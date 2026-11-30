mod core;
mod tui;

#[cfg(feature = "audio")]
mod audio;

#[cfg(feature = "gui")]
mod gui;

use anyhow::{bail, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LaunchMode {
    Default,
    Tui,
    Gui,
    Help,
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_target(false)
        .without_time()
        .init();

    match parse_mode()? {
        LaunchMode::Help => {
            print_help();
            Ok(())
        }
        mode => {
            let summary = core::starter_project_preflight()?;
            tracing::info!(%summary, "startup preflight complete");

            #[cfg(feature = "audio")]
            tracing::info!(
                backend = %audio::compiled_backend_summary(),
                "audio feature compiled"
            );

            match mode {
                LaunchMode::Default => run_default(summary),
                LaunchMode::Tui => tui::run(&summary),
                LaunchMode::Gui => run_gui(summary),
                LaunchMode::Help => unreachable!("help is handled before preflight"),
            }
        }
    }
}

fn parse_mode() -> Result<LaunchMode> {
    let mut args = std::env::args().skip(1);

    match args.next().as_deref() {
        None => Ok(LaunchMode::Default),
        Some("--tui") => Ok(LaunchMode::Tui),
        Some("--gui") => Ok(LaunchMode::Gui),
        Some("--help" | "-h") => Ok(LaunchMode::Help),
        Some(argument) => {
            bail!("unknown argument: {argument}\nRun `thespis-studio --help` for usage.")
        }
    }
}

fn run_default(summary: String) -> Result<()> {
    #[cfg(feature = "gui")]
    {
        gui::run(summary)
    }

    #[cfg(not(feature = "gui"))]
    {
        tui::run(&summary)
    }
}

fn run_gui(summary: String) -> Result<()> {
    #[cfg(feature = "gui")]
    {
        gui::run(summary)
    }

    #[cfg(not(feature = "gui"))]
    {
        let _ = summary;
        bail!("GUI support was not compiled. Rebuild with `--features gui`.")
    }
}

fn print_help() {
    println!(
        "\
Thespis Studio

USAGE:
    thespis-studio [OPTION]

OPTIONS:
    --tui       Launch the terminal user interface.
    --gui       Launch the graphical user interface when compiled with `gui`.
    -h, --help  Show this help text.

BUILD PROFILES:
    cargo check --no-default-features   Core/TUI-capable build without GUI or audio.
    cargo check --features gui          GUI build.
    cargo check --features gui,audio    GUI and audio-capable build.
"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_preflight_creates_a_summary() {
        let summary = core::starter_project_preflight().expect("preflight should succeed");
        assert!(summary.contains("title=Untitled Thespis Project"));
        assert!(summary.contains("archive_bytes="));
    }
}
