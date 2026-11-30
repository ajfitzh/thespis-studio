//! Local, ignored Thespis Studio session-state persistence.
//!
//! Session files contain local convenience state only. They do not embed
//! SoundFonts, audio, scripts, MusicXML, or project content.

use crate::project::ReaderPreferences;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

pub const SESSION_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionState {
    pub schema_version: u32,

    #[serde(default)]
    pub last_project_path: Option<PathBuf>,

    #[serde(default)]
    pub last_musicxml_path: Option<PathBuf>,

    #[serde(default)]
    pub last_script_path: Option<PathBuf>,

    #[serde(default)]
    pub last_selected_block_id: Option<String>,

    #[serde(default)]
    pub reader: ReaderPreferences,
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            schema_version: SESSION_SCHEMA_VERSION,
            last_project_path: None,
            last_musicxml_path: None,
            last_script_path: None,
            last_selected_block_id: None,
            reader: ReaderPreferences::default(),
        }
    }
}

pub fn import_file(path: impl AsRef<Path>) -> Result<SessionState> {
    let path = path.as_ref();

    if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
        bail!(
            "unsupported session-state extension for {}; expected .json",
            path.display()
        )
    }

    let source = fs::read_to_string(path)
        .with_context(|| format!("could not read session state {}", path.display()))?;

    let session: SessionState =
        serde_json::from_str(&source).context("session state is not valid JSON")?;

    validate(&session)?;

    Ok(session)
}

pub fn save_file(session: &SessionState, destination: impl AsRef<Path>) -> Result<()> {
    validate(session)?;

    let destination = destination.as_ref();
    let parent = destination.parent().unwrap_or_else(|| Path::new("."));

    fs::create_dir_all(parent)
        .with_context(|| format!("could not create session directory {}", parent.display()))?;

    let file_name = destination
        .file_name()
        .and_then(|file_name| file_name.to_str())
        .context("session destination has no usable file name")?;

    let temporary_path = parent.join(format!(".{file_name}.thespis-tmp"));

    let serialized =
        serde_json::to_string_pretty(session).context("could not serialize session state")?;

    fs::write(&temporary_path, format!("{serialized}\n")).with_context(|| {
        format!(
            "could not write temporary session {}",
            temporary_path.display()
        )
    })?;

    fs::rename(&temporary_path, destination).with_context(|| {
        format!(
            "could not replace session state {} with temporary output",
            destination.display()
        )
    })?;

    Ok(())
}

pub fn format_summary(session: &SessionState) -> String {
    format!(
        "Session schema: {}\nLast project: {}\nLast MusicXML: {}\nLast script: {}\nLast selected block: {}\nFollow Playback: {}\nSelected character: {}\nRehearsal mode: {}\nCue readout: {}",
        session.schema_version,
        display_optional_path(session.last_project_path.as_deref()),
        display_optional_path(session.last_musicxml_path.as_deref()),
        display_optional_path(session.last_script_path.as_deref()),
        session
            .last_selected_block_id
            .as_deref()
            .unwrap_or("none selected"),
        if session.reader.follow_playback { "ON" } else { "OFF" },
        session
            .reader
            .selected_character
            .as_deref()
            .unwrap_or("none selected"),
        session.reader.rehearsal_visibility.label(),
        session.reader.cue_readout_mode.label(),
    )
}

pub fn validate(session: &SessionState) -> Result<()> {
    if session.schema_version != SESSION_SCHEMA_VERSION {
        bail!(
            "unsupported session schema version {}; expected {}",
            session.schema_version,
            SESSION_SCHEMA_VERSION
        )
    }

    for (description, path) in [
        ("last_project_path", session.last_project_path.as_deref()),
        ("last_musicxml_path", session.last_musicxml_path.as_deref()),
        ("last_script_path", session.last_script_path.as_deref()),
    ] {
        if let Some(path) = path {
            validate_local_path(path, description)?;
        }
    }

    if let Some(block_id) = &session.last_selected_block_id {
        if block_id.trim().is_empty() {
            bail!("last_selected_block_id must not be empty when configured")
        }
    }

    if let Some(character) = &session.reader.selected_character {
        if character.trim().is_empty() {
            bail!("reader selected_character must not be empty when configured")
        }
    }

    Ok(())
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

fn display_optional_path(path: Option<&Path>) -> String {
    path.map(|path| path.display().to_string())
        .unwrap_or_else(|| "none configured".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_valid_local_session_state() {
        let session = import_file("fixtures/session-state.json")
            .expect("fixture session state should import");

        assert_eq!(session.schema_version, SESSION_SCHEMA_VERSION);
        assert_eq!(
            session.last_musicxml_path,
            Some(PathBuf::from("fixtures/timeline.musicxml"))
        );
        assert_eq!(
            session.last_selected_block_id.as_deref(),
            Some("line-elena-timeline")
        );
        assert!(!session.reader.follow_playback);
    }

    #[test]
    fn rejects_parent_directory_session_path() {
        let error = import_file("fixtures/invalid-session-state.json")
            .expect_err("unsafe session path should fail");

        assert!(error.to_string().contains("parent-directory traversal"));
    }

    #[test]
    fn saves_and_reloads_session_state() {
        let session = SessionState {
            last_script_path: Some(PathBuf::from("fixtures/timeline-rehearsal-script.json")),
            ..SessionState::default()
        };

        let destination = std::env::temp_dir().join(format!(
            "thespis-session-{}-{}.json",
            std::process::id(),
            std::thread::current().name().unwrap_or("test")
        ));

        save_file(&session, &destination).expect("session should save");

        let reloaded = import_file(&destination).expect("saved session should reload");

        assert_eq!(
            reloaded.last_script_path,
            Some(PathBuf::from("fixtures/timeline-rehearsal-script.json"))
        );

        let _ = fs::remove_file(destination);
    }
}
