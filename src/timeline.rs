use crate::musicxml;
use anyhow::{bail, Context, Result};
use roxmltree::{Document, Node};
use std::{collections::HashMap, path::Path};

#[derive(Debug, Clone)]
pub struct ScoreTimeline {
    pub ticks_per_quarter: u32,
    pub parts: Vec<PartTimeline>,
    pub tempo_changes: Vec<TempoChange>,
    pub total_ticks: u64,
}

#[derive(Debug, Clone)]
pub struct PartTimeline {
    pub id: String,
    pub name: String,
    pub events: Vec<NoteEvent>,
    pub measures: Vec<MeasureTiming>,
}

#[derive(Debug, Clone)]
pub struct NoteEvent {
    pub part_id: String,
    pub measure_index: u32,
    pub measure_label: String,
    pub onset_tick: u64,
    pub duration_ticks: u64,
    pub midi_pitch: Option<u8>,
    pub is_rest: bool,
    pub is_chord: bool,
    pub voice: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MeasureTiming {
    pub index: u32,
    pub label: String,
    pub start_tick: u64,
    pub end_tick: u64,
}

#[derive(Debug, Clone)]
pub struct TempoChange {
    pub part_id: String,
    pub measure_index: u32,
    pub onset_tick: u64,
    pub bpm: f64,
}

pub fn extract_timeline_from_path(path: impl AsRef<Path>) -> Result<Option<ScoreTimeline>> {
    let xml = musicxml::load_musicxml_text(path)?;
    extract_timeline_from_text(&xml)
}

pub fn extract_timeline_from_text(xml: &str) -> Result<Option<ScoreTimeline>> {
    let document = Document::parse(xml).context("timeline source is not well-formed XML")?;
    let root = document.root_element();

    match root.tag_name().name() {
        "score-partwise" => extract_partwise_timeline(root).map(Some),
        "score-timewise" => Ok(None),
        root_name => bail!(
            "cannot extract timeline: expected score-partwise or score-timewise, found {root_name}"
        ),
    }
}

impl ScoreTimeline {
    pub fn event_count(&self) -> usize {
        self.parts.iter().map(|part| part.events.len()).sum()
    }

    pub fn measure_range_ticks(&self, measure_start: u32, measure_end: u32) -> Option<(u64, u64)> {
        let conductor_part = self.parts.first()?;

        let start = conductor_part
            .measures
            .iter()
            .find(|measure| measure.index == measure_start)?;

        let end = conductor_part
            .measures
            .iter()
            .find(|measure| measure.index == measure_end)?;

        Some((start.start_tick, end.end_tick))
    }
}

pub fn format_timeline_summary(timeline: &ScoreTimeline) -> String {
    let measure_span = timeline
        .parts
        .first()
        .and_then(|part| {
            let first = part.measures.first()?;
            let last = part.measures.last()?;
            Some(format!("M. {}–{}", first.label, last.label))
        })
        .unwrap_or_else(|| "no measures".to_owned());

    let tempo_preview = if timeline.tempo_changes.is_empty() {
        "none".to_owned()
    } else {
        timeline
            .tempo_changes
            .iter()
            .take(3)
            .map(|tempo| {
                format!(
                    "{} M. {} tick {} = {:.1} BPM",
                    tempo.part_id, tempo.measure_index, tempo.onset_tick, tempo.bpm
                )
            })
            .collect::<Vec<_>>()
            .join(" | ")
    };

    format!(
        "Timeline: {} part(s), {} note/rest event(s), {} tick(s)/quarter, total {} tick(s), {measure_span}, {} tempo change(s): {tempo_preview}",
        timeline.parts.len(),
        timeline.event_count(),
        timeline.ticks_per_quarter,
        timeline.total_ticks,
        timeline.tempo_changes.len()
    )
}

pub fn format_event_preview(timeline: &ScoreTimeline, maximum_events: usize) -> String {
    let mut lines = Vec::new();

    for part in &timeline.parts {
        lines.push(format!(
            "Part {} ({}) — {} event(s)",
            part.id,
            part.name,
            part.events.len()
        ));

        for event in part.events.iter().take(maximum_events) {
            let pitch = event
                .midi_pitch
                .map(|pitch| pitch.to_string())
                .unwrap_or_else(|| "none".to_owned());

            let event_kind = if event.is_rest {
                "rest"
            } else if event.is_chord {
                "chord tone"
            } else {
                "note"
            };

            let voice = event
                .voice
                .as_deref()
                .map(|voice| format!(" voice={voice}"))
                .unwrap_or_default();

            lines.push(format!(
                "  Part {} | M. {} ({}) | tick={} | duration={} | kind={} | pitch={}{}",
                event.part_id,
                event.measure_index,
                event.measure_label,
                event.onset_tick,
                event.duration_ticks,
                event_kind,
                pitch,
                voice
            ));
        }
    }

    lines.join("\n")
}

fn extract_partwise_timeline(root: Node<'_, '_>) -> Result<ScoreTimeline> {
    let ticks_per_quarter = calculate_ticks_per_quarter(root)?;
    let part_names = collect_part_names(root);

    let mut parts = Vec::new();
    let mut tempo_changes = Vec::new();
    let mut total_ticks = 0;

    for part_node in root.children().filter(|node| is_named(*node, "part")) {
        let part_id = part_node
            .attribute("id")
            .unwrap_or("unnamed-part")
            .to_owned();
        let part_name = part_names
            .get(&part_id)
            .cloned()
            .unwrap_or_else(|| part_id.clone());

        let (part_timeline, mut part_tempos) =
            extract_part_timeline(part_node, &part_id, &part_name, ticks_per_quarter)?;

        total_ticks = total_ticks.max(
            part_timeline
                .measures
                .last()
                .map(|measure| measure.end_tick)
                .unwrap_or(0),
        );

        tempo_changes.append(&mut part_tempos);
        parts.push(part_timeline);
    }

    if parts.is_empty() {
        bail!("score-partwise contains no part elements")
    }

    Ok(ScoreTimeline {
        ticks_per_quarter,
        parts,
        tempo_changes,
        total_ticks,
    })
}

fn extract_part_timeline(
    part_node: Node<'_, '_>,
    part_id: &str,
    part_name: &str,
    ticks_per_quarter: u32,
) -> Result<(PartTimeline, Vec<TempoChange>)> {
    let mut current_divisions = 1_u32;
    let mut cursor = 0_u64;
    let mut events = Vec::new();
    let mut measures = Vec::new();
    let mut tempo_changes = Vec::new();

    for (position, measure) in part_node
        .children()
        .filter(|node| is_named(*node, "measure"))
        .enumerate()
    {
        let measure_index = u32::try_from(position + 1).context("too many measures in part")?;
        let measure_label = measure.attribute("number").unwrap_or_default().to_owned();

        let measure_start = cursor;
        let mut measure_max_cursor = cursor;
        let mut last_non_chord_onset = None;

        for child in measure.children().filter(|node| node.is_element()) {
            match child.tag_name().name() {
                "attributes" => {
                    if let Some(divisions_text) = direct_child_text(child, "divisions") {
                        current_divisions =
                            parse_positive_u32(divisions_text, "MusicXML divisions value")?;
                    }
                }
                "direction" | "sound" => {
                    for sound in child.descendants().filter(|node| is_named(*node, "sound")) {
                        if let Some(tempo_text) = sound.attribute("tempo") {
                            let bpm = tempo_text
                                .parse::<f64>()
                                .with_context(|| format!("invalid MusicXML tempo {tempo_text}"))?;

                            if !bpm.is_finite() || bpm <= 0.0 {
                                bail!("MusicXML tempo must be a positive finite value, found {bpm}")
                            }

                            tempo_changes.push(TempoChange {
                                part_id: part_id.to_owned(),
                                measure_index,
                                onset_tick: cursor,
                                bpm,
                            });
                        }
                    }
                }
                "backup" => {
                    let duration = scaled_duration(
                        required_duration(child, "backup")?,
                        current_divisions,
                        ticks_per_quarter,
                    )?;

                    let available = cursor.saturating_sub(measure_start);

                    if duration > available {
                        bail!(
                            "part {part_id} measure {measure_label}: backup duration {duration} exceeds current measure position {available}"
                        )
                    }

                    cursor -= duration;
                    last_non_chord_onset = None;
                }
                "forward" => {
                    let duration = scaled_duration(
                        required_duration(child, "forward")?,
                        current_divisions,
                        ticks_per_quarter,
                    )?;

                    cursor += duration;
                    measure_max_cursor = measure_max_cursor.max(cursor);
                    last_non_chord_onset = None;
                }
                "note" => {
                    let is_grace = child.children().any(|node| is_named(node, "grace"));
                    let is_chord = child.children().any(|node| is_named(node, "chord"));
                    let is_rest = child.children().any(|node| is_named(node, "rest"));

                    let duration = match direct_child_text(child, "duration") {
                        Some(duration_text) => scaled_duration(
                            parse_positive_u32(duration_text, "note duration")?,
                            current_divisions,
                            ticks_per_quarter,
                        )?,
                        None if is_grace => 0,
                        None => {
                            bail!(
                                "part {part_id} measure {measure_label}: non-grace note has no duration"
                            )
                        }
                    };

                    let onset_tick = if is_chord {
                        last_non_chord_onset.with_context(|| {
                            format!(
                                "part {part_id} measure {measure_label}: chord note has no preceding non-chord note"
                            )
                        })?
                    } else {
                        cursor
                    };

                    let midi_pitch = if is_rest {
                        None
                    } else {
                        parse_midi_pitch(child)?
                    };

                    let voice = direct_child_text(child, "voice");

                    events.push(NoteEvent {
                        part_id: part_id.to_owned(),
                        measure_index,
                        measure_label: measure_label.clone(),
                        onset_tick,
                        duration_ticks: duration,
                        midi_pitch,
                        is_rest,
                        is_chord,
                        voice,
                    });

                    if !is_chord {
                        last_non_chord_onset = Some(onset_tick);
                        cursor += duration;
                        measure_max_cursor = measure_max_cursor.max(cursor);
                    }
                }
                _ => {}
            }
        }

        cursor = measure_max_cursor;

        measures.push(MeasureTiming {
            index: measure_index,
            label: measure_label,
            start_tick: measure_start,
            end_tick: cursor,
        });
    }

    events.sort_by_key(|event| (event.onset_tick, event.is_chord));

    Ok((
        PartTimeline {
            id: part_id.to_owned(),
            name: part_name.to_owned(),
            events,
            measures,
        },
        tempo_changes,
    ))
}

fn calculate_ticks_per_quarter(root: Node<'_, '_>) -> Result<u32> {
    const MAX_TICKS_PER_QUARTER: u64 = 1_000_000;

    let mut common_multiple = 1_u64;

    for divisions in root
        .descendants()
        .filter(|node| is_named(*node, "divisions"))
    {
        let value = parse_positive_u32(
            text_of(divisions).context("MusicXML divisions element is empty")?,
            "MusicXML divisions value",
        )?;

        common_multiple = least_common_multiple(common_multiple, u64::from(value));

        if common_multiple > MAX_TICKS_PER_QUARTER {
            bail!(
                "MusicXML divisions require {common_multiple} ticks per quarter, exceeding the supported limit of {MAX_TICKS_PER_QUARTER}"
            )
        }
    }

    u32::try_from(common_multiple).context("ticks-per-quarter value exceeded u32")
}

fn collect_part_names(root: Node<'_, '_>) -> HashMap<String, String> {
    root.descendants()
        .filter(|node| is_named(*node, "score-part"))
        .filter_map(|score_part| {
            let id = score_part.attribute("id")?.to_owned();
            let name = direct_child_text(score_part, "part-name").unwrap_or_else(|| id.clone());

            Some((id, name))
        })
        .collect()
}

fn scaled_duration(duration: u32, divisions: u32, ticks_per_quarter: u32) -> Result<u64> {
    let numerator = u64::from(duration) * u64::from(ticks_per_quarter);
    let denominator = u64::from(divisions);

    if numerator % denominator != 0 {
        bail!(
            "duration {duration} at divisions {divisions} cannot be represented by {ticks_per_quarter} ticks per quarter"
        )
    }

    Ok(numerator / denominator)
}

fn required_duration(node: Node<'_, '_>, element_name: &str) -> Result<u32> {
    let duration = direct_child_text(node, "duration")
        .with_context(|| format!("{element_name} element is missing duration"))?;

    parse_positive_u32(duration, &format!("{element_name} duration"))
}

fn parse_midi_pitch(note: Node<'_, '_>) -> Result<Option<u8>> {
    let Some(pitch) = note.children().find(|node| is_named(*node, "pitch")) else {
        return Ok(None);
    };

    let step_text = direct_child_text(pitch, "step").context("pitched note is missing step")?;

    let step_offset = match step_text.trim() {
        "C" => 0_i16,
        "D" => 2,
        "E" => 4,
        "F" => 5,
        "G" => 7,
        "A" => 9,
        "B" => 11,
        _ => bail!("unsupported MusicXML pitch step {}", step_text.trim()),
    };

    let octave = direct_child_text(pitch, "octave")
        .context("pitched note is missing octave")?
        .trim()
        .parse::<i16>()
        .context("invalid MusicXML pitch octave")?;

    let alter = match direct_child_text(pitch, "alter") {
        Some(value) => value
            .trim()
            .parse::<i16>()
            .context("invalid MusicXML pitch alter")?,
        None => 0,
    };

    let midi_value = (octave + 1) * 12 + step_offset + alter;

    if !(0..=127).contains(&midi_value) {
        bail!("MusicXML pitch resolves outside MIDI range: {midi_value}")
    }

    Ok(Some(
        u8::try_from(midi_value).context("MIDI pitch conversion failed")?,
    ))
}

fn parse_positive_u32(value: impl AsRef<str>, description: &str) -> Result<u32> {
    let raw_value = value.as_ref().trim();

    let parsed = raw_value
        .parse::<u32>()
        .with_context(|| format!("invalid {description}: {raw_value}"))?;

    if parsed == 0 {
        bail!("{description} must be greater than zero")
    }

    Ok(parsed)
}

fn least_common_multiple(left: u64, right: u64) -> u64 {
    left / greatest_common_divisor(left, right) * right
}

fn greatest_common_divisor(mut left: u64, mut right: u64) -> u64 {
    while right != 0 {
        let remainder = left % right;
        left = right;
        right = remainder;
    }

    left
}

fn direct_child_text(node: Node<'_, '_>, child_name: &str) -> Option<String> {
    node.children()
        .find(|child| is_named(*child, child_name))
        .and_then(|child| child.text())
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

fn is_named(node: Node<'_, '_>, expected_name: &str) -> bool {
    node.is_element() && node.tag_name().name() == expected_name
}

fn text_of(node: Node<'_, '_>) -> Option<String> {
    node.text()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

pub fn measure_at_tick(timeline: &ScoreTimeline, tick: u64) -> Option<u32> {
    let conductor_part = timeline.parts.first()?;
    let last_measure = conductor_part.measures.last()?;

    conductor_part
        .measures
        .iter()
        .find(|measure| {
            tick >= measure.start_tick
                && (tick < measure.end_tick
                    || (measure.index == last_measure.index && tick == measure.end_tick))
        })
        .map(|measure| measure.index)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_notes_rests_chords_and_tempo_changes() {
        let timeline = extract_timeline_from_text(include_str!("../fixtures/timeline.musicxml"))
            .expect("timeline should parse")
            .expect("partwise score should have a timeline");

        assert_eq!(timeline.ticks_per_quarter, 4);
        assert_eq!(timeline.parts.len(), 2);
        assert_eq!(timeline.tempo_changes.len(), 2);
        assert_eq!(timeline.total_ticks, 16);

        let piano = &timeline.parts[0];
        assert_eq!(piano.events.len(), 5);
        assert_eq!(piano.measures.len(), 2);

        let chord_tone = piano
            .events
            .iter()
            .find(|event| event.is_chord)
            .expect("fixture should contain chord tone");

        assert_eq!(chord_tone.midi_pitch, Some(64));
        assert_eq!(chord_tone.onset_tick, 0);

        let rest = piano
            .events
            .iter()
            .find(|event| event.is_rest)
            .expect("fixture should contain rest");

        assert_eq!(rest.onset_tick, 0);
        assert_eq!(rest.duration_ticks, 4);
    }

    #[test]
    fn resolves_measure_ranges_using_first_part_as_conductor() {
        let timeline = extract_timeline_from_text(include_str!("../fixtures/timeline.musicxml"))
            .expect("timeline should parse")
            .expect("partwise score should have a timeline");

        assert_eq!(timeline.measure_range_ticks(1, 1), Some((0, 8)));
        assert_eq!(timeline.measure_range_ticks(1, 2), Some((0, 16)));
        assert_eq!(timeline.measure_range_ticks(3, 3), None);
    }

    #[test]
    fn timewise_metadata_can_import_but_has_no_event_timeline_yet() {
        let xml = r#"
            <score-timewise version="4.0">
              <measure number="1">
                <part id="P1"/>
              </measure>
            </score-timewise>
        "#;

        assert!(extract_timeline_from_text(xml)
            .expect("timewise XML should parse")
            .is_none());
    }

    #[test]
    fn rejects_backup_that_precedes_measure_start() {
        let xml = r#"
            <score-partwise version="4.0">
              <part-list>
                <score-part id="P1"><part-name>Piano</part-name></score-part>
              </part-list>
              <part id="P1">
                <measure number="1">
                  <attributes><divisions>1</divisions></attributes>
                  <backup><duration>1</duration></backup>
                </measure>
              </part>
            </score-partwise>
        "#;

        let error = extract_timeline_from_text(xml).expect_err("invalid backup should fail");

        assert!(error.to_string().contains("backup duration"));
    }
}
