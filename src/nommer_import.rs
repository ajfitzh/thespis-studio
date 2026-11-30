//! Pure normalization of Theater-Script-Nommer artifacts into Thespis scripts.

use crate::script::{
    NommerAlignmentProvenance, NommerBoundingBox, NommerProvenance, NommerReviewProvenance,
    PlaybackLink, ScriptBlock, ScriptBlockKind, ScriptDocument,
};
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use zip::ZipArchive;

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

#[derive(Debug, Clone)]
pub struct NommerHandoffPackage {
    pub handoff_dir: PathBuf,
    pub manifest: HandoffManifest,
    pub decisions: MappingDecisionManifest,
    pub inventory: IntegrityInventory,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HandoffManifest {
    pub schema_version: u32,
    pub handoff_id: String,
    pub show: HandoffShow,
    pub mapping_decisions: HandoffFileReference,
    pub artifact_integrity_inventory: HandoffFileReference,
    pub musicxml_contexts: MusicXmlContexts,

    #[serde(default)]
    pub prohibited_inferences: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HandoffShow {
    pub slug: String,
    pub nommer_input_hash: String,
    pub source_run_dir: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HandoffFileReference {
    pub path: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MusicXmlContexts {
    pub integration_mode: String,

    #[serde(default)]
    pub accepted_contexts: Vec<AcceptedMusicXmlContext>,

    #[serde(default)]
    pub deferred_contexts: Vec<DeferredMusicXmlContext>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AcceptedMusicXmlContext {
    pub candidate_id: String,
    pub source_pdf_page: usize,
    pub status: String,
    pub eligible_for_thespis_project_generation: bool,
    pub musicxml_asset: MusicXmlAsset,
    pub score_aggregate: ScoreAggregate,

    #[serde(default)]
    pub caveat: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeferredMusicXmlContext {
    pub candidate_id: String,
    pub source_pdf_page: usize,
    pub status: String,
    pub eligible_for_thespis_project_generation: bool,
    pub reason: String,
    pub caveat: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MusicXmlAsset {
    pub source_path: String,
    pub sha256: String,
    pub bytes: u64,

    #[serde(default)]
    pub internal_musicxml_members: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ScoreAggregate {
    pub id: String,
    pub title: String,
    pub measure_count: usize,

    #[serde(default)]
    pub part_ids: Vec<String>,

    #[serde(default)]
    pub tempo: Option<String>,

    #[serde(default)]
    pub key: Option<String>,

    #[serde(default)]
    pub time: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct IntegrityInventory {
    pub schema_version: u32,
    pub show: String,
    pub source_run_dir: String,

    #[serde(default)]
    pub source_artifacts: Vec<IntegrityArtifact>,

    #[serde(default)]
    pub validated_musicxml_assets: Vec<IntegrityMusicXmlAsset>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct IntegrityArtifact {
    pub logical_name: String,
    pub source_path: String,
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct IntegrityMusicXmlAsset {
    pub candidate_id: String,
    pub source_path: String,
    pub sha256: String,
    pub bytes: u64,
    pub source_pdf_page: usize,
    pub status: String,

    #[serde(default)]
    pub internal_musicxml_members: Vec<String>,
}

pub fn load_verified_handoff(handoff_dir: impl AsRef<Path>) -> Result<NommerHandoffPackage> {
    let handoff_dir = handoff_dir.as_ref();

    if !handoff_dir.is_dir() {
        bail!(
            "Nommer handoff directory does not exist: {}",
            handoff_dir.display()
        )
    }

    let manifest_path = handoff_dir.join("handoff-manifest.json");

    let manifest: HandoffManifest = read_json_file(&manifest_path).with_context(|| {
        format!(
            "could not load handoff manifest {}",
            manifest_path.display()
        )
    })?;

    if manifest.schema_version != 1 {
        bail!(
            "unsupported Nommer handoff schema {}; expected 1",
            manifest.schema_version
        )
    }

    if manifest.handoff_id.trim().is_empty() {
        bail!("Nommer handoff ID must not be empty")
    }

    if manifest.show.slug.trim().is_empty() {
        bail!("Nommer handoff show slug must not be empty")
    }

    let decisions_path = resolve_handoff_reference(handoff_dir, &manifest.mapping_decisions.path)?;

    verify_file_integrity(
        &decisions_path,
        None,
        &manifest.mapping_decisions.sha256,
        "mapping-decisions manifest reference",
    )?;

    let inventory_path =
        resolve_handoff_reference(handoff_dir, &manifest.artifact_integrity_inventory.path)?;

    verify_file_integrity(
        &inventory_path,
        None,
        &manifest.artifact_integrity_inventory.sha256,
        "integrity-inventory manifest reference",
    )?;

    let decisions: MappingDecisionManifest =
        read_json_file(&decisions_path).with_context(|| {
            format!(
                "could not load mapping decisions {}",
                decisions_path.display()
            )
        })?;

    let inventory: IntegrityInventory = read_json_file(&inventory_path).with_context(|| {
        format!(
            "could not load integrity inventory {}",
            inventory_path.display()
        )
    })?;

    validate_handoff_consistency(&manifest, &decisions, &inventory)?;
    verify_inventory_artifacts(&inventory)?;
    verify_accepted_musicxml_contexts(&manifest, &inventory)?;

    Ok(NommerHandoffPackage {
        handoff_dir: handoff_dir.to_path_buf(),
        manifest,
        decisions,
        inventory,
    })
}

fn validate_handoff_consistency(
    manifest: &HandoffManifest,
    decisions: &MappingDecisionManifest,
    inventory: &IntegrityInventory,
) -> Result<()> {
    if decisions.schema_version != 1 {
        bail!(
            "unsupported Nommer mapping-decision schema {}; expected 1",
            decisions.schema_version
        )
    }

    if inventory.schema_version != 1 {
        bail!(
            "unsupported Nommer integrity-inventory schema {}; expected 1",
            inventory.schema_version
        )
    }

    if decisions.show != manifest.show.slug {
        bail!(
            "mapping-decision show {} does not match handoff show {}",
            decisions.show,
            manifest.show.slug
        )
    }

    if inventory.show != manifest.show.slug {
        bail!(
            "integrity-inventory show {} does not match handoff show {}",
            inventory.show,
            manifest.show.slug
        )
    }

    if decisions.source_run_dir != manifest.show.source_run_dir {
        bail!("mapping-decision source_run_dir does not match handoff manifest")
    }

    if inventory.source_run_dir != manifest.show.source_run_dir {
        bail!("integrity-inventory source_run_dir does not match handoff manifest")
    }

    if manifest.musicxml_contexts.integration_mode != "provisional_page_scoped" {
        bail!(
            "unsupported Nommer integration mode {}; expected provisional_page_scoped",
            manifest.musicxml_contexts.integration_mode
        )
    }

    let mut decision_block_ids = BTreeSet::new();

    for decision in &decisions.decisions {
        if decision.block_id.trim().is_empty() {
            bail!("mapping decision block_id must not be empty")
        }

        if !decision_block_ids.insert(decision.block_id.as_str()) {
            bail!(
                "mapping decisions contain duplicate decision for block {}",
                decision.block_id
            )
        }

        if decision.score_aggregate_id.trim().is_empty()
            || decision.score_aggregate_title.trim().is_empty()
        {
            bail!(
                "mapping decision {} must include aggregate ID and title",
                decision.block_id
            )
        }
    }

    Ok(())
}

fn verify_inventory_artifacts(inventory: &IntegrityInventory) -> Result<()> {
    for artifact in &inventory.source_artifacts {
        verify_file_integrity(
            Path::new(&artifact.source_path),
            Some(artifact.bytes),
            &artifact.sha256,
            &artifact.logical_name,
        )?;
    }

    Ok(())
}

fn verify_accepted_musicxml_contexts(
    manifest: &HandoffManifest,
    inventory: &IntegrityInventory,
) -> Result<()> {
    let inventory_assets = inventory
        .validated_musicxml_assets
        .iter()
        .map(|asset| (asset.candidate_id.as_str(), asset))
        .collect::<BTreeMap<_, _>>();

    let mut candidate_ids = BTreeSet::new();

    for context in &manifest.musicxml_contexts.accepted_contexts {
        if !context.eligible_for_thespis_project_generation {
            bail!(
                "accepted MusicXML context {} is not eligible for Thespis project generation",
                context.candidate_id
            )
        }

        if !candidate_ids.insert(context.candidate_id.as_str()) {
            bail!(
                "handoff manifest contains duplicate accepted MusicXML candidate {}",
                context.candidate_id
            )
        }

        if context.score_aggregate.id != context.candidate_id {
            bail!(
                "accepted MusicXML context {} aggregate ID does not match candidate ID {}",
                context.score_aggregate.id,
                context.candidate_id
            )
        }

        let inventory_asset = inventory_assets
            .get(context.candidate_id.as_str())
            .with_context(|| {
                format!(
                    "accepted MusicXML candidate {} is absent from integrity inventory",
                    context.candidate_id
                )
            })?;

        if inventory_asset.source_path != context.musicxml_asset.source_path
            || inventory_asset.sha256 != context.musicxml_asset.sha256
            || inventory_asset.bytes != context.musicxml_asset.bytes
        {
            bail!(
                "accepted MusicXML candidate {} differs between handoff manifest and integrity inventory",
                context.candidate_id
            )
        }

        verify_file_integrity(
            Path::new(&context.musicxml_asset.source_path),
            Some(context.musicxml_asset.bytes),
            &context.musicxml_asset.sha256,
            &context.candidate_id,
        )?;

        verify_mxl_members(
            Path::new(&context.musicxml_asset.source_path),
            &context.musicxml_asset.internal_musicxml_members,
            &context.candidate_id,
        )?;
    }

    Ok(())
}

fn resolve_handoff_reference(handoff_dir: &Path, value: &str) -> Result<PathBuf> {
    let reference = Path::new(value);

    if reference.is_absolute() {
        return Ok(reference.to_path_buf());
    }

    if reference
        .components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        bail!("handoff reference must not contain parent-directory traversal: {value}")
    }

    Ok(handoff_dir.join(reference))
}

fn read_json_file<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T> {
    let source =
        fs::read_to_string(path).with_context(|| format!("could not read {}", path.display()))?;

    serde_json::from_str(&source)
        .with_context(|| format!("JSON document is invalid: {}", path.display()))
}

fn verify_file_integrity(
    path: &Path,
    expected_bytes: Option<u64>,
    expected_sha256: &str,
    description: &str,
) -> Result<()> {
    let metadata = fs::metadata(path)
        .with_context(|| format!("{description} does not exist: {}", path.display()))?;

    if !metadata.is_file() {
        bail!("{description} is not a regular file: {}", path.display())
    }

    if let Some(expected_bytes) = expected_bytes {
        if metadata.len() != expected_bytes {
            bail!(
                "{description} byte count {} does not match expected {} for {}",
                metadata.len(),
                expected_bytes,
                path.display()
            )
        }
    }

    let actual_sha256 = sha256_file(path)?;

    if actual_sha256 != expected_sha256 {
        bail!(
            "{description} SHA-256 mismatch for {}: expected {}, got {}",
            path.display(),
            expected_sha256,
            actual_sha256
        )
    }

    Ok(())
}

fn sha256_file(path: &Path) -> Result<String> {
    let output = Command::new("sha256sum")
        .arg(path)
        .output()
        .with_context(|| format!("could not execute sha256sum for {}", path.display()))?;

    if !output.status.success() {
        bail!(
            "sha256sum failed for {}: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        )
    }

    let stdout = String::from_utf8(output.stdout).context("sha256sum returned non-UTF-8 output")?;

    stdout
        .split_whitespace()
        .next()
        .map(str::to_owned)
        .context("sha256sum returned no digest")
}

fn verify_mxl_members(path: &Path, expected_members: &[String], candidate_id: &str) -> Result<()> {
    if expected_members.is_empty() {
        bail!(
            "accepted MusicXML candidate {candidate_id} has no expected internal MusicXML members"
        )
    }

    let file =
        fs::File::open(path).with_context(|| format!("could not open MXL {}", path.display()))?;

    let mut archive = ZipArchive::new(file)
        .with_context(|| format!("MXL is not a readable ZIP archive: {}", path.display()))?;

    for expected_member in expected_members {
        archive.by_name(expected_member).with_context(|| {
            format!(
                "MXL {} for candidate {candidate_id} is missing expected member {expected_member}",
                path.display()
            )
        })?;
    }

    Ok(())
}

#[cfg(test)]
mod handoff_tests {
    use super::*;

    #[test]
    fn resolves_relative_handoff_references_within_handoff_directory() {
        let handoff_dir = Path::new("/tmp/nommer-handoff");
        let resolved = resolve_handoff_reference(handoff_dir, "mapping-decisions.json")
            .expect("relative reference should resolve");

        assert_eq!(
            resolved,
            PathBuf::from("/tmp/nommer-handoff/mapping-decisions.json")
        );
    }

    #[test]
    fn rejects_parent_directory_handoff_reference() {
        let error = resolve_handoff_reference(
            Path::new("/tmp/nommer-handoff"),
            "../mapping-decisions.json",
        )
        .expect_err("parent-directory traversal must fail");

        assert!(error.to_string().contains("parent-directory traversal"));
    }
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
