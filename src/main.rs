mod core;
mod cue_readout;
mod musicxml;
#[allow(dead_code)]
mod nommer_import;
mod project;
mod script;
mod session;
mod show_runtime;
mod stage;
mod timeline;
mod transport;
mod tui;

#[cfg(feature = "audio")]
mod audio;

#[cfg(feature = "audio")]
mod audio_bridge;

#[cfg(feature = "audio")]
mod audio_playback;

#[cfg(feature = "audio")]
mod audio_render;

#[cfg(feature = "gui")]
mod gui;

use anyhow::{bail, Context, Result};
use musicxml::ScoreDocument;
use script::ScriptDocument;
use std::path::PathBuf;
use timeline::ScoreTimeline;

type ImportedScore = (ScoreDocument, Option<ScoreTimeline>);

const DEFAULT_SESSION_STATE_PATH: &str = ".thespis/session-state.json";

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
    project_path: Option<PathBuf>,
    session_state_path: Option<PathBuf>,
    write_session_path: Option<PathBuf>,
    open_path: Option<PathBuf>,
    script_path: Option<PathBuf>,
    soundfont_path: Option<PathBuf>,
    render_wav_path: Option<PathBuf>,
    play_wav_path: Option<PathBuf>,
    edit_block_text: Option<(String, String)>,
    save_script: bool,
    nommer_import: Option<NommerImportOptions>,
}

#[derive(Debug)]
struct NommerImportOptions {
    handoff_dir: PathBuf,
    output_dir: PathBuf,
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_target(false)
        .without_time()
        .init();

    let options = parse_cli()?;

    if let Some(nommer_import_options) = options.nommer_import.as_ref() {
        return run_nommer_import(nommer_import_options);
    }

    if options.mode == LaunchMode::Help {
        print_help();
        return Ok(());
    }

    let automatic_session_candidate = if options.session_state_path.is_none()
        && options.project_path.is_none()
        && options.open_path.is_none()
        && options.script_path.is_none()
        && options.soundfont_path.is_none()
        && options.render_wav_path.is_none()
        && options.play_wav_path.is_none()
        && options.edit_block_text.is_none()
        && !options.save_script
    {
        let default_path = PathBuf::from(DEFAULT_SESSION_STATE_PATH);
        default_path.is_file().then_some(default_path)
    } else {
        None
    };

    let session_state_path = options
        .session_state_path
        .as_ref()
        .or(automatic_session_candidate.as_ref());

    let session_loaded_automatically =
        options.session_state_path.is_none() && automatic_session_candidate.is_some();

    let session_state = match session_state_path {
        Some(session_state_path) => match session::import_file(session_state_path) {
            Ok(session_state) => {
                tracing::info!(
                    summary = %session::format_summary(&session_state),
                    automatic = session_loaded_automatically,
                    "local session state loaded"
                );
                Some(session_state)
            }
            Err(error) if session_loaded_automatically => {
                tracing::warn!(
                    path = %session_state_path.display(),
                    "automatic session restore skipped: {error}"
                );
                None
            }
            Err(error) => return Err(error),
        },
        None => None,
    };

    let use_session_project = options.project_path.is_none()
        && options.open_path.is_none()
        && options.script_path.is_none();

    let effective_project_path = options.project_path.as_ref().or_else(|| {
        use_session_project
            .then(|| {
                session_state
                    .as_ref()
                    .and_then(|session_state| session_state.last_project_path.as_ref())
            })
            .flatten()
    });

    let rehearsal_project = match effective_project_path {
        Some(project_path) => {
            if options.project_path.is_some()
                && (options.open_path.is_some()
                    || options.script_path.is_some()
                    || options.soundfont_path.is_some()
                    || options.render_wav_path.is_some()
                    || options.play_wav_path.is_some())
            {
                bail!("--project cannot be combined with direct file-selection options")
            }

            let project = project::import_file(project_path)?;
            tracing::info!(
                summary = %project::format_summary(&project),
                "rehearsal project loaded"
            );
            Some(project)
        }
        None => None,
    };

    let selected_score_path = rehearsal_project
        .as_ref()
        .map(|project| project.musicxml_path.clone())
        .or(options.open_path.clone())
        .or_else(|| {
            session_state
                .as_ref()
                .and_then(|session_state| session_state.last_musicxml_path.clone())
        });

    let selected_script_path = rehearsal_project
        .as_ref()
        .map(|project| project.script_path.clone())
        .or(options.script_path.clone())
        .or_else(|| {
            session_state
                .as_ref()
                .and_then(|session_state| session_state.last_script_path.clone())
        });

    let session_score_path = selected_score_path.clone();
    let session_script_path = selected_script_path.clone();

    let reader_preferences = rehearsal_project
        .as_ref()
        .map(|project| project.reader.clone())
        .or_else(|| {
            session_state
                .as_ref()
                .map(|session_state| session_state.reader.clone())
        });

    let preflight_summary = core::starter_project_preflight()?;

    #[cfg(feature = "audio")]
    tracing::info!(
        backend = %audio::compiled_backend_summary(),
        "audio feature compiled"
    );

    let imported_score = match selected_score_path {
        Some(path) => Some(import_score(&path)?),
        None => None,
    };

    let mut imported_script = match selected_script_path {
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

    if let (Some(project), Some(script_document)) =
        (rehearsal_project.as_ref(), imported_script.as_mut())
    {
        if let Some(backing_audio_path) = &project.backing_audio_path {
            script_document.backing_audio_path = Some(backing_audio_path.clone());
        }

        if let Some(soundfont_path) = &project.soundfont_path {
            script_document.runtime_soundfont_path = Some(soundfont_path.clone());
        }

        script_document.runtime_project_path = project.source_path.clone();
        script_document.runtime_stage_map = project.stage_map.clone();
    }

    if let (Some(session_state), Some(script_document)) =
        (session_state.as_ref(), imported_script.as_mut())
    {
        script_document.runtime_selected_block_id = session_state.last_selected_block_id.clone();
    }

    if let Some((block_id, replacement_text)) = options.edit_block_text.as_ref() {
        let script_document = imported_script
            .as_mut()
            .context("--set-block-text requires --script or --project")?;

        script::update_block_text(script_document, block_id, replacement_text.clone())?;

        if !options.save_script {
            bail!("--set-block-text requires --save-script to persist the edit")
        }

        let destination = script_document
            .source_path
            .clone()
            .context("loaded script has no source path for --save-script")?;

        script::save_file(script_document, &destination)?;

        println!(
            "Saved updated script block {block_id} to {}.",
            destination.display()
        );
        return Ok(());
    }

    if options.save_script {
        bail!("--save-script requires --set-block-text <BLOCK_ID> <TEXT>")
    }

    #[cfg(feature = "audio")]
    if let Some(wav_path) = options.play_wav_path.as_ref() {
        if options.render_wav_path.is_some() || options.soundfont_path.is_some() {
            bail!("--play-wav cannot be combined with --soundfont or --render-wav")
        }

        let playback_report = audio_playback::play_wav_blocking(wav_path)?;
        println!("{playback_report}");
        return Ok(());
    }

    #[cfg(feature = "audio")]
    if options.render_wav_path.is_some() || options.soundfont_path.is_some() {
        let output_path = options
            .render_wav_path
            .as_ref()
            .context("--render-wav requires an output WAV path")?;

        let soundfont_path = options
            .soundfont_path
            .as_ref()
            .context("--render-wav requires --soundfont <PATH>")?;

        let (_, timeline) = imported_score
            .as_ref()
            .context("--render-wav requires --open <MusicXML path>")?;

        let timeline = timeline
            .as_ref()
            .context("--render-wav currently requires score-partwise timeline extraction")?;

        let render_report =
            audio_render::render_musicxml_to_wav(timeline, soundfont_path, output_path)?;

        println!("{render_report}");
        return Ok(());
    }

    #[cfg(not(feature = "audio"))]
    if options.play_wav_path.is_some() {
        bail!("audio playback requires rebuilding with --features audio")
    }

    #[cfg(not(feature = "audio"))]
    if options.render_wav_path.is_some() || options.soundfont_path.is_some() {
        bail!("offline WAV rendering requires rebuilding with --features audio")
    }

    if let Some(write_session_path) = options.write_session_path.as_ref() {
        let session_to_write = session::SessionState {
            schema_version: session::SESSION_SCHEMA_VERSION,
            last_project_path: rehearsal_project
                .as_ref()
                .and_then(|project| project.source_path.clone()),
            last_musicxml_path: session_score_path,
            last_script_path: session_script_path,
            last_selected_block_id: None,
            reader: reader_preferences.clone().unwrap_or_default(),
        };

        session::save_file(&session_to_write, write_session_path)?;

        println!(
            "Saved local Thespis session state to {}.",
            write_session_path.display()
        );

        return Ok(());
    }

    if options.mode == LaunchMode::Default
        && !session_loaded_automatically
        && (imported_score.is_some() || imported_script.is_some())
    {
        print_imported_summaries(imported_score.as_ref(), imported_script.as_ref());
        return Ok(());
    }

    match options.mode {
        LaunchMode::Default => run_default(
            preflight_summary,
            imported_score,
            imported_script,
            reader_preferences,
        ),
        LaunchMode::Tui => tui::run(
            &preflight_summary,
            imported_score.as_ref().map(|(score, _)| score),
            imported_score
                .as_ref()
                .and_then(|(_, timeline)| timeline.as_ref()),
            imported_script,
            reader_preferences.as_ref(),
        ),
        LaunchMode::Gui => run_gui(
            preflight_summary,
            imported_score,
            imported_script,
            reader_preferences,
        ),
        LaunchMode::Help => unreachable!("help is handled before startup preflight"),
    }
}

fn import_score(path: &PathBuf) -> Result<ImportedScore> {
    let score = musicxml::import_file(path)?;
    let timeline = timeline::extract_timeline_from_path(path)?;

    tracing::info!(
        title = %score.title,
        parts = score.part_count,
        measures = score.measure_count,
        timeline_available = timeline.is_some(),
        "MusicXML score imported"
    );

    Ok((score, timeline))
}

fn parse_cli() -> Result<CliOptions> {
    parse_cli_from(std::env::args().skip(1))
}

fn parse_cli_from(arguments: impl IntoIterator<Item = String>) -> Result<CliOptions> {
    let mut args = arguments.into_iter().peekable();

    if matches!(args.peek().map(String::as_str), Some("import-nommer")) {
        args.next();
        return parse_import_nommer_cli(args);
    }
    let mut mode = LaunchMode::Default;
    let mut project_path = None;
    let mut session_state_path = None;
    let mut write_session_path = None;
    let mut open_path = None;
    let mut script_path = None;
    let mut soundfont_path = None;
    let mut render_wav_path = None;
    let mut play_wav_path = None;
    let mut edit_block_text = None;
    let mut save_script = false;
    let nommer_import = None;

    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--tui" => set_launch_mode(&mut mode, LaunchMode::Tui)?,
            "--gui" => set_launch_mode(&mut mode, LaunchMode::Gui)?,
            "--project" => {
                let path = args
                    .next()
                    .context("missing project path after --project")?;

                if project_path.replace(PathBuf::from(path)).is_some() {
                    bail!("--project may be provided only once");
                }
            }
            "--session-state" => {
                let path = args
                    .next()
                    .context("missing session-state path after --session-state")?;

                if session_state_path.replace(PathBuf::from(path)).is_some() {
                    bail!("--session-state may be provided only once");
                }
            }
            "--write-session" => {
                let path = args
                    .next()
                    .context("missing output path after --write-session")?;

                if write_session_path.replace(PathBuf::from(path)).is_some() {
                    bail!("--write-session may be provided only once");
                }
            }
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
            "--soundfont" => {
                let path = args.next().context("missing file path after --soundfont")?;

                if soundfont_path.replace(PathBuf::from(path)).is_some() {
                    bail!("--soundfont may be provided only once");
                }
            }
            "--render-wav" => {
                let path = args
                    .next()
                    .context("missing output path after --render-wav")?;

                if render_wav_path.replace(PathBuf::from(path)).is_some() {
                    bail!("--render-wav may be provided only once");
                }
            }
            "--play-wav" => {
                let path = args.next().context("missing WAV path after --play-wav")?;

                if play_wav_path.replace(PathBuf::from(path)).is_some() {
                    bail!("--play-wav may be provided only once");
                }
            }
            "--set-block-text" => {
                let block_id = args
                    .next()
                    .context("missing script block ID after --set-block-text")?;

                let replacement_text = args
                    .next()
                    .context("missing replacement text after --set-block-text <BLOCK_ID>")?;

                if edit_block_text
                    .replace((block_id, replacement_text))
                    .is_some()
                {
                    bail!("--set-block-text may be provided only once");
                }
            }
            "--save-script" => {
                if save_script {
                    bail!("--save-script may be provided only once");
                }

                save_script = true;
            }
            "--help" | "-h" => {
                if mode != LaunchMode::Default
                    || project_path.is_some()
                    || session_state_path.is_some()
                    || write_session_path.is_some()
                    || open_path.is_some()
                    || script_path.is_some()
                    || soundfont_path.is_some()
                    || render_wav_path.is_some()
                    || play_wav_path.is_some()
                    || edit_block_text.is_some()
                    || save_script
                {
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
        project_path,
        session_state_path,
        write_session_path,
        open_path,
        script_path,
        soundfont_path,
        render_wav_path,
        play_wav_path,
        edit_block_text,
        save_script,
        nommer_import,
    })
}

fn parse_import_nommer_cli(mut args: impl Iterator<Item = String>) -> Result<CliOptions> {
    let mut handoff_dir = None;
    let mut output_dir = None;

    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--handoff-dir" => {
                let path = args
                    .next()
                    .context("missing handoff directory after --handoff-dir")?;

                if handoff_dir.replace(PathBuf::from(path)).is_some() {
                    bail!("--handoff-dir may be provided only once");
                }
            }
            "--out" => {
                let path = args
                    .next()
                    .context("missing output directory after --out")?;

                if output_dir.replace(PathBuf::from(path)).is_some() {
                    bail!("--out may be provided only once");
                }
            }
            "--help" | "-h" => {
                return Ok(CliOptions {
                    mode: LaunchMode::Help,
                    project_path: None,
                    session_state_path: None,
                    write_session_path: None,
                    open_path: None,
                    script_path: None,
                    soundfont_path: None,
                    render_wav_path: None,
                    play_wav_path: None,
                    edit_block_text: None,
                    save_script: false,
                    nommer_import: None,
                });
            }
            _ => {
                bail!(
                    "unknown import-nommer argument: {argument}
                     Run `thespis-studio --help` for usage."
                )
            }
        }
    }

    let handoff_dir = handoff_dir.context("import-nommer requires --handoff-dir <DIRECTORY>")?;
    let output_dir = output_dir.context("import-nommer requires --out <DIRECTORY>")?;

    Ok(CliOptions {
        mode: LaunchMode::Default,
        project_path: None,
        session_state_path: None,
        write_session_path: None,
        open_path: None,
        script_path: None,
        soundfont_path: None,
        render_wav_path: None,
        play_wav_path: None,
        edit_block_text: None,
        save_script: false,
        nommer_import: Some(NommerImportOptions {
            handoff_dir,
            output_dir,
        }),
    })
}

fn run_nommer_import(options: &NommerImportOptions) -> Result<()> {
    let generation =
        nommer_import::generate_page_scoped_output(&options.handoff_dir, &options.output_dir)?;

    println!(
        "Generated verified Nommer import output at {}.",
        generation.output_dir.display()
    );
    println!(
        "Generated {} page-scoped rehearsal project(s).",
        generation.projects.len()
    );

    for project in generation.projects {
        println!(
            "- {} (source page {}): {}",
            project.candidate_id,
            project.source_pdf_page,
            project.project_path.display()
        );
    }

    Ok(())
}

fn set_launch_mode(current: &mut LaunchMode, requested: LaunchMode) -> Result<()> {
    if *current != LaunchMode::Default && *current != requested {
        bail!("--tui and --gui cannot be used together");
    }

    *current = requested;
    Ok(())
}

fn print_imported_summaries(
    imported_score: Option<&ImportedScore>,
    imported_script: Option<&ScriptDocument>,
) {
    if let Some((score, timeline)) = imported_score {
        println!("=== Imported MusicXML Score ===");
        println!("{}", musicxml::format_summary(score));

        match timeline {
            Some(timeline) => {
                println!();
                println!("=== MusicXML Event Timeline ===");
                println!("{}", timeline::format_timeline_summary(timeline));
                println!("{}", timeline::format_event_preview(timeline, 4));
            }
            None => {
                println!();
                println!("=== MusicXML Event Timeline ===");
                println!("No event timeline is available for score-timewise input yet.");
            }
        }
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

        if let Some((_, Some(timeline))) = imported_score {
            println!();
            println!("=== Script-to-Measure Cue Resolution ===");
            println!(
                "{}",
                script::format_cue_resolution_preview(script_document, timeline, usize::MAX,)
            );
        }
    }
}

fn run_default(
    preflight_summary: String,
    imported_score: Option<ImportedScore>,
    script_document: Option<ScriptDocument>,
    reader_preferences: Option<project::ReaderPreferences>,
) -> Result<()> {
    #[cfg(feature = "gui")]
    {
        let (score, timeline) = match imported_score {
            Some((score, timeline)) => (Some(score), timeline),
            None => (None, None),
        };

        gui::run(
            preflight_summary,
            score,
            timeline,
            script_document,
            reader_preferences,
        )
    }

    #[cfg(not(feature = "gui"))]
    {
        tui::run(
            &preflight_summary,
            imported_score.as_ref().map(|(score, _)| score),
            imported_score
                .as_ref()
                .and_then(|(_, timeline)| timeline.as_ref()),
            script_document,
            reader_preferences.as_ref(),
        )
    }
}

fn run_gui(
    preflight_summary: String,
    imported_score: Option<ImportedScore>,
    script_document: Option<ScriptDocument>,
    reader_preferences: Option<project::ReaderPreferences>,
) -> Result<()> {
    #[cfg(feature = "gui")]
    {
        let (score, timeline) = match imported_score {
            Some((score, timeline)) => (Some(score), timeline),
            None => (None, None),
        };

        gui::run(
            preflight_summary,
            score,
            timeline,
            script_document,
            reader_preferences,
        )
    }

    #[cfg(not(feature = "gui"))]
    {
        let _ = (
            preflight_summary,
            imported_score,
            script_document,
            reader_preferences,
        );
        bail!("GUI support was not compiled. Rebuild with `--features gui`.")
    }
}

fn print_help() {
    println!(
        "\
Thespis Studio

USAGE:
    thespis-studio [OPTION] [--open <PATH>] [--script <PATH>]
    thespis-studio import-nommer --handoff-dir <DIRECTORY> --out <DIRECTORY>

OPTIONS:
    --project <PATH>       Launch from a rehearsal-project .json configuration.
    --session-state <PATH> Load local session paths and reader preferences.
    --write-session <PATH> Save current launch paths and reader preferences locally.
    --open <PATH>          Read a .xml, .musicxml, or compressed .mxl score.
    --script <PATH>     Read a Thespis rehearsal-script .json file.
    --soundfont <PATH>  Select an SF2 SoundFont for offline WAV synthesis.
    --render-wav <PATH> Render an imported score-partwise timeline to stereo PCM WAV.
    --play-wav <PATH>   Play a rendered WAV through the default local audio device.
    --set-block-text <ID> <TEXT>
                       Replace one script block's text; requires --script or --project.
    --save-script       Persist --set-block-text through an atomic JSON save.
    --tui               Launch the terminal interface; optionally use with --open and --script.
    --gui            Launch the graphical interface; optionally use with --open and --script.
    -h, --help       Show this help text.

EXAMPLES:
    thespis-studio --open fixtures/timeline.musicxml
    thespis-studio --open fixtures/timeline.musicxml --script fixtures/rehearsal-script.json
    thespis-studio --no-default-features --features audio --open fixtures/timeline.musicxml \
        --soundfont assets/soundfonts/GeneralUser-GS.sf2 \
        --render-wav .validation/timeline.wav
    thespis-studio --tui --open fixtures/timeline.musicxml --script fixtures/rehearsal-script.json
    thespis-studio --gui --open fixtures/timeline.musicxml --script fixtures/rehearsal-script.json
    thespis-studio import-nommer --handoff-dir ../nommer-handoffs/fiddler/fiddler-20261130T144842 \
        --out projects/fiddler/

CURRENT IMPLEMENTATION:
    MusicXML metadata, compressed MXL, script JSON, and score-partwise event timelines are supported.
    Verified Nommer handoffs can generate page-scoped projects with copied MXL assets and provenance sidecars.
    Timeline extraction supports notes, rests, chords, durations, divisions, tempo, backup, and forward.
    Score-timewise metadata imports remain supported, but score-timewise event-timeline extraction is deferred.
    Playback transport, Follow Playback, Jump to Line, loop vamp, rehearsal filters,
    and spoken cue readout are planned for subsequent milestones.
"
    );
}

#[cfg(test)]
mod cli_tests {
    use super::*;

    #[test]
    fn parses_import_nommer_command_with_required_paths() {
        let options = parse_cli_from(
            [
                "import-nommer",
                "--handoff-dir",
                "../nommer-handoffs/fiddler/fiddler-20261130T144842",
                "--out",
                "projects/fiddler/",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .expect("Nommer import command should parse");

        let import = options
            .nommer_import
            .expect("Nommer import options should be present");

        assert_eq!(
            import.handoff_dir,
            PathBuf::from("../nommer-handoffs/fiddler/fiddler-20261130T144842")
        );
        assert_eq!(import.output_dir, PathBuf::from("projects/fiddler/"));
        assert_eq!(options.mode, LaunchMode::Default);
        assert!(options.project_path.is_none());
        assert!(options.script_path.is_none());
    }

    #[test]
    fn rejects_import_nommer_command_without_output_directory() {
        let error = parse_cli_from(
            [
                "import-nommer",
                "--handoff-dir",
                "../nommer-handoffs/fiddler",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .expect_err("Nommer import command without --out should fail");

        assert!(error.to_string().contains("requires --out"));
    }
}
