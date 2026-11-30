//! Pure normalization of Theater-Script-Nommer artifacts into Thespis scripts.

use crate::{
    project::{self, RehearsalProject, PROJECT_SCHEMA_VERSION},
    script::{
        self, NommerAlignmentProvenance, NommerBoundingBox, NommerProvenance,
        NommerReviewProvenance, PlaybackLink, ScriptBlock, ScriptBlockKind, ScriptDocument,
    },
};
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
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

#[derive(Debug, Clone)]
pub struct NommerOutputGeneration {
    pub output_dir: PathBuf,
    pub projects: Vec<GeneratedNommerProject>,
}

#[derive(Debug, Clone)]
pub struct GeneratedNommerProject {
    pub candidate_id: String,
    pub source_pdf_page: usize,
    pub project_path: PathBuf,
    pub script_path: PathBuf,
    pub musicxml_path: PathBuf,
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

struct GenerationInputs {
    pass3: Pass3Document,
    pass4: Pass4Document,
    review_queue_raw: String,
    review_queue_json: Value,
}

fn load_generation_inputs(package: &NommerHandoffPackage) -> Result<GenerationInputs> {
    let pass3_artifact =
        required_source_artifact(&package.inventory, "pass-03-disambiguated.json")?;
    let pass4_artifact = required_source_artifact(&package.inventory, "pass-04-aligned.json")?;
    let review_artifact = required_source_artifact(&package.inventory, "review-queue.json")?;

    let pass3_source = read_verified_source_artifact(pass3_artifact)?;
    let pass4_source = read_verified_source_artifact(pass4_artifact)?;
    let review_queue_raw = read_verified_source_artifact(review_artifact)?;

    let pass3 = parse_pass3(&pass3_source)?;
    let pass4 = parse_pass4(&pass4_source)?;
    let review_queue_json: Value =
        serde_json::from_str(&review_queue_raw).context("Nommer review-queue JSON is invalid")?;

    if pass3.input_hash != package.manifest.show.nommer_input_hash {
        bail!(
            "Nommer Pass 3 input hash {} does not match handoff input hash {}",
            pass3.input_hash,
            package.manifest.show.nommer_input_hash
        )
    }

    if pass4.input_hash != package.manifest.show.nommer_input_hash {
        bail!(
            "Nommer Pass 4 input hash {} does not match handoff input hash {}",
            pass4.input_hash,
            package.manifest.show.nommer_input_hash
        )
    }

    if pass3.input_hash != pass4.input_hash {
        bail!(
            "Nommer Pass 3 input hash {} does not match Pass 4 input hash {}",
            pass3.input_hash,
            pass4.input_hash
        )
    }

    Ok(GenerationInputs {
        pass3,
        pass4,
        review_queue_raw,
        review_queue_json,
    })
}

fn required_source_artifact<'a>(
    inventory: &'a IntegrityInventory,
    logical_name: &str,
) -> Result<&'a IntegrityArtifact> {
    let matches = inventory
        .source_artifacts
        .iter()
        .filter(|artifact| artifact.logical_name == logical_name)
        .collect::<Vec<_>>();

    match matches.as_slice() {
        [artifact] => Ok(*artifact),
        [] => bail!("integrity inventory is missing required source artifact {logical_name}"),
        _ => bail!("integrity inventory contains duplicate source artifacts named {logical_name}"),
    }
}

fn read_verified_source_artifact(artifact: &IntegrityArtifact) -> Result<String> {
    let path = Path::new(&artifact.source_path);

    verify_file_integrity(
        path,
        Some(artifact.bytes),
        &artifact.sha256,
        &artifact.logical_name,
    )?;

    fs::read_to_string(path)
        .with_context(|| format!("could not read verified source artifact {}", path.display()))
}

fn index_review_queue(
    review_queue: &[NommerReviewItem],
) -> Result<BTreeMap<&str, &NommerReviewItem>> {
    let mut review_by_block_id = BTreeMap::new();

    for item in review_queue {
        if item.block_id.trim().is_empty() {
            bail!("Nommer review-queue item block_id must not be empty")
        }

        if review_by_block_id
            .insert(item.block_id.as_str(), item)
            .is_some()
        {
            bail!(
                "Nommer review queue contains duplicate block ID {}",
                item.block_id
            )
        }
    }

    Ok(review_by_block_id)
}

fn normalized_delivery_mode(source_block: &NommerBlock) -> Result<String> {
    match source_block.delivery_mode.as_deref() {
        None => Ok("Unknown".to_owned()),
        Some("Spoken" | "Sung" | "Underscore" | "SpokenOverMusic" | "Unknown") => Ok(source_block
            .delivery_mode
            .clone()
            .expect("recognized delivery mode must be present")),
        Some(delivery_mode) => bail!(
            "Nommer block {} has unsupported delivery_mode {}",
            source_block.id,
            delivery_mode
        ),
    }
}

fn validate_delivery_mode(source_block: &NommerBlock) -> Result<()> {
    normalized_delivery_mode(source_block).map(|_| ())
}

/// Generates an atomic, page-scoped Thespis import from a verified Nommer
/// handoff. This function has no CLI concerns.
pub fn generate_page_scoped_output(
    handoff_dir: impl AsRef<Path>,
    output_dir: impl AsRef<Path>,
) -> Result<NommerOutputGeneration> {
    let package = load_verified_handoff(handoff_dir)?;
    generate_page_scoped_output_from_verified_handoff(&package, output_dir)
}

pub fn generate_page_scoped_output_from_verified_handoff(
    package: &NommerHandoffPackage,
    output_dir: impl AsRef<Path>,
) -> Result<NommerOutputGeneration> {
    let output_dir = absolute_path(output_dir.as_ref())?;

    if output_dir.exists() {
        bail!(
            "Nommer import output directory already exists: {}",
            output_dir.display()
        )
    }

    let manifest_path = package.handoff_dir.join("handoff-manifest.json");
    let manifest_sha256 = sha256_file(&manifest_path).with_context(|| {
        format!(
            "could not calculate handoff manifest SHA-256 for {}",
            manifest_path.display()
        )
    })?;

    let inputs = load_generation_inputs(package)?;
    let temporary_dir = create_sibling_temporary_directory(&output_dir)?;

    let generated_projects = match write_page_scoped_output(
        package,
        &inputs,
        &manifest_sha256,
        &temporary_dir,
        &output_dir,
    ) {
        Ok(projects) => projects,
        Err(error) => {
            let _ = fs::remove_dir_all(&temporary_dir);
            return Err(error);
        }
    };

    if let Err(error) = validate_generated_output(
        package,
        &inputs,
        &temporary_dir,
        &output_dir,
        &generated_projects,
    ) {
        let _ = fs::remove_dir_all(&temporary_dir);
        return Err(error);
    }

    if let Err(error) = fs::rename(&temporary_dir, &output_dir).with_context(|| {
        format!(
            "could not atomically publish Nommer import output {}",
            output_dir.display()
        )
    }) {
        let _ = fs::remove_dir_all(&temporary_dir);
        return Err(error);
    }

    Ok(NommerOutputGeneration {
        output_dir,
        projects: generated_projects,
    })
}

fn write_page_scoped_output(
    package: &NommerHandoffPackage,
    inputs: &GenerationInputs,
    manifest_sha256: &str,
    temporary_dir: &Path,
    final_output_dir: &Path,
) -> Result<Vec<GeneratedNommerProject>> {
    let core_dir = temporary_dir.join("core-script");
    fs::create_dir_all(&core_dir)
        .with_context(|| format!("could not create {}", core_dir.display()))?;

    let core_script = normalize_core_script(
        &package.manifest.show.slug,
        &inputs.pass3,
        &inputs.pass4.review_queue,
    )?;
    script::save_file(&core_script, core_dir.join("script.json"))?;

    write_json_file(
        &core_dir.join("provenance.json"),
        &json!({
            "schema_version": 1,
            "scope": "core_script",
            "handoff": handoff_provenance_json(package, manifest_sha256),
            "source_artifacts": source_artifacts_json(&package.inventory),
            "prohibited_inferences": package.manifest.prohibited_inferences.clone(),
            "notes": [
                "Core script blocks retain Nommer provenance but do not assert MusicXML alignment.",
                "Accepted page-scoped alignments are emitted only in their corresponding music-page project."
            ]
        }),
    )?;

    let review_queue_path = temporary_dir.join("nommer-review-queue.json");
    fs::write(&review_queue_path, &inputs.review_queue_raw).with_context(|| {
        format!(
            "could not write Nommer review-queue sidecar {}",
            review_queue_path.display()
        )
    })?;
    validate_json_file(&review_queue_path)?;

    let mut seen_pages = BTreeSet::new();
    let mut generated_projects = Vec::new();
    let mut music_index_entries = Vec::new();

    for context in &package.manifest.musicxml_contexts.accepted_contexts {
        if !seen_pages.insert(context.source_pdf_page) {
            bail!(
                "accepted MusicXML contexts contain duplicate source page {}",
                context.source_pdf_page
            )
        }

        let page_directory_name = format!("music-page-{}", context.source_pdf_page);
        let temporary_page_dir = temporary_dir.join(&page_directory_name);
        let final_page_dir = final_output_dir.join(&page_directory_name);
        let temporary_musicxml_dir = temporary_page_dir.join("musicxml");
        let final_musicxml_dir = final_page_dir.join("musicxml");

        fs::create_dir_all(&temporary_musicxml_dir)
            .with_context(|| format!("could not create {}", temporary_musicxml_dir.display()))?;

        let copied_mxl_name = copy_verified_musicxml_asset(context, &temporary_musicxml_dir)?;
        let final_mxl_path = final_musicxml_dir.join(&copied_mxl_name);

        let page_script = normalize_page_scoped_script(
            &package.manifest.show.slug,
            &context.score_aggregate.id,
            &inputs.pass3,
            &inputs.pass4,
            &inputs.pass4.review_queue,
            &package.decisions,
        )?;
        let temporary_script_path = temporary_page_dir.join("script.json");
        let final_script_path = final_page_dir.join("script.json");
        script::save_file(&page_script, &temporary_script_path)?;

        let project = RehearsalProject {
            schema_version: PROJECT_SCHEMA_VERSION,
            title: page_script.title.clone(),
            musicxml_path: final_mxl_path.clone(),
            script_path: final_script_path.clone(),
            soundfont_path: None,
            backing_audio_path: None,
            reader: Default::default(),
            stage_map: None,
            source_path: None,
        };
        let temporary_project_path = temporary_page_dir.join("rehearsal-project.json");
        let final_project_path = final_page_dir.join("rehearsal-project.json");
        project::save_file(&project, &temporary_project_path)?;

        write_json_file(
            &temporary_page_dir.join("provenance.json"),
            &json!({
                "schema_version": 1,
                "scope": "accepted_provisional_page_scoped_music",
                "handoff": handoff_provenance_json(package, manifest_sha256),
                "candidate_id": context.candidate_id.clone(),
                "source_pdf_page": context.source_pdf_page,
                "status": context.status.clone(),
                "caveat": context.caveat.clone(),
                "score_aggregate": score_aggregate_json(&context.score_aggregate),
                "musicxml": {
                    "copied_output_path": final_mxl_path.display().to_string(),
                    "source_sha256": context.musicxml_asset.sha256.clone(),
                    "source_bytes": context.musicxml_asset.bytes,
                    "internal_musicxml_members": context.musicxml_asset.internal_musicxml_members.clone(),
                },
                "accepted_mapping_decisions": package.decisions.decisions.iter()
                    .filter(|decision| {
                        decision.decision == MappingDecisionKind::Accepted
                            && decision.score_aggregate_id == context.score_aggregate.id
                    })
                    .map(mapping_decision_json)
                    .collect::<Vec<_>>(),
                "prohibited_inferences": package.manifest.prohibited_inferences.clone(),
            }),
        )?;

        music_index_entries.push(json!({
            "candidate_id": context.candidate_id.clone(),
            "source_pdf_page": context.source_pdf_page,
            "status": context.status.clone(),
            "caveat": context.caveat.clone(),
            "score_aggregate": score_aggregate_json(&context.score_aggregate),
            "rehearsal_project": final_project_path.display().to_string(),
            "script": final_script_path.display().to_string(),
            "musicxml": {
                "path": final_mxl_path.display().to_string(),
                "sha256": context.musicxml_asset.sha256.clone(),
                "bytes": context.musicxml_asset.bytes,
                "internal_musicxml_members": context.musicxml_asset.internal_musicxml_members.clone(),
            }
        }));

        generated_projects.push(GeneratedNommerProject {
            candidate_id: context.candidate_id.clone(),
            source_pdf_page: context.source_pdf_page,
            project_path: final_project_path,
            script_path: final_script_path,
            musicxml_path: final_mxl_path,
        });
    }

    write_json_file(
        &temporary_dir.join("music-index.json"),
        &json!({
            "schema_version": 1,
            "integration_mode": package.manifest.musicxml_contexts.integration_mode.clone(),
            "non_combination_statement": "Each accepted MusicXML context is an independent page-scoped project. No cross-page measure, tempo, ordering, or score continuity is asserted.",
            "accepted_contexts": music_index_entries,
            "deferred_contexts": package.manifest.musicxml_contexts.deferred_contexts.iter()
                .map(deferred_context_json)
                .collect::<Vec<_>>(),
        }),
    )?;

    write_json_file(
        &temporary_dir.join("import-report.json"),
        &json!({
            "schema_version": 1,
            "result": "generated",
            "handoff": handoff_provenance_json(package, manifest_sha256),
            "source_artifacts": source_artifacts_json(&package.inventory),
            "accepted_project_count": generated_projects.len(),
            "generated_projects": generated_projects.iter().map(|project| json!({
                "candidate_id": project.candidate_id.clone(),
                "source_pdf_page": project.source_pdf_page,
                "rehearsal_project": project.project_path.display().to_string(),
                "script": project.script_path.display().to_string(),
                "musicxml": project.musicxml_path.display().to_string(),
            })).collect::<Vec<_>>(),
            "mapping_decisions": package.decisions.decisions.iter()
                .map(mapping_decision_json)
                .collect::<Vec<_>>(),
            "deferred_musicxml_contexts": package.manifest.musicxml_contexts.deferred_contexts.iter()
                .map(deferred_context_json)
                .collect::<Vec<_>>(),
            "review_queue_sidecar": {
                "path": final_output_dir.join("nommer-review-queue.json").display().to_string(),
                "validated_json": inputs.review_queue_json.clone(),
            },
            "prohibited_inferences": package.manifest.prohibited_inferences.clone(),
        }),
    )?;

    Ok(generated_projects)
}

fn normalize_core_script(
    show_slug: &str,
    pass3: &Pass3Document,
    review_queue: &[NommerReviewItem],
) -> Result<ScriptDocument> {
    let review_by_block_id = index_review_queue(review_queue)?;
    let mut blocks = Vec::with_capacity(pass3.blocks.len());

    for source_block in &pass3.blocks {
        validate_delivery_mode(source_block)?;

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
                delivery_mode: Some(normalized_delivery_mode(source_block)?),
                confidence: source_block.confidence,
                source_page: source_block.line.source_page,
                line_idx: source_block.line.line_idx,
                bbox: source_block.line.bbox.clone(),
                song_context: source_block.song_context.clone(),
                notes: source_block.notes.clone(),
                alignment: None,
                review: review_by_block_id
                    .get(source_block.id.as_str())
                    .map(|item| NommerReviewProvenance {
                        confidence: item.confidence,
                        reason: item.reason.clone(),
                    }),
            }),
        });
    }

    Ok(ScriptDocument {
        title: format!("{show_slug} — Nommer core script"),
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

fn copy_verified_musicxml_asset(
    context: &AcceptedMusicXmlContext,
    destination_dir: &Path,
) -> Result<String> {
    let source_path = Path::new(&context.musicxml_asset.source_path);
    let file_name = source_path
        .file_name()
        .and_then(|value| value.to_str())
        .context("accepted MusicXML source path has no usable file name")?;

    if Path::new(file_name)
        .extension()
        .and_then(|value| value.to_str())
        != Some("mxl")
    {
        bail!(
            "accepted MusicXML candidate {} source asset is not an .mxl file: {}",
            context.candidate_id,
            source_path.display()
        )
    }

    verify_file_integrity(
        source_path,
        Some(context.musicxml_asset.bytes),
        &context.musicxml_asset.sha256,
        &context.candidate_id,
    )?;
    verify_mxl_members(
        source_path,
        &context.musicxml_asset.internal_musicxml_members,
        &context.candidate_id,
    )?;

    let destination_path = destination_dir.join(file_name);
    fs::copy(source_path, &destination_path).with_context(|| {
        format!(
            "could not copy verified MXL {} to {}",
            source_path.display(),
            destination_path.display()
        )
    })?;

    verify_file_integrity(
        &destination_path,
        Some(context.musicxml_asset.bytes),
        &context.musicxml_asset.sha256,
        &format!("copied {}", context.candidate_id),
    )?;
    verify_mxl_members(
        &destination_path,
        &context.musicxml_asset.internal_musicxml_members,
        &context.candidate_id,
    )?;

    Ok(file_name.to_owned())
}

fn validate_generated_output(
    package: &NommerHandoffPackage,
    inputs: &GenerationInputs,
    temporary_dir: &Path,
    final_output_dir: &Path,
    generated_projects: &[GeneratedNommerProject],
) -> Result<()> {
    let core_script = script::import_file(temporary_dir.join("core-script").join("script.json"))?;

    if core_script.blocks.len() != inputs.pass3.blocks.len() {
        bail!("generated core script does not retain every Pass 3 block")
    }

    validate_json_file(&temporary_dir.join("core-script").join("provenance.json"))?;
    validate_json_file(&temporary_dir.join("import-report.json"))?;
    validate_json_file(&temporary_dir.join("music-index.json"))?;
    validate_json_file(&temporary_dir.join("nommer-review-queue.json"))?;

    if generated_projects.len() != package.manifest.musicxml_contexts.accepted_contexts.len() {
        bail!("generated project count does not match accepted MusicXML context count")
    }

    for context in &package.manifest.musicxml_contexts.accepted_contexts {
        let page_directory_name = format!("music-page-{}", context.source_pdf_page);
        let temporary_page_dir = temporary_dir.join(&page_directory_name);
        let final_page_dir = final_output_dir.join(&page_directory_name);
        let mxl_name = Path::new(&context.musicxml_asset.source_path)
            .file_name()
            .context("accepted MusicXML source path has no file name")?;
        let copied_mxl_path = temporary_page_dir.join("musicxml").join(mxl_name);

        let page_script = script::import_file(temporary_page_dir.join("script.json"))?;
        let expected_blocks = package
            .decisions
            .decisions
            .iter()
            .filter(|decision| {
                decision.decision == MappingDecisionKind::Accepted
                    && decision.score_aggregate_id == context.score_aggregate.id
            })
            .count();

        if page_script.blocks.len() != expected_blocks {
            bail!(
                "generated script for {} contains {} blocks; expected {} accepted mappings",
                context.candidate_id,
                page_script.blocks.len(),
                expected_blocks
            )
        }

        if page_script.blocks.iter().any(|block| {
            block.playback_link.audio_timestamp_ms.is_some()
                || block.playback_link.music_ref.is_some()
                || block.character.is_some()
        }) {
            bail!(
                "generated script for {} contains an inferred timing, measure reference, or character",
                context.candidate_id
            )
        }

        let project = project::import_file(temporary_page_dir.join("rehearsal-project.json"))?;
        let expected_final_mxl_path = final_page_dir.join("musicxml").join(mxl_name);
        let expected_final_script_path = final_page_dir.join("script.json");

        if project.musicxml_path != expected_final_mxl_path
            || project.script_path != expected_final_script_path
        {
            bail!(
                "generated project for {} does not use required absolute final output paths",
                context.candidate_id
            )
        }

        verify_file_integrity(
            &copied_mxl_path,
            Some(context.musicxml_asset.bytes),
            &context.musicxml_asset.sha256,
            &format!("copied {}", context.candidate_id),
        )?;
        verify_mxl_members(
            &copied_mxl_path,
            &context.musicxml_asset.internal_musicxml_members,
            &context.candidate_id,
        )?;
        validate_json_file(&temporary_page_dir.join("provenance.json"))?;
    }

    Ok(())
}

fn write_json_file(path: &Path, value: &Value) -> Result<()> {
    let serialized =
        serde_json::to_string_pretty(value).context("could not serialize generated JSON")?;

    fs::write(path, format!("{serialized}\n"))
        .with_context(|| format!("could not write generated JSON {}", path.display()))
}

fn validate_json_file(path: &Path) -> Result<()> {
    let source =
        fs::read_to_string(path).with_context(|| format!("could not read {}", path.display()))?;
    let _: Value = serde_json::from_str(&source)
        .with_context(|| format!("invalid JSON {}", path.display()))?;
    Ok(())
}

fn absolute_path(path: &Path) -> Result<PathBuf> {
    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }

    std::env::current_dir()
        .context("could not determine current directory for output path")
        .map(|current_dir| current_dir.join(path))
}

fn create_sibling_temporary_directory(output_dir: &Path) -> Result<PathBuf> {
    let parent = output_dir
        .parent()
        .context("Nommer import output directory has no parent")?;
    let output_name = output_dir
        .file_name()
        .and_then(|value| value.to_str())
        .context("Nommer import output directory has no usable name")?;

    fs::create_dir_all(parent)
        .with_context(|| format!("could not create output parent {}", parent.display()))?;

    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .context("system clock is before the Unix epoch")?
        .as_nanos();

    for attempt in 0..100_u32 {
        let candidate = parent.join(format!(
            ".{output_name}.thespis-import-{}-{timestamp}-{attempt}",
            std::process::id()
        ));

        match fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(error).with_context(|| {
                    format!(
                        "could not create temporary Nommer import directory {}",
                        candidate.display()
                    )
                })
            }
        }
    }

    bail!(
        "could not allocate a unique temporary Nommer import directory beside {}",
        output_dir.display()
    )
}

fn handoff_provenance_json(package: &NommerHandoffPackage, manifest_sha256: &str) -> Value {
    json!({
        "handoff_id": package.manifest.handoff_id.clone(),
        "handoff_directory": package.handoff_dir.display().to_string(),
        "handoff_manifest_sha256": manifest_sha256,
        "show_slug": package.manifest.show.slug.clone(),
        "nommer_input_hash": package.manifest.show.nommer_input_hash.clone(),
        "source_run_dir": package.manifest.show.source_run_dir.clone(),
        "mapping_decisions_sha256": package.manifest.mapping_decisions.sha256.clone(),
        "integrity_inventory_sha256": package.manifest.artifact_integrity_inventory.sha256.clone(),
    })
}

fn source_artifacts_json(inventory: &IntegrityInventory) -> Vec<Value> {
    inventory
        .source_artifacts
        .iter()
        .map(|artifact| {
            json!({
                "logical_name": artifact.logical_name.clone(),
                "source_path": artifact.source_path.clone(),
                "sha256": artifact.sha256.clone(),
                "bytes": artifact.bytes,
            })
        })
        .collect()
}

fn score_aggregate_json(score: &ScoreAggregate) -> Value {
    json!({
        "id": score.id.clone(),
        "title": score.title.clone(),
        "measure_count": score.measure_count,
        "part_ids": score.part_ids.clone(),
        "tempo": score.tempo.clone(),
        "key": score.key.clone(),
        "time": score.time.clone(),
    })
}

fn mapping_decision_json(decision: &MappingDecision) -> Value {
    let decision_kind = match decision.decision {
        MappingDecisionKind::Accepted => "accepted",
        MappingDecisionKind::Rejected => "rejected",
        MappingDecisionKind::Deferred => "deferred",
    };

    json!({
        "block_id": decision.block_id.clone(),
        "decision": decision_kind,
        "score_aggregate_id": decision.score_aggregate_id.clone(),
        "score_aggregate_title": decision.score_aggregate_title.clone(),
        "review_note": decision.review_note.clone(),
        "nommer_alignment_evidence": {
            "confidence": decision.nommer_alignment_evidence.confidence,
            "rationale": decision.nommer_alignment_evidence.rationale.clone(),
            "source_target_title": decision.nommer_alignment_evidence.source_target_title.clone(),
        }
    })
}

fn deferred_context_json(context: &DeferredMusicXmlContext) -> Value {
    json!({
        "candidate_id": context.candidate_id.clone(),
        "source_pdf_page": context.source_pdf_page,
        "status": context.status.clone(),
        "eligible_for_thespis_project_generation": context.eligible_for_thespis_project_generation,
        "reason": context.reason.clone(),
        "caveat": context.caveat.clone(),
    })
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

    let review_by_block_id = index_review_queue(review_queue)?;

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
        validate_delivery_mode(source_block)?;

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
                delivery_mode: Some(normalized_delivery_mode(source_block)?),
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

fn normalize_block_kind(block_type: &str, _delivery_mode: Option<&str>) -> ScriptBlockKind {
    match block_type {
        "Dialogue" | "CharacterCue" => ScriptBlockKind::Dialogue,
        "Lyric" => ScriptBlockKind::Lyric,
        "SongHeader" => ScriptBlockKind::SongHeader,
        "MusicCue" => ScriptBlockKind::MusicCue,
        "UnderscoreMarker" => ScriptBlockKind::UnderscoreMarker,
        "VampMarker" => ScriptBlockKind::VampMarker,
        _ => ScriptBlockKind::StageDirection,
    }
}

#[cfg(test)]
mod generation_tests {
    use super::*;
    use serde_json::json;
    use std::{
        fs,
        io::Write,
        path::{Path, PathBuf},
        time::{SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn generates_atomic_page_scoped_projects_from_verified_synthetic_handoff() {
        let root = unique_test_directory("page-scoped-output");
        let handoff_dir = root.join("handoff");
        let output_dir = root.join("generated").join("fiddler");
        let review_queue_source = create_synthetic_handoff(&handoff_dir);

        let generated = generate_page_scoped_output(&handoff_dir, &output_dir)
            .expect("synthetic verified handoff should generate");

        assert_eq!(generated.output_dir, output_dir);
        assert_eq!(generated.projects.len(), 2);
        assert!(output_dir.join("import-report.json").is_file());
        assert!(output_dir.join("music-index.json").is_file());
        assert!(output_dir.join("nommer-review-queue.json").is_file());
        assert!(output_dir.join("core-script/script.json").is_file());
        assert!(output_dir.join("core-script/provenance.json").is_file());
        assert!(!output_dir.join("music-page-161").exists());

        assert_eq!(
            fs::read_to_string(output_dir.join("nommer-review-queue.json"))
                .expect("review queue sidecar should exist"),
            review_queue_source
        );

        let core_script = script::import_file(output_dir.join("core-script/script.json"))
            .expect("generated core script should validate");
        assert_eq!(core_script.blocks.len(), 3);
        assert!(core_script.blocks.iter().all(|block| {
            block.character.is_none()
                && block.playback_link.audio_timestamp_ms.is_none()
                && block.playback_link.music_ref.is_none()
        }));

        let page_139_dir = output_dir.join("music-page-139");
        let page_139_script = script::import_file(page_139_dir.join("script.json"))
            .expect("page 139 script should validate");
        assert_eq!(
            page_139_script
                .blocks
                .iter()
                .map(|block| block.id.as_str())
                .collect::<Vec<_>>(),
            vec!["p139-accepted"]
        );
        assert!(page_139_script.blocks[0].character.is_none());
        assert!(page_139_script.blocks[0]
            .playback_link
            .audio_timestamp_ms
            .is_none());
        assert!(page_139_script.blocks[0].playback_link.music_ref.is_none());

        let page_139_project = project::import_file(page_139_dir.join("rehearsal-project.json"))
            .expect("page 139 project should validate");
        assert_eq!(
            page_139_project.script_path,
            output_dir.join("music-page-139/script.json")
        );
        assert_eq!(
            page_139_project.musicxml_path,
            output_dir.join("music-page-139/musicxml/page-139.mxl")
        );
        assert!(page_139_project.script_path.is_absolute());
        assert!(page_139_project.musicxml_path.is_absolute());

        let page_150_dir = output_dir.join("music-page-150");
        let page_150_script = script::import_file(page_150_dir.join("script.json"))
            .expect("page 150 script should validate");
        assert_eq!(
            page_150_script
                .blocks
                .iter()
                .map(|block| block.id.as_str())
                .collect::<Vec<_>>(),
            vec!["p150-accepted"]
        );

        let page_150_project = project::import_file(page_150_dir.join("rehearsal-project.json"))
            .expect("page 150 project should validate");
        assert_eq!(
            page_150_project.script_path,
            output_dir.join("music-page-150/script.json")
        );
        assert_eq!(
            page_150_project.musicxml_path,
            output_dir.join("music-page-150/musicxml/page-150.mxl")
        );

        assert_eq!(
            sha256_file(&page_139_dir.join("musicxml/page-139.mxl"))
                .expect("copied page 139 MXL should hash"),
            sha256_file(&handoff_source_mxl_path(&root, "page-139.mxl"))
                .expect("source page 139 MXL should hash")
        );
        assert_eq!(
            sha256_file(&page_150_dir.join("musicxml/page-150.mxl"))
                .expect("copied page 150 MXL should hash"),
            sha256_file(&handoff_source_mxl_path(&root, "page-150.mxl"))
                .expect("source page 150 MXL should hash")
        );

        let report: Value = serde_json::from_str(
            &fs::read_to_string(output_dir.join("import-report.json"))
                .expect("import report should exist"),
        )
        .expect("import report should be valid JSON");

        assert_eq!(report["accepted_project_count"], 2);
        assert_eq!(
            report["mapping_decisions"]
                .as_array()
                .expect("mapping decisions should be an array")
                .iter()
                .filter(|decision| decision["decision"] == "deferred")
                .count(),
            1
        );
        assert_eq!(
            report["mapping_decisions"]
                .as_array()
                .expect("mapping decisions should be an array")
                .iter()
                .filter(|decision| decision["decision"] == "rejected")
                .count(),
            1
        );

        let second_run = generate_page_scoped_output(&handoff_dir, &output_dir)
            .expect_err("existing output directory must not be overwritten");
        assert!(second_run
            .to_string()
            .contains("output directory already exists"));

        let _ = fs::remove_dir_all(root);
    }

    fn create_synthetic_handoff(handoff_dir: &Path) -> String {
        let root = handoff_dir
            .parent()
            .expect("synthetic handoff should have a root directory");
        let source_dir = root.join("nommer-source");
        let mxl_dir = source_dir.join("validated-musicxml");
        fs::create_dir_all(&mxl_dir).expect("synthetic source directory should exist");
        fs::create_dir_all(handoff_dir).expect("synthetic handoff directory should exist");

        let page_139_mxl = mxl_dir.join("page-139.mxl");
        let page_150_mxl = mxl_dir.join("page-150.mxl");
        write_test_mxl(&page_139_mxl, "page-139.xml");
        write_test_mxl(&page_150_mxl, "page-150.xml");

        let source_run_dir = source_dir.join("run").display().to_string();
        let pass3_path = source_dir.join("pass-03-disambiguated.json");
        let pass4_path = source_dir.join("pass-04-aligned.json");
        let review_queue_path = source_dir.join("review-queue.json");

        write_test_json(
            &pass3_path,
            &json!({
                "input_hash": "synthetic-input-hash",
                "blocks": [
                    synthetic_block(
                        "p139-accepted",
                        139,
                        "Accepted page 139 lyric.",
                        "Lyric",
                        "Sung"
                    ),
                    synthetic_block(
                        "p150-accepted",
                        150,
                        "Accepted page 150 lyric.",
                        "Lyric",
                        "Sung"
                    ),
                    synthetic_block(
                        "p-core-only",
                        12,
                        "Core-only stage direction.",
                        "StageDirection",
                        "SpokenOverMusic"
                    )
                ],
                "songs": []
            }),
        );

        write_test_json(
            &pass4_path,
            &json!({
                "input_hash": "synthetic-input-hash",
                "movements": [
                    {
                        "id": "omr-score-page-139",
                        "title": "OMR score page-139",
                        "measures": 24,
                        "is_score_aggregate": true
                    },
                    {
                        "id": "omr-score-page-150",
                        "title": "OMR score page-150",
                        "measures": 26,
                        "is_score_aggregate": true
                    }
                ],
                "alignments": [
                    {
                        "block_id": "p139-accepted",
                        "target": "OMR score page-139",
                        "confidence": 1.0,
                        "rationale": "synthetic reviewed page 139 alignment"
                    },
                    {
                        "block_id": "p150-accepted",
                        "target": "OMR score page-150",
                        "confidence": 0.8,
                        "rationale": "synthetic reviewed page 150 alignment"
                    }
                ],
                "review_queue": [
                    {
                        "block_id": "p-core-only",
                        "text": "Core-only stage direction.",
                        "confidence": 0.4,
                        "reason": "synthetic unclassified item"
                    }
                ]
            }),
        );

        let review_queue_source = serde_json::to_string_pretty(&json!({
            "schema_version": 1,
            "items": [
                {
                    "block_id": "p-core-only",
                    "confidence": 0.4,
                    "reason": "synthetic unclassified item"
                }
            ]
        }))
        .expect("synthetic review queue should serialize")
            + "\n";
        fs::write(&review_queue_path, &review_queue_source)
            .expect("synthetic review queue should write");

        let decisions_path = handoff_dir.join("mapping-decisions.json");
        write_test_json(
            &decisions_path,
            &json!({
                "schema_version": 1,
                "show": "synthetic-fiddler",
                "source_run_dir": source_run_dir,
                "decisions": [
                    synthetic_decision(
                        "p139-accepted",
                        "accepted",
                        "omr-score-page-139",
                        "OMR score page-139",
                        1.0,
                        "synthetic reviewed page 139 alignment"
                    ),
                    synthetic_decision(
                        "p150-accepted",
                        "accepted",
                        "omr-score-page-150",
                        "OMR score page-150",
                        0.8,
                        "synthetic reviewed page 150 alignment"
                    ),
                    synthetic_decision(
                        "p-core-only",
                        "deferred",
                        "omr-score-page-139",
                        "OMR score page-139",
                        0.4,
                        "synthetic deferred mapping"
                    ),
                    synthetic_decision(
                        "p-rejected",
                        "rejected",
                        "omr-score-page-150",
                        "OMR score page-150",
                        0.2,
                        "synthetic rejected mapping"
                    )
                ]
            }),
        );

        let inventory_path = handoff_dir.join("integrity-inventory.json");
        write_test_json(
            &inventory_path,
            &json!({
                "schema_version": 1,
                "show": "synthetic-fiddler",
                "source_run_dir": source_run_dir,
                "source_artifacts": [
                    source_artifact_json("pass-03-disambiguated.json", &pass3_path),
                    source_artifact_json("pass-04-aligned.json", &pass4_path),
                    source_artifact_json("review-queue.json", &review_queue_path)
                ],
                "validated_musicxml_assets": [
                    musicxml_inventory_json(
                        "omr-score-page-139",
                        139,
                        "accepted_provisional",
                        &page_139_mxl,
                        "page-139.xml"
                    ),
                    musicxml_inventory_json(
                        "omr-score-page-150",
                        150,
                        "accepted_provisional_with_rhythm_warning",
                        &page_150_mxl,
                        "page-150.xml"
                    )
                ]
            }),
        );

        let manifest_path = handoff_dir.join("handoff-manifest.json");
        write_test_json(
            &manifest_path,
            &json!({
                "schema_version": 1,
                "handoff_id": "synthetic-fiddler-handoff",
                "show": {
                    "slug": "synthetic-fiddler",
                    "nommer_input_hash": "synthetic-input-hash",
                    "source_run_dir": source_run_dir
                },
                "mapping_decisions": {
                    "path": "mapping-decisions.json",
                    "sha256": sha256_file(&decisions_path).expect("decision hash should calculate")
                },
                "artifact_integrity_inventory": {
                    "path": "integrity-inventory.json",
                    "sha256": sha256_file(&inventory_path).expect("inventory hash should calculate")
                },
                "musicxml_contexts": {
                    "integration_mode": "provisional_page_scoped",
                    "accepted_contexts": [
                        accepted_context_json(
                            "omr-score-page-139",
                            139,
                            "accepted_provisional",
                            &page_139_mxl,
                            "page-139.xml",
                            (24, "-2", "3/4"),
                            None
                        ),
                        accepted_context_json(
                            "omr-score-page-150",
                            150,
                            "accepted_provisional_with_rhythm_warning",
                            &page_150_mxl,
                            "page-150.xml",
                            (26, "2", "4/4"),
                            Some("synthetic rhythm warning")
                        )
                    ],
                    "deferred_contexts": [
                        {
                            "candidate_id": "omr-score-page-161",
                            "source_pdf_page": 161,
                            "status": "deferred_export_warning",
                            "eligible_for_thespis_project_generation": false,
                            "reason": "synthetic deferred export",
                            "caveat": "synthetic invalid metronome warning"
                        }
                    ]
                },
                "prohibited_inferences": [
                    "cross-page measure continuity",
                    "audio timestamps",
                    "unreviewed character identity"
                ]
            }),
        );

        review_queue_source
    }

    fn synthetic_block(
        id: &str,
        source_page: usize,
        text: &str,
        block_type: &str,
        delivery_mode: &str,
    ) -> Value {
        json!({
            "id": id,
            "line": {
                "id": id,
                "source_page": source_page,
                "line_idx": 1,
                "text": text,
                "bbox": { "x": 1.0, "y": 2.0, "w": 3.0, "h": 4.0 }
            },
            "block_type": block_type,
            "confidence": 0.9,
            "delivery_mode": delivery_mode,
            "song_context": null,
            "notes": ["synthetic"]
        })
    }

    fn synthetic_decision(
        block_id: &str,
        decision: &str,
        score_aggregate_id: &str,
        score_aggregate_title: &str,
        confidence: f32,
        rationale: &str,
    ) -> Value {
        json!({
            "block_id": block_id,
            "decision": decision,
            "score_aggregate_id": score_aggregate_id,
            "score_aggregate_title": score_aggregate_title,
            "review_note": format!("synthetic {decision} decision"),
            "nommer_alignment_evidence": {
                "confidence": confidence,
                "rationale": rationale,
                "source_target_title": score_aggregate_title
            }
        })
    }

    fn source_artifact_json(logical_name: &str, path: &Path) -> Value {
        json!({
            "logical_name": logical_name,
            "source_path": path.display().to_string(),
            "sha256": sha256_file(path).expect("synthetic source hash should calculate"),
            "bytes": fs::metadata(path).expect("synthetic source metadata should exist").len()
        })
    }

    fn musicxml_inventory_json(
        candidate_id: &str,
        page: usize,
        status: &str,
        path: &Path,
        member: &str,
    ) -> Value {
        json!({
            "candidate_id": candidate_id,
            "source_path": path.display().to_string(),
            "sha256": sha256_file(path).expect("synthetic MXL hash should calculate"),
            "bytes": fs::metadata(path).expect("synthetic MXL metadata should exist").len(),
            "source_pdf_page": page,
            "status": status,
            "internal_musicxml_members": [member]
        })
    }

    fn accepted_context_json(
        candidate_id: &str,
        page: usize,
        status: &str,
        path: &Path,
        member: &str,
        score_metadata: (usize, &str, &str),
        caveat: Option<&str>,
    ) -> Value {
        let (measure_count, key, time) = score_metadata;
        json!({
            "candidate_id": candidate_id,
            "source_pdf_page": page,
            "status": status,
            "eligible_for_thespis_project_generation": true,
            "musicxml_asset": {
                "source_path": path.display().to_string(),
                "sha256": sha256_file(path).expect("synthetic MXL hash should calculate"),
                "bytes": fs::metadata(path).expect("synthetic MXL metadata should exist").len(),
                "internal_musicxml_members": [member]
            },
            "score_aggregate": {
                "id": candidate_id,
                "title": format!("OMR score page-{page}"),
                "measure_count": measure_count,
                "part_ids": ["P1"],
                "tempo": null,
                "key": key,
                "time": time
            },
            "caveat": caveat
        })
    }

    fn write_test_json(path: &Path, value: &Value) {
        let source =
            serde_json::to_string_pretty(value).expect("synthetic JSON should serialize") + "\n";
        fs::write(path, source).expect("synthetic JSON should write");
    }

    fn write_test_mxl(path: &Path, musicxml_member: &str) {
        let file = fs::File::create(path).expect("synthetic MXL should create");
        let mut archive = zip::ZipWriter::new(file);

        archive
            .start_file(
                "META-INF/container.xml",
                zip::write::SimpleFileOptions::default(),
            )
            .expect("synthetic MXL container member should create");
        archive
            .write_all(b"<container><rootfiles/></container>")
            .expect("synthetic MXL container member should write");

        archive
            .start_file(musicxml_member, zip::write::SimpleFileOptions::default())
            .expect("synthetic MusicXML member should create");
        archive
            .write_all(b"<score-partwise version=\"4.0\"><part-list/></score-partwise>")
            .expect("synthetic MusicXML member should write");

        archive.finish().expect("synthetic MXL should finish");
    }

    fn handoff_source_mxl_path(root: &Path, file_name: &str) -> PathBuf {
        root.join("nommer-source")
            .join("validated-musicxml")
            .join(file_name)
    }

    fn unique_test_directory(label: &str) -> PathBuf {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time should be after Unix epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "thespis-nommer-{label}-{}-{timestamp}",
            std::process::id()
        ));

        fs::create_dir_all(&path).expect("unique synthetic test directory should create");
        path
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

#[cfg(test)]
mod block_kind_normalization_tests {
    use super::*;

    #[test]
    fn block_type_normalization_does_not_infer_kind_from_delivery_mode() {
        assert_eq!(
            normalize_block_kind("MusicCue", Some("Sung")),
            ScriptBlockKind::MusicCue
        );
        assert_eq!(
            normalize_block_kind("Dialogue", Some("Underscore")),
            ScriptBlockKind::Dialogue
        );
        assert_eq!(
            normalize_block_kind("CharacterCue", Some("Sung")),
            ScriptBlockKind::Dialogue
        );
        assert_eq!(
            normalize_block_kind("ScoreNotationFragment", Some("Spoken")),
            ScriptBlockKind::StageDirection
        );
    }
}

#[cfg(test)]
mod delivery_mode_tests {
    use super::*;

    #[test]
    fn missing_source_delivery_mode_is_represented_as_unknown() {
        let block = NommerBlock {
            id: "missing-delivery-mode".to_owned(),
            line: NommerLine {
                id: "missing-delivery-mode".to_owned(),
                source_page: 1,
                line_idx: 1,
                text: "Example lyric.".to_owned(),
                bbox: NommerBoundingBox {
                    x: 0.0,
                    y: 0.0,
                    w: 1.0,
                    h: 1.0,
                },
            },
            block_type: "Lyric".to_owned(),
            confidence: 1.0,
            delivery_mode: None,
            song_context: None,
            notes: Vec::new(),
        };

        assert_eq!(
            normalized_delivery_mode(&block).expect("missing mode should normalize"),
            "Unknown"
        );
        assert_eq!(
            normalize_block_kind(&block.block_type, block.delivery_mode.as_deref()),
            ScriptBlockKind::Lyric
        );
    }
}
