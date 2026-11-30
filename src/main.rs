mod core;
mod musicxml;
mod script;
mod tui;

#[cfg(feature = "audio")]
mod audio;

#[cfg(feature = "gui")]
mod gui;

use anyhow::{bail, Context, Result};
use musicxml::ScoreDocument;
use script::ScriptDocument;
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
    script_path: Option<PathBuf>,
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

    let imported_script = match options.script_path {
        Some(path) => {
            let script_document = script::import_file(&path)?;
            tracing::info!(
                title = %script_document.title,
                blocks = script_document.blocks.len(),
                "rehearsal script imported"
            );
            Some(script_document)
        }
        None => None,
    };

    if options.mode == LaunchMode::Default
        && (imported_score.is_some() || imported_script.is_some())
    {
        print_imported_summaries(imported_score.as_ref(), imported_script.as_ref());
        return Ok(());
    }

    match options.mode {
        LaunchMode::Default => run_default(preflight_summary, imported_score, imported_script),
        LaunchMode::Tui => tui::run(
            &preflight_summary,
            imported_score.as_ref(),
            imported_script.as_ref(),
        ),
        LaunchMode::Gui => run_gui(preflight_summary, imported_score, imported_script),
        LaunchMode::Help => unreachable!("help is handled before startup preflight"),
    }
}

fn parse_cli() -> Result<CliOptions> {
    let mut args = std::env::args().skip(1);
    let mut mode = LaunchMode::Default;
    let mut open_path = None;
    let mut script_path = None;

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
            "--script" => {
                let path = args.next().context("missing file path after --script")?;

                if script_path.replace(PathBuf::from(path)).is_some() {
                    bail!("--script may be provided only once");
                }
            }
            "--help" | "-h" => {
                if mode != LaunchMode::Default || open_path.is_some() || script_path.is_some() {
                    bail!("--help cannot be combined with other options");
                }

                mode = LaunchMode::Help;
            }
            _ => {
                bail!("unknown argument: {argument}\nRun `thespis-studio --help` for usage.")
            }
        }
    }

    Ok(CliOptions {
        mode,
        open_path,
        script_path,
    })
}

fn set_launch_mode(current: &mut LaunchMode, requested: LaunchMode) -> Result<()> {
    if *current != LaunchMode::Default && *current != requested {
        bail!("--tui and --gui cannot be used together");
    }

    *current = requested;
    Ok(())
}

fn print_imported_summaries(
    imported_score: Option<&ScoreDocument>,
    imported_script: Option<&ScriptDocument>,
) {
    if let Some(score) = imported_score {
        println!("=== Imported MusicXML Score ===");
        println!("{}", musicxml::format_summary(score));
    }

    if imported_score.is_some() && imported_script.is_some() {
        println!();
    }

    if let Some(script_document) = imported_script {
        println!("=== Imported Rehearsal Script ===");
        println!("{}", script::format_script_summary(script_document));
        println!();
        println!("=== Inline Script Blocks ===");
        println!(
            "{}",
            script::format_script_preview(script_document, usize::MAX)
        );
    }
}

fn run_default(
    preflight_summary: String,
    score: Option<ScoreDocument>,
    script_document: Option<ScriptDocument>,
) -> Result<()> {
    #[cfg(feature = "gui")]
    {
        gui::run(preflight_summary, score, script_document)
    }

    #[cfg(not(feature = "gui"))]
    {
        tui::run(&preflight_summary, score.as_ref(), script_document.as_ref())
    }
}

fn run_gui(
    preflight_summary: String,
    score: Option<ScoreDocument>,
    script_document: Option<ScriptDocument>,
) -> Result<()> {
    #[cfg(feature = "gui")]
    {
        gui::run(preflight_summary, score, script_document)
    }

    #[cfg(not(feature = "gui"))]
    {
        let _ = (preflight_summary, score, script_document);
        bail!("GUI support was not compiled. Rebuild with `--features gui`.")
    }
}

fn print_help() {
    println!(
        "\
Thespis Studio

USAGE:
    thespis-studio [OPTION] [--open <PATH>] [--script <PATH>]

OPTIONS:
    --open <PATH>    Read and summarize a .xml, .musicxml, or compressed .mxl score.
    --script <PATH>  Read and summarize a Thespis rehearsal-script .json file.
    --tui            Launch the terminal interface; optionally use with --open and --script.
    --gui            Launch the graphical interface; optionally use with --open and --script.
    -h, --help       Show this help text.

EXAMPLES:
    thespis-studio --open fixtures/title-composer.musicxml
    thespis-studio --open fixtures/title-composer.mxl
    thespis-studio --script fixtures/rehearsal-script.json
    thespis-studio --tui --open fixtures/title-composer.mxl --script fixtures/rehearsal-script.json
    thespis-studio --gui --open fixtures/title-composer.mxl --script fixtures/rehearsal-script.json

CURRENT IMPLEMENTATION:
    Plain MusicXML, compressed MXL, and rehearsal-script JSON import are supported.
    The GUI and TUI render inline dialogue, lyrics, music cues, vamps, and underscore markers.
    Playback transport, Follow Playback, Jump to Line, loop vamp, rehearsal filters,
    and spoken cue readout are planned for subsequent milestones.
"
    );
}
