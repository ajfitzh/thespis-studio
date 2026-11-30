//! Pure normalization of Theater-Script-Nommer artifacts into Thespis scripts.

use crate::script::{
    NommerAlignmentProvenance, NommerBoundingBox, NommerProvenance, NommerReviewProvenance,
    PlaybackLink, ScriptBlock, ScriptBlockKind, ScriptDocument,
};
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Deserialize)]
pub struct Pass3Document {
    pub input_hash: String,
    pub blocks: Vec<NommerBlock>,

    #[serde(default)]
    pub songs: Vec<NommerSongSpan>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NommerBlock {
    pub id: String,
    pub line: NommerLine,
    pub block_type: String,
    pub confidence: f32,

    #[serde(default)]
    pub delivery_mode: Option<String>,

    #[serde(default)]
    pub song_context: Option<String>,

    #[serde(default)]
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NommerLine {
    pub id: String,
    pub source_page: usize,
    pub line_idx: usize,
    pub text: String,
    pub bbox: NommerBoundingBox,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NommerSongSpan {
    pub title: String,
    pub start_block: usize,
    pub end_block: usize,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Pass4Document {
    pub input_hash: String,

    #[serde(default)]
    pub movements: Vec<NommerMovement>,

    #[serde(default)]
    pub alignments: Vec<NommerAlignment>,

    #[serde(default)]
    pub review_queue: Vec<NommerReviewItem>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NommerMovement {
    pub id: String,
    pub title: String,
    pub measures: usize,

    #[serde(default)]
    pub is_score_aggregate: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NommerAlignment {
    pub block_id: String,
    pub target: String,
    pub confidence: f32,
    pub rationale: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NommerReviewItem {
    pub block_id: String,
    pub text: String,
    pub confidence: f32,
    pub reason: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MappingDecisionManifest {
    pub schema_version: u32,
    pub show: String,
    pub source_run_dir: String,

    #[serde(default)]
    pub decisions: Vec<MappingDecision>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MappingDecision {
    pub block_id: String,
    pub decision: MappingDecisionKind,
    pub score_aggregate_id: String,
    pub score_aggregate_title: String,
    pub review_note: String,
    pub nommer_alignment_evidence: NommerAlignmentEvidence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MappingDecisionKind {
    Accepted,
    Rejected,
    Deferred,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NommerAlignmentEvidence {
    pub confidence: f32,
    pub rationale: String,
    pub source_target_title: String,
}

pub fn parse_pass3(source: &str) -> Result<Pass3Document> {
    serde_json::from_str(source).context("Nommer pass-03-disambiguated JSON is invalid")
}

pub fn parse_pass4(source: &str) -> Result<Pass4Document> {
    serde_json::from_str(source).context("Nommer pass-04-aligned JSON is invalid")
}

pub fn parse_mapping_decisions(source: &str) -> Result<MappingDecisionManifest> {
    let manifest: MappingDecisionManifest =
        serde_json::from_str(source).context("Nommer mapping-decisions JSON is invalid")?;

    if manifest.schema_version != 1 {
        bail!(
            "unsupported Nommer mapping-decision schema {}; expected 1",
            manifest.schema_version
        )
    }

    if manifest.show.trim().is_empty() {
        bail!("Nommer mapping-decision show must not be empty")
    }

    if manifest.source_run_dir.trim().is_empty() {
        bail!("Nommer mapping-decision source_run_dir must not be empty")
    }

    Ok(manifest)
}

pub fn normalize_page_scoped_script(
    show_title: &str,
    score_aggregate_id: &str,
    pass3: &Pass3Document,
    pass4: &Pass4Document,
    review_queue: &[NommerReviewItem],
    decisions: &MappingDecisionManifest,
) -> Result<ScriptDocument> {
    if pass3.input_hash != pass4.input_hash {
        bail!(
            "Nommer Pass 3 input hash {} does not match Pass 4 input hash {}",
            pass3.input_hash,
            pass4.input_hash
        )
    }

    let movement = pass4
        .movements
        .iter()
        .find(|movement| movement.id == score_aggregate_id)
        .with_context(|| {
            format!("accepted mapping references unknown score aggregate {score_aggregate_id}")
        })?;

    if !movement.is_score_aggregate {
        bail!("score aggregate {score_aggregate_id} is not marked as a score aggregate")
    }

    let review_by_block_id = review_queue
        .iter()
        .map(|item| (item.block_id.as_str(), item))
        .collect::<BTreeMap<_, _>>();

    let mut accepted_by_block_id = BTreeMap::new();

    for decision in &decisions.decisions {
        if decision.decision != MappingDecisionKind::Accepted {
            continue;
        }

        if decision.score_aggregate_id != score_aggregate_id {
            continue;
        }

        if decision.score_aggregate_title != movement.title {
            bail!(
                "accepted mapping {} title {} does not match score aggregate title {}",
                decision.block_id,
                decision.score_aggregate_title,
                movement.title
            )
        }

        if accepted_by_block_id
            .insert(decision.block_id.as_str(), decision)
            .is_some()
        {
            bail!(
                "mapping decisions contain duplicate accepted block {} for aggregate {}",
                decision.block_id,
                score_aggregate_id
            )
        }
    }

    if accepted_by_block_id.is_empty() {
        bail!(
            "mapping decisions contain no accepted blocks for score aggregate {score_aggregate_id}"
        )
    }

    let mut blocks = Vec::new();

    for source_block in &pass3.blocks {
        let Some(decision) = accepted_by_block_id.get(source_block.id.as_str()) else {
            continue;
        };

        let source_alignment = pass4
            .alignments
            .iter()
            .find(|alignment| {
                alignment.block_id == source_block.id
                    && alignment.target == decision.score_aggregate_title
            })
            .with_context(|| {
                format!(
                    "accepted mapping {} has no matching Pass 4 alignment for {}",
                    source_block.id, decision.score_aggregate_title
                )
            })?;

        if source_alignment.confidence != decision.nommer_alignment_evidence.confidence {
            bail!(
                "accepted mapping {} confidence differs from Pass 4 alignment evidence",
                source_block.id
            )
        }

        if source_alignment.rationale != decision.nommer_alignment_evidence.rationale {
            bail!(
                "accepted mapping {} rationale differs from Pass 4 alignment evidence",
                source_block.id
            )
        }

        let review = review_by_block_id
            .get(source_block.id.as_str())
            .map(|item| NommerReviewProvenance {
                confidence: item.confidence,
                reason: item.reason.clone(),
            });

        blocks.push(ScriptBlock {
            id: source_block.id.clone(),
            kind: normalize_block_kind(
                &source_block.block_type,
                source_block.delivery_mode.as_deref(),
            ),
            character: None,
            text: source_block.line.text.clone(),
            cue_audio_path: None,
            playback_link: PlaybackLink::default(),
            nommer: Some(NommerProvenance {
                input_hash: pass3.input_hash.clone(),
                original_block_type: source_block.block_type.clone(),
                delivery_mode: source_block.delivery_mode.clone(),
                confidence: source_block.confidence,
                source_page: source_block.line.source_page,
                line_idx: source_block.line.line_idx,
                bbox: source_block.line.bbox.clone(),
                song_context: source_block.song_context.clone(),
                notes: source_block.notes.clone(),
                alignment: Some(NommerAlignmentProvenance {
                    target: source_alignment.target.clone(),
                    confidence: source_alignment.confidence,
                    rationale: source_alignment.rationale.clone(),
                }),
                review,
            }),
        });
    }

    let expected = accepted_by_block_id
        .keys()
        .copied()
        .collect::<BTreeSet<_>>();

    let actual = blocks
        .iter()
        .map(|block| block.id.as_str())
        .collect::<BTreeSet<_>>();

    if actual != expected {
        let missing = expected.difference(&actual).copied().collect::<Vec<_>>();

        bail!(
            "accepted mappings referenced Nommer block IDs missing from Pass 3: {}",
            missing.join(", ")
        )
    }

    Ok(ScriptDocument {
        title: format!("{show_title} — {}", movement.title),
        characters: Vec::new(),
        backing_audio_path: None,
        blocks,
        source_path: None,
        runtime_soundfont_path: None,
        runtime_project_path: None,
        runtime_selected_block_id: None,
        runtime_stage_map: None,
    })
}

fn normalize_block_kind(block_type: &str, delivery_mode: Option<&str>) -> ScriptBlockKind {
    match delivery_mode {
        Some("Sung") => ScriptBlockKind::Lyric,
        Some("Underscore") => ScriptBlockKind::UnderscoreMarker,
        _ => match block_type {
            "Dialogue" | "CharacterCue" => ScriptBlockKind::Dialogue,
            "Lyric" => ScriptBlockKind::Lyric,
            "SongHeader" => ScriptBlockKind::SongHeader,
            "MusicCue" => ScriptBlockKind::MusicCue,
            "UnderscoreMarker" => ScriptBlockKind::UnderscoreMarker,
            "VampMarker" => ScriptBlockKind::VampMarker,
            _ => ScriptBlockKind::StageDirection,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASS3: &str = r#"
    {
      "input_hash": "input-hash",
      "blocks": [
        {
          "id": "p48-l65",
          "line": {
            "id": "p48-l65",
            "source_page": 48,
            "line_idx": 65,
            "text": "Example lyric line.",
            "bbox": { "x": 1.0, "y": 2.0, "w": 3.0, "h": 4.0 }
          },
          "block_type": "Lyric",
          "confidence": 1.0,
          "delivery_mode": "Sung",
          "song_context": "Example Song",
          "notes": ["reviewed"]
        },
        {
          "id": "p49-l1",
          "line": {
            "id": "p49-l1",
            "source_page": 49,
            "line_idx": 1,
            "text": "Unaccepted source line.",
            "bbox": { "x": 5.0, "y": 6.0, "w": 7.0, "h": 8.0 }
          },
          "block_type": "Dialogue",
          "confidence": 0.57,
          "delivery_mode": "Spoken",
          "notes": []
        }
      ],
      "songs": []
    }
    "#;

    const PASS4: &str = r#"
    {
      "input_hash": "input-hash",
      "movements": [
        {
          "id": "omr-score-page-139",
          "title": "OMR score page-139",
          "measures": 24,
          "is_score_aggregate": true
        }
      ],
      "alignments": [
        {
          "block_id": "p48-l65",
          "target": "OMR score page-139",
          "confidence": 1.0,
          "rationale": "reviewed alignment"
        }
      ],
      "review_queue": []
    }
    "#;

    const DECISIONS: &str = r#"
    {
      "schema_version": 1,
      "show": "fiddler",
      "source_run_dir": "/example/run",
      "decisions": [
        {
          "block_id": "p48-l65",
          "decision": "accepted",
          "score_aggregate_id": "omr-score-page-139",
          "score_aggregate_title": "OMR score page-139",
          "review_note": "accepted",
          "nommer_alignment_evidence": {
            "confidence": 1.0,
            "rationale": "reviewed alignment",
            "source_target_title": "OMR score page-139"
          }
        }
      ]
    }
    "#;

    #[test]
    fn normalizes_only_reviewed_page_scoped_blocks_with_provenance() {
        let pass3 = parse_pass3(PASS3).expect("Pass 3 should parse");
        let pass4 = parse_pass4(PASS4).expect("Pass 4 should parse");
        let decisions = parse_mapping_decisions(DECISIONS).expect("decisions should parse");

        let script = normalize_page_scoped_script(
            "Fiddler",
            "omr-score-page-139",
            &pass3,
            &pass4,
            &[],
            &decisions,
        )
        .expect("accepted page project should normalize");

        assert_eq!(script.blocks.len(), 1);
        assert_eq!(script.blocks[0].id, "p48-l65");
        assert_eq!(script.blocks[0].kind, ScriptBlockKind::Lyric);

        let metadata = script.blocks[0]
            .nommer
            .as_ref()
            .expect("Nommer provenance should be present");

        assert_eq!(metadata.source_page, 48);
        assert_eq!(metadata.line_idx, 65);
        assert_eq!(metadata.delivery_mode.as_deref(), Some("Sung"));
        assert_eq!(
            metadata
                .alignment
                .as_ref()
                .map(|value| value.target.as_str()),
            Some("OMR score page-139")
        );
    }

    #[test]
    fn rejects_duplicate_accepted_mapping_decisions() {
        let pass3 = parse_pass3(PASS3).expect("Pass 3 should parse");
        let pass4 = parse_pass4(PASS4).expect("Pass 4 should parse");
        let mut decisions = parse_mapping_decisions(DECISIONS).expect("decisions should parse");

        decisions.decisions.push(decisions.decisions[0].clone());

        let error = normalize_page_scoped_script(
            "Fiddler",
            "omr-score-page-139",
            &pass3,
            &pass4,
            &[],
            &decisions,
        )
        .expect_err("duplicate accepted mapping must fail");

        assert!(error.to_string().contains("duplicate accepted block"));
    }
}
