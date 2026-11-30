use crate::{
    musicxml::{self, ScoreDocument},
    script::{self, ScriptBlock, ScriptDocument},
    timeline::{self, ScoreTimeline},
};
use anyhow::Result;
use eframe::egui;
use std::path::PathBuf;

pub fn run(
    preflight_summary: String,
    score: Option<ScoreDocument>,
    timeline: Option<ScoreTimeline>,
    script_document: Option<ScriptDocument>,
) -> Result<()> {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([940.0, 760.0])
            .with_min_inner_size([660.0, 480.0]),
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

        Self {
            preflight_summary,
            selected_score_file,
            selected_script_file,
            score,
            timeline,
            script_document,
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
                    self.score_import_error = None;
                }
                Err(error) => {
                    self.score = Some(score);
                    self.timeline = None;
                    self.score_import_error = Some(format!(
                        "Score metadata imported, but timeline extraction failed: {error}"
                    ));
                }
            },
            Err(error) => {
                self.score = None;
                self.timeline = None;
                self.score_import_error = Some(error.to_string());
            }
        }
    }

    fn load_script(&mut self, path: PathBuf) {
        self.selected_script_file = Some(path.clone());

        match script::import_file(&path) {
            Ok(script_document) => {
                self.script_document = Some(script_document);
                self.script_import_error = None;
            }
            Err(error) => {
                self.script_document = None;
                self.script_import_error = Some(error.to_string());
            }
        }
    }
}

impl eframe::App for StudioApp {
    fn update(&mut self, context: &egui::Context, _frame: &mut eframe::Frame) {
        egui::TopBottomPanel::top("top_panel").show(context, |ui| {
            ui.heading("Thespis Studio");
            ui.label(
                "Phase 4B: MusicXML events, measure timing, tempo, and script-cue resolution.",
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

                if ui.button("Clear imported files").clicked() {
                    self.selected_score_file = None;
                    self.selected_script_file = None;
                    self.score = None;
                    self.timeline = None;
                    self.script_document = None;
                    self.score_import_error = None;
                    self.script_import_error = None;
                }
            });

            ui.separator();

            if let Some(score) = &self.score {
                ui.label("Imported score summary:");
                ui.monospace(musicxml::format_summary(score));
            }

            if let Some(error) = &self.score_import_error {
                ui.colored_label(egui::Color32::RED, "Score/timeline import warning:");
                ui.monospace(error);
            }

            if let Some(timeline) = &self.timeline {
                ui.separator();
                ui.label("MusicXML event timeline:");
                ui.monospace(timeline::format_timeline_summary(timeline));
                ui.monospace(timeline::format_event_preview(timeline, 4));
            }

            if let Some(error) = &self.script_import_error {
                ui.separator();
                ui.colored_label(egui::Color32::RED, "Script import error:");
                ui.monospace(error);
            }

            ui.separator();
            ui.heading("Inline Script Reader");

            if let Some(script_document) = &self.script_document {
                ui.monospace(script::format_script_summary(script_document));

                if let Some(timeline) = &self.timeline {
                    ui.separator();
                    ui.label("Resolved MusicXML cue timing:");
                    ui.monospace(script::format_cue_resolution_preview(
                        script_document,
                        timeline,
                        8,
                    ));
                }

                ui.separator();

                egui::ScrollArea::vertical()
                    .max_height(300.0)
                    .show(ui, |ui| {
                        for block in &script_document.blocks {
                            render_script_block(ui, block);
                            ui.add_space(4.0);
                        }
                    });
            } else {
                ui.weak("No script imported. Select a rehearsal-script JSON file to view inline blocks.");
            }

            ui.separator();
            ui.label("Startup preflight:");
            ui.monospace(&self.preflight_summary);
        });
    }
}

fn render_script_block(ui: &mut egui::Ui, block: &ScriptBlock) {
    ui.group(|ui| {
        ui.horizontal_wrapped(|ui| {
            if block.kind.is_inline_music_or_cue() {
                ui.colored_label(egui::Color32::LIGHT_BLUE, block.kind.label());
            } else {
                ui.strong(block.kind.label());
            }

            if let Some(character) = &block.character {
                ui.strong(character);
            }
        });

        ui.label(&block.text);

        let timing = script::format_playback_link(&block.playback_link);
        if !timing.is_empty() {
            ui.monospace(timing);
        }

        if block.kind.is_inline_music_or_cue() {
            ui.weak("Transport actions, Follow Playback, Jump to Line, and vamp looping arrive in later milestones.");
        }
    });
}
