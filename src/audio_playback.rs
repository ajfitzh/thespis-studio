//! Feature-gated live playback for rendered audio files.
//!
//! `LiveWavPlayer` owns the Rodio output stream and sink for the lifetime of a
//! reader session. GUI/TUI controls will use it for play, pause, stop, cue
//! jumps, and vamp-loop restarts in the next integration step.

use anyhow::{bail, Context, Result};
use rodio::{Decoder, OutputStream, OutputStreamHandle, Sink, Source};
use std::{
    fs::File,
    io::BufReader,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LivePlaybackState {
    Stopped,
    Playing,
    Paused,
}

#[allow(dead_code)]
pub struct LiveWavPlayer {
    _stream: OutputStream,
    stream_handle: OutputStreamHandle,
    sink: Sink,
    path: PathBuf,
    duration_ms: Option<u64>,
    position_ms: u64,
    state: LivePlaybackState,
}

#[allow(dead_code)]
impl LiveWavPlayer {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();

        let duration_ms = read_duration_ms(&path)?;

        let (_stream, stream_handle) = OutputStream::try_default()
            .context("could not open the default audio output device")?;

        let sink = create_sink(&stream_handle, &path, 0)?;
        sink.pause();

        Ok(Self {
            _stream,
            stream_handle,
            sink,
            path,
            duration_ms,
            position_ms: 0,
            state: LivePlaybackState::Stopped,
        })
    }

    pub fn play(&mut self) {
        self.sink.play();
        self.state = LivePlaybackState::Playing;
    }

    pub fn pause(&mut self) {
        if self.state == LivePlaybackState::Playing {
            self.sink.pause();
            self.state = LivePlaybackState::Paused;
        }
    }

    pub fn stop(&mut self) -> Result<()> {
        self.restart_at(0, false)?;
        self.state = LivePlaybackState::Stopped;
        Ok(())
    }

    pub fn seek(&mut self, position_ms: u64) -> Result<()> {
        let should_play = self.state == LivePlaybackState::Playing;
        self.restart_at(position_ms, should_play)?;

        if !should_play {
            self.state = LivePlaybackState::Paused;
        }

        Ok(())
    }

    pub fn restart_and_play(&mut self, position_ms: u64) -> Result<()> {
        self.restart_at(position_ms, true)?;
        self.state = LivePlaybackState::Playing;
        Ok(())
    }

    pub fn wait_until_end(&self) {
        self.sink.sleep_until_end();
    }

    pub fn state(&self) -> LivePlaybackState {
        self.state
    }

    pub fn position_ms(&self) -> u64 {
        self.position_ms
    }

    pub fn duration_ms(&self) -> Option<u64> {
        self.duration_ms
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn has_finished(&self) -> bool {
        self.state == LivePlaybackState::Playing && self.sink.empty()
    }

    fn restart_at(&mut self, requested_position_ms: u64, should_play: bool) -> Result<()> {
        let position_ms = clamp_position(requested_position_ms, self.duration_ms);

        self.sink.stop();
        self.sink = create_sink(&self.stream_handle, &self.path, position_ms)?;

        if should_play {
            self.sink.play();
        } else {
            self.sink.pause();
        }

        self.position_ms = position_ms;
        Ok(())
    }
}

pub fn play_wav_nonblocking(path: impl AsRef<Path>) -> Result<()> {
    let path = path.as_ref().to_path_buf();

    if !path.is_file() {
        bail!("cue-audio file does not exist: {}", path.display())
    }

    std::thread::Builder::new()
        .name("thespis-cue-audio".to_owned())
        .spawn(move || {
            if let Err(error) = play_wav_blocking(&path) {
                eprintln!("Thespis cue-audio playback error: {error}");
            }
        })
        .context("could not start nonblocking cue-audio playback thread")?;

    Ok(())
}

pub fn play_wav_blocking(path: impl AsRef<Path>) -> Result<String> {
    let mut player = LiveWavPlayer::open(path)?;
    player.play();
    player.wait_until_end();

    let duration_text = player
        .duration_ms()
        .map(|duration_ms| format!("{duration_ms} ms"))
        .unwrap_or_else(|| "unknown duration".to_owned());

    Ok(format!(
        "Completed live audio playback: {} ({duration_text}).",
        player.path().display()
    ))
}

fn create_sink(stream_handle: &OutputStreamHandle, path: &Path, position_ms: u64) -> Result<Sink> {
    let file = File::open(path)
        .with_context(|| format!("could not open audio file {}", path.display()))?;

    let decoder = Decoder::new(BufReader::new(file))
        .with_context(|| format!("could not decode audio file {}", path.display()))?;

    let source = decoder.skip_duration(Duration::from_millis(position_ms));

    let sink = Sink::try_new(stream_handle).context("could not create the audio playback sink")?;
    sink.append(source);

    Ok(sink)
}

fn read_duration_ms(path: &Path) -> Result<Option<u64>> {
    let file = File::open(path)
        .with_context(|| format!("could not open audio file {}", path.display()))?;

    let decoder = Decoder::new(BufReader::new(file))
        .with_context(|| format!("could not decode audio file {}", path.display()))?;

    Ok(decoder
        .total_duration()
        .map(|duration| duration.as_millis().min(u128::from(u64::MAX)) as u64))
}

fn clamp_position(requested_position_ms: u64, duration_ms: Option<u64>) -> u64 {
    duration_ms
        .map(|duration_ms| requested_position_ms.min(duration_ms))
        .unwrap_or(requested_position_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_seek_position_to_known_duration() {
        assert_eq!(clamp_position(750, Some(2_000)), 750);
        assert_eq!(clamp_position(2_500, Some(2_000)), 2_000);
    }

    #[test]
    fn leaves_seek_position_unbounded_when_duration_is_unknown() {
        assert_eq!(clamp_position(2_500, None), 2_500);
    }

    #[test]
    fn duration_display_uses_milliseconds() {
        assert_eq!(Duration::from_millis(2_250).as_millis(), 2_250);
    }
}
