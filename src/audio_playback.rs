//! Feature-gated live playback for rendered audio files.
//!
//! This module is intentionally small: it proves Rodio can use the host audio
//! device with the rendered MusicXML WAV. GUI/TUI transport synchronization and
//! seekable playback are the next implementation step.

use anyhow::{Context, Result};
use rodio::{Decoder, OutputStream, Sink, Source};
use std::{fs::File, io::BufReader, path::Path};

pub fn play_wav_blocking(path: impl AsRef<Path>) -> Result<String> {
    let path = path.as_ref();

    let file = File::open(path)
        .with_context(|| format!("could not open audio file {}", path.display()))?;

    let decoder = Decoder::new(BufReader::new(file))
        .with_context(|| format!("could not decode audio file {}", path.display()))?;

    let duration = decoder.total_duration();

    let (_stream, stream_handle) =
        OutputStream::try_default().context("could not open the default audio output device")?;

    let sink = Sink::try_new(&stream_handle).context("could not create the audio playback sink")?;

    sink.append(decoder);
    sink.play();
    sink.sleep_until_end();

    let duration_text = duration
        .map(|duration| format!("{} ms", duration.as_millis()))
        .unwrap_or_else(|| "unknown duration".to_owned());

    Ok(format!(
        "Completed live audio playback: {} ({duration_text}).",
        path.display()
    ))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    #[test]
    fn duration_display_is_measured_in_milliseconds() {
        assert_eq!(Duration::from_millis(2_250).as_millis(), 2_250);
    }
}
