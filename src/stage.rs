//! Portable 2D overhead stage-map and cue-linked blocking data.

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StageMap {
    pub bounds: StageBounds,

    #[serde(default)]
    pub set_pieces: Vec<SetPiece>,

    #[serde(default)]
    pub blocking_cues: Vec<BlockingCue>,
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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActorPosition {
    pub actor: String,
    pub x: f32,
    pub y: f32,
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
        "Stage: {:.1} × {:.1} | Set pieces: {} | Blocking cues: {} | Actor positions: {}",
        stage_map.bounds.width,
        stage_map.bounds.height,
        stage_map.set_pieces.len(),
        stage_map.blocking_cues.len(),
        actor_position_count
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

#[cfg(test)]
mod tests {
    use super::*;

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
                }],
            }],
        }
    }

    #[test]
    fn validates_stage_map_with_set_and_blocking_data() {
        let stage_map = valid_stage_map();

        validate(&stage_map).expect("stage map should validate");

        assert!(format_summary(&stage_map).contains("Blocking cues: 1"));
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
}
