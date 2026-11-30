#[cfg(feature = "audio")]
use crate::audio_bridge::AudioBridge;

use crate::{
    cue_readout::{self, CueReadoutMode},
    musicxml::{self, ScoreDocument},
    project::{self, ReaderPreferences},
    script::{self, BlockVisibility, PlaybackLink, RehearsalVisibility, ScriptDocument},
    session,
    show_runtime::{self, RuntimeStageState},
    stage::{self, StageMap},
    timeline::{self, ScoreTimeline},
    transport::{PlaybackState, Transport, TransportCommand},
};
use anyhow::Result;
use eframe::egui;
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

pub fn run(
    preflight_summary: String,
    score: Option<ScoreDocument>,
    timeline: Option<ScoreTimeline>,
    script_document: Option<ScriptDocument>,
    initial_preferences: Option<ReaderPreferences>,
) -> Result<()> {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1080.0, 820.0])
            .with_min_inner_size([720.0, 560.0]),
        ..Default::default()
    };

    let app_creator = Box::new(move |_creation_context: &eframe::CreationContext<'_>| {
        Ok::<Box<dyn eframe::App>, Box<dyn std::error::Error + Send + Sync>>(Box::new(
            StudioApp::new(
                preflight_summary,
                score,
                timeline,
                script_document,
                initial_preferences,
            ),
        ))
    });

    eframe::run_native("Thespis Studio", native_options, app_creator)
        .map_err(|error| anyhow::anyhow!("{error}"))?;

    Ok(())
}

struct StudioApp {
    preflight_summary: String,
    selected_score_file: Option<PathBuf>,
    selected_script_file: Option<PathBuf>,
    score: Option<ScoreDocument>,
    timeline: Option<ScoreTimeline>,
    script_document: Option<ScriptDocument>,
    transport: Option<Transport>,

    #[cfg(feature = "audio")]
    audio_bridge: Option<AudioBridge>,

    selected_block_id: Option<String>,
    follow_playback: bool,
    selected_character: Option<String>,
    rehearsal_visibility: RehearsalVisibility,
    cue_readout_mode: CueReadoutMode,
    transport_status: String,
    previous_update: Instant,
    score_import_error: Option<String>,
    script_import_error: Option<String>,
    editing_block_id: Option<String>,
    editing_text: String,
    script_dirty: bool,
    selected_stage_actor: Option<String>,
    stage_dirty: bool,
}

impl StudioApp {
    fn new(
        preflight_summary: String,
        score: Option<ScoreDocument>,
        timeline: Option<ScoreTimeline>,
        script_document: Option<ScriptDocument>,
        initial_preferences: Option<ReaderPreferences>,
    ) -> Self {
        let selected_score_file = score.as_ref().and_then(|score| score.source_path.clone());
        let selected_script_file = script_document
            .as_ref()
            .and_then(|script_document| script_document.source_path.clone());

        let transport = timeline
            .as_ref()
            .and_then(|timeline| Transport::new(timeline).ok());

        #[cfg(feature = "audio")]
        let audio_bridge = timeline.as_ref().map(|timeline| {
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

        let selected_block_id = script_document.as_ref().and_then(|script_document| {
            script_document
                .runtime_selected_block_id
                .as_ref()
                .filter(|saved_block_id| {
                    script_document
                        .blocks
                        .iter()
                        .any(|block| &block.id == *saved_block_id)
                })
                .cloned()
                .or_else(|| script_document.blocks.first().map(|block| block.id.clone()))
        });

        let preferences = initial_preferences.unwrap_or_default();

        Self {
            preflight_summary,
            selected_score_file,
            selected_script_file,
            score,
            timeline,
            script_document,
            transport,

            #[cfg(feature = "audio")]
            audio_bridge,

            selected_block_id,
            follow_playback: preferences.follow_playback,
            selected_character: preferences.selected_character,
            rehearsal_visibility: preferences.rehearsal_visibility,
            cue_readout_mode: preferences.cue_readout_mode,
            transport_status: "Silent transport ready. Audio output is not enabled yet.".to_owned(),
            previous_update: Instant::now(),
            score_import_error: None,
            script_import_error: None,
            editing_block_id: None,
            editing_text: String::new(),
            script_dirty: false,
            selected_stage_actor: None,
            stage_dirty: false,
        }
    }

    fn save_stage_map(&mut self) {
        let project_path = match self
            .script_document
            .as_ref()
            .and_then(|script_document| script_document.runtime_project_path.clone())
        {
            Some(project_path) => project_path,
            None => {
                self.transport_status =
                    "Save Stage Map requires a rehearsal project launched with --project."
                        .to_owned();
                return;
            }
        };

        let runtime_stage_map = match self
            .script_document
            .as_ref()
            .and_then(|script_document| script_document.runtime_stage_map.clone())
        {
            Some(stage_map) => stage_map,
            None => {
                self.transport_status =
                    "No stage map is attached to the active rehearsal project.".to_owned();
                return;
            }
        };

        match project::import_file(&project_path) {
            Ok(mut rehearsal_project) => {
                rehearsal_project.stage_map = Some(runtime_stage_map);

                match project::save_file(&rehearsal_project, &project_path) {
                    Ok(()) => {
                        self.stage_dirty = false;
                        self.transport_status =
                            format!("Saved stage map to {}.", project_path.display());
                    }
                    Err(error) => {
                        self.transport_status = format!("Unable to save stage map: {error}");
                    }
                }
            }
            Err(error) => {
                self.transport_status =
                    format!("Unable to reopen rehearsal project for stage save: {error}");
            }
        }
    }

    fn runtime_stage_state(
        &self,
        stage_map: &StageMap,
        active_script_block_id: Option<&str>,
    ) -> RuntimeStageState {
        let Some(script_document) = self.script_document.as_ref() else {
            return RuntimeStageState::default();
        };

        let script_block_ids = script_document
            .blocks
            .iter()
            .map(|block| block.id.clone())
            .collect::<Vec<_>>();

        let current_ms = self
            .transport
            .as_ref()
            .map(|transport| transport.snapshot().audio_timestamp_ms)
            .unwrap_or(0);

        let script_block_starts_ms = script_document
            .blocks
            .iter()
            .map(|block| {
                self.transport
                    .as_ref()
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

    fn update_blocking_cue(&mut self, blocking_cue: stage::BlockingCue) {
        let script_block_id = blocking_cue.script_block_id.clone();

        let Some(script_document) = self.script_document.as_mut() else {
            self.transport_status =
                "No rehearsal script is loaded for blocking editing.".to_owned();
            return;
        };

        let Some(stage_map) = script_document.runtime_stage_map.as_mut() else {
            self.transport_status =
                "No stage map is attached to the active rehearsal project.".to_owned();
            return;
        };

        if let Some(existing_cue) = stage_map
            .blocking_cues
            .iter_mut()
            .find(|cue| cue.script_block_id == script_block_id)
        {
            *existing_cue = blocking_cue;
        } else {
            stage_map.blocking_cues.push(blocking_cue);
        }

        self.stage_dirty = true;
        self.transport_status = format!(
            "Updated blocking cue for script block {script_block_id}. Stage map is unsaved."
        );
    }

    fn clone_previous_blocking_cue(&mut self, target_script_block_id: &str) {
        let previous_cue = {
            let Some(script_document) = self.script_document.as_ref() else {
                self.transport_status =
                    "No rehearsal script is loaded for blocking editing.".to_owned();
                return;
            };

            let Some(target_index) = script_document
                .blocks
                .iter()
                .position(|block| block.id == target_script_block_id)
            else {
                self.transport_status =
                    format!("Script block {target_script_block_id} was not found.");
                return;
            };

            let Some(stage_map) = script_document.runtime_stage_map.as_ref() else {
                self.transport_status =
                    "No stage map is attached to the active rehearsal project.".to_owned();
                return;
            };

            script_document.blocks[..target_index]
                .iter()
                .rev()
                .find_map(|block| {
                    stage::blocking_cue_for_script_block(stage_map, &block.id)
                        .filter(|cue| !cue.clear_stage)
                        .cloned()
                })
        };

        let Some(mut previous_cue) = previous_cue else {
            self.transport_status =
                "No prior non-cleared blocking cue is available to clone.".to_owned();
            return;
        };

        previous_cue.script_block_id = target_script_block_id.to_owned();
        previous_cue.transition_ms = 0;
        previous_cue.clear_stage = false;
        self.update_blocking_cue(previous_cue);
    }

    fn export_visualizer_snapshot(&mut self, active_script_block_id: Option<&str>) {
        let Some(stage_map) = self
            .script_document
            .as_ref()
            .and_then(|script_document| script_document.runtime_stage_map.clone())
        else {
            self.transport_status =
                "No stage map is attached to the active rehearsal project.".to_owned();
            return;
        };

        let runtime_stage_state = self.runtime_stage_state(&stage_map, active_script_block_id);

        let transport_time_ms = self
            .transport
            .as_ref()
            .map(|transport| transport.snapshot().audio_timestamp_ms);

        match stage::save_visualizer_snapshot(
            &stage_map,
            active_script_block_id,
            transport_time_ms,
            Some(&runtime_stage_state),
            stage::DEFAULT_VISUALIZER_SNAPSHOT_PATH,
        ) {
            Ok(()) => {
                self.transport_status =
                    "Exported visualizer snapshot to .thespis/visualizer-state.json.".to_owned();
            }
            Err(error) => {
                self.transport_status = format!("Unable to export visualizer snapshot: {error}");
            }
        }
    }

    fn update_lighting_cue(&mut self, lighting_cue: stage::LightingCue) {
        if lighting_cue.label.trim().is_empty() {
            self.transport_status = "Lighting cue label must not be empty.".to_owned();
            return;
        }

        let script_block_id = lighting_cue.script_block_id.clone();

        let Some(script_document) = self.script_document.as_mut() else {
            self.transport_status =
                "No rehearsal script is loaded for lighting editing.".to_owned();
            return;
        };

        let Some(stage_map) = script_document.runtime_stage_map.as_mut() else {
            self.transport_status =
                "No stage map is attached to the active rehearsal project.".to_owned();
            return;
        };

        if let Some(existing_cue) = stage_map
            .lighting_cues
            .iter_mut()
            .find(|cue| cue.script_block_id == script_block_id)
        {
            *existing_cue = lighting_cue;
        } else {
            stage_map.lighting_cues.push(lighting_cue);
        }

        self.stage_dirty = true;
        self.transport_status = format!(
            "Updated lighting cue for script block {script_block_id}. Stage map is unsaved."
        );
    }

    fn remove_lighting_cue(&mut self, script_block_id: &str) {
        let Some(script_document) = self.script_document.as_mut() else {
            self.transport_status =
                "No rehearsal script is loaded for lighting editing.".to_owned();
            return;
        };

        let Some(stage_map) = script_document.runtime_stage_map.as_mut() else {
            self.transport_status =
                "No stage map is attached to the active rehearsal project.".to_owned();
            return;
        };

        let original_count = stage_map.lighting_cues.len();
        stage_map
            .lighting_cues
            .retain(|cue| cue.script_block_id != script_block_id);

        if stage_map.lighting_cues.len() == original_count {
            self.transport_status =
                format!("No lighting cue exists for script block {script_block_id}.");
            return;
        }

        self.stage_dirty = true;
        self.transport_status = format!(
            "Removed lighting cue for script block {script_block_id}. Stage map is unsaved."
        );
    }

    fn update_actor_style(
        &mut self,
        source_script_block_id: &str,
        actor: &str,
        color: stage::RgbColor,
        facing_deg: f32,
    ) {
        let Some(script_document) = self.script_document.as_mut() else {
            self.transport_status = "No rehearsal script is loaded for actor styling.".to_owned();
            return;
        };

        let Some(stage_map) = script_document.runtime_stage_map.as_mut() else {
            self.transport_status =
                "No stage map is attached to the active rehearsal project.".to_owned();
            return;
        };

        let Some(blocking_cue) = stage_map
            .blocking_cues
            .iter_mut()
            .find(|cue| cue.script_block_id == source_script_block_id)
        else {
            self.transport_status =
                format!("No blocking cue exists for actor style source {source_script_block_id}.");
            return;
        };

        let Some(actor_position) = blocking_cue
            .actor_positions
            .iter_mut()
            .find(|actor_position| actor_position.actor == actor)
        else {
            self.transport_status =
                format!("No actor position exists for {actor} in cue {source_script_block_id}.");
            return;
        };

        actor_position.color = Some(color);
        actor_position.facing_deg = Some(facing_deg);

        self.stage_dirty = true;
        self.transport_status = format!("Updated actor style for {actor}. Stage map is unsaved.");
    }

    fn apply_actor_move(&mut self, move_request: ActorMoveRequest) {
        let Some(script_document) = self.script_document.as_mut() else {
            self.transport_status = "No rehearsal script is loaded for stage editing.".to_owned();
            return;
        };

        let Some(stage_map) = script_document.runtime_stage_map.as_mut() else {
            self.transport_status =
                "No stage map is attached to the active rehearsal project.".to_owned();
            return;
        };

        let Some(blocking_cue) = stage_map
            .blocking_cues
            .iter_mut()
            .find(|cue| cue.script_block_id == move_request.script_block_id)
        else {
            self.transport_status = format!(
                "No blocking cue exists for script block {}.",
                move_request.script_block_id
            );
            return;
        };

        let Some(actor_position) = blocking_cue
            .actor_positions
            .iter_mut()
            .find(|actor_position| actor_position.actor == move_request.actor)
        else {
            self.transport_status = format!(
                "No actor position exists for {} in cue {}.",
                move_request.actor, move_request.script_block_id
            );
            return;
        };

        actor_position.x = move_request.x;
        actor_position.y = move_request.y;

        self.selected_stage_actor = Some(move_request.actor.clone());
        self.stage_dirty = true;
        self.transport_status = format!(
            "Moved {} to stage position ({:.1}, {:.1}). Stage map is unsaved.",
            move_request.actor, move_request.x, move_request.y
        );
    }

    fn save_local_session(&mut self) {
        let selected_block_id = self.selected_block_id.clone();

        let session_state = session::SessionState {
            schema_version: session::SESSION_SCHEMA_VERSION,
            last_project_path: self
                .script_document
                .as_ref()
                .and_then(|script_document| script_document.runtime_project_path.clone()),
            last_musicxml_path: self
                .score
                .as_ref()
                .and_then(|score| score.source_path.clone()),
            last_script_path: self
                .script_document
                .as_ref()
                .and_then(|script_document| script_document.source_path.clone()),
            last_selected_block_id: selected_block_id,
            reader: ReaderPreferences {
                follow_playback: self.follow_playback,
                selected_character: self.selected_character.clone(),
                rehearsal_visibility: self.rehearsal_visibility,
                cue_readout_mode: self.cue_readout_mode,
            },
        };

        match session::save_file(&session_state, ".thespis/session-state.json") {
            Ok(()) => {
                self.transport_status =
                    "Saved local session state to .thespis/session-state.json.".to_owned();
            }
            Err(error) => {
                self.transport_status = format!("Unable to save local session state: {error}");
            }
        }
    }

    fn load_score(&mut self, path: PathBuf) {
        self.selected_score_file = Some(path.clone());

        match musicxml::import_file(&path) {
            Ok(score) => match timeline::extract_timeline_from_path(&path) {
                Ok(timeline) => {
                    self.score = Some(score);
                    self.timeline = timeline;
                    self.transport = self
                        .timeline
                        .as_ref()
                        .and_then(|timeline| Transport::new(timeline).ok());

                    #[cfg(feature = "audio")]
                    {
                        self.audio_bridge = self.timeline.as_ref().map(|timeline| {
                            AudioBridge::prepare_with_backing(
                                timeline,
                                self.script_document
                                    .as_ref()
                                    .and_then(script::configured_backing_audio_path),
                                self.script_document.as_ref().and_then(|script_document| {
                                    script_document.runtime_soundfont_path.as_deref()
                                }),
                            )
                        });
                    }

                    self.transport_status = "Loaded score and reset transport.".to_owned();
                    self.score_import_error = None;
                }
                Err(error) => {
                    self.score = Some(score);
                    self.timeline = None;
                    self.transport = None;

                    #[cfg(feature = "audio")]
                    {
                        self.audio_bridge = None;
                    }

                    self.score_import_error = Some(format!(
                        "Score metadata imported, but timeline extraction failed: {error}"
                    ));
                }
            },
            Err(error) => {
                self.score = None;
                self.timeline = None;
                self.transport = None;

                #[cfg(feature = "audio")]
                {
                    self.audio_bridge = None;
                }

                self.score_import_error = Some(error.to_string());
            }
        }
    }

    fn load_script(&mut self, path: PathBuf) {
        self.selected_script_file = Some(path.clone());

        match script::import_file(&path) {
            Ok(script_document) => {
                self.selected_block_id =
                    script_document.blocks.first().map(|block| block.id.clone());
                self.script_document = Some(script_document);
                self.editing_block_id = None;
                self.editing_text.clear();
                self.script_dirty = false;

                #[cfg(feature = "audio")]
                {
                    self.audio_bridge = self.timeline.as_ref().map(|timeline| {
                        AudioBridge::prepare_with_backing(
                            timeline,
                            self.script_document
                                .as_ref()
                                .and_then(script::configured_backing_audio_path),
                            self.script_document.as_ref().and_then(|script_document| {
                                script_document.runtime_soundfont_path.as_deref()
                            }),
                        )
                    });
                }

                self.selected_character = None;
                self.rehearsal_visibility = RehearsalVisibility::ShowAll;
                self.script_import_error = None;
            }
            Err(error) => {
                self.script_document = None;
                self.selected_block_id = None;
                self.selected_character = None;
                self.editing_block_id = None;
                self.editing_text.clear();
                self.script_dirty = false;
                self.script_import_error = Some(error.to_string());
            }
        }
    }

    fn advance_transport(&mut self, context: &egui::Context) {
        let now = Instant::now();
        let elapsed_ms = now
            .saturating_duration_since(self.previous_update)
            .as_millis()
            .min(u128::from(u64::MAX)) as u64;

        self.previous_update = now;

        let Some(transport) = self.transport.as_mut() else {
            return;
        };

        if transport.snapshot().state != PlaybackState::Playing {
            return;
        }

        if let Err(error) = transport.apply(TransportCommand::AdvanceByMs(elapsed_ms)) {
            self.transport_status = format!("Transport error: {error}");
            return;
        }

        #[cfg(feature = "audio")]
        self.synchronize_audio_bridge();

        context.request_repaint_after(std::time::Duration::from_millis(16));
    }

    fn active_block_id(&self) -> Option<String> {
        let script_document = self.script_document.as_ref()?;
        let transport = self.transport.as_ref()?;

        transport
            .active_script_block(script_document)
            .map(|block| block.id.clone())
    }

    fn apply_transport_command(&mut self, command: TransportCommand) {
        let Some(transport) = self.transport.as_mut() else {
            self.transport_status =
                "No score-partwise timeline is available for transport.".to_owned();
            return;
        };

        match transport.apply(command) {
            Ok(snapshot) => {
                self.transport_status = format!(
                    "{:?} | {} ms | tick {} | measure {:?}",
                    snapshot.state,
                    snapshot.audio_timestamp_ms,
                    snapshot.current_tick,
                    snapshot.current_measure
                );
            }
            Err(error) => {
                self.transport_status = format!("Transport error: {error}");
            }
        }

        #[cfg(feature = "audio")]
        self.synchronize_audio_bridge();
    }

    #[cfg(feature = "audio")]
    fn synchronize_audio_bridge(&mut self) {
        if let (Some(audio_bridge), Some(transport)) =
            (self.audio_bridge.as_mut(), self.transport.as_ref())
        {
            audio_bridge.synchronize(transport.snapshot());
        }
    }

    fn jump_to_link(
        &mut self,
        block_id: &str,
        link: &PlaybackLink,
        cue_audio_path: Option<&Path>,
        cue_text: &str,
    ) {
        #[cfg(not(feature = "audio"))]
        let _ = cue_audio_path;

        self.selected_block_id = Some(block_id.to_owned());

        let command = if let Some(music_ref) = link.music_ref.as_ref() {
            TransportCommand::SeekMeasure(music_ref.measure_start)
        } else if let Some(timestamp_ms) = link.audio_timestamp_ms {
            TransportCommand::SeekAudioMs(timestamp_ms)
        } else {
            self.transport_status = format!("Block {block_id} has no transport cue.");
            return;
        };

        self.apply_transport_command(command);

        #[cfg(feature = "audio")]
        if let (Some(audio_bridge), Some(cue_audio_path)) =
            (self.audio_bridge.as_mut(), cue_audio_path)
        {
            audio_bridge.trigger_cue_asset(cue_audio_path);
        }

        if self.cue_readout_mode == CueReadoutMode::SystemTtsHook && cue_audio_path.is_none() {
            match cue_readout::speak_nonblocking(cue_text) {
                Ok(message) => {
                    self.transport_status = format!("{} {message}", self.transport_status);
                }
                Err(error) => {
                    self.transport_status =
                        format!("{} System TTS unavailable: {error}", self.transport_status);
                }
            }
        }

        self.transport_status = format!("Jump to Line: {block_id}. {}", self.transport_status);
    }

    fn toggle_vamp_loop(&mut self, block_id: &str, link: &PlaybackLink) {
        self.selected_block_id = Some(block_id.to_owned());

        let Some(music_ref) = link.music_ref.as_ref() else {
            self.transport_status = format!("Block {block_id} has no measure range to loop.");
            return;
        };

        let command = match self
            .transport
            .as_ref()
            .and_then(|transport| transport.snapshot().loop_range)
        {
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

        self.apply_transport_command(command);
    }
}

impl eframe::App for StudioApp {
    fn update(&mut self, context: &egui::Context, _frame: &mut eframe::Frame) {
        self.advance_transport(context);

        let active_block_id = self.active_block_id();

        if self.follow_playback {
            if let Some(active_block_id) = &active_block_id {
                self.selected_block_id = Some(active_block_id.clone());
            }
        }

        let available_characters = self
            .script_document
            .as_ref()
            .map(script::available_characters)
            .unwrap_or_default();

        egui::TopBottomPanel::top("top_panel").show(context, |ui| {
            ui.heading("Thespis Studio");
            ui.label(
                "Phase 4E: rehearsal filters, cue-readout mode selection, and inline transport.",
            );
        });

        egui::CentralPanel::default().show(context, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.button("Choose MusicXML file…").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("MusicXML", &["musicxml", "xml", "mxl"])
                        .pick_file()
                    {
                        self.load_score(path);
                    }
                }

                if ui.button("Choose rehearsal script…").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Thespis rehearsal script", &["json"])
                        .pick_file()
                    {
                        self.load_script(path);
                    }
                }

                if ui.button("Save Session State").clicked() {
                    self.save_local_session();
                }

                if ui.button("Clear imported files").clicked() {
                    self.selected_score_file = None;
                    self.selected_script_file = None;
                    self.score = None;
                    self.timeline = None;
                    self.script_document = None;
                    self.transport = None;
                    self.editing_block_id = None;
                    self.editing_text.clear();
                    self.script_dirty = false;

                    #[cfg(feature = "audio")]
                    {
                        self.audio_bridge = None;
                    }

                    self.selected_block_id = None;
                    self.selected_character = None;
                    self.score_import_error = None;
                    self.script_import_error = None;
                    self.transport_status = "Imported files cleared.".to_owned();
                }
            });

            ui.separator();

            ui.horizontal_wrapped(|ui| {
                if ui.button("Play").clicked() {
                    self.apply_transport_command(TransportCommand::Play);
                }

                if ui.button("Pause").clicked() {
                    self.apply_transport_command(TransportCommand::Pause);
                }

                if ui.button("Stop").clicked() {
                    self.apply_transport_command(TransportCommand::Stop);
                }

                ui.checkbox(&mut self.follow_playback, "Follow Playback");

                if let Some(snapshot) = self.transport.as_ref().map(Transport::snapshot) {
                    ui.monospace(format!(
                        "State: {:?} | {} ms | tick {} | M. {:?}",
                        snapshot.state,
                        snapshot.audio_timestamp_ms,
                        snapshot.current_tick,
                        snapshot.current_measure
                    ));

                    if let Some(loop_range) = snapshot.loop_range {
                        ui.colored_label(
                            egui::Color32::LIGHT_BLUE,
                            format!(
                                "Loop: M. {}–{}",
                                loop_range.start_measure, loop_range.end_measure
                            ),
                        );
                    }
                } else {
                    ui.weak("Transport unavailable: load a score-partwise timeline.");
                }
            });

            ui.horizontal_wrapped(|ui| {
                let selected_character_text = self
                    .selected_character
                    .as_deref()
                    .unwrap_or("No character selected");

                egui::ComboBox::from_label("Rehearsal character")
                    .selected_text(selected_character_text)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.selected_character,
                            None,
                            "No character selected",
                        );

                        for character in &available_characters {
                            ui.selectable_value(
                                &mut self.selected_character,
                                Some(character.clone()),
                                character,
                            );
                        }
                    });

                egui::ComboBox::from_label("Rehearsal mode")
                    .selected_text(self.rehearsal_visibility.label())
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.rehearsal_visibility,
                            RehearsalVisibility::ShowAll,
                            RehearsalVisibility::ShowAll.label(),
                        );
                        ui.selectable_value(
                            &mut self.rehearsal_visibility,
                            RehearsalVisibility::DimCharacter,
                            RehearsalVisibility::DimCharacter.label(),
                        );
                        ui.selectable_value(
                            &mut self.rehearsal_visibility,
                            RehearsalVisibility::HideCharacter,
                            RehearsalVisibility::HideCharacter.label(),
                        );
                    });

                egui::ComboBox::from_label("Cue readout")
                    .selected_text(self.cue_readout_mode.label())
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.cue_readout_mode,
                            CueReadoutMode::Disabled,
                            CueReadoutMode::Disabled.label(),
                        );
                        ui.selectable_value(
                            &mut self.cue_readout_mode,
                            CueReadoutMode::PreRecordedCueAudio,
                            CueReadoutMode::PreRecordedCueAudio.label(),
                        );
                        ui.selectable_value(
                            &mut self.cue_readout_mode,
                            CueReadoutMode::SystemTtsHook,
                            CueReadoutMode::SystemTtsHook.label(),
                        );
                    });
            });

            ui.label(&self.transport_status);

            #[cfg(feature = "audio")]
            if let Some(audio_bridge) = &self.audio_bridge {
                ui.colored_label(egui::Color32::LIGHT_GREEN, audio_bridge.status());
            }

            #[cfg(not(feature = "audio"))]
            ui.weak("Audio feature not compiled; silent transport mode is active.");

            ui.weak(self.cue_readout_mode.status_text());

            if let Some(error) = &self.score_import_error {
                ui.colored_label(egui::Color32::RED, "Score/timeline import warning:");
                ui.monospace(error);
            }

            if let Some(error) = &self.script_import_error {
                ui.colored_label(egui::Color32::RED, "Script import error:");
                ui.monospace(error);
            }

            if let Some(score) = &self.score {
                ui.separator();
                ui.label("Imported score summary:");
                ui.monospace(musicxml::format_summary(score));
            }

            if let Some(timeline) = &self.timeline {
                ui.separator();
                ui.label("MusicXML timeline:");
                ui.monospace(timeline::format_timeline_summary(timeline));
            }

            let stage_map = self
                .script_document
                .as_ref()
                .and_then(|script_document| script_document.runtime_stage_map.clone());

            if let Some(stage_map) = stage_map {
                ui.separator();
                ui.heading("2D Stage Map / Blocking + Lighting");

                let runtime_stage_state =
                    self.runtime_stage_state(&stage_map, active_block_id.as_deref());

                if let Some(move_request) = render_stage_canvas(
                    ui,
                    &stage_map,
                    &runtime_stage_state,
                    active_block_id.as_deref(),
                    self.selected_block_id.as_deref(),
                    self.selected_stage_actor.as_deref(),
                ) {
                    self.apply_actor_move(move_request);
                }

                ui.separator();
                ui.heading("Blocking Cue Inspector");

                let blocking_target_block_id = self
                    .selected_block_id
                    .clone()
                    .or_else(|| active_block_id.clone());

                if let Some(blocking_target_block_id) = blocking_target_block_id {
                    match stage::blocking_cue_for_script_block(
                        &stage_map,
                        &blocking_target_block_id,
                    )
                    .cloned()
                    {
                        Some(mut blocking_cue) => {
                            let mut changed = false;

                            ui.group(|ui| {
                                changed |= ui
                                    .add(
                                        egui::Slider::new(
                                            &mut blocking_cue.transition_ms,
                                            0..=10_000,
                                        )
                                        .text("Actor transition")
                                        .suffix(" ms"),
                                    )
                                    .changed();

                                let clear_stage_changed = ui
                                    .checkbox(&mut blocking_cue.clear_stage, "Clear stage")
                                    .changed();

                                if clear_stage_changed && blocking_cue.clear_stage {
                                    blocking_cue.actor_positions.clear();
                                }

                                changed |= clear_stage_changed;

                                if blocking_cue.clear_stage {
                                    ui.weak(
                                        "This cue explicitly clears all carried-forward actor positions.",
                                    );
                                } else {
                                    ui.weak(
                                        "Drag actors on the map to edit positions. Optional color and facing values remain JSON-authorable.",
                                    );
                                }
                            });

                            if changed {
                                self.update_blocking_cue(blocking_cue);
                            }
                        }
                        None => {
                            ui.weak(
                                "No blocking cue exists for this block. Clone the prior formation to direct incrementally.",
                            );

                            if ui.button("Clone Previous Blocking Cue").clicked() {
                                self.clone_previous_blocking_cue(&blocking_target_block_id);
                            }
                        }
                    }
                } else {
                    ui.weak("Select a script block or start playback to inspect blocking continuity.");
                }

                ui.separator();
                ui.heading("Actor Style Inspector");

                let selected_runtime_actor = self
                    .selected_stage_actor
                    .as_deref()
                    .and_then(|selected_actor| {
                        runtime_stage_state
                            .actors
                            .iter()
                            .find(|actor| actor.actor == selected_actor)
                    })
                    .cloned();

                if let Some(selected_runtime_actor) = selected_runtime_actor {
                    let mut red = selected_runtime_actor.color.red;
                    let mut green = selected_runtime_actor.color.green;
                    let mut blue = selected_runtime_actor.color.blue;
                    let mut facing_deg = selected_runtime_actor.facing_deg;
                    let mut changed = false;

                    ui.label(format!(
                        "Actor: {} | Source cue: {}",
                        selected_runtime_actor.actor,
                        selected_runtime_actor.source_script_block_id
                    ));

                    ui.group(|ui| {
                        ui.horizontal(|ui| {
                            changed |= ui
                                .add(egui::Slider::new(&mut red, 0..=255).text("Red"))
                                .changed();

                            changed |= ui
                                .add(egui::Slider::new(&mut green, 0..=255).text("Green"))
                                .changed();

                            changed |= ui
                                .add(egui::Slider::new(&mut blue, 0..=255).text("Blue"))
                                .changed();

                            ui.colored_label(
                                egui::Color32::from_rgb(red, green, blue),
                                "■■■",
                            );
                        });

                        changed |= ui
                            .add(
                                egui::Slider::new(&mut facing_deg, 0.0..=359.0)
                                    .step_by(1.0)
                                    .text("Facing")
                                    .suffix("°"),
                            )
                            .changed();
                    });

                    if changed {
                        self.update_actor_style(
                            &selected_runtime_actor.source_script_block_id,
                            &selected_runtime_actor.actor,
                            stage::RgbColor { red, green, blue },
                            facing_deg,
                        );
                    }
                } else {
                    ui.weak(
                        "Drag an active actor marker once to select it for persistent color and facing edits.",
                    );
                }

                ui.separator();
                ui.heading("Lighting Cue Inspector");

                let lighting_target_block_id = self
                    .selected_block_id
                    .clone()
                    .or_else(|| active_block_id.clone());

                if let Some(lighting_target_block_id) = lighting_target_block_id {
                    ui.label(format!(
                        "Editing lighting for script block: {lighting_target_block_id}"
                    ));

                    let existing_lighting_cue =
                        stage::lighting_cue_for_script_block(&stage_map, &lighting_target_block_id)
                            .cloned();

                    match existing_lighting_cue {
                        Some(mut lighting_cue) => {
                            let mut changed = false;
                            let mut remove_requested = false;

                            ui.group(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label("Label:");
                                    changed |= ui
                                        .text_edit_singleline(&mut lighting_cue.label)
                                        .changed();
                                });

                                ui.horizontal(|ui| {
                                    changed |= ui
                                        .add(
                                            egui::Slider::new(
                                                &mut lighting_cue.color.red,
                                                0..=255,
                                            )
                                            .text("Red"),
                                        )
                                        .changed();

                                    changed |= ui
                                        .add(
                                            egui::Slider::new(
                                                &mut lighting_cue.color.green,
                                                0..=255,
                                            )
                                            .text("Green"),
                                        )
                                        .changed();

                                    changed |= ui
                                        .add(
                                            egui::Slider::new(
                                                &mut lighting_cue.color.blue,
                                                0..=255,
                                            )
                                            .text("Blue"),
                                        )
                                        .changed();
                                });

                                ui.horizontal(|ui| {
                                    changed |= ui
                                        .add(
                                            egui::Slider::new(
                                                &mut lighting_cue.intensity,
                                                0.0..=1.0,
                                            )
                                            .step_by(0.01)
                                            .text("Intensity"),
                                        )
                                        .changed();

                                    ui.label(format!("{:.0}%", lighting_cue.intensity * 100.0));

                                    ui.colored_label(
                                        egui::Color32::from_rgb(
                                            lighting_cue.color.red,
                                            lighting_cue.color.green,
                                            lighting_cue.color.blue,
                                        ),
                                        "■■■",
                                    );
                                });

                                ui.horizontal(|ui| {
                                    changed |= ui
                                        .add(
                                            egui::Slider::new(
                                                &mut lighting_cue.fade_ms,
                                                0..=10_000,
                                            )
                                            .text("Fade")
                                            .suffix(" ms"),
                                        )
                                        .changed();

                                    changed |= ui
                                        .checkbox(&mut lighting_cue.blackout, "Blackout")
                                        .changed();
                                });

                                remove_requested = ui.button("Remove Lighting Cue").clicked();
                            });

                            if remove_requested {
                                self.remove_lighting_cue(&lighting_target_block_id);
                            } else if changed {
                                self.update_lighting_cue(lighting_cue);
                            }
                        }
                        None => {
                            ui.weak(
                                "No lighting cue exists for this block. Add one to create a persistent wash.",
                            );

                            if ui.button("Add Lighting Cue").clicked() {
                                self.update_lighting_cue(stage::LightingCue {
                                    script_block_id: lighting_target_block_id,
                                    label: "New Wash".to_owned(),
                                    color: stage::RgbColor {
                                        red: 255,
                                        green: 255,
                                        blue: 255,
                                    },
                                    intensity: 0.50,
                                    fade_ms: 0,
                                    blackout: false,
                                });
                            }
                        }
                    }
                } else {
                    ui.weak(
                        "Select a script block or start playback to inspect and edit its lighting cue.",
                    );
                }

                ui.horizontal(|ui| {
                    if ui.button("Export Visualizer Snapshot").clicked() {
                        self.export_visualizer_snapshot(active_block_id.as_deref());
                    }

                    ui.weak("Writes a portable static state file; it does not control external systems.");
                });

                if self.stage_dirty {
                    ui.horizontal(|ui| {
                        ui.colored_label(
                            egui::Color32::YELLOW,
                            "Stage Map Modified — Unsaved",
                        );

                        if ui.button("Save Stage Map").clicked() {
                            self.save_stage_map();
                        }
                    });
                }
            }

            ui.separator();
            ui.heading("Inline Script Reader");

            if let Some(script_document) = &self.script_document {
                let blocks = script_document.blocks.clone();

                egui::ScrollArea::vertical()
                    .max_height(360.0)
                    .show(ui, |ui| {
                        for block in &blocks {
                            let is_active = active_block_id.as_deref() == Some(block.id.as_str());

                            let visibility = script::block_visibility(
                                block,
                                self.selected_character.as_deref(),
                                self.rehearsal_visibility,
                                is_active,
                            );

                            if visibility == BlockVisibility::Hidden {
                                continue;
                            }

                            let is_selected =
                                self.selected_block_id.as_deref() == Some(block.id.as_str());

                            let should_follow_here = self.follow_playback && is_active;
                            let mut jump_requested = false;
                            let mut loop_requested = false;
                            let mut edit_requested = false;

                            let group_response = ui.group(|ui| {
                                ui.horizontal_wrapped(|ui| {
                                    let label = format!(
                                        "{} {}",
                                        if is_active { "▶" } else { " " },
                                        block.kind.label()
                                    );

                                    if is_active {
                                        ui.colored_label(egui::Color32::LIGHT_GREEN, label);
                                    } else if visibility == BlockVisibility::Dimmed {
                                        ui.colored_label(egui::Color32::GRAY, label);
                                    } else if block.kind.is_inline_music_or_cue() {
                                        ui.colored_label(egui::Color32::LIGHT_BLUE, label);
                                    } else {
                                        ui.strong(label);
                                    }

                                    if let Some(character) = &block.character {
                                        if visibility == BlockVisibility::Dimmed {
                                            ui.colored_label(egui::Color32::GRAY, character);
                                        } else {
                                            ui.strong(character);
                                        }
                                    }

                                    if is_selected {
                                        ui.colored_label(egui::Color32::YELLOW, "SELECTED");
                                    }
                                });

                                let response = if visibility == BlockVisibility::Dimmed {
                                    ui.colored_label(egui::Color32::GRAY, &block.text)
                                } else {
                                    ui.selectable_label(is_selected, &block.text)
                                };

                                if response.clicked() {
                                    jump_requested = true;
                                }

                                let timing = script::format_playback_link(&block.playback_link);
                                if !timing.is_empty() {
                                    ui.monospace(timing);
                                }

                                if ui.button("Edit").clicked() {
                                    edit_requested = true;
                                }

                                if block.kind.is_inline_music_or_cue() {
                                    ui.horizontal(|ui| {
                                        if ui.button("Play / Jump").clicked() {
                                            jump_requested = true;
                                        }

                                        if ui.button("Loop Vamp").clicked() {
                                            loop_requested = true;
                                        }
                                    });
                                }
                            });

                            if should_follow_here {
                                ui.scroll_to_rect(
                                    group_response.response.rect,
                                    Some(egui::Align::Center),
                                );
                            }

                            if jump_requested {
                                self.jump_to_link(
                                    &block.id,
                                    &block.playback_link,
                                    block.cue_audio_path.as_deref(),
                                    &block.text,
                                );
                            }

                            if loop_requested {
                                self.toggle_vamp_loop(&block.id, &block.playback_link);
                            }

                            if edit_requested {
                                self.editing_block_id = Some(block.id.clone());
                                self.editing_text = block.text.clone();
                                self.transport_status =
                                    format!("Editing script block {}.", block.id);
                            }

                            ui.add_space(4.0);
                        }
                    });
            } else {
                ui.weak("Load a rehearsal script to activate rehearsal controls.");
            }

            if let Some(block_id) = self.editing_block_id.clone() {
                ui.separator();
                ui.heading(format!("Edit Script Block: {block_id}"));

                ui.add(
                    egui::TextEdit::multiline(&mut self.editing_text)
                        .desired_rows(5)
                        .desired_width(f32::INFINITY),
                );

                ui.horizontal_wrapped(|ui| {
                    if ui.button("Apply Block Edit").clicked() {
                        match self.script_document.as_mut() {
                            Some(script_document) => {
                                match script::update_block_text(
                                    script_document,
                                    &block_id,
                                    self.editing_text.clone(),
                                ) {
                                    Ok(()) => {
                                        self.script_dirty = true;
                                        self.transport_status =
                                            format!("Applied validated edit to {block_id}. Script is unsaved.");
                                    }
                                    Err(error) => {
                                        self.transport_status =
                                            format!("Unable to apply block edit: {error}");
                                    }
                                }
                            }
                            None => {
                                self.transport_status =
                                    "No loaded rehearsal script is available to edit.".to_owned();
                            }
                        }
                    }

                    if ui.button("Cancel Edit").clicked() {
                        self.editing_block_id = None;
                        self.editing_text.clear();
                        self.transport_status = "Cancelled current block edit.".to_owned();
                    }

                    if self.script_dirty && ui.button("Save Script").clicked() {
                        match self.script_document.as_ref() {
                            Some(script_document) => match &script_document.source_path {
                                Some(destination) => match script::save_file(script_document, destination) {
                                    Ok(()) => {
                                        self.script_dirty = false;
                                        self.transport_status =
                                            format!("Saved rehearsal script to {}.", destination.display());
                                    }
                                    Err(error) => {
                                        self.transport_status =
                                            format!("Unable to save rehearsal script: {error}");
                                    }
                                },
                                None => {
                                    self.transport_status =
                                        "Save Script requires a source path; use Save Script As."
                                            .to_owned();
                                }
                            },
                            None => {
                                self.transport_status =
                                    "No loaded rehearsal script is available to save.".to_owned();
                            }
                        }
                    }

                    if ui.button("Save Script As…").clicked() {
                        if let Some(destination) = rfd::FileDialog::new()
                            .add_filter("Thespis rehearsal script", &["json"])
                            .set_file_name("rehearsal-script.json")
                            .save_file()
                        {
                            match self.script_document.as_mut() {
                                Some(script_document) => {
                                    match script::save_file(script_document, &destination) {
                                        Ok(()) => {
                                            script_document.source_path = Some(destination.clone());
                                            self.script_dirty = false;
                                            self.transport_status = format!(
                                                "Saved rehearsal script as {}.",
                                                destination.display()
                                            );
                                        }
                                        Err(error) => {
                                            self.transport_status =
                                                format!("Unable to save rehearsal script: {error}");
                                        }
                                    }
                                }
                                None => {
                                    self.transport_status =
                                        "No loaded rehearsal script is available to save.".to_owned();
                                }
                            }
                        }
                    }
                });

                if self.script_dirty {
                    ui.colored_label(
                        egui::Color32::YELLOW,
                        "Script Modified — Unsaved",
                    );
                }
            }

            ui.separator();
            ui.label("Startup preflight:");
            ui.monospace(&self.preflight_summary);
        });
    }
}

#[derive(Debug, Clone)]
struct ActorMoveRequest {
    script_block_id: String,
    actor: String,
    x: f32,
    y: f32,
}

fn render_stage_canvas(
    ui: &mut egui::Ui,
    stage_map: &StageMap,
    runtime_stage_state: &RuntimeStageState,
    active_block_id: Option<&str>,
    selected_block_id: Option<&str>,
    selected_stage_actor: Option<&str>,
) -> Option<ActorMoveRequest> {
    let canvas_width = ui.available_width().clamp(360.0, 760.0);
    let desired_size = egui::vec2(canvas_width, canvas_width * 0.58);
    let (response, painter) = ui.allocate_painter(desired_size, egui::Sense::hover());

    let stage_rect = response.rect.shrink(12.0);
    let border_stroke = egui::Stroke::new(2.0_f32, egui::Color32::LIGHT_GRAY);
    let mut move_request = None;

    painter.rect_filled(stage_rect, 0.0, egui::Color32::from_rgb(24, 30, 38));
    draw_rect_outline(&painter, stage_rect, border_stroke);

    painter.text(
        stage_rect.left_top() + egui::vec2(6.0, 6.0),
        egui::Align2::LEFT_TOP,
        "UPSTAGE",
        egui::FontId::proportional(12.0),
        egui::Color32::LIGHT_GRAY,
    );

    for set_piece in &stage_map.set_pieces {
        let set_rect = egui::Rect::from_min_max(
            stage_point_to_screen(stage_map, stage_rect, set_piece.x, set_piece.y),
            stage_point_to_screen(
                stage_map,
                stage_rect,
                set_piece.x + set_piece.width,
                set_piece.y + set_piece.height,
            ),
        );

        painter.rect_filled(set_rect, 2.0, egui::Color32::from_rgb(80, 78, 62));

        draw_rect_outline(
            &painter,
            set_rect,
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(205, 195, 145)),
        );

        painter.text(
            set_rect.center(),
            egui::Align2::CENTER_CENTER,
            &set_piece.name,
            egui::FontId::proportional(11.0),
            egui::Color32::WHITE,
        );
    }

    if let Some(lighting) = &runtime_stage_state.lighting {
        if !lighting.blackout {
            let overlay_alpha = (lighting.intensity.clamp(0.0, 1.0) * 180.0).round() as u8;
            let overlay_color = egui::Color32::from_rgba_unmultiplied(
                lighting.color.red,
                lighting.color.green,
                lighting.color.blue,
                overlay_alpha,
            );

            painter.rect_filled(stage_rect, 0.0, overlay_color);
        }

        painter.text(
            stage_rect.right_bottom() - egui::vec2(6.0, 6.0),
            egui::Align2::RIGHT_BOTTOM,
            if lighting.blackout {
                format!("LIGHTING: BLACKOUT ({})", lighting.label)
            } else {
                format!(
                    "LIGHTING: {} {:.0}% ({:.0}% fade)",
                    lighting.label,
                    lighting.intensity * 100.0,
                    lighting.fade_progress * 100.0
                )
            },
            egui::FontId::proportional(11.0),
            egui::Color32::WHITE,
        );
    }

    if !runtime_stage_state.actors.is_empty() {
        for actor_position in &runtime_stage_state.actors {
            let actor_center =
                stage_point_to_screen(stage_map, stage_rect, actor_position.x, actor_position.y);

            let is_selected_actor = selected_stage_actor == Some(actor_position.actor.as_str());

            let actor_fill = if is_selected_actor {
                egui::Color32::YELLOW
            } else {
                egui::Color32::from_rgb(
                    actor_position.color.red,
                    actor_position.color.green,
                    actor_position.color.blue,
                )
            };

            painter.circle_filled(actor_center, 12.0, actor_fill);

            painter.circle_stroke(
                actor_center,
                12.0,
                egui::Stroke::new(2.0_f32, egui::Color32::WHITE),
            );

            let facing_radians = (actor_position.facing_deg - 90.0).to_radians();
            let facing_tip =
                actor_center + egui::vec2(facing_radians.cos() * 10.0, facing_radians.sin() * 10.0);

            painter.line_segment(
                [actor_center, facing_tip],
                egui::Stroke::new(2.0_f32, egui::Color32::BLACK),
            );

            let actor_label = actor_position
                .actor
                .chars()
                .next()
                .unwrap_or('?')
                .to_ascii_uppercase()
                .to_string();

            painter.text(
                actor_center,
                egui::Align2::CENTER_CENTER,
                actor_label,
                egui::FontId::proportional(13.0),
                egui::Color32::BLACK,
            );

            painter.text(
                actor_center + egui::vec2(0.0, 18.0),
                egui::Align2::CENTER_TOP,
                &actor_position.actor,
                egui::FontId::proportional(10.0),
                actor_fill,
            );

            let actor_hitbox = egui::Rect::from_center_size(actor_center, egui::vec2(30.0, 30.0));

            let actor_response = ui.interact(
                actor_hitbox,
                ui.make_persistent_id((
                    "thespis-stage-actor",
                    &actor_position.source_script_block_id,
                    &actor_position.actor,
                )),
                egui::Sense::drag(),
            );

            if actor_response.dragged() {
                if let Some(pointer_position) = actor_response.interact_pointer_pos() {
                    let (x, y) = screen_point_to_stage(stage_map, stage_rect, pointer_position);

                    move_request = Some(ActorMoveRequest {
                        script_block_id: actor_position.source_script_block_id.clone(),
                        actor: actor_position.actor.clone(),
                        x,
                        y,
                    });

                    ui.ctx().request_repaint();
                }
            }
        }
    } else {
        painter.text(
            stage_rect.center(),
            egui::Align2::CENTER_CENTER,
            if runtime_stage_state.stage_cleared {
                "Stage explicitly cleared by the active blocking state."
            } else {
                "No blocking positions have occurred for the current script position."
            },
            egui::FontId::proportional(13.0),
            egui::Color32::GRAY,
        );
    }

    let active_label = active_block_id.unwrap_or("none");
    let selected_label = selected_block_id.unwrap_or("none");
    let lighting_label = show_runtime::format_lighting(runtime_stage_state);

    ui.label(format!(
        "Active playback block: {active_label} | Selected reader block: {selected_label}"
    ));
    ui.label(lighting_label);

    ui.weak(
        "Drag active-cue actor dots to reposition them. Changes are held in memory until saved.",
    );

    move_request
}

fn stage_point_to_screen(
    stage_map: &StageMap,
    stage_rect: egui::Rect,
    x: f32,
    y: f32,
) -> egui::Pos2 {
    let normalized_x = (x / stage_map.bounds.width).clamp(0.0, 1.0);
    let normalized_y = (y / stage_map.bounds.height).clamp(0.0, 1.0);

    egui::pos2(
        stage_rect.left() + normalized_x * stage_rect.width(),
        stage_rect.top() + normalized_y * stage_rect.height(),
    )
}

fn screen_point_to_stage(
    stage_map: &StageMap,
    stage_rect: egui::Rect,
    screen_position: egui::Pos2,
) -> (f32, f32) {
    let normalized_x =
        ((screen_position.x - stage_rect.left()) / stage_rect.width()).clamp(0.0, 1.0);

    let normalized_y =
        ((screen_position.y - stage_rect.top()) / stage_rect.height()).clamp(0.0, 1.0);

    (
        normalized_x * stage_map.bounds.width,
        normalized_y * stage_map.bounds.height,
    )
}

fn draw_rect_outline(painter: &egui::Painter, rect: egui::Rect, stroke: egui::Stroke) {
    painter.line_segment([rect.left_top(), rect.right_top()], stroke);
    painter.line_segment([rect.right_top(), rect.right_bottom()], stroke);
    painter.line_segment([rect.right_bottom(), rect.left_bottom()], stroke);
    painter.line_segment([rect.left_bottom(), rect.left_top()], stroke);
}
