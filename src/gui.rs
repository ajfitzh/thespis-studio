use crate::{
    musicxml::{self, ScoreDocument},
    script::{self, PlaybackLink, ScriptDocument},
    timeline::{self, ScoreTimeline},
    transport::{PlaybackState, Transport, TransportCommand},
};
use anyhow::Result;
use eframe::egui;
use std::{path::PathBuf, time::Instant};

pub fn run(
    preflight_summary: String,
    score: Option<ScoreDocument>,
    timeline: Option<ScoreTimeline>,
    script_document: Option<ScriptDocument>,
) -> Result<()> {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1020.0, 800.0])
            .with_min_inner_size([700.0, 520.0]),
        ..Default::default()
    };

    let app_creator = Box::new(move |_creation_context: &eframe::CreationContext<'_>| {
        Ok::<Box<dyn eframe::App>, Box<dyn std::error::Error + Send + Sync>>(Box::new(
            StudioApp::new(preflight_summary, score, timeline, script_document),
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
    selected_block_id: Option<String>,
    follow_playback: bool,
    transport_status: String,
    previous_update: Instant,
    score_import_error: Option<String>,
    script_import_error: Option<String>,
}

impl StudioApp {
    fn new(
        preflight_summary: String,
        score: Option<ScoreDocument>,
        timeline: Option<ScoreTimeline>,
        script_document: Option<ScriptDocument>,
    ) -> Self {
        let selected_score_file = score.as_ref().and_then(|score| score.source_path.clone());
        let selected_script_file = script_document
            .as_ref()
            .and_then(|script_document| script_document.source_path.clone());

        let transport = timeline
            .as_ref()
            .and_then(|timeline| Transport::new(timeline).ok());

        let selected_block_id = script_document
            .as_ref()
            .and_then(|script_document| script_document.blocks.first())
            .map(|block| block.id.clone());

        Self {
            preflight_summary,
            selected_score_file,
            selected_script_file,
            score,
            timeline,
            script_document,
            transport,
            selected_block_id,
            follow_playback: true,
            transport_status: "Silent transport ready. Audio output is not enabled yet.".to_owned(),
            previous_update: Instant::now(),
            score_import_error: None,
            script_import_error: None,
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
                    self.transport_status = "Loaded score and reset silent transport.".to_owned();
                    self.score_import_error = None;
                }
                Err(error) => {
                    self.score = Some(score);
                    self.timeline = None;
                    self.transport = None;
                    self.score_import_error = Some(format!(
                        "Score metadata imported, but timeline extraction failed: {error}"
                    ));
                }
            },
            Err(error) => {
                self.score = None;
                self.timeline = None;
                self.transport = None;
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
                self.script_import_error = None;
            }
            Err(error) => {
                self.script_document = None;
                self.selected_block_id = None;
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
    }

    fn jump_to_link(&mut self, block_id: &str, link: &PlaybackLink) {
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

        egui::TopBottomPanel::top("top_panel").show(context, |ui| {
            ui.heading("Thespis Studio");
            ui.label("Phase 4D: interactive silent transport, cue jumping, follow mode, and vamp-loop control.");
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

                if ui.button("Clear imported files").clicked() {
                    self.selected_score_file = None;
                    self.selected_script_file = None;
                    self.score = None;
                    self.timeline = None;
                    self.script_document = None;
                    self.transport = None;
                    self.selected_block_id = None;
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

            ui.label(&self.transport_status);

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

            ui.separator();
            ui.heading("Inline Script Reader");

            if let Some(script_document) = &self.script_document {
                let blocks = script_document.blocks.clone();

                egui::ScrollArea::vertical()
                    .max_height(360.0)
                    .show(ui, |ui| {
                        for block in &blocks {
                            let is_active = active_block_id.as_deref() == Some(block.id.as_str());
                            let is_selected =
                                self.selected_block_id.as_deref() == Some(block.id.as_str());

                            let should_follow_here = self.follow_playback && is_active;

                            let mut jump_requested = false;
                            let mut loop_requested = false;

                            let group_response = ui.group(|ui| {
                                ui.horizontal_wrapped(|ui| {
                                    let label = format!(
                                        "{} {}",
                                        if is_active { "▶" } else { " " },
                                        block.kind.label()
                                    );

                                    if is_active {
                                        ui.colored_label(egui::Color32::LIGHT_GREEN, label);
                                    } else if block.kind.is_inline_music_or_cue() {
                                        ui.colored_label(egui::Color32::LIGHT_BLUE, label);
                                    } else {
                                        ui.strong(label);
                                    }

                                    if let Some(character) = &block.character {
                                        ui.strong(character);
                                    }

                                    if is_selected {
                                        ui.colored_label(egui::Color32::YELLOW, "SELECTED");
                                    }
                                });

                                if ui.selectable_label(is_selected, &block.text).clicked() {
                                    jump_requested = true;
                                }

                                let timing = script::format_playback_link(&block.playback_link);
                                if !timing.is_empty() {
                                    ui.monospace(timing);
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
                                self.jump_to_link(&block.id, &block.playback_link);
                            }

                            if loop_requested {
                                self.toggle_vamp_loop(&block.id, &block.playback_link);
                            }

                            ui.add_space(4.0);
                        }
                    });
            } else {
                ui.weak("Load a rehearsal script to activate inline cue controls.");
            }

            ui.separator();
            ui.label("Startup preflight:");
            ui.monospace(&self.preflight_summary);
        });
    }
}
