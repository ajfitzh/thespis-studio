//! Cue-readout configuration boundary.
//!
//! This module intentionally does not invoke an operating-system TTS command
//! or play pre-recorded cue audio. It provides the UI state and capability
//! boundary that later audio/readout work will implement.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CueReadoutMode {
    Disabled,
    PreRecordedCueAudio,
    SystemTtsHook,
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

    pub fn status_text(self) -> &'static str {
        match self {
            Self::Disabled => "Cue readout disabled.",
            Self::PreRecordedCueAudio => {
                "Pre-recorded cue-audio mode selected; asset playback is not implemented yet."
            }
            Self::SystemTtsHook => {
                "System-TTS hook selected; no operating-system speech command is invoked yet."
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycles_through_readout_modes() {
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
}
