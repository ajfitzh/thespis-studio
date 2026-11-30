//! Deterministic transport core for later GUI/TUI transport controls.
//!
//! This module deliberately has no audio device, thread, or UI dependency.
//! Milestone 4D will connect these commands and snapshots to the readers.

use crate::{
    script::{ScriptBlock, ScriptDocument},
    timeline::{self, ScoreTimeline},
};
use anyhow::{bail, Context, Result};
use std::cmp::Reverse;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackState {
    Stopped,
    Playing,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportCommand {
    Play,
    Pause,
    Stop,
    SeekAudioMs(u64),
    SeekMeasure(u32),
    SetLoopMeasureRange {
        start_measure: u32,
        end_measure: u32,
    },
    ClearLoop,
    AdvanceByMs(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoopRange {
    pub start_measure: u32,
    pub end_measure: u32,
    pub start_tick: u64,
    pub end_tick: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransportSnapshot {
    pub state: PlaybackState,
    pub audio_timestamp_ms: u64,
    pub current_tick: u64,
    pub current_measure: Option<u32>,
    pub loop_range: Option<LoopRange>,
}

#[derive(Debug, Clone)]
struct TempoPoint {
    onset_tick: u64,
    bpm: f64,
}

#[derive(Debug, Clone)]
pub struct Transport {
    timeline: ScoreTimeline,
    tempo_points: Vec<TempoPoint>,
    state: PlaybackState,
    audio_timestamp_ms: u64,
    current_tick: u64,
    loop_range: Option<LoopRange>,
}

impl Transport {
    pub fn new(timeline: &ScoreTimeline) -> Result<Self> {
        let conductor_part = timeline
            .parts
            .first()
            .context("cannot create transport without a conductor part")?;

        let mut tempo_points = timeline
            .tempo_changes
            .iter()
            .filter(|tempo| tempo.part_id == conductor_part.id)
            .map(|tempo| TempoPoint {
                onset_tick: tempo.onset_tick,
                bpm: tempo.bpm,
            })
            .collect::<Vec<_>>();

        tempo_points.sort_by_key(|tempo| tempo.onset_tick);
        tempo_points.dedup_by_key(|tempo| tempo.onset_tick);

        if tempo_points
            .first()
            .is_none_or(|tempo| tempo.onset_tick != 0)
        {
            tempo_points.insert(
                0,
                TempoPoint {
                    onset_tick: 0,
                    bpm: 120.0,
                },
            );
        }

        Ok(Self {
            timeline: timeline.clone(),
            tempo_points,
            state: PlaybackState::Stopped,
            audio_timestamp_ms: 0,
            current_tick: 0,
            loop_range: None,
        })
    }

    pub fn apply(&mut self, command: TransportCommand) -> Result<TransportSnapshot> {
        match command {
            TransportCommand::Play => {
                self.state = PlaybackState::Playing;
            }
            TransportCommand::Pause => {
                if self.state == PlaybackState::Playing {
                    self.state = PlaybackState::Paused;
                }
            }
            TransportCommand::Stop => {
                self.state = PlaybackState::Stopped;
                self.audio_timestamp_ms = 0;
                self.current_tick = 0;
            }
            TransportCommand::SeekAudioMs(timestamp_ms) => {
                self.seek_audio_ms(timestamp_ms);
            }
            TransportCommand::SeekMeasure(measure) => {
                self.seek_measure(measure)?;
            }
            TransportCommand::SetLoopMeasureRange {
                start_measure,
                end_measure,
            } => {
                self.set_loop_measure_range(start_measure, end_measure)?;
            }
            TransportCommand::ClearLoop => {
                self.loop_range = None;
            }
            TransportCommand::AdvanceByMs(delta_ms) => {
                self.advance_by_ms(delta_ms);
            }
        }

        Ok(self.snapshot())
    }

    pub fn snapshot(&self) -> TransportSnapshot {
        TransportSnapshot {
            state: self.state,
            audio_timestamp_ms: self.audio_timestamp_ms,
            current_tick: self.current_tick,
            current_measure: timeline::measure_at_tick(&self.timeline, self.current_tick),
            loop_range: self.loop_range,
        }
    }

    // Phase 1 runtime continuity will consume this deterministic cue-start lookup.
    #[allow(dead_code)]
    pub fn script_block_start_ms(&self, block: &ScriptBlock) -> Option<u64> {
        block.playback_link.audio_timestamp_ms.or_else(|| {
            block
                .playback_link
                .music_ref
                .as_ref()
                .and_then(|music_ref| {
                    self.timeline
                        .measure_range_ticks(music_ref.measure_start, music_ref.measure_start)
                        .map(|(start_tick, _)| self.tick_to_ms(start_tick))
                })
        })
    }

    pub fn active_script_block<'a>(
        &self,
        script_document: &'a ScriptDocument,
    ) -> Option<&'a ScriptBlock> {
        let snapshot = self.snapshot();

        let measure_match = snapshot.current_measure.and_then(|current_measure| {
            script_document
                .blocks
                .iter()
                .enumerate()
                .filter_map(|(index, block)| {
                    let music_ref = block.playback_link.music_ref.as_ref()?;

                    (current_measure >= music_ref.measure_start
                        && current_measure <= music_ref.measure_end)
                        .then_some((index, block, music_ref))
                })
                .min_by_key(|(index, _, music_ref)| {
                    (
                        music_ref.measure_end - music_ref.measure_start,
                        Reverse(*index),
                    )
                })
                .map(|(_, block, _)| block)
        });

        let timestamp_match = script_document
            .blocks
            .iter()
            .filter(|block| {
                block
                    .playback_link
                    .audio_timestamp_ms
                    .is_some_and(|timestamp| timestamp <= snapshot.audio_timestamp_ms)
            })
            .max_by_key(|block| block.playback_link.audio_timestamp_ms);

        timestamp_match.or(measure_match)
    }

    fn seek_measure(&mut self, measure: u32) -> Result<()> {
        let (start_tick, _) = self
            .timeline
            .measure_range_ticks(measure, measure)
            .with_context(|| format!("cannot seek to unavailable measure {measure}"))?;

        self.current_tick = start_tick;
        self.audio_timestamp_ms = self.tick_to_ms(start_tick);
        Ok(())
    }

    fn set_loop_measure_range(&mut self, start_measure: u32, end_measure: u32) -> Result<()> {
        if end_measure < start_measure {
            bail!("loop end measure {end_measure} occurs before loop start measure {start_measure}")
        }

        let (start_tick, end_tick) = self
            .timeline
            .measure_range_ticks(start_measure, end_measure)
            .with_context(|| {
                format!(
                    "cannot create loop range for unavailable measures {start_measure}–{end_measure}"
                )
            })?;

        if end_tick <= start_tick {
            bail!("loop range {start_measure}–{end_measure} has no positive duration")
        }

        self.loop_range = Some(LoopRange {
            start_measure,
            end_measure,
            start_tick,
            end_tick,
        });

        Ok(())
    }

    fn seek_audio_ms(&mut self, timestamp_ms: u64) {
        let unclamped_tick = self.tick_at_ms(timestamp_ms);
        self.current_tick = unclamped_tick.min(self.timeline.total_ticks);
        self.audio_timestamp_ms = timestamp_ms.min(self.tick_to_ms(self.timeline.total_ticks));
    }

    fn advance_by_ms(&mut self, delta_ms: u64) {
        if self.state != PlaybackState::Playing {
            return;
        }

        let target_ms = self.audio_timestamp_ms.saturating_add(delta_ms);
        let mut target_tick = self.tick_at_ms(target_ms);

        if let Some(loop_range) = self.loop_range {
            if target_tick >= loop_range.end_tick {
                let loop_span = loop_range.end_tick - loop_range.start_tick;
                target_tick =
                    loop_range.start_tick + (target_tick - loop_range.start_tick) % loop_span;
            }

            self.audio_timestamp_ms = self.tick_to_ms(target_tick);
        } else {
            target_tick = target_tick.min(self.timeline.total_ticks);
            self.audio_timestamp_ms = target_ms.min(self.tick_to_ms(self.timeline.total_ticks));
        }

        self.current_tick = target_tick;
    }

    fn tick_at_ms(&self, timestamp_ms: u64) -> u64 {
        let ticks_per_quarter = f64::from(self.timeline.ticks_per_quarter);
        let mut remaining_ms = timestamp_ms as f64;

        for (index, tempo) in self.tempo_points.iter().enumerate() {
            let next_tick = self.tempo_points.get(index + 1).map(|next| next.onset_tick);

            let ms_per_tick = 60_000.0 / (tempo.bpm * ticks_per_quarter);

            match next_tick {
                Some(next_tick) => {
                    let segment_ticks = next_tick - tempo.onset_tick;
                    let segment_ms = segment_ticks as f64 * ms_per_tick;

                    if remaining_ms < segment_ms {
                        return tempo.onset_tick + (remaining_ms / ms_per_tick).floor() as u64;
                    }

                    remaining_ms -= segment_ms;
                }
                None => {
                    return tempo.onset_tick + (remaining_ms / ms_per_tick).floor() as u64;
                }
            }
        }

        0
    }

    fn tick_to_ms(&self, target_tick: u64) -> u64 {
        let ticks_per_quarter = f64::from(self.timeline.ticks_per_quarter);
        let mut elapsed_ms = 0.0;

        for (index, tempo) in self.tempo_points.iter().enumerate() {
            let next_tick = self
                .tempo_points
                .get(index + 1)
                .map(|next| next.onset_tick)
                .unwrap_or(target_tick);

            if target_tick <= tempo.onset_tick {
                break;
            }

            let segment_end = target_tick.min(next_tick);
            let segment_ticks = segment_end - tempo.onset_tick;
            let ms_per_tick = 60_000.0 / (tempo.bpm * ticks_per_quarter);
            elapsed_ms += segment_ticks as f64 * ms_per_tick;

            if target_tick <= next_tick {
                break;
            }
        }

        elapsed_ms.round() as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{script, timeline};

    fn timeline_fixture() -> ScoreTimeline {
        timeline::extract_timeline_from_text(include_str!("../fixtures/timeline.musicxml"))
            .expect("timeline fixture should parse")
            .expect("partwise timeline should be available")
    }

    #[test]
    fn starts_stopped_at_zero() {
        let transport = Transport::new(&timeline_fixture()).expect("transport should initialize");
        let snapshot = transport.snapshot();

        assert_eq!(snapshot.state, PlaybackState::Stopped);
        assert_eq!(snapshot.audio_timestamp_ms, 0);
        assert_eq!(snapshot.current_tick, 0);
        assert_eq!(snapshot.current_measure, Some(1));
    }

    #[test]
    fn play_pause_and_stop_have_deterministic_state_transitions() {
        let mut transport =
            Transport::new(&timeline_fixture()).expect("transport should initialize");

        transport
            .apply(TransportCommand::Play)
            .expect("play should succeed");
        transport
            .apply(TransportCommand::AdvanceByMs(500))
            .expect("advance should succeed");

        assert_eq!(transport.snapshot().state, PlaybackState::Playing);
        assert_eq!(transport.snapshot().current_tick, 4);

        transport
            .apply(TransportCommand::Pause)
            .expect("pause should succeed");
        transport
            .apply(TransportCommand::AdvanceByMs(500))
            .expect("paused advance should not fail");

        assert_eq!(transport.snapshot().current_tick, 4);

        transport
            .apply(TransportCommand::Stop)
            .expect("stop should succeed");

        assert_eq!(transport.snapshot().state, PlaybackState::Stopped);
        assert_eq!(transport.snapshot().current_tick, 0);
        assert_eq!(transport.snapshot().audio_timestamp_ms, 0);
    }

    #[test]
    fn seeking_to_measure_resolves_timeline_ticks() {
        let mut transport =
            Transport::new(&timeline_fixture()).expect("transport should initialize");

        transport
            .apply(TransportCommand::SeekMeasure(2))
            .expect("seek should succeed");

        let snapshot = transport.snapshot();

        assert_eq!(snapshot.current_tick, 8);
        assert_eq!(snapshot.current_measure, Some(2));
        assert_eq!(snapshot.audio_timestamp_ms, 1_000);
    }

    #[test]
    fn looping_wraps_inside_selected_measure_range() {
        let mut transport =
            Transport::new(&timeline_fixture()).expect("transport should initialize");

        transport
            .apply(TransportCommand::SetLoopMeasureRange {
                start_measure: 2,
                end_measure: 2,
            })
            .expect("loop setup should succeed");

        transport
            .apply(TransportCommand::SeekMeasure(2))
            .expect("seek should succeed");

        transport
            .apply(TransportCommand::Play)
            .expect("play should succeed");

        transport
            .apply(TransportCommand::AdvanceByMs(1_500))
            .expect("advance should succeed");

        let snapshot = transport.snapshot();
        let loop_range = snapshot
            .loop_range
            .expect("loop range should remain active");

        assert!(snapshot.current_tick >= loop_range.start_tick);
        assert!(snapshot.current_tick < loop_range.end_tick);
        assert_eq!(snapshot.current_measure, Some(2));
    }

    #[test]
    fn timestamp_first_resolution_selects_uncued_dialogue() {
        let timeline = timeline_fixture();
        let script_document = script::import_file("fixtures/timeline-rehearsal-script.json")
            .expect("script fixture should import");

        let mut transport = Transport::new(&timeline).expect("transport should initialize");

        transport
            .apply(TransportCommand::SeekAudioMs(1_500))
            .expect("seek should succeed");

        let active_block = transport
            .active_script_block(&script_document)
            .expect("timestamp-linked dialogue should resolve");

        assert_eq!(active_block.id, "line-elena-timeline");
        assert_eq!(transport.script_block_start_ms(active_block), Some(1_500));
    }

    #[test]
    fn timestamp_first_resolution_carries_earlier_timestamp_until_next_timestamp() {
        let timeline = timeline_fixture();
        let script_document = script::import_file("fixtures/timeline-rehearsal-script.json")
            .expect("script fixture should import");

        let mut transport = Transport::new(&timeline).expect("transport should initialize");

        let measure_one_active = transport
            .active_script_block(&script_document)
            .expect("measure-one block should be active");

        assert_eq!(measure_one_active.id, "cue-downbeat");

        transport
            .apply(TransportCommand::SeekMeasure(2))
            .expect("seek should succeed");

        let measure_two_active = transport
            .active_script_block(&script_document)
            .expect("measure-two block should be active");

        assert_eq!(measure_two_active.id, "cue-downbeat");
    }
}
