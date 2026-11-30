use anyhow::Result;
use eframe::egui;
use std::path::PathBuf;

pub fn run(summary: String) -> Result<()> {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([760.0, 460.0])
            .with_min_inner_size([560.0, 340.0]),
        ..Default::default()
    };

    let app_creator = Box::new(move |_creation_context: &eframe::CreationContext<'_>| {
        Ok::<Box<dyn eframe::App>, Box<dyn std::error::Error + Send + Sync>>(Box::new(
            StudioApp::new(summary),
        ))
    });

    eframe::run_native("Thespis Studio", native_options, app_creator)
        .map_err(|error| anyhow::anyhow!("{error}"))?;

    Ok(())
}

struct StudioApp {
    preflight_summary: String,
    selected_file: Option<PathBuf>,
}

impl StudioApp {
    fn new(preflight_summary: String) -> Self {
        Self {
            preflight_summary,
            selected_file: None,
        }
    }
}

impl eframe::App for StudioApp {
    fn update(&mut self, context: &egui::Context, _frame: &mut eframe::Frame) {
        egui::TopBottomPanel::top("top_panel").show(context, |ui| {
            ui.heading("Thespis Studio");
            ui.label("Phase 1: application shell, file selection, and startup preflight.");
        });

        egui::CentralPanel::default().show(context, |ui| {
            ui.horizontal(|ui| {
                if ui.button("Choose score file…").clicked() {
                    self.selected_file = rfd::FileDialog::new()
                        .add_filter("Score files", &["musicxml", "xml", "mxl"])
                        .pick_file();
                }

                if ui.button("Clear selection").clicked() {
                    self.selected_file = None;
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

            ui.separator();
            ui.label("Startup preflight:");
            ui.monospace(&self.preflight_summary);
        });
    }
}
