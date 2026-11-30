use crate::stage::StageMap;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashSet},
    fs,
    path::{Component, Path, PathBuf},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScriptDocument {
    pub title: String,

    #[serde(default)]
    pub characters: Vec<String>,

    #[serde(default)]
    pub backing_audio_path: Option<PathBuf>,

    pub blocks: Vec<ScriptBlock>,

    #[serde(skip)]
    pub source_path: Option<PathBuf>,

    #[serde(skip)]
    pub runtime_soundfont_path: Option<PathBuf>,

    #[serde(skip)]
    pub runtime_project_path: Option<PathBuf>,

    #[serde(skip)]
    pub runtime_selected_block_id: Option<String>,

    #[serde(skip)]
    pub runtime_stage_map: Option<StageMap>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScriptBlock {
    pub id: String,
    pub kind: ScriptBlockKind,

    #[serde(default)]
    pub character: Option<String>,

    #[serde(default)]
    pub text: String,

    #[serde(default)]
    pub cue_audio_path: Option<PathBuf>,

    #[serde(default)]
    pub playback_link: PlaybackLink,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nommer: Option<NommerProvenance>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ScriptBlockKind {
    Dialogue,
    Lyric,
    StageDirection,
    SongHeader,
    MusicCue,
    VampMarker,
    UnderscoreMarker,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NommerProvenance {
    pub input_hash: String,
    pub original_block_type: String,

    #[serde(default)]
    pub delivery_mode: Option<String>,

    pub confidence: f32,
    pub source_page: usize,
    pub line_idx: usize,
    pub bbox: NommerBoundingBox,

    #[serde(default)]
    pub song_context: Option<String>,

    #[serde(default)]
    pub notes: Vec<String>,

    #[serde(default)]
    pub alignment: Option<NommerAlignmentProvenance>,

    #[serde(default)]
    pub review: Option<NommerReviewProvenance>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NommerBoundingBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NommerAlignmentProvenance {
    pub target: String,
    pub confidence: f32,
    pub rationale: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NommerReviewProvenance {
    pub confidence: f32,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlaybackLink {
    #[serde(default)]
    pub audio_timestamp_ms: Option<u64>,

    #[serde(default)]
    pub music_ref: Option<MusicReference>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MusicReference {
    pub score_id: String,
    pub measure_start: u32,
    pub measure_end: u32,

    #[serde(default)]
    pub bpm: Option<f64>,
}

impl ScriptBlockKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Dialogue => "DIALOGUE",
            Self::Lyric => "LYRIC",
            Self::StageDirection => "DIRECTION",
            Self::SongHeader => "SONG",
            Self::MusicCue => "CUE",
            Self::VampMarker => "VAMP",
            Self::UnderscoreMarker => "UNDERSCORE",
        }
    }

    pub fn is_inline_music_or_cue(self) -> bool {
        matches!(
            self,
            Self::SongHeader | Self::MusicCue | Self::VampMarker | Self::UnderscoreMarker
        )
    }
}

pub fn import_file(path: impl AsRef<Path>) -> Result<ScriptDocument> {
    let path = path.as_ref();

    if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
        bail!(
            "unsupported script file extension for {}; expected .json",
            path.display()
        )
    }

    let source = fs::read_to_string(path)
        .with_context(|| format!("could not read script file {}", path.display()))?;

    parse_script_text(Some(path), &source)
}

pub fn parse_script_text(source_path: Option<&Path>, source: &str) -> Result<ScriptDocument> {
    let mut script: ScriptDocument =
        serde_json::from_str(source).context("script file is not valid JSON")?;

    script.source_path = source_path.map(Path::to_path_buf);
    validate_script(&script)?;

    Ok(script)
}

pub fn validate_script(script: &ScriptDocument) -> Result<()> {
    if script.title.trim().is_empty() {
        bail!("script title must not be empty")
    }

    if script.blocks.is_empty() {
        bail!("script must include at least one block")
    }

    let mut declared_characters = HashSet::new();

    for character in &script.characters {
        let normalized = character.trim();

        if normalized.is_empty() {
            bail!("script character names must not be empty")
        }

        if !declared_characters.insert(normalized.to_owned()) {
            bail!("script declares duplicate character name {normalized}")
        }
    }

    if let Some(backing_audio_path) = &script.backing_audio_path {
        validate_asset_path(backing_audio_path, "backing_audio_path")?;
    }

    let mut block_ids = HashSet::new();

    for block in &script.blocks {
        let block_id = block.id.trim();

        if block_id.is_empty() {
            bail!("script block ID must not be empty")
        }

        if !block_ids.insert(block_id.to_owned()) {
            bail!("script contains duplicate block ID {block_id}")
        }

        if block.text.trim().is_empty() {
            bail!("script block {block_id} must include non-empty text")
        }

        if let Some(character) = &block.character {
            if character.trim().is_empty() {
                bail!("script block {block_id} has an empty character name")
            }
        }

        if let Some(cue_audio_path) = &block.cue_audio_path {
            validate_asset_path(
                cue_audio_path,
                &format!("script block {block_id} cue_audio_path"),
            )?;
        }

        if let Some(music_ref) = &block.playback_link.music_ref {
            validate_music_reference(block_id, music_ref)?;
        }
    }

    Ok(())
}

pub fn format_script_summary(script: &ScriptDocument) -> String {
    let source = script
        .source_path
        .as_ref()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "<in-memory script>".to_owned());

    let unique_characters = script
        .blocks
        .iter()
        .filter_map(|block| block.character.as_deref())
        .collect::<BTreeSet<_>>();

    let cue_count = script
        .blocks
        .iter()
        .filter(|block| block.kind.is_inline_music_or_cue())
        .count();

    let backing_audio = configured_backing_audio_path(script)
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "none configured".to_owned());

    format!(
        "Script: {}\nBlocks: {}\nCharacters: {}\nInline music/cue blocks: {}\nBacking audio: {}\nSource: {}",
        script.title,
        script.blocks.len(),
        unique_characters.len(),
        cue_count,
        backing_audio,
        source
    )
}

pub fn format_script_preview(script: &ScriptDocument, maximum_blocks: usize) -> String {
    let mut lines = Vec::new();

    for block in script.blocks.iter().take(maximum_blocks) {
        lines.push(format_inline_block(block));
    }

    if script.blocks.len() > maximum_blocks {
        lines.push(format!(
            "... {} additional script block(s) not shown",
            script.blocks.len() - maximum_blocks
        ));
    }

    lines.join("\n")
}

pub fn format_inline_block(block: &ScriptBlock) -> String {
    let character_prefix = block
        .character
        .as_deref()
        .map(|character| format!("{character}: "))
        .unwrap_or_default();

    let mut segments = vec![format!(
        "[{}] {}{}",
        block.kind.label(),
        character_prefix,
        block.text
    )];

    let timing = format_playback_link(&block.playback_link);
    if !timing.is_empty() {
        segments.push(timing);
    }

    if let Some(cue_audio_path) = configured_cue_audio_path(block) {
        segments.push(format!("Cue audio: {}", cue_audio_path.display()));
    }

    segments.join(" | ")
}

pub fn format_playback_link(link: &PlaybackLink) -> String {
    let mut components = Vec::new();

    if let Some(timestamp_ms) = link.audio_timestamp_ms {
        components.push(format!("Audio: {timestamp_ms} ms"));
    }

    if let Some(music_ref) = &link.music_ref {
        let mut measure_text = format!(
            "Music: {} M. {}–{}",
            music_ref.score_id, music_ref.measure_start, music_ref.measure_end
        );

        if let Some(bpm) = music_ref.bpm {
            measure_text.push_str(&format!(" @ {bpm:.1} BPM"));
        }

        components.push(measure_text);
    }

    components.join(" | ")
}

fn validate_music_reference(block_id: &str, music_ref: &MusicReference) -> Result<()> {
    if music_ref.score_id.trim().is_empty() {
        bail!("script block {block_id} has a MusicXML reference with an empty score_id")
    }

    if music_ref.measure_start == 0 {
        bail!("script block {block_id} has MusicXML measure_start 0; measures start at 1")
    }

    if music_ref.measure_end < music_ref.measure_start {
        bail!(
            "script block {block_id} has invalid MusicXML measure range {}–{}",
            music_ref.measure_start,
            music_ref.measure_end
        )
    }

    if let Some(bpm) = music_ref.bpm {
        if !bpm.is_finite() || bpm <= 0.0 {
            bail!("script block {block_id} has an invalid BPM value {bpm}")
        }
    }

    Ok(())
}

use crate::timeline::ScoreTimeline;

#[derive(Debug, Clone)]
pub enum MusicCueResolution {
    Resolved {
        block_id: String,
        measure_start: u32,
        measure_end: u32,
        start_tick: u64,
        end_tick: u64,
    },
    Unresolved {
        block_id: String,
        measure_start: u32,
        measure_end: u32,
        reason: String,
    },
}

pub fn resolve_music_cues(
    script_document: &ScriptDocument,
    timeline: &ScoreTimeline,
) -> Vec<MusicCueResolution> {
    script_document
        .blocks
        .iter()
        .filter_map(|block| {
            let music_ref = block.playback_link.music_ref.as_ref()?;

            Some(
                match timeline.measure_range_ticks(music_ref.measure_start, music_ref.measure_end) {
                    Some((start_tick, end_tick)) => MusicCueResolution::Resolved {
                        block_id: block.id.clone(),
                        measure_start: music_ref.measure_start,
                        measure_end: music_ref.measure_end,
                        start_tick,
                        end_tick,
                    },
                    None => MusicCueResolution::Unresolved {
                        block_id: block.id.clone(),
                        measure_start: music_ref.measure_start,
                        measure_end: music_ref.measure_end,
                        reason: "referenced measure range is unavailable in the conductor timeline"
                            .to_owned(),
                    },
                },
            )
        })
        .collect()
}

pub fn format_cue_resolution_preview(
    script_document: &ScriptDocument,
    timeline: &ScoreTimeline,
    maximum_cues: usize,
) -> String {
    let resolutions = resolve_music_cues(script_document, timeline);

    if resolutions.is_empty() {
        return "No script blocks link to MusicXML measures.".to_owned();
    }

    let mut lines = Vec::new();

    for resolution in resolutions.iter().take(maximum_cues) {
        match resolution {
            MusicCueResolution::Resolved {
                block_id,
                measure_start,
                measure_end,
                start_tick,
                end_tick,
            } => lines.push(format!(
                "{block_id}: M. {measure_start}–{measure_end} => ticks {start_tick}–{end_tick}"
            )),
            MusicCueResolution::Unresolved {
                block_id,
                measure_start,
                measure_end,
                reason,
            } => lines.push(format!(
                "{block_id}: M. {measure_start}–{measure_end} => unresolved ({reason})"
            )),
        }
    }

    if resolutions.len() > maximum_cues {
        lines.push(format!(
            "... {} additional cue resolution(s) not shown",
            resolutions.len() - maximum_cues
        ));
    }

    lines.join("\n")
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RehearsalVisibility {
    #[default]
    ShowAll,
    DimCharacter,
    HideCharacter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockVisibility {
    Visible,
    Dimmed,
    Hidden,
}

impl RehearsalVisibility {
    pub fn label(self) -> &'static str {
        match self {
            Self::ShowAll => "Show All",
            Self::DimCharacter => "Dim Character",
            Self::HideCharacter => "Hide Character",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::ShowAll => Self::DimCharacter,
            Self::DimCharacter => Self::HideCharacter,
            Self::HideCharacter => Self::ShowAll,
        }
    }
}

pub fn available_characters(script_document: &ScriptDocument) -> Vec<String> {
    let mut characters = BTreeSet::new();

    for character in &script_document.characters {
        let character = character.trim();

        if !character.is_empty() {
            characters.insert(character.to_owned());
        }
    }

    for character in script_document
        .blocks
        .iter()
        .filter_map(|block| block.character.as_deref())
    {
        let character = character.trim();

        if !character.is_empty() {
            characters.insert(character.to_owned());
        }
    }

    characters.into_iter().collect()
}

pub fn block_visibility(
    block: &ScriptBlock,
    selected_character: Option<&str>,
    rehearsal_visibility: RehearsalVisibility,
    is_active_playback_block: bool,
) -> BlockVisibility {
    if is_active_playback_block {
        return BlockVisibility::Visible;
    }

    if rehearsal_visibility == RehearsalVisibility::ShowAll {
        return BlockVisibility::Visible;
    }

    if !matches!(
        block.kind,
        ScriptBlockKind::Dialogue | ScriptBlockKind::Lyric
    ) {
        return BlockVisibility::Visible;
    }

    let Some(selected_character) = selected_character else {
        return BlockVisibility::Visible;
    };

    let Some(block_character) = block.character.as_deref() else {
        return BlockVisibility::Visible;
    };

    if block_character != selected_character {
        return BlockVisibility::Visible;
    }

    match rehearsal_visibility {
        RehearsalVisibility::ShowAll => BlockVisibility::Visible,
        RehearsalVisibility::DimCharacter => BlockVisibility::Dimmed,
        RehearsalVisibility::HideCharacter => BlockVisibility::Hidden,
    }
}

pub fn configured_backing_audio_path(script_document: &ScriptDocument) -> Option<&Path> {
    script_document.backing_audio_path.as_deref()
}

pub fn configured_cue_audio_path(block: &ScriptBlock) -> Option<&Path> {
    block.cue_audio_path.as_deref()
}

fn validate_asset_path(path: &Path, description: &str) -> Result<()> {
    if path.as_os_str().is_empty() {
        bail!("{description} must not be empty")
    }

    if !path.is_absolute()
        && path
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        bail!("{description} must not contain parent-directory traversal")
    }

    Ok(())
}

pub fn update_block_text(
    script_document: &mut ScriptDocument,
    block_id: &str,
    replacement_text: String,
) -> Result<()> {
    let replacement_text = replacement_text.trim().to_owned();

    if replacement_text.is_empty() {
        bail!("replacement text for script block {block_id} must not be empty")
    }

    let block = script_document
        .blocks
        .iter_mut()
        .find(|block| block.id == block_id)
        .with_context(|| format!("script block {block_id} was not found"))?;

    let original_text = std::mem::replace(&mut block.text, replacement_text);

    if let Err(error) = validate_script(script_document) {
        let block = script_document
            .blocks
            .iter_mut()
            .find(|block| block.id == block_id)
            .expect("edited block must remain present");

        block.text = original_text;
        return Err(error);
    }

    Ok(())
}

pub fn save_file(script_document: &ScriptDocument, destination: impl AsRef<Path>) -> Result<()> {
    validate_script(script_document)?;

    let destination = destination.as_ref();

    if destination
        .extension()
        .and_then(|extension| extension.to_str())
        != Some("json")
    {
        bail!(
            "script save destination must use .json extension: {}",
            destination.display()
        )
    }

    let parent = destination.parent().unwrap_or_else(|| Path::new("."));
    let file_name = destination
        .file_name()
        .and_then(|file_name| file_name.to_str())
        .context("script save destination has no usable file name")?;

    let temporary_path = parent.join(format!(".{file_name}.thespis-tmp"));

    let serialized = serde_json::to_string_pretty(script_document)
        .context("could not serialize rehearsal script")?;

    fs::write(&temporary_path, format!("{serialized}\n")).with_context(|| {
        format!(
            "could not write temporary script {}",
            temporary_path.display()
        )
    })?;

    fs::rename(&temporary_path, destination).with_context(|| {
        format!(
            "could not replace rehearsal script {} with temporary output",
            destination.display()
        )
    })?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_valid_rehearsal_script() {
        let script = import_file("fixtures/rehearsal-script.json")
            .expect("valid rehearsal script should import");

        assert_eq!(script.title, "Northbound Rehearsal Script");
        assert_eq!(script.blocks.len(), 8);
        assert_eq!(script.characters.len(), 2);
        assert!(format_script_summary(&script).contains("Inline music/cue blocks: 4"));
    }

    #[test]
    fn formats_inline_cue_block_with_measure_and_audio_links() {
        let script = import_file("fixtures/rehearsal-script.json")
            .expect("valid rehearsal script should import");

        let cue = script
            .blocks
            .iter()
            .find(|block| block.id == "cue-house-lights")
            .expect("fixture should include the cue block");

        let formatted = format_inline_block(cue);

        assert!(formatted.contains("[CUE]"));
        assert!(formatted.contains("Audio: 0 ms"));
        assert!(formatted.contains("Music: northbound-overture M. 1–1"));
    }

    #[test]
    fn rejects_duplicate_block_ids() {
        let error = import_file("fixtures/invalid-script.json")
            .expect_err("invalid fixture should fail validation");

        assert!(error.to_string().contains("duplicate block ID"));
    }

    #[test]
    fn rejects_invalid_measure_ranges() {
        let script = r#"
        {
          "title": "Invalid Measure Range",
          "blocks": [
            {
              "id": "bad-range",
              "kind": "music_cue",
              "text": "Bad cue",
              "playback_link": {
                "music_ref": {
                  "score_id": "example",
                  "measure_start": 4,
                  "measure_end": 3
                }
              }
            }
          ]
        }
        "#;

        let error = parse_script_text(None, script)
            .expect_err("invalid measure range should fail validation");

        assert!(error.to_string().contains("invalid MusicXML measure range"));
    }

    #[test]
    fn rejects_script_without_blocks() {
        let script = r#"
        {
          "title": "Empty Script",
          "blocks": []
        }
        "#;

        let error =
            parse_script_text(None, script).expect_err("empty script should fail validation");

        assert!(error.to_string().contains("at least one block"));
    }
    #[test]
    fn resolves_matching_script_cues_to_timeline_ticks() {
        let script_document = import_file("fixtures/timeline-rehearsal-script.json")
            .expect("matching script fixture should import");

        let timeline = crate::timeline::extract_timeline_from_text(include_str!(
            "../fixtures/timeline.musicxml"
        ))
        .expect("timeline fixture should parse")
        .expect("partwise timeline should be available");

        let resolutions = resolve_music_cues(&script_document, &timeline);

        assert_eq!(resolutions.len(), 5);
        assert!(resolutions
            .iter()
            .all(|resolution| matches!(resolution, MusicCueResolution::Resolved { .. })));

        let downbeat = resolutions
            .iter()
            .find(|resolution| {
                matches!(
                    resolution,
                    MusicCueResolution::Resolved { block_id, .. } if block_id == "cue-downbeat"
                )
            })
            .expect("downbeat cue should resolve");

        assert!(matches!(
            downbeat,
            MusicCueResolution::Resolved {
                measure_start: 1,
                measure_end: 1,
                start_tick: 0,
                end_tick: 8,
                ..
            }
        ));
    }
    #[test]
    fn hides_selected_character_but_preserves_active_block() {
        let script_document = import_file("fixtures/timeline-rehearsal-script.json")
            .expect("matching script fixture should import");

        let dialogue = script_document
            .blocks
            .iter()
            .find(|block| block.id == "line-elena-timeline")
            .expect("fixture should include Elena dialogue");

        assert_eq!(
            block_visibility(
                dialogue,
                Some("ELENA"),
                RehearsalVisibility::HideCharacter,
                false
            ),
            BlockVisibility::Hidden
        );

        assert_eq!(
            block_visibility(
                dialogue,
                Some("ELENA"),
                RehearsalVisibility::HideCharacter,
                true
            ),
            BlockVisibility::Visible
        );

        let cue = script_document
            .blocks
            .iter()
            .find(|block| block.id == "cue-downbeat")
            .expect("fixture should include cue block");

        assert_eq!(
            block_visibility(
                cue,
                Some("ELENA"),
                RehearsalVisibility::HideCharacter,
                false
            ),
            BlockVisibility::Visible
        );
    }

    #[test]
    fn available_characters_merges_declared_and_referenced_characters() {
        let script_document = import_file("fixtures/timeline-rehearsal-script.json")
            .expect("matching script fixture should import");

        assert_eq!(
            available_characters(&script_document),
            vec!["ELENA".to_owned(), "MARCUS".to_owned()]
        );
    }
    #[test]
    fn imports_audio_asset_bindings() {
        let script_document = import_file("fixtures/audio-bindings-script.json")
            .expect("audio-binding script should import");

        assert_eq!(
            configured_backing_audio_path(&script_document),
            Some(Path::new("assets/audio/demo-backing.wav"))
        );

        let cue = script_document
            .blocks
            .iter()
            .find(|block| block.id == "cue-open")
            .expect("fixture should include cue-open");

        assert_eq!(
            configured_cue_audio_path(cue),
            Some(Path::new("assets/audio/cue-open.wav"))
        );
    }

    #[test]
    fn rejects_parent_directory_asset_traversal() {
        let error = import_file("fixtures/invalid-asset-script.json")
            .expect_err("parent-directory asset path should fail validation");

        assert!(error.to_string().contains("parent-directory traversal"));
    }
    #[test]
    fn updates_and_saves_script_text() {
        let mut script_document = import_file("fixtures/timeline-rehearsal-script.json")
            .expect("fixture script should import");

        update_block_text(
            &mut script_document,
            "line-elena-timeline",
            "Updated rehearsal dialogue.".to_owned(),
        )
        .expect("text update should validate");

        let edited_block = script_document
            .blocks
            .iter()
            .find(|block| block.id == "line-elena-timeline")
            .expect("fixture block should remain present");

        assert_eq!(edited_block.text, "Updated rehearsal dialogue.");

        let output = std::env::temp_dir().join(format!(
            "thespis-script-edit-{}-{}.json",
            std::process::id(),
            std::thread::current().name().unwrap_or("test")
        ));

        save_file(&script_document, &output).expect("script should save");

        let reloaded = import_file(&output).expect("saved script should reload");

        assert_eq!(
            reloaded
                .blocks
                .iter()
                .find(|block| block.id == "line-elena-timeline")
                .expect("edited block should reload")
                .text,
            "Updated rehearsal dialogue."
        );

        let _ = std::fs::remove_file(output);
    }

    #[test]
    fn rejects_empty_script_replacement_text() {
        let mut script_document = import_file("fixtures/timeline-rehearsal-script.json")
            .expect("fixture script should import");

        assert!(update_block_text(
            &mut script_document,
            "line-elena-timeline",
            "   ".to_owned(),
        )
        .is_err());
    }
}
