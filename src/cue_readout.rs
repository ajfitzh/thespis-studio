//! Cue-readout mode, local system-TTS detection, and explicit asynchronous TTS.
//!
//! No TTS package is installed or configured. The application only invokes a
//! supported command when a user selects System TTS Hook and explicitly cues a
//! block that has no pre-recorded cue-audio asset.

use anyhow::{bail, Context, Result};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const MAX_SPOKEN_CHARACTERS: usize = 1_500;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CueReadoutMode {
    #[default]
    Disabled,
    PreRecordedCueAudio,
    SystemTtsHook,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemTtsBackend {
    Unavailable,
    MacSay,
    SpdSay,
    EspeakNg,
}

impl CueReadoutMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Disabled => "Disabled",
            Self::PreRecordedCueAudio => "Pre-recorded Cue Audio",
            Self::SystemTtsHook => "System TTS Hook",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Disabled => Self::PreRecordedCueAudio,
            Self::PreRecordedCueAudio => Self::SystemTtsHook,
            Self::SystemTtsHook => Self::Disabled,
        }
    }

    pub fn status_text(self) -> String {
        match self {
            Self::Disabled => "Cue readout disabled.".to_owned(),
            Self::PreRecordedCueAudio => {
                "Pre-recorded cue-audio mode selected; cue assets play when configured.".to_owned()
            }
            Self::SystemTtsHook => match detect_system_tts_backend() {
                SystemTtsBackend::Unavailable => {
                    "System TTS Hook selected; no supported local TTS command is available."
                        .to_owned()
                }
                backend => format!(
                    "System TTS Hook selected; detected local backend: {}.",
                    backend.label()
                ),
            },
        }
    }
}

impl SystemTtsBackend {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unavailable => "Unavailable",
            Self::MacSay => "macOS say",
            Self::SpdSay => "spd-say",
            Self::EspeakNg => "espeak-ng",
        }
    }

    pub fn command_name(self) -> Option<&'static str> {
        match self {
            Self::Unavailable => None,
            Self::MacSay => Some("say"),
            Self::SpdSay => Some("spd-say"),
            Self::EspeakNg => Some("espeak-ng"),
        }
    }
}

pub fn detect_system_tts_backend() -> SystemTtsBackend {
    if cfg!(target_os = "macos") && executable_on_path("say") {
        return SystemTtsBackend::MacSay;
    }

    if executable_on_path("spd-say") {
        return SystemTtsBackend::SpdSay;
    }

    if executable_on_path("espeak-ng") {
        return SystemTtsBackend::EspeakNg;
    }

    SystemTtsBackend::Unavailable
}

pub fn speak_nonblocking(text: &str) -> Result<String> {
    let backend = detect_system_tts_backend();
    let command_name = backend
        .command_name()
        .context("no supported local system-TTS backend is available")?;

    let speech_text = prepare_speech_text(text)?;
    let executable = PathBuf::from(command_name);
    let backend_label = backend.label();

    std::thread::Builder::new()
        .name("thespis-system-tts".to_owned())
        .spawn(move || {
            let result = Command::new(executable)
                .arg(speech_text)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();

            if let Err(error) = result {
                eprintln!("Thespis system-TTS backend failed: {error}");
            }
        })
        .context("could not start system-TTS worker thread")?;

    Ok(format!("System TTS started through {backend_label}."))
}

fn prepare_speech_text(text: &str) -> Result<String> {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");

    if normalized.is_empty() {
        bail!("cannot speak an empty cue")
    }

    let shortened = normalized
        .chars()
        .take(MAX_SPOKEN_CHARACTERS)
        .collect::<String>();

    Ok(shortened)
}

fn executable_on_path(command: &str) -> bool {
    let Some(path_value) = env::var_os("PATH") else {
        return false;
    };

    env::split_paths(&path_value)
        .map(|directory| directory.join(command))
        .any(|candidate| is_regular_file(&candidate))
}

fn is_regular_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|metadata| metadata.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cue_readout_modes_cycle_in_order() {
        assert_eq!(
            CueReadoutMode::Disabled.next(),
            CueReadoutMode::PreRecordedCueAudio
        );
        assert_eq!(
            CueReadoutMode::PreRecordedCueAudio.next(),
            CueReadoutMode::SystemTtsHook
        );
        assert_eq!(
            CueReadoutMode::SystemTtsHook.next(),
            CueReadoutMode::Disabled
        );
    }

    #[test]
    fn backends_expose_human_and_command_labels() {
        assert_eq!(SystemTtsBackend::MacSay.label(), "macOS say");
        assert_eq!(SystemTtsBackend::SpdSay.command_name(), Some("spd-say"));
        assert_eq!(SystemTtsBackend::Unavailable.command_name(), None);
    }

    #[test]
    fn speech_text_is_trimmed_collapsed_and_bounded() {
        let prepared =
            prepare_speech_text("  Hello\n\n  rehearsal   cue  ").expect("text should prepare");

        assert_eq!(prepared, "Hello rehearsal cue");

        let oversized = "a".repeat(MAX_SPOKEN_CHARACTERS + 20);
        let prepared = prepare_speech_text(&oversized).expect("text should truncate");

        assert_eq!(prepared.chars().count(), MAX_SPOKEN_CHARACTERS);
    }

    #[test]
    fn empty_speech_text_is_rejected() {
        assert!(prepare_speech_text("   \n\t ").is_err());
    }

    #[test]
    fn regular_file_check_rejects_missing_path() {
        assert!(!is_regular_file(Path::new("fixtures/no-such-tts-command")));
    }
}
