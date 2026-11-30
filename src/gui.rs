use crate::musicxml::{self, ScoreDocument};
use anyhow::Result;
use eframe::egui;
use std::path::PathBuf;

pub fn run(preflight_summary: String, score: Option<ScoreDocument>) -> Result<()> {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([760.0, 520.0])
            .with_min_inner_size([560.0, 360.0]),
        ..Default::default()
    };

    let app_creator = Box::new(move |_creation_context: &eframe::CreationContext<'_>| {
        Ok::<Box<dyn eframe::App>, Box<dyn std::error::Error + Send + Sync>>(Box::new(
            StudioApp::new(preflight_summary, score),
        ))
    });

    eframe::run_native("Thespis Studio", native_options, app_creator)
        .map_err(|error| anyhow::anyhow!("{error}"))?;

    Ok(())
}

struct StudioApp {
    preflight_summary: String,
    selected_file: Option<PathBuf>,
    score: Option<ScoreDocument>,
    import_error: Option<String>,
}

impl StudioApp {
    fn new(preflight_summary: String, score: Option<ScoreDocument>) -> Self {
        let selected_file = score.as_ref().and_then(|score| score.source_path.clone());

        Self {
            preflight_summary,
            selected_file,
            score,
            import_error: None,
        }
    }

    fn load_score(&mut self, path: PathBuf) {
        self.selected_file = Some(path.clone());

        match musicxml::import_file(&path) {
            Ok(score) => {
                self.score = Some(score);
                self.import_error = None;
            }
            Err(error) => {
                self.score = None;
                self.import_error = Some(error.to_string());
            }
        }
    }
}

impl eframe::App for StudioApp {
    fn update(&mut self, context: &egui::Context, _frame: &mut eframe::Frame) {
        egui::TopBottomPanel::top("top_panel").show(context, |ui| {
            ui.heading("Thespis Studio");
            ui.label("Phase 2: read-only MusicXML import and score metadata display.");
        });

        egui::CentralPanel::default().show(context, |ui| {
            ui.horizontal(|ui| {
                if ui.button("Choose MusicXML file…").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("MusicXML", &["musicxml", "xml", "mxl"])
                        .pick_file()
                    {
                        self.load_score(path);
                    }
                }

                if ui.button("Clear score").clicked() {
                    self.selected_file = None;
                    self.score = None;
                    self.import_error = None;
                }
            });

            ui.separator();
            ui.label("Selected score file:");

            match &self.selected_file {
                Some(path) => {
                    ui.monospace(path.display().to_string());
                }
                None => {
                    ui.weak("No file selected.");
                }
            }

            if let Some(error) = &self.import_error {
                ui.separator();
                ui.colored_label(egui::Color32::RED, "Import error:");
                ui.monospace(error);
            }

            ui.separator();
            ui.label("Imported score summary:");

            match &self.score {
                Some(score) => {
                    ui.monospace(musicxml::format_summary(score));
                }
                None => {
                    ui.weak("No score imported.");
                }
            }

            ui.separator();
            ui.label("Startup preflight:");
            ui.monospace(&self.preflight_summary);
        });
    }
}
