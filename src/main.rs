mod core;
mod musicxml;
mod tui;

#[cfg(feature = "audio")]
mod audio;

#[cfg(feature = "gui")]
mod gui;

use anyhow::{bail, Context, Result};
use musicxml::ScoreDocument;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LaunchMode {
    Default,
    Tui,
    Gui,
    Help,
}

#[derive(Debug)]
struct CliOptions {
    mode: LaunchMode,
    open_path: Option<PathBuf>,
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_target(false)
        .without_time()
        .init();

    let options = parse_cli()?;

    if options.mode == LaunchMode::Help {
        print_help();
        return Ok(());
    }

    let preflight_summary = core::starter_project_preflight()?;

    #[cfg(feature = "audio")]
    tracing::info!(
        backend = %audio::compiled_backend_summary(),
        "audio feature compiled"
    );

    let imported_score = match options.open_path {
        Some(path) => {
            let score = musicxml::import_file(&path)?;
            tracing::info!(
                title = %score.title,
                parts = score.part_count,
                measures = score.measure_count,
                "MusicXML score imported"
            );
            Some(score)
        }
        None => None,
    };

    if options.mode == LaunchMode::Default {
        if let Some(score) = imported_score.as_ref() {
            println!("{}", musicxml::format_summary(score));
            return Ok(());
        }
    }

    match options.mode {
        LaunchMode::Default => run_default(preflight_summary, imported_score),
        LaunchMode::Tui => tui::run(&preflight_summary, imported_score.as_ref()),
        LaunchMode::Gui => run_gui(preflight_summary, imported_score),
        LaunchMode::Help => unreachable!("help is handled before startup preflight"),
    }
}

fn parse_cli() -> Result<CliOptions> {
    let mut args = std::env::args().skip(1);
    let mut mode = LaunchMode::Default;
    let mut open_path = None;

    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--tui" => set_launch_mode(&mut mode, LaunchMode::Tui)?,
            "--gui" => set_launch_mode(&mut mode, LaunchMode::Gui)?,
            "--open" => {
                let path = args.next().context("missing file path after --open")?;

                if open_path.replace(PathBuf::from(path)).is_some() {
                    bail!("--open may be provided only once");
                }
            }
            "--help" | "-h" => {
                if mode != LaunchMode::Default || open_path.is_some() {
                    bail!("--help cannot be combined with other options");
                }

                mode = LaunchMode::Help;
            }
            _ => {
                bail!("unknown argument: {argument}\nRun `thespis-studio --help` for usage.")
            }
        }
    }

    Ok(CliOptions { mode, open_path })
}

fn set_launch_mode(current: &mut LaunchMode, requested: LaunchMode) -> Result<()> {
    if *current != LaunchMode::Default && *current != requested {
        bail!("--tui and --gui cannot be used together");
    }

    *current = requested;
    Ok(())
}

fn run_default(preflight_summary: String, score: Option<ScoreDocument>) -> Result<()> {
    #[cfg(feature = "gui")]
    {
        gui::run(preflight_summary, score)
    }

    #[cfg(not(feature = "gui"))]
    {
        tui::run(&preflight_summary, score.as_ref())
    }
}

fn run_gui(preflight_summary: String, score: Option<ScoreDocument>) -> Result<()> {
    #[cfg(feature = "gui")]
    {
        gui::run(preflight_summary, score)
    }

    #[cfg(not(feature = "gui"))]
    {
        let _ = (preflight_summary, score);
        bail!("GUI support was not compiled. Rebuild with `--features gui`.")
    }
}

fn print_help() {
    println!(
        "\
Thespis Studio

USAGE:
    thespis-studio [OPTION] [--open <PATH>]

OPTIONS:
    --open <PATH>  Read and summarize a .xml, .musicxml, or compressed .mxl score file.
    --tui          Launch the terminal interface; optionally use with --open.
    --gui          Launch the graphical interface; optionally use with --open.
    -h, --help     Show this help text.

EXAMPLES:
    thespis-studio --open fixtures/title-composer.musicxml
    thespis-studio --tui --open fixtures/title-composer.musicxml
    thespis-studio --gui --open fixtures/title-composer.musicxml

BUILD PROFILES:
    cargo check --no-default-features   Core/TUI-capable build without GUI or audio.
    cargo check --features gui          GUI build.
    cargo check --features gui,audio    GUI and audio-capable build.

CURRENT LIMITATIONS:
    Plain .xml, .musicxml, and compressed .mxl import are supported.
MusicXML XSD validation, image/media extraction, and playback are not implemented yet.
"
    );
}
