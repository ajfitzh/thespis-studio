//! Deterministic carry-forward resolution for blocking and lighting.

use crate::stage::{BlockingCue, LightingCue, RgbColor, StageMap};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RuntimeStageState {
    pub lighting: Option<RuntimeLighting>,
    pub actors: Vec<RuntimeActor>,
    pub stage_cleared: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeLighting {
    pub source_script_block_id: String,
    pub label: String,
    pub color: RgbColor,
    pub intensity: f32,
    pub blackout: bool,
    pub fade_progress: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeActor {
    // Used by the GUI drag target; intentionally absent from the text-only TUI.
    #[allow(dead_code)]
    pub source_script_block_id: String,
    pub actor: String,
    pub x: f32,
    pub y: f32,
    // Used by the GUI stage canvas; TUI remains colorless by design.
    #[allow(dead_code)]
    pub color: RgbColor,

    // Used by the GUI facing tick; TUI remains text-only by design.
    #[allow(dead_code)]
    pub facing_deg: f32,
}

pub fn resolve(
    stage_map: &StageMap,
    script_block_ids: &[String],
    script_block_starts_ms: &[u64],
    active_script_block_id: Option<&str>,
    current_ms: u64,
) -> RuntimeStageState {
    let Some(active_script_block_id) = active_script_block_id else {
        return RuntimeStageState::default();
    };

    let Some(active_index) = script_block_ids
        .iter()
        .position(|block_id| block_id == active_script_block_id)
    else {
        return RuntimeStageState::default();
    };

    let lighting =
        latest_lighting(stage_map, script_block_ids, active_index).map(|(index, cue)| {
            let fade_progress = transition_progress(
                cue.fade_ms,
                current_ms,
                script_block_starts_ms.get(index).copied().unwrap_or(0),
            );

            if cue.blackout {
                return RuntimeLighting {
                    source_script_block_id: cue.script_block_id.clone(),
                    label: cue.label.clone(),
                    color: RgbColor {
                        red: 0,
                        green: 0,
                        blue: 0,
                    },
                    intensity: 0.0,
                    blackout: true,
                    fade_progress,
                };
            }

            let prior_lighting = index
                .checked_sub(1)
                .and_then(|prior_index| latest_lighting(stage_map, script_block_ids, prior_index))
                .map(|(_, cue)| cue)
                .filter(|cue| !cue.blackout);

            let source_color = prior_lighting.map(|cue| cue.color).unwrap_or(RgbColor {
                red: 0,
                green: 0,
                blue: 0,
            });

            let source_intensity = prior_lighting.map(|cue| cue.intensity).unwrap_or(0.0);

            RuntimeLighting {
                source_script_block_id: cue.script_block_id.clone(),
                label: cue.label.clone(),
                color: interpolate_color(source_color, cue.color, fade_progress),
                intensity: interpolate(source_intensity, cue.intensity, fade_progress),
                blackout: false,
                fade_progress,
            }
        });

    let Some((index, cue)) = latest_blocking(stage_map, script_block_ids, active_index) else {
        return RuntimeStageState {
            lighting,
            ..RuntimeStageState::default()
        };
    };

    if cue.clear_stage {
        return RuntimeStageState {
            lighting,
            actors: Vec::new(),
            stage_cleared: true,
        };
    }

    let transition_progress = transition_progress(
        cue.transition_ms,
        current_ms,
        script_block_starts_ms.get(index).copied().unwrap_or(0),
    );

    let prior_positions = index
        .checked_sub(1)
        .and_then(|prior_index| latest_blocking(stage_map, script_block_ids, prior_index))
        .filter(|(_, cue)| !cue.clear_stage)
        .map(|(_, cue)| {
            cue.actor_positions
                .iter()
                .map(|position| (position.actor.as_str(), position))
                .collect::<BTreeMap<_, _>>()
        })
        .unwrap_or_default();

    let actors = cue
        .actor_positions
        .iter()
        .map(|target| {
            let source = prior_positions.get(target.actor.as_str()).copied();

            let (x, y) = source
                .map(|source| {
                    (
                        interpolate(source.x, target.x, transition_progress),
                        interpolate(source.y, target.y, transition_progress),
                    )
                })
                .unwrap_or((target.x, target.y));

            RuntimeActor {
                source_script_block_id: cue.script_block_id.clone(),
                actor: target.actor.clone(),
                x,
                y,
                color: target
                    .color
                    .or_else(|| source.and_then(|actor| actor.color))
                    .unwrap_or_else(|| default_actor_color(&target.actor)),
                facing_deg: target
                    .facing_deg
                    .or_else(|| source.and_then(|actor| actor.facing_deg))
                    .unwrap_or(0.0),
            }
        })
        .collect();

    RuntimeStageState {
        lighting,
        actors,
        stage_cleared: false,
    }
}

pub fn format_lighting(state: &RuntimeStageState) -> String {
    match &state.lighting {
        Some(lighting) if lighting.blackout => format!(
            "Lighting: BLACKOUT ({}) | source: {}",
            lighting.label, lighting.source_script_block_id
        ),
        Some(lighting) => format!(
            "Lighting: {} | RGB({}, {}, {}) | {:.0}% | fade {:.0}% | source: {}",
            lighting.label,
            lighting.color.red,
            lighting.color.green,
            lighting.color.blue,
            lighting.intensity * 100.0,
            lighting.fade_progress * 100.0,
            lighting.source_script_block_id
        ),
        None => "Lighting: no cue has occurred yet".to_owned(),
    }
}

pub fn default_actor_color(actor: &str) -> RgbColor {
    const PALETTE: [RgbColor; 6] = [
        RgbColor {
            red: 90,
            green: 210,
            blue: 130,
        },
        RgbColor {
            red: 105,
            green: 180,
            blue: 255,
        },
        RgbColor {
            red: 242,
            green: 190,
            blue: 80,
        },
        RgbColor {
            red: 225,
            green: 120,
            blue: 160,
        },
        RgbColor {
            red: 155,
            green: 135,
            blue: 240,
        },
        RgbColor {
            red: 80,
            green: 205,
            blue: 205,
        },
    ];

    let index = actor
        .bytes()
        .fold(0usize, |sum, byte| sum.wrapping_add(usize::from(byte)))
        % PALETTE.len();

    PALETTE[index]
}

fn latest_lighting<'a>(
    stage_map: &'a StageMap,
    ids: &[String],
    through_index: usize,
) -> Option<(usize, &'a LightingCue)> {
    ids.iter()
        .enumerate()
        .take(through_index + 1)
        .rev()
        .find_map(|(index, id)| {
            stage_map
                .lighting_cues
                .iter()
                .find(|cue| cue.script_block_id == *id)
                .map(|cue| (index, cue))
        })
}

fn latest_blocking<'a>(
    stage_map: &'a StageMap,
    ids: &[String],
    through_index: usize,
) -> Option<(usize, &'a BlockingCue)> {
    ids.iter()
        .enumerate()
        .take(through_index + 1)
        .rev()
        .find_map(|(index, id)| {
            stage_map
                .blocking_cues
                .iter()
                .find(|cue| cue.script_block_id == *id)
                .map(|cue| (index, cue))
        })
}

fn transition_progress(duration_ms: u64, current_ms: u64, start_ms: u64) -> f32 {
    if duration_ms == 0 {
        1.0
    } else {
        current_ms.saturating_sub(start_ms).min(duration_ms) as f32 / duration_ms as f32
    }
}

fn interpolate(source: f32, target: f32, progress: f32) -> f32 {
    source + (target - source) * progress.clamp(0.0, 1.0)
}

fn interpolate_color(source: RgbColor, target: RgbColor, progress: f32) -> RgbColor {
    RgbColor {
        red: interpolate(f32::from(source.red), f32::from(target.red), progress).round() as u8,
        green: interpolate(f32::from(source.green), f32::from(target.green), progress).round()
            as u8,
        blue: interpolate(f32::from(source.blue), f32::from(target.blue), progress).round() as u8,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stage::ActorPosition;
    use crate::stage::{SetPiece, StageBounds};

    fn stage_map() -> StageMap {
        StageMap {
            bounds: StageBounds {
                width: 40.0,
                height: 30.0,
            },
            set_pieces: vec![SetPiece {
                id: "table".to_owned(),
                name: "Table".to_owned(),
                x: 10.0,
                y: 10.0,
                width: 4.0,
                height: 2.0,
            }],
            blocking_cues: Vec::new(),
            lighting_cues: Vec::new(),
        }
    }

    fn ids() -> Vec<String> {
        vec![
            "cue-a".to_owned(),
            "dialogue-b".to_owned(),
            "cue-c".to_owned(),
        ]
    }

    #[test]
    fn carries_forward_state_across_uncued_dialogue() {
        let mut stage_map = stage_map();

        stage_map.lighting_cues.push(LightingCue {
            script_block_id: "cue-a".to_owned(),
            label: "Blue State".to_owned(),
            color: RgbColor {
                red: 20,
                green: 60,
                blue: 180,
            },
            intensity: 0.6,
            fade_ms: 0,
            blackout: false,
        });

        stage_map.blocking_cues.push(BlockingCue {
            script_block_id: "cue-a".to_owned(),
            actor_positions: vec![ActorPosition {
                actor: "ELENA".to_owned(),
                x: 8.0,
                y: 12.0,
                color: None,
                facing_deg: None,
            }],
            transition_ms: 0,
            clear_stage: false,
        });

        let runtime = resolve(
            &stage_map,
            &ids(),
            &[0, 1_000, 2_000],
            Some("dialogue-b"),
            1_500,
        );

        assert_eq!(
            runtime.lighting.expect("lighting should carry").label,
            "Blue State"
        );
        assert_eq!(runtime.actors.len(), 1);
        assert_eq!(runtime.actors[0].actor, "ELENA");
        assert_eq!(runtime.actors[0].x, 8.0);
    }

    #[test]
    fn interpolates_mid_fade_and_actor_positions() {
        let mut stage_map = stage_map();

        stage_map.lighting_cues = vec![
            LightingCue {
                script_block_id: "cue-a".to_owned(),
                label: "Black".to_owned(),
                color: RgbColor {
                    red: 0,
                    green: 0,
                    blue: 0,
                },
                intensity: 0.0,
                fade_ms: 0,
                blackout: false,
            },
            LightingCue {
                script_block_id: "cue-c".to_owned(),
                label: "Red".to_owned(),
                color: RgbColor {
                    red: 200,
                    green: 100,
                    blue: 40,
                },
                intensity: 1.0,
                fade_ms: 1_000,
                blackout: false,
            },
        ];

        stage_map.blocking_cues = vec![
            BlockingCue {
                script_block_id: "cue-a".to_owned(),
                actor_positions: vec![ActorPosition {
                    actor: "ELENA".to_owned(),
                    x: 0.0,
                    y: 0.0,
                    color: Some(RgbColor {
                        red: 10,
                        green: 20,
                        blue: 30,
                    }),
                    facing_deg: Some(45.0),
                }],
                transition_ms: 0,
                clear_stage: false,
            },
            BlockingCue {
                script_block_id: "cue-c".to_owned(),
                actor_positions: vec![ActorPosition {
                    actor: "ELENA".to_owned(),
                    x: 10.0,
                    y: 20.0,
                    color: None,
                    facing_deg: None,
                }],
                transition_ms: 1_000,
                clear_stage: false,
            },
        ];

        let runtime = resolve(&stage_map, &ids(), &[0, 1_000, 2_000], Some("cue-c"), 2_500);

        let lighting = runtime.lighting.expect("lighting should resolve");

        assert_eq!(lighting.color.red, 100);
        assert_eq!(lighting.color.green, 50);
        assert_eq!(lighting.color.blue, 20);
        assert!((lighting.intensity - 0.5).abs() < f32::EPSILON);

        assert_eq!(runtime.actors[0].x, 5.0);
        assert_eq!(runtime.actors[0].y, 10.0);
        assert_eq!(runtime.actors[0].color.red, 10);
        assert_eq!(runtime.actors[0].facing_deg, 45.0);
    }

    #[test]
    fn runtime_state_round_trips_through_snapshot_json() {
        let runtime = RuntimeStageState {
            lighting: Some(RuntimeLighting {
                source_script_block_id: "cue-a".to_owned(),
                label: "Blue State".to_owned(),
                color: RgbColor {
                    red: 20,
                    green: 60,
                    blue: 180,
                },
                intensity: 0.6,
                blackout: false,
                fade_progress: 0.5,
            }),
            actors: vec![RuntimeActor {
                source_script_block_id: "cue-a".to_owned(),
                actor: "ELENA".to_owned(),
                x: 8.0,
                y: 12.0,
                color: RgbColor {
                    red: 90,
                    green: 210,
                    blue: 130,
                },
                facing_deg: 45.0,
            }],
            stage_cleared: false,
        };

        let serialized = serde_json::to_string(&runtime).expect("runtime state should serialize");
        let reloaded: RuntimeStageState =
            serde_json::from_str(&serialized).expect("runtime state should deserialize");

        assert_eq!(reloaded.actors.len(), 1);
        assert_eq!(reloaded.actors[0].actor, "ELENA");
        assert_eq!(
            reloaded
                .lighting
                .as_ref()
                .map(|lighting| lighting.label.as_str()),
            Some("Blue State")
        );
    }

    #[test]
    fn blackout_and_clear_stage_cancel_carried_state() {
        let mut stage_map = stage_map();

        stage_map.lighting_cues.push(LightingCue {
            script_block_id: "cue-a".to_owned(),
            label: "Blackout".to_owned(),
            color: RgbColor {
                red: 0,
                green: 0,
                blue: 0,
            },
            intensity: 0.0,
            fade_ms: 0,
            blackout: true,
        });

        stage_map.blocking_cues.push(BlockingCue {
            script_block_id: "cue-a".to_owned(),
            actor_positions: Vec::new(),
            transition_ms: 0,
            clear_stage: true,
        });

        let runtime = resolve(
            &stage_map,
            &ids(),
            &[0, 1_000, 2_000],
            Some("dialogue-b"),
            1_500,
        );

        assert!(runtime.lighting.expect("blackout should resolve").blackout);
        assert!(runtime.stage_cleared);
        assert!(runtime.actors.is_empty());
    }
}
