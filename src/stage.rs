//! Portable 2D overhead stage-map and cue-linked blocking data.

use crate::show_runtime::RuntimeStageState;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, fs, path::Path};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StageMap {
    pub bounds: StageBounds,

    #[serde(default)]
    pub set_pieces: Vec<SetPiece>,

    #[serde(default)]
    pub blocking_cues: Vec<BlockingCue>,

    #[serde(default)]
    pub lighting_cues: Vec<LightingCue>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StageBounds {
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetPiece {
    pub id: String,
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockingCue {
    pub script_block_id: String,

    #[serde(default)]
    pub actor_positions: Vec<ActorPosition>,

    #[serde(default)]
    pub transition_ms: u64,

    #[serde(default)]
    pub clear_stage: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LightingCue {
    pub script_block_id: String,
    pub label: String,
    pub color: RgbColor,
    pub intensity: f32,

    #[serde(default)]
    pub fade_ms: u64,

    #[serde(default)]
    pub blackout: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RgbColor {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

pub const VISUALIZER_SNAPSHOT_SCHEMA_VERSION: u32 = 1;
pub const DEFAULT_VISUALIZER_SNAPSHOT_PATH: &str = ".thespis/visualizer-state.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VisualizerSnapshot {
    pub schema_version: u32,
    pub active_script_block_id: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport_time_ms: Option<u64>,

    pub stage_map: StageMap,
    pub active_blocking_cue: Option<BlockingCue>,
    pub active_lighting_cue: Option<LightingCue>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_stage_state: Option<RuntimeStageState>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActorPosition {
    pub actor: String,
    pub x: f32,
    pub y: f32,

    #[serde(default)]
    pub color: Option<RgbColor>,

    #[serde(default)]
    pub facing_deg: Option<f32>,
}

pub fn validate(stage_map: &StageMap) -> Result<()> {
    validate_positive_finite(stage_map.bounds.width, "stage bounds width")?;
    validate_positive_finite(stage_map.bounds.height, "stage bounds height")?;

    let mut set_piece_ids = HashSet::new();

    for set_piece in &stage_map.set_pieces {
        validate_nonempty(&set_piece.id, "set piece ID")?;
        validate_nonempty(&set_piece.name, "set piece name")?;

        if !set_piece_ids.insert(set_piece.id.as_str()) {
            bail!("stage map contains duplicate set piece ID {}", set_piece.id)
        }

        validate_positive_finite(set_piece.width, "set piece width")?;
        validate_positive_finite(set_piece.height, "set piece height")?;

        validate_rectangle_within_bounds(stage_map, set_piece)?;
    }

    let mut cue_ids = HashSet::new();

    for blocking_cue in &stage_map.blocking_cues {
        validate_nonempty(
            &blocking_cue.script_block_id,
            "blocking cue script_block_id",
        )?;

        if !cue_ids.insert(blocking_cue.script_block_id.as_str()) {
            bail!(
                "stage map contains duplicate blocking cue for script block {}",
                blocking_cue.script_block_id
            )
        }

        if blocking_cue.clear_stage && !blocking_cue.actor_positions.is_empty() {
            bail!(
                "blocking cue {} clears the stage and must not include actor positions",
                blocking_cue.script_block_id
            )
        }

        let mut actor_names = HashSet::new();

        for actor_position in &blocking_cue.actor_positions {
            validate_nonempty(&actor_position.actor, "blocking actor name")?;

            if !actor_names.insert(actor_position.actor.as_str()) {
                bail!(
                    "blocking cue {} contains duplicate actor {}",
                    blocking_cue.script_block_id,
                    actor_position.actor
                )
            }

            validate_point_within_bounds(
                stage_map,
                actor_position.x,
                actor_position.y,
                &format!(
                    "blocking actor {} in cue {}",
                    actor_position.actor, blocking_cue.script_block_id
                ),
            )?;

            if let Some(facing_deg) = actor_position.facing_deg {
                if !facing_deg.is_finite() || !(0.0..360.0).contains(&facing_deg) {
                    bail!(
                        "blocking actor {} in cue {} has facing_deg outside 0.0 through 360.0",
                        actor_position.actor,
                        blocking_cue.script_block_id
                    )
                }
            }
        }
    }

    let mut lighting_cue_script_block_ids = HashSet::new();

    for lighting_cue in &stage_map.lighting_cues {
        validate_nonempty(
            &lighting_cue.script_block_id,
            "lighting cue script_block_id",
        )?;
        validate_nonempty(&lighting_cue.label, "lighting cue label")?;
        validate_unit_interval(lighting_cue.intensity, "lighting cue intensity")?;

        if !lighting_cue_script_block_ids.insert(lighting_cue.script_block_id.as_str()) {
            bail!(
                "stage map contains duplicate lighting cue for script block {}",
                lighting_cue.script_block_id
            )
        }
    }

    Ok(())
}

pub fn format_summary(stage_map: &StageMap) -> String {
    let actor_position_count = stage_map
        .blocking_cues
        .iter()
        .map(|cue| cue.actor_positions.len())
        .sum::<usize>();

    format!(
        "Stage: {:.1} × {:.1} | Set pieces: {} | Blocking cues: {} | Actor positions: {} | Lighting cues: {}",
        stage_map.bounds.width,
        stage_map.bounds.height,
        stage_map.set_pieces.len(),
        stage_map.blocking_cues.len(),
        actor_position_count,
        stage_map.lighting_cues.len()
    )
}

fn validate_nonempty(value: &str, description: &str) -> Result<()> {
    if value.trim().is_empty() {
        bail!("{description} must not be empty")
    }

    Ok(())
}

fn validate_positive_finite(value: f32, description: &str) -> Result<()> {
    if !value.is_finite() || value <= 0.0 {
        bail!("{description} must be a positive finite number")
    }

    Ok(())
}

fn validate_unit_interval(value: f32, description: &str) -> Result<()> {
    if !value.is_finite() || !(0.0..=1.0).contains(&value) {
        bail!("{description} must be a finite number from 0.0 through 1.0")
    }

    Ok(())
}

fn validate_point_within_bounds(
    stage_map: &StageMap,
    x: f32,
    y: f32,
    description: &str,
) -> Result<()> {
    if !x.is_finite() || !y.is_finite() {
        bail!("{description} coordinates must be finite")
    }

    if x < 0.0 || x > stage_map.bounds.width || y < 0.0 || y > stage_map.bounds.height {
        bail!(
            "{description} position ({x}, {y}) is outside stage bounds {:.1} × {:.1}",
            stage_map.bounds.width,
            stage_map.bounds.height
        )
    }

    Ok(())
}

fn validate_rectangle_within_bounds(stage_map: &StageMap, set_piece: &SetPiece) -> Result<()> {
    validate_point_within_bounds(stage_map, set_piece.x, set_piece.y, &set_piece.name)?;

    let right = set_piece.x + set_piece.width;
    let bottom = set_piece.y + set_piece.height;

    if right > stage_map.bounds.width || bottom > stage_map.bounds.height {
        bail!("set piece {} extends outside stage bounds", set_piece.id)
    }

    Ok(())
}

pub fn blocking_cue_for_script_block<'a>(
    stage_map: &'a StageMap,
    script_block_id: &str,
) -> Option<&'a BlockingCue> {
    stage_map
        .blocking_cues
        .iter()
        .find(|cue| cue.script_block_id == script_block_id)
}

pub fn lighting_cue_for_script_block<'a>(
    stage_map: &'a StageMap,
    script_block_id: &str,
) -> Option<&'a LightingCue> {
    stage_map
        .lighting_cues
        .iter()
        .find(|cue| cue.script_block_id == script_block_id)
}

// Retained for direct StageMap consumers and focused unit coverage.
#[allow(dead_code)]
pub fn format_active_lighting_cue(
    stage_map: &StageMap,
    active_script_block_id: Option<&str>,
) -> String {
    let Some(script_block_id) = active_script_block_id else {
        return "Lighting: no active script block".to_owned();
    };

    let Some(lighting_cue) = lighting_cue_for_script_block(stage_map, script_block_id) else {
        return "Lighting: none configured for active cue".to_owned();
    };

    format!(
        "Lighting: {} | RGB({}, {}, {}) | {:.0}%",
        lighting_cue.label,
        lighting_cue.color.red,
        lighting_cue.color.green,
        lighting_cue.color.blue,
        lighting_cue.intensity * 100.0
    )
}

pub fn visualizer_snapshot(
    stage_map: &StageMap,
    active_script_block_id: Option<&str>,
    transport_time_ms: Option<u64>,
    runtime_stage_state: Option<&RuntimeStageState>,
) -> VisualizerSnapshot {
    VisualizerSnapshot {
        schema_version: VISUALIZER_SNAPSHOT_SCHEMA_VERSION,
        active_script_block_id: active_script_block_id.map(str::to_owned),
        transport_time_ms,
        stage_map: stage_map.clone(),
        active_blocking_cue: active_script_block_id
            .and_then(|script_block_id| blocking_cue_for_script_block(stage_map, script_block_id))
            .cloned(),
        active_lighting_cue: active_script_block_id
            .and_then(|script_block_id| lighting_cue_for_script_block(stage_map, script_block_id))
            .cloned(),
        runtime_stage_state: runtime_stage_state.cloned(),
    }
}

pub fn save_visualizer_snapshot(
    stage_map: &StageMap,
    active_script_block_id: Option<&str>,
    transport_time_ms: Option<u64>,
    runtime_stage_state: Option<&RuntimeStageState>,
    destination: impl AsRef<Path>,
) -> Result<()> {
    validate(stage_map)?;

    let destination = destination.as_ref();
    let parent = destination.parent().unwrap_or_else(|| Path::new("."));

    fs::create_dir_all(parent).with_context(|| {
        format!(
            "could not create visualizer snapshot directory {}",
            parent.display()
        )
    })?;

    let file_name = destination
        .file_name()
        .and_then(|file_name| file_name.to_str())
        .context("visualizer snapshot destination has no usable file name")?;

    let temporary_path = parent.join(format!(".{file_name}.thespis-tmp"));
    let snapshot = visualizer_snapshot(
        stage_map,
        active_script_block_id,
        transport_time_ms,
        runtime_stage_state,
    );
    let serialized = serde_json::to_string_pretty(&snapshot)
        .context("could not serialize visualizer snapshot")?;

    fs::write(&temporary_path, format!("{serialized}\n")).with_context(|| {
        format!(
            "could not write temporary visualizer snapshot {}",
            temporary_path.display()
        )
    })?;

    fs::rename(&temporary_path, destination).with_context(|| {
        format!(
            "could not replace visualizer snapshot {} with temporary output",
            destination.display()
        )
    })?;

    Ok(())
}

// Retained for direct StageMap consumers; TUI now renders resolved runtime state.
#[allow(dead_code)]
pub fn render_ascii_grid(stage_map: &StageMap, active_script_block_id: Option<&str>) -> String {
    const COLUMNS: usize = 32;
    const ROWS: usize = 12;

    let mut grid = vec![vec!['.'; COLUMNS]; ROWS];

    for set_piece in &stage_map.set_pieces {
        let left = map_x(stage_map, set_piece.x, COLUMNS);
        let top = map_y(stage_map, set_piece.y, ROWS);
        let right = map_x(stage_map, set_piece.x + set_piece.width, COLUMNS);
        let bottom = map_y(stage_map, set_piece.y + set_piece.height, ROWS);

        let first_row = top.min(ROWS - 1);
        let final_row = bottom.min(ROWS - 1);
        let first_column = left.min(COLUMNS - 1);
        let final_column = right.min(COLUMNS - 1);

        for row in grid.iter_mut().take(final_row + 1).skip(first_row) {
            for cell in row.iter_mut().take(final_column + 1).skip(first_column) {
                *cell = '#';
            }
        }
    }

    if let Some(active_script_block_id) = active_script_block_id {
        if let Some(blocking_cue) = blocking_cue_for_script_block(stage_map, active_script_block_id)
        {
            for actor_position in &blocking_cue.actor_positions {
                let column = map_x(stage_map, actor_position.x, COLUMNS);
                let row = map_y(stage_map, actor_position.y, ROWS);

                let marker = actor_position
                    .actor
                    .chars()
                    .next()
                    .unwrap_or('?')
                    .to_ascii_uppercase();

                grid[row.min(ROWS - 1)][column.min(COLUMNS - 1)] = marker;
            }
        }
    }

    let mut output = String::new();
    output.push('+');
    output.push_str(&"-".repeat(COLUMNS));
    output.push_str("+\n");

    for row in grid {
        output.push('|');
        output.extend(row);
        output.push_str("|\n");
    }

    output.push('+');
    output.push_str(&"-".repeat(COLUMNS));
    output.push('+');

    output
}

#[allow(dead_code)]
fn map_x(stage_map: &StageMap, x: f32, columns: usize) -> usize {
    let ratio = (x / stage_map.bounds.width).clamp(0.0, 1.0);
    (ratio * (columns.saturating_sub(1)) as f32).round() as usize
}

#[allow(dead_code)]
fn map_y(stage_map: &StageMap, y: f32, rows: usize) -> usize {
    let ratio = (y / stage_map.bounds.height).clamp(0.0, 1.0);
    (ratio * (rows.saturating_sub(1)) as f32).round() as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::show_runtime::{RuntimeActor, RuntimeLighting, RuntimeStageState};

    fn valid_stage_map() -> StageMap {
        StageMap {
            bounds: StageBounds {
                width: 40.0,
                height: 30.0,
            },
            set_pieces: vec![SetPiece {
                id: "table-1".to_owned(),
                name: "Dining Table".to_owned(),
                x: 12.0,
                y: 10.0,
                width: 8.0,
                height: 4.0,
            }],
            blocking_cues: vec![BlockingCue {
                script_block_id: "line-elena-timeline".to_owned(),
                actor_positions: vec![ActorPosition {
                    actor: "ELENA".to_owned(),
                    x: 8.0,
                    y: 14.0,
                    color: None,
                    facing_deg: None,
                }],
                transition_ms: 0,
                clear_stage: false,
            }],
            lighting_cues: vec![LightingCue {
                script_block_id: "line-elena-timeline".to_owned(),
                label: "Warm Amber".to_owned(),
                color: RgbColor {
                    red: 232,
                    green: 155,
                    blue: 72,
                },
                intensity: 0.65,
                fade_ms: 0,
                blackout: false,
            }],
        }
    }

    #[test]
    fn validates_stage_map_with_set_and_blocking_data() {
        let stage_map = valid_stage_map();

        validate(&stage_map).expect("stage map should validate");

        assert!(format_summary(&stage_map).contains("Blocking cues: 1"));
        assert!(format_summary(&stage_map).contains("Lighting cues: 1"));

        let lighting_cue = lighting_cue_for_script_block(&stage_map, "line-elena-timeline")
            .expect("matching lighting cue should resolve");

        assert_eq!(lighting_cue.label, "Warm Amber");
        assert!(
            format_active_lighting_cue(&stage_map, Some("line-elena-timeline"))
                .contains("RGB(232, 155, 72)")
        );
    }

    #[test]
    fn rejects_actor_position_outside_stage() {
        let mut stage_map = valid_stage_map();
        stage_map.blocking_cues[0].actor_positions[0].x = 99.0;

        let error = validate(&stage_map).expect_err("out-of-bounds actor must fail");

        assert!(error.to_string().contains("outside stage bounds"));
    }

    #[test]
    fn rejects_duplicate_blocking_cue_ids() {
        let mut stage_map = valid_stage_map();
        stage_map
            .blocking_cues
            .push(stage_map.blocking_cues[0].clone());

        let error = validate(&stage_map).expect_err("duplicate cue must fail");

        assert!(error.to_string().contains("duplicate blocking cue"));
    }
    #[test]
    fn rejects_duplicate_lighting_cue_ids() {
        let mut stage_map = valid_stage_map();
        stage_map
            .lighting_cues
            .push(stage_map.lighting_cues[0].clone());

        let error = validate(&stage_map).expect_err("duplicate lighting cue must fail");

        assert!(error.to_string().contains("duplicate lighting cue"));
    }

    #[test]
    fn rejects_invalid_lighting_cue_data() {
        let mut stage_map = valid_stage_map();
        stage_map.lighting_cues[0].label.clear();

        let error = validate(&stage_map).expect_err("empty lighting label must fail");

        assert!(error.to_string().contains("lighting cue label"));

        stage_map.lighting_cues[0].label = "Restored Label".to_owned();
        stage_map.lighting_cues[0].intensity = 1.1;

        let error = validate(&stage_map).expect_err("out-of-range intensity must fail");

        assert!(error.to_string().contains("lighting cue intensity"));
    }
    #[test]
    fn builds_visualizer_snapshot_for_active_script_block() {
        let stage_map = valid_stage_map();

        let runtime_stage_state = RuntimeStageState::default();

        let snapshot = visualizer_snapshot(
            &stage_map,
            Some("line-elena-timeline"),
            Some(1_500),
            Some(&runtime_stage_state),
        );

        assert_eq!(snapshot.schema_version, VISUALIZER_SNAPSHOT_SCHEMA_VERSION);
        assert_eq!(snapshot.transport_time_ms, Some(1_500));
        assert!(snapshot.runtime_stage_state.is_some());
        assert_eq!(
            snapshot.active_script_block_id.as_deref(),
            Some("line-elena-timeline")
        );
        assert_eq!(
            snapshot
                .active_blocking_cue
                .as_ref()
                .expect("active blocking cue should resolve")
                .actor_positions
                .len(),
            1
        );
        assert_eq!(
            snapshot
                .active_lighting_cue
                .as_ref()
                .expect("active lighting cue should resolve")
                .label,
            "Warm Amber"
        );
    }

    #[test]
    fn saves_runtime_visualizer_snapshot_with_carried_state() {
        let stage_map = valid_stage_map();

        let runtime_stage_state = RuntimeStageState {
            lighting: Some(RuntimeLighting {
                source_script_block_id: "cue-downbeat".to_owned(),
                label: "Carried Blue".to_owned(),
                color: RgbColor {
                    red: 70,
                    green: 125,
                    blue: 220,
                },
                intensity: 0.42,
                blackout: false,
                fade_progress: 1.0,
            }),
            actors: vec![RuntimeActor {
                source_script_block_id: "cue-downbeat".to_owned(),
                actor: "ELENA".to_owned(),
                x: 8.0,
                y: 17.0,
                color: RgbColor {
                    red: 80,
                    green: 170,
                    blue: 255,
                },
                facing_deg: 45.0,
            }],
            stage_cleared: false,
        };

        let destination = std::env::temp_dir().join(format!(
            "thespis-runtime-visualizer-snapshot-{}-{}.json",
            std::process::id(),
            std::thread::current().name().unwrap_or("test")
        ));

        save_visualizer_snapshot(
            &stage_map,
            Some("line-elena-timeline"),
            Some(2_250),
            Some(&runtime_stage_state),
            &destination,
        )
        .expect("runtime visualizer snapshot should save");

        let serialized =
            std::fs::read_to_string(&destination).expect("saved snapshot should be readable");

        let snapshot: VisualizerSnapshot =
            serde_json::from_str(&serialized).expect("saved snapshot should be valid JSON");

        assert_eq!(
            snapshot.active_script_block_id.as_deref(),
            Some("line-elena-timeline")
        );
        assert_eq!(snapshot.transport_time_ms, Some(2_250));

        let runtime = snapshot
            .runtime_stage_state
            .expect("runtime stage state should be exported");

        let lighting = runtime
            .lighting
            .expect("carried runtime lighting should be exported");

        assert_eq!(lighting.source_script_block_id, "cue-downbeat");
        assert_eq!(lighting.label, "Carried Blue");
        assert_eq!(lighting.color.red, 70);
        assert!((lighting.intensity - 0.42).abs() < f32::EPSILON);

        assert_eq!(runtime.actors.len(), 1);

        let actor = &runtime.actors[0];
        assert_eq!(actor.source_script_block_id, "cue-downbeat");
        assert_eq!(actor.actor, "ELENA");
        assert_eq!(actor.x, 8.0);
        assert_eq!(actor.y, 17.0);
        assert_eq!(actor.color.blue, 255);
        assert_eq!(actor.facing_deg, 45.0);

        let _ = std::fs::remove_file(destination);
    }

    #[test]
    fn saves_visualizer_snapshot_as_json() {
        let stage_map = valid_stage_map();
        let destination = std::env::temp_dir().join(format!(
            "thespis-visualizer-snapshot-{}-{}.json",
            std::process::id(),
            std::thread::current().name().unwrap_or("test")
        ));

        save_visualizer_snapshot(
            &stage_map,
            Some("line-elena-timeline"),
            None,
            None,
            &destination,
        )
        .expect("snapshot should save");

        let serialized =
            std::fs::read_to_string(&destination).expect("saved snapshot should be readable");
        let snapshot: VisualizerSnapshot =
            serde_json::from_str(&serialized).expect("saved snapshot should be valid JSON");

        assert_eq!(
            snapshot
                .active_lighting_cue
                .as_ref()
                .map(|cue| cue.label.as_str()),
            Some("Warm Amber")
        );

        let _ = std::fs::remove_file(destination);
    }
}
