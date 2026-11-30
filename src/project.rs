//! Saved rehearsal-project configuration.
//!
//! Project files contain local path references and reader preferences. They do
//! not embed audio binaries, SoundFonts, scripts, or scores.

use crate::{
    cue_readout::CueReadoutMode,
    script::RehearsalVisibility,
    stage::{self, StageMap},
};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

pub const PROJECT_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RehearsalProject {
    pub schema_version: u32,
    pub title: String,
    pub musicxml_path: PathBuf,
    pub script_path: PathBuf,

    #[serde(default)]
    pub soundfont_path: Option<PathBuf>,

    #[serde(default)]
    pub backing_audio_path: Option<PathBuf>,

    #[serde(default)]
    pub reader: ReaderPreferences,

    #[serde(default)]
    pub stage_map: Option<StageMap>,

    #[serde(skip)]
    pub source_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReaderPreferences {
    #[serde(default = "default_follow_playback")]
    pub follow_playback: bool,

    #[serde(default)]
    pub selected_character: Option<String>,

    #[serde(default)]
    pub rehearsal_visibility: RehearsalVisibility,

    #[serde(default)]
    pub cue_readout_mode: CueReadoutMode,
}

impl Default for ReaderPreferences {
    fn default() -> Self {
        Self {
            follow_playback: true,
            selected_character: None,
            rehearsal_visibility: RehearsalVisibility::ShowAll,
            cue_readout_mode: CueReadoutMode::Disabled,
        }
    }
}

pub fn import_file(path: impl AsRef<Path>) -> Result<RehearsalProject> {
    let path = path.as_ref();

    if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
        bail!(
            "unsupported rehearsal-project extension for {}; expected .json",
            path.display()
        )
    }

    let source = fs::read_to_string(path)
        .with_context(|| format!("could not read rehearsal project {}", path.display()))?;

    let mut project: RehearsalProject =
        serde_json::from_str(&source).context("rehearsal project is not valid JSON")?;

    project.source_path = Some(path.to_path_buf());
    validate(&project)?;

    Ok(project)
}

pub fn save_file(project: &RehearsalProject, destination: impl AsRef<Path>) -> Result<()> {
    validate(project)?;

    let destination = destination.as_ref();

    if destination
        .extension()
        .and_then(|extension| extension.to_str())
        != Some("json")
    {
        bail!(
            "rehearsal-project save destination must use .json extension: {}",
            destination.display()
        )
    }

    let parent = destination.parent().unwrap_or_else(|| Path::new("."));
    let file_name = destination
        .file_name()
        .and_then(|file_name| file_name.to_str())
        .context("rehearsal-project save destination has no usable file name")?;

    let temporary_path = parent.join(format!(".{file_name}.thespis-tmp"));

    let serialized =
        serde_json::to_string_pretty(project).context("could not serialize rehearsal project")?;

    fs::write(&temporary_path, format!("{serialized}\n")).with_context(|| {
        format!(
            "could not write temporary project {}",
            temporary_path.display()
        )
    })?;

    fs::rename(&temporary_path, destination).with_context(|| {
        format!(
            "could not replace rehearsal project {} with temporary output",
            destination.display()
        )
    })?;

    Ok(())
}

pub fn validate(project: &RehearsalProject) -> Result<()> {
    if project.schema_version != PROJECT_SCHEMA_VERSION {
        bail!(
            "unsupported rehearsal-project schema version {}; expected {}",
            project.schema_version,
            PROJECT_SCHEMA_VERSION
        )
    }

    if project.title.trim().is_empty() {
        bail!("rehearsal-project title must not be empty")
    }

    validate_local_path(&project.musicxml_path, "musicxml_path")?;
    validate_local_path(&project.script_path, "script_path")?;

    if let Some(soundfont_path) = &project.soundfont_path {
        validate_local_path(soundfont_path, "soundfont_path")?;
    }

    if let Some(backing_audio_path) = &project.backing_audio_path {
        validate_local_path(backing_audio_path, "backing_audio_path")?;
    }

    if let Some(stage_map) = &project.stage_map {
        stage::validate(stage_map)?;
    }

    if let Some(character) = &project.reader.selected_character {
        if character.trim().is_empty() {
            bail!("reader selected_character must not be empty when configured")
        }
    }

    Ok(())
}

pub fn format_summary(project: &RehearsalProject) -> String {
    let stage_summary = project
        .stage_map
        .as_ref()
        .map(stage::format_summary)
        .unwrap_or_else(|| "none configured".to_owned());

    format!(
        "Project: {}\nSchema: {}\nMusicXML: {}\nScript: {}\nSoundFont: {}\nBacking audio: {}\nStage map: {}\nFollow Playback: {}\nSelected character: {}\nRehearsal mode: {}\nCue readout: {}",
        project.title,
        project.schema_version,
        project.musicxml_path.display(),
        project.script_path.display(),
        project
            .soundfont_path
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "none configured".to_owned()),
        project
            .backing_audio_path
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "none configured".to_owned()),
        stage_summary,
        if project.reader.follow_playback { "ON" } else { "OFF" },
        project
            .reader
            .selected_character
            .as_deref()
            .unwrap_or("none selected"),
        project.reader.rehearsal_visibility.label(),
        project.reader.cue_readout_mode.label(),
    )
}

fn default_follow_playback() -> bool {
    true
}

fn validate_local_path(path: &Path, description: &str) -> Result<()> {
    if path.as_os_str().is_empty() {
        bail!("{description} must not be empty")
    }

    if !path.is_absolute()
        && path
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        bail!("{description} must not contain parent-directory traversal")
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_valid_rehearsal_project() {
        let project =
            import_file("fixtures/rehearsal-project.json").expect("fixture project should import");

        assert_eq!(project.schema_version, PROJECT_SCHEMA_VERSION);
        assert_eq!(project.title, "Timeline Demonstration Rehearsal");
        assert!(project.reader.follow_playback);
        assert_eq!(project.reader.selected_character.as_deref(), Some("ELENA"));
        assert!(format_summary(&project).contains("Cue readout: Pre-recorded Cue Audio"));

        let stage_map = project
            .stage_map
            .expect("fixture should include a stage map");
        assert_eq!(stage_map.lighting_cues[0].fade_ms, 0);
        assert!(!stage_map.lighting_cues[0].blackout);
        assert_eq!(stage_map.blocking_cues[0].transition_ms, 0);
        assert!(!stage_map.blocking_cues[0].clear_stage);
        assert!(stage_map.blocking_cues[0].actor_positions[0]
            .color
            .is_none());
        assert!(stage_map.blocking_cues[0].actor_positions[0]
            .facing_deg
            .is_none());
    }

    #[test]
    fn saves_and_reloads_project_stage_map() {
        let mut project =
            import_file("fixtures/rehearsal-project.json").expect("fixture project should import");

        let stage_map = project
            .stage_map
            .as_mut()
            .expect("fixture should include a stage map");

        let actor_position = &mut stage_map.blocking_cues[0].actor_positions[0];
        actor_position.color = Some(crate::stage::RgbColor {
            red: 80,
            green: 170,
            blue: 255,
        });
        actor_position.facing_deg = Some(45.0);

        let destination = std::env::temp_dir().join(format!(
            "thespis-project-stage-save-{}-{}.json",
            std::process::id(),
            std::thread::current().name().unwrap_or("test")
        ));

        save_file(&project, &destination).expect("project should save");

        let reloaded = import_file(&destination).expect("saved project should reload");

        assert!(reloaded.stage_map.is_some());
        let stage_map = reloaded
            .stage_map
            .as_ref()
            .expect("stage map should be present");

        assert_eq!(stage_map.blocking_cues.len(), 3);
        assert_eq!(stage_map.lighting_cues.len(), 3);

        let actor_position = &stage_map.blocking_cues[0].actor_positions[0];
        assert_eq!(
            actor_position.color.as_ref().map(|color| color.red),
            Some(80)
        );
        assert_eq!(
            actor_position.color.as_ref().map(|color| color.green),
            Some(170)
        );
        assert_eq!(
            actor_position.color.as_ref().map(|color| color.blue),
            Some(255)
        );
        assert_eq!(actor_position.facing_deg, Some(45.0));

        let _ = std::fs::remove_file(destination);
    }

    #[test]
    fn rejects_invalid_stage_map_coordinates() {
        let error = import_file("fixtures/invalid-stage-project.json")
            .expect_err("invalid stage project should fail");

        assert!(error.to_string().contains("outside stage bounds"));
    }

    #[test]
    fn rejects_parent_directory_project_paths() {
        let error = import_file("fixtures/invalid-rehearsal-project.json")
            .expect_err("unsafe path fixture should fail");

        assert!(error.to_string().contains("parent-directory traversal"));
    }
}
