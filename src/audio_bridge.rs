//! Synchronizes the deterministic reader transport with rendered-WAV playback.
//!
//! The transport remains the timing authority for active-line highlighting and
//! Follow Playback. This bridge mirrors transport state into Rodio playback,
//! prefers an optional configured backing track, and supports cue-audio overlays.

use crate::{
    audio_playback::{self, LivePlaybackState, LiveWavPlayer},
    audio_render,
    timeline::ScoreTimeline,
    transport::{PlaybackState, TransportSnapshot},
};
use std::path::{Path, PathBuf};

const DEFAULT_SOUNDFONT_PATH: &str = "assets/soundfonts/GeneralUser-GS.sf2";
const DEFAULT_RENDERED_WAV_PATH: &str = ".validation/thespis-live-score.wav";
const DISCONTINUITY_THRESHOLD_MS: u64 = 250;

pub struct AudioBridge {
    player: Option<LiveWavPlayer>,
    last_snapshot: TransportSnapshot,
    playback_path: PathBuf,
    status: String,
}

impl AudioBridge {
    pub fn prepare_with_backing(
        timeline: &ScoreTimeline,
        backing_audio_path: Option<&Path>,
        soundfont_path: Option<&Path>,
    ) -> Self {
        if let Some(backing_audio_path) = backing_audio_path {
            if backing_audio_path.is_file() {
                match LiveWavPlayer::open(backing_audio_path) {
                    Ok(player) => {
                        return Self {
                            player: Some(player),
                            last_snapshot: stopped_snapshot(),
                            playback_path: backing_audio_path.to_path_buf(),
                            status: format!(
                                "Audio ready using configured backing track: {}.",
                                backing_audio_path.display()
                            ),
                        };
                    }
                    Err(error) => {
                        return Self::render_musicxml_fallback(
                            timeline,
                            soundfont_path,
                            format!(
                                "Configured backing track could not initialize ({error}); using MusicXML render fallback."
                            ),
                        );
                    }
                }
            }

            return Self::render_musicxml_fallback(
                timeline,
                soundfont_path,
                format!(
                    "Configured backing track is unavailable ({}); using MusicXML render fallback.",
                    backing_audio_path.display()
                ),
            );
        }

        Self::render_musicxml_fallback(
            timeline,
            soundfont_path,
            "No backing track configured; using MusicXML render fallback.".to_owned(),
        )
    }

    pub fn synchronize(&mut self, snapshot: TransportSnapshot) {
        let Some(player) = self.player.as_mut() else {
            self.last_snapshot = snapshot;
            return;
        };

        let discontinuity = has_discontinuity(
            self.last_snapshot.audio_timestamp_ms,
            snapshot.audio_timestamp_ms,
        );

        let result = (|| -> anyhow::Result<()> {
            match snapshot.state {
                PlaybackState::Playing => {
                    if discontinuity {
                        player.restart_and_play(snapshot.audio_timestamp_ms)
                    } else {
                        if player.state() != LivePlaybackState::Playing {
                            player.play();
                        }
                        Ok(())
                    }
                }
                PlaybackState::Paused => {
                    if discontinuity {
                        player.seek(snapshot.audio_timestamp_ms)?;
                    }
                    player.pause();
                    Ok(())
                }
                PlaybackState::Stopped => {
                    if snapshot.audio_timestamp_ms == 0 {
                        player.stop()
                    } else {
                        player.seek(snapshot.audio_timestamp_ms)?;
                        player.pause();
                        Ok(())
                    }
                }
            }
        })();

        match result {
            Ok(()) => {
                self.status = format!(
                    "Live audio {:?} at {} ms via {}.",
                    snapshot.state,
                    snapshot.audio_timestamp_ms,
                    self.playback_path.display()
                );
            }
            Err(error) => {
                self.status = format!("Silent fallback after audio error: {error}");
                self.player = None;
            }
        }

        self.last_snapshot = snapshot;
    }

    pub fn trigger_cue_asset(&mut self, cue_audio_path: &Path) {
        match audio_playback::play_wav_nonblocking(cue_audio_path) {
            Ok(()) => {
                self.status = format!("Cue-audio overlay started: {}.", cue_audio_path.display());
            }
            Err(error) => {
                self.status =
                    format!("Cue-audio overlay unavailable (backing transport continues): {error}");
            }
        }
    }

    pub fn status(&self) -> &str {
        &self.status
    }

    fn render_musicxml_fallback(
        timeline: &ScoreTimeline,
        soundfont_path: Option<&Path>,
        prefix: String,
    ) -> Self {
        let playback_path = PathBuf::from(DEFAULT_RENDERED_WAV_PATH);
        let selected_soundfont =
            soundfont_path.unwrap_or_else(|| Path::new(DEFAULT_SOUNDFONT_PATH));

        let render_result =
            audio_render::render_musicxml_to_wav(timeline, selected_soundfont, &playback_path);

        match render_result {
            Ok(render_report) => match LiveWavPlayer::open(&playback_path) {
                Ok(player) => Self {
                    player: Some(player),
                    last_snapshot: stopped_snapshot(),
                    playback_path,
                    status: format!(
                        "{prefix} SoundFont: {}. {render_report}",
                        selected_soundfont.display()
                    ),
                },
                Err(error) => Self {
                    player: None,
                    last_snapshot: stopped_snapshot(),
                    playback_path,
                    status: format!(
                        "Silent fallback: WAV rendered, but live audio output is unavailable: {error}"
                    ),
                },
            },
            Err(error) => Self {
                player: None,
                last_snapshot: stopped_snapshot(),
                playback_path,
                status: format!("Silent fallback: could not render MusicXML audio: {error}"),
            },
        }
    }
}

fn has_discontinuity(previous_ms: u64, current_ms: u64) -> bool {
    current_ms < previous_ms || current_ms.abs_diff(previous_ms) > DISCONTINUITY_THRESHOLD_MS
}

fn stopped_snapshot() -> TransportSnapshot {
    TransportSnapshot {
        state: PlaybackState::Stopped,
        audio_timestamp_ms: 0,
        current_tick: 0,
        current_measure: Some(1),
        loop_range: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_backward_loop_wraps_and_large_forward_cue_jumps() {
        assert!(!has_discontinuity(1_000, 1_100));
        assert!(has_discontinuity(1_000, 1_500));
        assert!(has_discontinuity(1_000, 500));
    }
}
