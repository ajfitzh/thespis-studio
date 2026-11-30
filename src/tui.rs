use crate::{
    musicxml::{self, ScoreDocument},
    script::{self, PlaybackLink, ScriptDocument},
    timeline::{self, ScoreTimeline},
    transport::{PlaybackState, Transport, TransportCommand},
};
use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use ratatui::{
    layout::Alignment,
    widgets::{Block, Paragraph},
    Frame,
};
use std::time::{Duration, Instant};

const VISIBLE_SCRIPT_BLOCKS: usize = 10;

struct ReaderState {
    selected_index: usize,
    scroll_offset: usize,
    follow_playback: bool,
    status: String,
}

impl ReaderState {
    fn new(script_document: Option<&ScriptDocument>) -> Self {
        let status = if script_document.is_some() {
            "Silent transport ready. Space: Play/Pause | Enter: Jump | l: Loop Vamp | f: Follow"
                .to_owned()
        } else {
            "Load both a script and score timeline to enable cue transport.".to_owned()
        };

        Self {
            selected_index: 0,
            scroll_offset: 0,
            follow_playback: true,
            status,
        }
    }

    fn move_selection(&mut self, script_document: &ScriptDocument, delta: isize) {
        let block_count = script_document.blocks.len();

        if block_count == 0 {
            return;
        }

        self.selected_index = self
            .selected_index
            .saturating_add_signed(delta)
            .min(block_count - 1);

        self.ensure_selection_visible(block_count);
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
        self.ensure_selection_visible(script_document.blocks.len());
    }

    fn ensure_selection_visible(&mut self, block_count: usize) {
        if self.selected_index < self.scroll_offset {
            self.scroll_offset = self.selected_index;
        }

        let final_visible_index = self.scroll_offset + VISIBLE_SCRIPT_BLOCKS;

        if self.selected_index >= final_visible_index {
            self.scroll_offset = self.selected_index + 1 - VISIBLE_SCRIPT_BLOCKS;
        }

        let maximum_offset = block_count.saturating_sub(VISIBLE_SCRIPT_BLOCKS);
        self.scroll_offset = self.scroll_offset.min(maximum_offset);
    }
}

pub fn run(
    preflight_summary: &str,
    score: Option<&ScoreDocument>,
    timeline: Option<&ScoreTimeline>,
    script_document: Option<&ScriptDocument>,
) -> Result<()> {
    let mut reader = ReaderState::new(script_document);
    let mut transport = timeline.map(Transport::new).transpose()?;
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

                if let Some(script_document) = script_document {
                    reader.select_active_block(script_document, transport);
                }
            }

            terminal.draw(|frame| {
                render(
                    frame,
                    preflight_summary,
                    score,
                    timeline,
                    script_document,
                    transport.as_ref(),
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

            match key.code {
                KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                KeyCode::Up | KeyCode::Char('k') => {
                    if let Some(script_document) = script_document {
                        reader.move_selection(script_document, -1);
                        reader.status = "Selected previous script block.".to_owned();
                    }
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if let Some(script_document) = script_document {
                        reader.move_selection(script_document, 1);
                        reader.status = "Selected next script block.".to_owned();
                    }
                }
                KeyCode::Char('f') => {
                    reader.follow_playback = !reader.follow_playback;
                    reader.status = format!(
                        "Follow Playback: {}",
                        if reader.follow_playback { "ON" } else { "OFF" }
                    );
                }
                KeyCode::Char(' ') => toggle_play_pause(transport.as_mut(), &mut reader.status),
                KeyCode::Char('s') => stop_transport(transport.as_mut(), &mut reader.status),
                KeyCode::Enter => jump_to_selected(
                    script_document,
                    transport.as_mut(),
                    reader.selected_index,
                    &mut reader.status,
                ),
                KeyCode::Char('l') => toggle_selected_vamp_loop(
                    script_document,
                    transport.as_mut(),
                    reader.selected_index,
                    &mut reader.status,
                ),
                _ => {}
            }
        }
    })?;

    Ok(())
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
        *status = "No script block is selected.".to_owned();
        return;
    };

    *status = apply_jump_link(transport, &block.playback_link, &block.id);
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
        *status = "No script block is selected.".to_owned();
        return;
    };

    let Some(music_ref) = block.playback_link.music_ref.as_ref() else {
        *status = "Selected block has no MusicXML measure range to loop.".to_owned();
        return;
    };

    let existing_loop = transport.snapshot().loop_range;

    let command = match existing_loop {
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

fn render(
    frame: &mut Frame,
    preflight_summary: &str,
    score: Option<&ScoreDocument>,
    timeline: Option<&ScoreTimeline>,
    script_document: Option<&ScriptDocument>,
    transport: Option<&Transport>,
    reader: &ReaderState,
) {
    let score_text = score
        .map(musicxml::format_summary)
        .unwrap_or_else(|| "No score file loaded.".to_owned());

    let timeline_text = timeline
        .map(timeline::format_timeline_summary)
        .unwrap_or_else(|| "No score-partwise event timeline is available.".to_owned());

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

    let reader_text = match (script_document, transport) {
        (Some(script_document), transport) => {
            let active_id = transport
                .and_then(|transport| transport.active_script_block(script_document))
                .map(|block| block.id.as_str());

            let visible_blocks = script_document
                .blocks
                .iter()
                .enumerate()
                .skip(reader.scroll_offset)
                .take(VISIBLE_SCRIPT_BLOCKS)
                .map(|(index, block)| {
                    let selected_marker = if index == reader.selected_index {
                        ">"
                    } else {
                        " "
                    };
                    let active_marker = if active_id == Some(block.id.as_str()) {
                        "*"
                    } else {
                        " "
                    };

                    format!(
                        "{selected_marker}{active_marker} {}",
                        script::format_inline_block(block)
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");

            format!(
                "Follow Playback: {}\n\
                 Controls: Up/Down or j/k select | Enter jump | Space play/pause | s stop | l loop vamp | f follow toggle\n\
                 Reader (* = active playback block):\n{}",
                if reader.follow_playback { "ON" } else { "OFF" },
                visible_blocks
            )
        }
        _ => "No rehearsal script loaded.".to_owned(),
    };

    let text = format!(
        "Thespis Studio — Interactive Reader Transport\n\n\
         {transport_text}\n\
         Status: {}\n\n\
         Score:\n{score_text}\n\n\
         Timeline:\n{timeline_text}\n\n\
         Inline Script Reader:\n{reader_text}\n\n\
         Startup preflight:\n{preflight_summary}",
        reader.status
    );

    let panel = Paragraph::new(text)
        .block(Block::bordered().title(" Thespis Studio — TUI "))
        .alignment(Alignment::Left);

    frame.render_widget(panel, frame.area());
}
