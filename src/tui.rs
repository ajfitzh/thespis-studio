#[cfg(feature = "audio")]
use crate::audio_bridge::AudioBridge;

use crate::{
    cue_readout::{self, CueReadoutMode},
    musicxml::ScoreDocument,
    project::ReaderPreferences,
    script::{self, BlockVisibility, PlaybackLink, RehearsalVisibility, ScriptDocument},
    session, show_runtime,
    stage::{self},
    timeline::{self, ScoreTimeline},
    transport::{PlaybackState, Transport, TransportCommand},
};
use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::{
    layout::{Constraint, Direction, Layout},
    style::{Color, Style},
    widgets::{Block, Borders, Paragraph, Wrap},
    Frame,
};
use std::time::{Duration, Instant};

const VISIBLE_SCRIPT_BLOCKS: usize = 9;
const DEFAULT_SESSION_PATH: &str = ".thespis/session-state.json";

struct ReaderState {
    selected_index: usize,
    scroll_offset: usize,
    follow_playback: bool,
    selected_character: Option<String>,
    rehearsal_visibility: RehearsalVisibility,
    cue_readout_mode: CueReadoutMode,
    status: String,
    editing: bool,
    editing_block_id: Option<String>,
    edit_buffer: String,
}

impl ReaderState {
    fn new(
        script_document: Option<&ScriptDocument>,
        initial_preferences: Option<&ReaderPreferences>,
    ) -> Self {
        let status = if script_document.is_some() {
            "Silent transport ready. Space: Play/Pause | Enter: Jump | l: Loop Vamp | f: Follow"
                .to_owned()
        } else {
            "Load both a script and score timeline to enable cue transport.".to_owned()
        };

        let preferences = initial_preferences.cloned().unwrap_or_default();

        let saved_selected_index = script_document
            .and_then(|script_document| {
                script_document
                    .runtime_selected_block_id
                    .as_deref()
                    .and_then(|saved_block_id| {
                        script_document
                            .blocks
                            .iter()
                            .position(|block| block.id == saved_block_id)
                    })
            })
            .unwrap_or(0);

        let mut reader = Self {
            selected_index: saved_selected_index,
            scroll_offset: 0,
            follow_playback: preferences.follow_playback,
            selected_character: preferences.selected_character,
            rehearsal_visibility: preferences.rehearsal_visibility,
            cue_readout_mode: preferences.cue_readout_mode,
            status,
            editing: false,
            editing_block_id: None,
            edit_buffer: String::new(),
        };

        if let Some(script_document) = script_document {
            let visible_indices = reader.visible_indices(script_document, None);

            if !visible_indices.contains(&reader.selected_index) {
                reader.selected_index = *visible_indices.first().unwrap_or(&0);
            }

            reader.ensure_selection_visible(&visible_indices);
        }

        reader
    }

    fn visible_indices(
        &self,
        script_document: &ScriptDocument,
        active_block_id: Option<&str>,
    ) -> Vec<usize> {
        script_document
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(index, block)| {
                let is_active = active_block_id == Some(block.id.as_str());

                let visibility = script::block_visibility(
                    block,
                    self.selected_character.as_deref(),
                    self.rehearsal_visibility,
                    is_active,
                );

                (visibility != BlockVisibility::Hidden).then_some(index)
            })
            .collect()
    }

    fn move_selection(
        &mut self,
        script_document: &ScriptDocument,
        active_block_id: Option<&str>,
        delta: isize,
    ) {
        let visible_indices = self.visible_indices(script_document, active_block_id);

        if visible_indices.is_empty() {
            return;
        }

        let selected_position = visible_indices
            .iter()
            .position(|index| *index == self.selected_index)
            .unwrap_or(0);

        let updated_position = selected_position
            .saturating_add_signed(delta)
            .min(visible_indices.len() - 1);

        self.selected_index = visible_indices[updated_position];
        self.ensure_selection_visible(&visible_indices);
    }

    fn select_active_block(&mut self, script_document: &ScriptDocument, transport: &Transport) {
        if !self.follow_playback {
            return;
        }

        let Some(active_block) = transport.active_script_block(script_document) else {
            return;
        };

        let Some(index) = script_document
            .blocks
            .iter()
            .position(|block| block.id == active_block.id)
        else {
            return;
        };

        self.selected_index = index;

        let visible_indices = self.visible_indices(script_document, Some(active_block.id.as_str()));
        self.ensure_selection_visible(&visible_indices);
    }

    fn ensure_selection_visible(&mut self, visible_indices: &[usize]) {
        let Some(selected_position) = visible_indices
            .iter()
            .position(|index| *index == self.selected_index)
        else {
            self.selected_index = *visible_indices.first().unwrap_or(&0);
            self.scroll_offset = 0;
            return;
        };

        if selected_position < self.scroll_offset {
            self.scroll_offset = selected_position;
        }

        let final_visible_position = self.scroll_offset + VISIBLE_SCRIPT_BLOCKS;

        if selected_position >= final_visible_position {
            self.scroll_offset = selected_position + 1 - VISIBLE_SCRIPT_BLOCKS;
        }

        let maximum_offset = visible_indices.len().saturating_sub(VISIBLE_SCRIPT_BLOCKS);
        self.scroll_offset = self.scroll_offset.min(maximum_offset);
    }

    fn cycle_character(&mut self, script_document: &ScriptDocument, active_block_id: Option<&str>) {
        let characters = script::available_characters(script_document);

        self.selected_character = match self.selected_character.as_deref() {
            None => characters.first().cloned(),
            Some(current_character) => {
                let next_index = characters
                    .iter()
                    .position(|character| character == current_character)
                    .map(|index| index + 1)
                    .unwrap_or(0);

                characters.get(next_index).cloned()
            }
        };

        let visible_indices = self.visible_indices(script_document, active_block_id);
        self.ensure_selection_visible(&visible_indices);

        self.status = match &self.selected_character {
            Some(character) => format!("Selected rehearsal character: {character}."),
            None => "Selected rehearsal character: none.".to_owned(),
        };
    }

    fn cycle_rehearsal_visibility(
        &mut self,
        script_document: &ScriptDocument,
        active_block_id: Option<&str>,
    ) {
        self.rehearsal_visibility = self.rehearsal_visibility.next();

        let visible_indices = self.visible_indices(script_document, active_block_id);
        self.ensure_selection_visible(&visible_indices);

        self.status = format!("Rehearsal Mode: {}.", self.rehearsal_visibility.label());
    }
}

pub fn run(
    preflight_summary: &str,
    score: Option<&ScoreDocument>,
    timeline: Option<&ScoreTimeline>,
    mut script_document: Option<ScriptDocument>,
    initial_preferences: Option<&ReaderPreferences>,
) -> Result<()> {
    let mut reader = ReaderState::new(script_document.as_ref(), initial_preferences);
    let mut transport = timeline.map(Transport::new).transpose()?;

    #[cfg(feature = "audio")]
    let mut audio_bridge = timeline.map(|timeline| {
        AudioBridge::prepare_with_backing(
            timeline,
            script_document
                .as_ref()
                .and_then(script::configured_backing_audio_path),
            script_document
                .as_ref()
                .and_then(|script_document| script_document.runtime_soundfont_path.as_deref()),
        )
    });

    let mut previous_frame_time = Instant::now();

    ratatui::run(|terminal| -> std::io::Result<()> {
        loop {
            let now = Instant::now();
            let elapsed_ms = now
                .saturating_duration_since(previous_frame_time)
                .as_millis()
                .min(u128::from(u64::MAX)) as u64;

            previous_frame_time = now;

            if let Some(transport) = transport.as_mut() {
                if let Err(error) = transport.apply(TransportCommand::AdvanceByMs(elapsed_ms)) {
                    reader.status = format!("Transport error: {error}");
                }

                if let Some(script_view) = script_document.as_ref() {
                    reader.select_active_block(script_view, transport);
                }
            }

            #[cfg(feature = "audio")]
            if let (Some(audio_bridge), Some(transport)) =
                (audio_bridge.as_mut(), transport.as_ref())
            {
                audio_bridge.synchronize(transport.snapshot());
            }

            #[cfg(feature = "audio")]
            let audio_status = audio_bridge.as_ref().map(AudioBridge::status);

            #[cfg(not(feature = "audio"))]
            let audio_status: Option<&str> =
                Some("Audio feature not compiled; silent transport mode is active.");

            terminal.draw(|frame| {
                render(
                    frame,
                    preflight_summary,
                    score,
                    timeline,
                    script_document.as_ref(),
                    transport.as_ref(),
                    audio_status,
                    &reader,
                )
            })?;

            if !event::poll(Duration::from_millis(50))? {
                continue;
            }

            let Event::Key(key) = event::read()? else {
                continue;
            };

            if key.kind != KeyEventKind::Press {
                continue;
            }

            if reader.editing {
                handle_edit_key(
                    key.code,
                    key.modifiers,
                    script_document.as_mut(),
                    &mut reader,
                );
                continue;
            }

            let active_block_id = script_document
                .as_ref()
                .and_then(|script_view| {
                    transport
                        .as_ref()
                        .and_then(|transport| transport.active_script_block(script_view))
                })
                .map(|block| block.id.clone());

            match key.code {
                KeyCode::Char('q') | KeyCode::Esc => {
                    if let Err(error) = save_local_session(score, script_document.as_ref(), &reader)
                    {
                        eprintln!("Thespis session save warning: {error}");
                    }

                    return Ok(());
                }
                KeyCode::Char('e') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    export_visualizer_snapshot(
                        script_document.as_ref(),
                        transport.as_ref(),
                        active_block_id.as_deref(),
                        &mut reader.status,
                    );
                }
                KeyCode::Char('e') => {
                    begin_edit(script_document.as_ref(), reader.selected_index, &mut reader)
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    if let Some(script_view) = script_document.as_ref() {
                        reader.move_selection(script_view, active_block_id.as_deref(), -1);
                        reader.status = "Selected previous visible script block.".to_owned();
                    }
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if let Some(script_view) = script_document.as_ref() {
                        reader.move_selection(script_view, active_block_id.as_deref(), 1);
                        reader.status = "Selected next visible script block.".to_owned();
                    }
                }
                KeyCode::Char('f') => {
                    reader.follow_playback = !reader.follow_playback;
                    reader.status = format!(
                        "Follow Playback: {}",
                        if reader.follow_playback { "ON" } else { "OFF" }
                    );
                }
                KeyCode::Char('c') => {
                    if let Some(script_view) = script_document.as_ref() {
                        reader.cycle_character(script_view, active_block_id.as_deref());
                    }
                }
                KeyCode::Char('h') => {
                    if let Some(script_view) = script_document.as_ref() {
                        reader.cycle_rehearsal_visibility(script_view, active_block_id.as_deref());
                    }
                }
                KeyCode::Char('r') => {
                    reader.cue_readout_mode = reader.cue_readout_mode.next();
                    reader.status = reader.cue_readout_mode.status_text();
                }
                KeyCode::Char(' ') => toggle_play_pause(transport.as_mut(), &mut reader.status),
                KeyCode::Char('s') => stop_transport(transport.as_mut(), &mut reader.status),
                KeyCode::Enter => {
                    jump_to_selected(
                        script_document.as_ref(),
                        transport.as_mut(),
                        reader.selected_index,
                        &mut reader.status,
                    );

                    #[cfg(feature = "audio")]
                    trigger_selected_cue_audio(
                        script_document.as_ref(),
                        audio_bridge.as_mut(),
                        reader.selected_index,
                        &mut reader.status,
                    );

                    trigger_selected_system_tts(
                        script_document.as_ref(),
                        reader.cue_readout_mode,
                        reader.selected_index,
                        &mut reader.status,
                    );
                }
                KeyCode::Char('l') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    match save_local_session(score, script_document.as_ref(), &reader) {
                        Ok(()) => {
                            reader.status =
                                format!("Saved local session state to {DEFAULT_SESSION_PATH}.");
                        }
                        Err(error) => {
                            reader.status = format!("Unable to save local session state: {error}");
                        }
                    }
                }
                KeyCode::Char('l') => toggle_selected_vamp_loop(
                    script_document.as_ref(),
                    transport.as_mut(),
                    reader.selected_index,
                    &mut reader.status,
                ),
                _ => {}
            }

            #[cfg(feature = "audio")]
            if let (Some(audio_bridge), Some(transport)) =
                (audio_bridge.as_mut(), transport.as_ref())
            {
                audio_bridge.synchronize(transport.snapshot());
            }
        }
    })?;

    Ok(())
}

fn begin_edit(
    script_document: Option<&ScriptDocument>,
    selected_index: usize,
    reader: &mut ReaderState,
) {
    let Some(script_document) = script_document else {
        reader.status = "No rehearsal script is loaded.".to_owned();
        return;
    };

    let Some(block) = script_document.blocks.get(selected_index) else {
        reader.status = "No script block is selected.".to_owned();
        return;
    };

    reader.editing = true;
    reader.editing_block_id = Some(block.id.clone());
    reader.edit_buffer = block.text.clone();
    reader.status = format!(
        "Editing {}. Ctrl-S saves. Esc cancels. Transport controls are reserved while typing.",
        block.id
    );
}

fn handle_edit_key(
    key_code: KeyCode,
    modifiers: KeyModifiers,
    script_document: Option<&mut ScriptDocument>,
    reader: &mut ReaderState,
) {
    if key_code == KeyCode::Esc {
        reader.editing = false;
        reader.editing_block_id = None;
        reader.edit_buffer.clear();
        reader.status = "Cancelled text edit without changing the script.".to_owned();
        return;
    }

    if key_code == KeyCode::Char('s') && modifiers.contains(KeyModifiers::CONTROL) {
        save_current_edit(script_document, reader);
        return;
    }

    match key_code {
        KeyCode::Backspace => {
            reader.edit_buffer.pop();
        }
        KeyCode::Enter => {
            reader.edit_buffer.push('\n');
        }
        KeyCode::Char(character) => {
            reader.edit_buffer.push(character);
        }
        _ => {}
    }
}

fn save_current_edit(script_document: Option<&mut ScriptDocument>, reader: &mut ReaderState) {
    let Some(script_document) = script_document else {
        reader.status = "No rehearsal script is loaded.".to_owned();
        return;
    };

    let Some(block_id) = reader.editing_block_id.clone() else {
        reader.status = "No script block is being edited.".to_owned();
        return;
    };

    if let Err(error) =
        script::update_block_text(script_document, &block_id, reader.edit_buffer.clone())
    {
        reader.status = format!("Unable to apply text edit: {error}");
        return;
    }

    let Some(destination) = script_document.source_path.clone() else {
        reader.status =
            "Edited block is valid, but no source path is available for saving.".to_owned();
        return;
    };

    match script::save_file(script_document, &destination) {
        Ok(()) => {
            reader.editing = false;
            reader.editing_block_id = None;
            reader.edit_buffer.clear();
            reader.status = format!(
                "Saved updated block {block_id} to {}.",
                destination.display()
            );
        }
        Err(error) => {
            reader.status = format!("Unable to save edited script: {error}");
        }
    }
}

fn export_visualizer_snapshot(
    script_document: Option<&ScriptDocument>,
    transport: Option<&Transport>,
    active_script_block_id: Option<&str>,
    status: &mut String,
) {
    let Some(script_document) = script_document else {
        *status = "No rehearsal script is loaded.".to_owned();
        return;
    };

    let Some(stage_map) = script_document.runtime_stage_map.as_ref() else {
        *status = "No stage map is attached to the active rehearsal project.".to_owned();
        return;
    };

    let runtime_stage_state = resolve_runtime_stage_state(
        stage_map,
        script_document,
        transport,
        active_script_block_id,
    );

    let transport_time_ms = transport.map(|transport| transport.snapshot().audio_timestamp_ms);

    match stage::save_visualizer_snapshot(
        stage_map,
        active_script_block_id,
        transport_time_ms,
        Some(&runtime_stage_state),
        stage::DEFAULT_VISUALIZER_SNAPSHOT_PATH,
    ) {
        Ok(()) => {
            *status = format!(
                "Exported visualizer snapshot to {}.",
                stage::DEFAULT_VISUALIZER_SNAPSHOT_PATH
            );
        }
        Err(error) => {
            *status = format!("Unable to export visualizer snapshot: {error}");
        }
    }
}

fn save_local_session(
    score: Option<&ScoreDocument>,
    script_document: Option<&ScriptDocument>,
    reader: &ReaderState,
) -> Result<()> {
    let selected_block_id = script_document
        .and_then(|script_document| script_document.blocks.get(reader.selected_index))
        .map(|block| block.id.clone());

    let session_state = session::SessionState {
        schema_version: session::SESSION_SCHEMA_VERSION,
        last_project_path: script_document
            .and_then(|script_document| script_document.runtime_project_path.clone()),
        last_musicxml_path: score.and_then(|score| score.source_path.clone()),
        last_script_path: script_document
            .and_then(|script_document| script_document.source_path.clone()),
        last_selected_block_id: selected_block_id,
        reader: ReaderPreferences {
            follow_playback: reader.follow_playback,
            selected_character: reader.selected_character.clone(),
            rehearsal_visibility: reader.rehearsal_visibility,
            cue_readout_mode: reader.cue_readout_mode,
        },
    };

    session::save_file(&session_state, DEFAULT_SESSION_PATH)
}

fn toggle_play_pause(transport: Option<&mut Transport>, status: &mut String) {
    let Some(transport) = transport else {
        *status = "No score-partwise timeline is available for transport.".to_owned();
        return;
    };

    let command = match transport.snapshot().state {
        PlaybackState::Playing => TransportCommand::Pause,
        PlaybackState::Stopped | PlaybackState::Paused => TransportCommand::Play,
    };

    match transport.apply(command) {
        Ok(snapshot) => {
            *status = format!("Transport is now {:?}.", snapshot.state);
        }
        Err(error) => {
            *status = format!("Transport error: {error}");
        }
    }
}

fn stop_transport(transport: Option<&mut Transport>, status: &mut String) {
    let Some(transport) = transport else {
        *status = "No score-partwise timeline is available for transport.".to_owned();
        return;
    };

    match transport.apply(TransportCommand::Stop) {
        Ok(_) => {
            *status = "Transport stopped and returned to the beginning.".to_owned();
        }
        Err(error) => {
            *status = format!("Transport error: {error}");
        }
    }
}

fn jump_to_selected(
    script_document: Option<&ScriptDocument>,
    transport: Option<&mut Transport>,
    selected_index: usize,
    status: &mut String,
) {
    let Some(script_document) = script_document else {
        *status = "No rehearsal script is loaded.".to_owned();
        return;
    };

    let Some(transport) = transport else {
        *status = "No score-partwise timeline is available for transport.".to_owned();
        return;
    };

    let Some(block) = script_document.blocks.get(selected_index) else {
        *status = "No visible script block is selected.".to_owned();
        return;
    };

    *status = apply_jump_link(transport, &block.playback_link, &block.id);
}

fn trigger_selected_system_tts(
    script_document: Option<&ScriptDocument>,
    cue_readout_mode: CueReadoutMode,
    selected_index: usize,
    status: &mut String,
) {
    if cue_readout_mode != CueReadoutMode::SystemTtsHook {
        return;
    }

    let Some(script_document) = script_document else {
        return;
    };

    let Some(block) = script_document.blocks.get(selected_index) else {
        return;
    };

    if script::configured_cue_audio_path(block).is_some() {
        return;
    }

    match cue_readout::speak_nonblocking(&block.text) {
        Ok(message) => {
            *status = format!("{} {message}", *status);
        }
        Err(error) => {
            *status = format!("{} System TTS unavailable: {error}", *status);
        }
    }
}

#[cfg(feature = "audio")]
fn trigger_selected_cue_audio(
    script_document: Option<&ScriptDocument>,
    audio_bridge: Option<&mut AudioBridge>,
    selected_index: usize,
    status: &mut String,
) {
    let Some(script_document) = script_document else {
        return;
    };

    let Some(audio_bridge) = audio_bridge else {
        return;
    };

    let Some(block) = script_document.blocks.get(selected_index) else {
        return;
    };

    let Some(cue_audio_path) = script::configured_cue_audio_path(block) else {
        return;
    };

    audio_bridge.trigger_cue_asset(cue_audio_path);
    *status = format!("{} {}", *status, audio_bridge.status());
}

fn toggle_selected_vamp_loop(
    script_document: Option<&ScriptDocument>,
    transport: Option<&mut Transport>,
    selected_index: usize,
    status: &mut String,
) {
    let Some(script_document) = script_document else {
        *status = "No rehearsal script is loaded.".to_owned();
        return;
    };

    let Some(transport) = transport else {
        *status = "No score-partwise timeline is available for transport.".to_owned();
        return;
    };

    let Some(block) = script_document.blocks.get(selected_index) else {
        *status = "No visible script block is selected.".to_owned();
        return;
    };

    let Some(music_ref) = block.playback_link.music_ref.as_ref() else {
        *status = "Selected block has no MusicXML measure range to loop.".to_owned();
        return;
    };

    let command = match transport.snapshot().loop_range {
        Some(loop_range)
            if loop_range.start_measure == music_ref.measure_start
                && loop_range.end_measure == music_ref.measure_end =>
        {
            TransportCommand::ClearLoop
        }
        _ => TransportCommand::SetLoopMeasureRange {
            start_measure: music_ref.measure_start,
            end_measure: music_ref.measure_end,
        },
    };

    match transport.apply(command) {
        Ok(snapshot) => {
            *status = match snapshot.loop_range {
                Some(loop_range) => format!(
                    "Loop Vamp enabled for M. {}–{}.",
                    loop_range.start_measure, loop_range.end_measure
                ),
                None => "Loop Vamp cleared.".to_owned(),
            };
        }
        Err(error) => {
            *status = format!("Unable to change vamp loop: {error}");
        }
    }
}

fn apply_jump_link(transport: &mut Transport, link: &PlaybackLink, block_id: &str) -> String {
    let command = if let Some(music_ref) = link.music_ref.as_ref() {
        TransportCommand::SeekMeasure(music_ref.measure_start)
    } else if let Some(audio_timestamp_ms) = link.audio_timestamp_ms {
        TransportCommand::SeekAudioMs(audio_timestamp_ms)
    } else {
        return format!("Block {block_id} has no audio or MusicXML cue link.");
    };

    match transport.apply(command) {
        Ok(snapshot) => format!(
            "Jumped to {block_id}: tick {} | measure {:?} | {} ms.",
            snapshot.current_tick, snapshot.current_measure, snapshot.audio_timestamp_ms
        ),
        Err(error) => format!("Unable to jump to {block_id}: {error}"),
    }
}

fn resolve_runtime_stage_state(
    stage_map: &stage::StageMap,
    script_document: &ScriptDocument,
    transport: Option<&Transport>,
    active_script_block_id: Option<&str>,
) -> show_runtime::RuntimeStageState {
    let script_block_ids = script_document
        .blocks
        .iter()
        .map(|block| block.id.clone())
        .collect::<Vec<_>>();

    let current_ms = transport
        .map(|transport| transport.snapshot().audio_timestamp_ms)
        .unwrap_or(0);

    let script_block_starts_ms = script_document
        .blocks
        .iter()
        .map(|block| {
            transport
                .and_then(|transport| transport.script_block_start_ms(block))
                .or(block.playback_link.audio_timestamp_ms)
                .unwrap_or(0)
        })
        .collect::<Vec<_>>();

    show_runtime::resolve(
        stage_map,
        &script_block_ids,
        &script_block_starts_ms,
        active_script_block_id,
        current_ms,
    )
}

fn render_runtime_ascii_grid(
    stage_map: &stage::StageMap,
    runtime_stage_state: &show_runtime::RuntimeStageState,
) -> String {
    const COLUMNS: usize = 32;
    const ROWS: usize = 12;

    let mut grid = vec![vec!['.'; COLUMNS]; ROWS];

    for set_piece in &stage_map.set_pieces {
        let left = map_stage_x(stage_map, set_piece.x, COLUMNS);
        let top = map_stage_y(stage_map, set_piece.y, ROWS);
        let right = map_stage_x(stage_map, set_piece.x + set_piece.width, COLUMNS);
        let bottom = map_stage_y(stage_map, set_piece.y + set_piece.height, ROWS);

        for row in grid
            .iter_mut()
            .take(bottom.min(ROWS - 1) + 1)
            .skip(top.min(ROWS - 1))
        {
            for cell in row
                .iter_mut()
                .take(right.min(COLUMNS - 1) + 1)
                .skip(left.min(COLUMNS - 1))
            {
                *cell = '#';
            }
        }
    }

    for actor_position in &runtime_stage_state.actors {
        let column = map_stage_x(stage_map, actor_position.x, COLUMNS);
        let row = map_stage_y(stage_map, actor_position.y, ROWS);

        let marker = actor_position
            .actor
            .chars()
            .next()
            .unwrap_or('?')
            .to_ascii_uppercase();

        grid[row.min(ROWS - 1)][column.min(COLUMNS - 1)] = marker;
    }

    let mut output = String::new();
    output.push('+');
    output.push_str(&"-".repeat(COLUMNS));
    output.push_str("+\n");

    for row in grid {
        output.push('|');
        output.extend(row);
        output.push_str("|\n");
    }

    output.push('+');
    output.push_str(&"-".repeat(COLUMNS));
    output.push('+');

    output
}

fn map_stage_x(stage_map: &stage::StageMap, x: f32, columns: usize) -> usize {
    let ratio = (x / stage_map.bounds.width).clamp(0.0, 1.0);
    (ratio * (columns.saturating_sub(1)) as f32).round() as usize
}

fn map_stage_y(stage_map: &stage::StageMap, y: f32, rows: usize) -> usize {
    let ratio = (y / stage_map.bounds.height).clamp(0.0, 1.0);
    (ratio * (rows.saturating_sub(1)) as f32).round() as usize
}

// Explicit references avoid allocating a transient render view-model.
#[allow(clippy::too_many_arguments)]
fn render(
    frame: &mut Frame,
    preflight_summary: &str,
    score: Option<&ScoreDocument>,
    timeline: Option<&ScoreTimeline>,
    script_document: Option<&ScriptDocument>,
    transport: Option<&Transport>,
    audio_status: Option<&str>,
    reader: &ReaderState,
) {
    let areas = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(8),
            Constraint::Length(16),
            Constraint::Min(8),
            Constraint::Length(7),
        ])
        .split(frame.area());

    let score_title = score
        .map(|score| score.title.as_str())
        .unwrap_or("No score loaded");

    let transport_text = transport
        .map(|transport| {
            let snapshot = transport.snapshot();
            let loop_text = snapshot
                .loop_range
                .map(|loop_range| {
                    format!(
                        " | Loop M. {}–{}",
                        loop_range.start_measure, loop_range.end_measure
                    )
                })
                .unwrap_or_default();

            format!(
                "Silent Transport: {:?} | {} ms | tick {} | measure {:?}{}",
                snapshot.state,
                snapshot.audio_timestamp_ms,
                snapshot.current_tick,
                snapshot.current_measure,
                loop_text
            )
        })
        .unwrap_or_else(|| "Silent Transport: unavailable".to_owned());

    let timeline_text = timeline
        .map(timeline::format_timeline_summary)
        .unwrap_or_else(|| "No score-partwise event timeline is available.".to_owned());

    let character_text = reader.selected_character.as_deref().unwrap_or("None");

    let header_text = format!(
        "{transport_text}\n\
         Score: {score_title}\n\
         {timeline_text}\n\
         Follow: {} | Character: {character_text} | Rehearsal: {} | Cue Readout: {}
         Audio: {}",
        if reader.follow_playback { "ON" } else { "OFF" },
        reader.rehearsal_visibility.label(),
        reader.cue_readout_mode.label(),
        audio_status.unwrap_or("Audio state unavailable.")
    );

    let header = Paragraph::new(header_text)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Transport / Score "),
        )
        .wrap(Wrap { trim: true });

    frame.render_widget(header, areas[0]);

    let active_stage_block_id = match (script_document, transport) {
        (Some(script_document), Some(transport)) => transport
            .active_script_block(script_document)
            .map(|block| block.id.as_str()),
        _ => None,
    };

    let stage_text = match script_document
        .and_then(|script_document| script_document.runtime_stage_map.as_ref())
    {
        Some(stage_map) => {
            let cue_label = active_stage_block_id.unwrap_or("no active script block");

            let runtime_stage_state = script_document
                .map(|script_document| {
                    resolve_runtime_stage_state(
                        stage_map,
                        script_document,
                        transport,
                        active_stage_block_id,
                    )
                })
                .unwrap_or_default();

            let blocking_readout = if runtime_stage_state.stage_cleared {
                "Blocking: STAGE CLEARED".to_owned()
            } else if runtime_stage_state.actors.is_empty() {
                "Blocking: no cue has occurred yet".to_owned()
            } else {
                format!(
                    "Blocking: {} active actor position(s)",
                    runtime_stage_state.actors.len()
                )
            };

            format!(
                "{}
Active cue: {cue_label}
{}
{}
{}",
                stage::format_summary(stage_map),
                show_runtime::format_lighting(&runtime_stage_state),
                blocking_readout,
                render_runtime_ascii_grid(stage_map, &runtime_stage_state)
            )
        }
        None => "No stage map is attached to the active rehearsal project.".to_owned(),
    };

    let stage_panel = Paragraph::new(stage_text)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" 2D Stage Map / Blocking + Lighting "),
        )
        .wrap(Wrap { trim: true });

    frame.render_widget(stage_panel, areas[1]);

    let reader_text = match (script_document, transport) {
        (Some(script_document), transport) => {
            let active_id = transport
                .and_then(|transport| transport.active_script_block(script_document))
                .map(|block| block.id.as_str());

            let visible_indices = reader.visible_indices(script_document, active_id);

            let lines = visible_indices
                .iter()
                .skip(reader.scroll_offset)
                .take(VISIBLE_SCRIPT_BLOCKS)
                .map(|index| {
                    let block = &script_document.blocks[*index];
                    let is_selected = *index == reader.selected_index;
                    let is_active = active_id == Some(block.id.as_str());

                    let visibility = script::block_visibility(
                        block,
                        reader.selected_character.as_deref(),
                        reader.rehearsal_visibility,
                        is_active,
                    );

                    let selected_marker = if is_selected { ">" } else { " " };
                    let active_marker = if is_active { "*" } else { " " };
                    let dim_marker = if visibility == BlockVisibility::Dimmed {
                        "~"
                    } else {
                        " "
                    };

                    format!(
                        "{selected_marker}{active_marker}{dim_marker} {}",
                        script::format_inline_block(block)
                    )
                })
                .collect::<Vec<_>>()
                .join("\n\n");

            if lines.is_empty() {
                "No script blocks remain visible under the selected rehearsal filter.".to_owned()
            } else {
                lines
            }
        }
        _ => "No rehearsal script loaded.".to_owned(),
    };

    let reader_panel = Paragraph::new(reader_text)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Inline Script Reader — > selected | * active | ~ dimmed "),
        )
        .wrap(Wrap { trim: true });

    frame.render_widget(reader_panel, areas[2]);

    let controls_text = if reader.editing {
        format!(
            "EDIT MODE — block: {}\n\
             Ctrl-S save | Esc cancel | Enter newline | Backspace delete\n\
             Buffer:\n{}",
            reader.editing_block_id.as_deref().unwrap_or("unknown"),
            reader.edit_buffer
        )
    } else {
        "Controls: Up/Down or j/k select | e edit | Enter jump | Space play/pause | s stop | l loop vamp\n\
         f Follow Playback | c character | h rehearsal mode | r cue readout | Ctrl-E export snapshot | Ctrl-L save session | q/Esc exit"
            .to_owned()
    };

    let footer_text = format!(
        "Status: {}\n\
         {}\n\
         Cue Readout: {}\n\
         Preflight: {}",
        reader.status,
        controls_text,
        reader.cue_readout_mode.status_text(),
        preflight_summary
    );

    let footer = Paragraph::new(footer_text)
        .style(Style::default().fg(Color::White))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Rehearsal Controls "),
        )
        .wrap(Wrap { trim: true });

    frame.render_widget(footer, areas[3]);
}
