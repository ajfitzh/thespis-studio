//! Offline MusicXML timeline renderer.
//!
//! This module synthesizes the normalized score timeline into a WAV file.
//! It does not open a live audio device. Live playback will be added later.

use crate::timeline::{NoteEvent, ScoreTimeline};
use anyhow::{bail, Context, Result};
use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{BufWriter, Write},
    path::Path,
    sync::Arc,
};

const SAMPLE_RATE: u32 = 44_100;
const RENDER_CHUNK_FRAMES: usize = 1_024;

#[derive(Debug, Clone)]
enum RenderEvent {
    NoteOn { channel: i32, key: i32 },
    NoteOff { channel: i32, key: i32 },
}

pub fn render_musicxml_to_wav(
    timeline: &ScoreTimeline,
    soundfont_path: impl AsRef<Path>,
    output_path: impl AsRef<Path>,
) -> Result<String> {
    if timeline.total_ticks == 0 {
        bail!("cannot render a score timeline with zero total ticks")
    }

    let soundfont_path = soundfont_path.as_ref();
    let output_path = output_path.as_ref();

    let mut soundfont_file = File::open(soundfont_path)
        .with_context(|| format!("could not open SoundFont {}", soundfont_path.display()))?;

    let sound_font = Arc::new(
        SoundFont::new(&mut soundfont_file)
            .with_context(|| format!("could not parse SoundFont {}", soundfont_path.display()))?,
    );

    let settings = SynthesizerSettings::new(SAMPLE_RATE as i32);
    let mut synthesizer = Synthesizer::new(&sound_font, &settings)
        .context("could not initialize SoundFont synthesizer")?;

    let events = build_render_events(timeline);
    let tempo_points = conductor_tempo_points(timeline);
    let breakpoints = collect_breakpoints(timeline, &events, &tempo_points);
    let total_frames = calculate_total_frames(timeline, &breakpoints, &tempo_points)?;

    let parent = output_path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)
        .with_context(|| format!("could not create output directory {}", parent.display()))?;

    let output_file = File::create(output_path)
        .with_context(|| format!("could not create WAV output {}", output_path.display()))?;

    let mut writer = WavWriter::new(output_file, SAMPLE_RATE, total_frames)?;

    for window in breakpoints.windows(2) {
        let start_tick = window[0];
        let end_tick = window[1];

        if let Some(commands) = events.get(&start_tick) {
            for command in commands {
                apply_render_event(&mut synthesizer, command);
            }
        }

        if end_tick <= start_tick {
            continue;
        }

        let bpm = tempo_at_tick(&tempo_points, start_tick);
        let frame_count = frames_for_ticks(end_tick - start_tick, bpm, timeline.ticks_per_quarter)?;

        render_frames(&mut synthesizer, &mut writer, frame_count)?;
    }

    if let Some(commands) = events.get(&timeline.total_ticks) {
        for command in commands {
            apply_render_event(&mut synthesizer, command);
        }
    }

    writer.finish()?;

    let event_count = timeline
        .parts
        .iter()
        .flat_map(|part| &part.events)
        .filter(|event| !event.is_rest && event.midi_pitch.is_some())
        .count();

    Ok(format!(
        "Rendered {event_count} pitched MusicXML event(s) to {} at {SAMPLE_RATE} Hz ({} frames).",
        output_path.display(),
        total_frames
    ))
}

fn build_render_events(timeline: &ScoreTimeline) -> BTreeMap<u64, Vec<RenderEvent>> {
    let mut events = BTreeMap::<u64, Vec<RenderEvent>>::new();

    for (part_index, part) in timeline.parts.iter().enumerate() {
        let channel = midi_channel_for_part(part_index);

        for note in &part.events {
            add_note_events(&mut events, note, channel);
        }
    }

    events
}

fn add_note_events(events: &mut BTreeMap<u64, Vec<RenderEvent>>, note: &NoteEvent, channel: i32) {
    let Some(midi_pitch) = note.midi_pitch else {
        return;
    };

    if note.is_rest || note.duration_ticks == 0 {
        return;
    }

    let key = i32::from(midi_pitch);

    events
        .entry(note.onset_tick)
        .or_default()
        .push(RenderEvent::NoteOn { channel, key });

    events
        .entry(note.onset_tick + note.duration_ticks)
        .or_default()
        .push(RenderEvent::NoteOff { channel, key });
}

fn midi_channel_for_part(part_index: usize) -> i32 {
    let channel = (part_index % 15) as i32;

    if channel >= 9 {
        channel + 1
    } else {
        channel
    }
}

fn conductor_tempo_points(timeline: &ScoreTimeline) -> Vec<(u64, f64)> {
    let Some(conductor_part) = timeline.parts.first() else {
        return vec![(0, 120.0)];
    };

    let mut points = timeline
        .tempo_changes
        .iter()
        .filter(|tempo| tempo.part_id == conductor_part.id)
        .map(|tempo| (tempo.onset_tick, tempo.bpm))
        .collect::<Vec<_>>();

    points.sort_by_key(|(tick, _)| *tick);
    points.dedup_by_key(|(tick, _)| *tick);

    if points.first().is_none_or(|(tick, _)| *tick != 0) {
        points.insert(0, (0, 120.0));
    }

    points
}

fn collect_breakpoints(
    timeline: &ScoreTimeline,
    events: &BTreeMap<u64, Vec<RenderEvent>>,
    tempo_points: &[(u64, f64)],
) -> Vec<u64> {
    let mut breakpoints = BTreeSet::new();

    breakpoints.insert(0);
    breakpoints.insert(timeline.total_ticks);

    for tick in events
        .keys()
        .copied()
        .filter(|tick| *tick <= timeline.total_ticks)
    {
        breakpoints.insert(tick);
    }

    for (tick, _) in tempo_points
        .iter()
        .copied()
        .filter(|(tick, _)| *tick <= timeline.total_ticks)
    {
        breakpoints.insert(tick);
    }

    breakpoints.into_iter().collect()
}

fn calculate_total_frames(
    timeline: &ScoreTimeline,
    breakpoints: &[u64],
    tempo_points: &[(u64, f64)],
) -> Result<u64> {
    let mut total = 0_u64;

    for window in breakpoints.windows(2) {
        let start_tick = window[0];
        let end_tick = window[1];

        let bpm = tempo_at_tick(tempo_points, start_tick);

        total = total
            .checked_add(frames_for_ticks(
                end_tick - start_tick,
                bpm,
                timeline.ticks_per_quarter,
            )?)
            .context("rendered WAV would exceed supported frame count")?;
    }

    let data_bytes = total
        .checked_mul(4)
        .context("rendered WAV byte count overflow")?;

    if data_bytes > u64::from(u32::MAX) {
        bail!("rendered WAV exceeds the 4 GiB RIFF/WAV size limit")
    }

    Ok(total)
}

fn frames_for_ticks(ticks: u64, bpm: f64, ticks_per_quarter: u32) -> Result<u64> {
    if !bpm.is_finite() || bpm <= 0.0 {
        bail!("tempo must be a positive finite number")
    }

    if ticks_per_quarter == 0 {
        bail!("timeline ticks-per-quarter must be greater than zero")
    }

    let frames = (ticks as f64 * 60.0 * f64::from(SAMPLE_RATE)
        / (bpm * f64::from(ticks_per_quarter)))
    .round();

    if !frames.is_finite() || frames < 0.0 || frames > u64::MAX as f64 {
        bail!("could not represent rendered frame count")
    }

    Ok(frames as u64)
}

fn tempo_at_tick(tempo_points: &[(u64, f64)], tick: u64) -> f64 {
    tempo_points
        .iter()
        .take_while(|(tempo_tick, _)| *tempo_tick <= tick)
        .last()
        .map(|(_, bpm)| *bpm)
        .unwrap_or(120.0)
}

fn apply_render_event(synthesizer: &mut Synthesizer, event: &RenderEvent) {
    match event {
        RenderEvent::NoteOn { channel, key } => synthesizer.note_on(*channel, *key, 100),
        RenderEvent::NoteOff { channel, key } => synthesizer.note_off(*channel, *key),
    }
}

fn render_frames(
    synthesizer: &mut Synthesizer,
    writer: &mut WavWriter,
    mut remaining_frames: u64,
) -> Result<()> {
    while remaining_frames > 0 {
        let frame_count = remaining_frames.min(RENDER_CHUNK_FRAMES as u64) as usize;

        let mut left = vec![0.0_f32; frame_count];
        let mut right = vec![0.0_f32; frame_count];

        synthesizer.render(&mut left, &mut right);

        writer.write_stereo_frames(&left, &right)?;
        remaining_frames -= frame_count as u64;
    }

    Ok(())
}

struct WavWriter {
    writer: BufWriter<File>,
    expected_frames: u64,
    written_frames: u64,
}

impl WavWriter {
    fn new(file: File, sample_rate: u32, expected_frames: u64) -> Result<Self> {
        let data_bytes = expected_frames
            .checked_mul(4)
            .context("WAV data size overflow")?;

        let data_bytes_u32 =
            u32::try_from(data_bytes).context("WAV data exceeds 32-bit RIFF size limit")?;

        let riff_size = 36_u32
            .checked_add(data_bytes_u32)
            .context("WAV RIFF size overflow")?;

        let mut writer = BufWriter::new(file);

        writer.write_all(b"RIFF")?;
        writer.write_all(&riff_size.to_le_bytes())?;
        writer.write_all(b"WAVE")?;
        writer.write_all(b"fmt ")?;
        writer.write_all(&16_u32.to_le_bytes())?;
        writer.write_all(&1_u16.to_le_bytes())?;
        writer.write_all(&2_u16.to_le_bytes())?;
        writer.write_all(&sample_rate.to_le_bytes())?;

        let byte_rate = sample_rate
            .checked_mul(4)
            .context("WAV byte-rate overflow")?;

        writer.write_all(&byte_rate.to_le_bytes())?;
        writer.write_all(&4_u16.to_le_bytes())?;
        writer.write_all(&16_u16.to_le_bytes())?;
        writer.write_all(b"data")?;
        writer.write_all(&data_bytes_u32.to_le_bytes())?;

        Ok(Self {
            writer,
            expected_frames,
            written_frames: 0,
        })
    }

    fn write_stereo_frames(&mut self, left: &[f32], right: &[f32]) -> Result<()> {
        if left.len() != right.len() {
            bail!("left and right render buffers have different lengths")
        }

        for (left_sample, right_sample) in left.iter().zip(right) {
            self.writer
                .write_all(&float_to_pcm16(*left_sample).to_le_bytes())?;
            self.writer
                .write_all(&float_to_pcm16(*right_sample).to_le_bytes())?;
        }

        self.written_frames += left.len() as u64;
        Ok(())
    }

    fn finish(mut self) -> Result<()> {
        if self.written_frames != self.expected_frames {
            bail!(
                "WAV frame count mismatch: wrote {}, expected {}",
                self.written_frames,
                self.expected_frames
            )
        }

        self.writer.flush().context("could not flush WAV output")
    }
}

fn float_to_pcm16(sample: f32) -> i16 {
    let clamped = sample.clamp(-1.0, 1.0);
    (clamped * i16::MAX as f32) as i16
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline;

    fn timeline_fixture() -> ScoreTimeline {
        timeline::extract_timeline_from_text(include_str!("../fixtures/timeline.musicxml"))
            .expect("timeline fixture should parse")
            .expect("partwise timeline should be available")
    }

    #[test]
    fn converts_ticks_to_expected_frame_counts() {
        assert_eq!(frames_for_ticks(4, 120.0, 4).expect("frame count"), 22_050);
        assert_eq!(frames_for_ticks(8, 120.0, 4).expect("frame count"), 44_100);
        assert_eq!(frames_for_ticks(8, 96.0, 4).expect("frame count"), 55_125);
    }

    #[test]
    fn schedules_note_on_and_note_off_events() {
        let timeline = timeline_fixture();
        let events = build_render_events(&timeline);

        assert!(events.contains_key(&0));
        assert!(events.contains_key(&4));
        assert!(events.contains_key(&8));
        assert!(events.contains_key(&16));
    }

    #[test]
    fn skips_rests_when_building_synth_events() {
        let timeline = timeline_fixture();
        let events = build_render_events(&timeline);

        let events_at_zero = events.get(&0).expect("tick zero events should exist");

        assert!(events_at_zero.iter().any(|event| {
            matches!(
                event,
                RenderEvent::NoteOn {
                    channel: 0,
                    key: 60
                }
            )
        }));

        assert!(!events_at_zero
            .iter()
            .any(|event| { matches!(event, RenderEvent::NoteOn { channel: _, key: 0 }) }));
    }
}
