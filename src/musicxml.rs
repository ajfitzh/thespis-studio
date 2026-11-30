use anyhow::{bail, Context, Result};
use roxmltree::{Document, Node};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
};
use zip::ZipArchive;

const MAX_ARCHIVE_ENTRIES: usize = 128;
const MAX_CONTAINER_BYTES: u64 = 1024 * 1024;
const MAX_SCORE_BYTES: u64 = 16 * 1024 * 1024;

const MUSICXML_ROOTFILE_MEDIA_TYPES: &[&str] = &[
    "application/vnd.recordare.musicxml+xml",
    "application/vnd.recordare.musicxml",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScoreDocument {
    pub source_path: Option<PathBuf>,
    pub title: String,
    pub composer: Option<String>,
    pub part_count: usize,
    pub measure_count: usize,
    pub warnings: Vec<String>,
}

pub fn import_file(path: impl AsRef<Path>) -> Result<ScoreDocument> {
    let path = path.as_ref();
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();

    match extension.as_str() {
        "xml" | "musicxml" => import_plain_musicxml(path),
        "mxl" => import_compressed_musicxml(path),
        _ => {
            bail!(
                "unsupported score file extension for {}; expected .xml, .musicxml, or .mxl",
                path.display()
            )
        }
    }
}

pub fn parse_musicxml_text(source_path: Option<&Path>, xml: &str) -> Result<ScoreDocument> {
    let document = Document::parse(xml).context("file is not well-formed XML")?;
    let root = document.root_element();
    let root_name = root.tag_name().name();

    if !matches!(root_name, "score-partwise" | "score-timewise") {
        bail!(
            "not a MusicXML score: expected root element score-partwise or score-timewise, found {root_name}"
        )
    }

    let mut warnings = Vec::new();

    let title = first_descendant_text(root, "work-title")
        .or_else(|| first_descendant_text(root, "movement-title"))
        .or_else(|| {
            source_path
                .and_then(Path::file_stem)
                .and_then(|name| name.to_str())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| {
            warnings.push(
                "No work-title or movement-title was present; using a placeholder title."
                    .to_owned(),
            );
            "Untitled Score".to_owned()
        });

    let composer = root
        .descendants()
        .find(|node| {
            is_named(*node, "creator")
                && node
                    .attribute("type")
                    .is_some_and(|role| role.eq_ignore_ascii_case("composer"))
        })
        .and_then(text_of);

    let part_count = match root_name {
        "score-partwise" => count_partwise_parts(root),
        "score-timewise" => count_timewise_parts(root),
        _ => unreachable!("root name was validated above"),
    };

    let measure_count = match root_name {
        "score-partwise" => root
            .children()
            .filter(|node| is_named(*node, "part"))
            .map(|part| {
                part.children()
                    .filter(|node| is_named(*node, "measure"))
                    .count()
            })
            .max()
            .unwrap_or(0),
        "score-timewise" => root
            .children()
            .filter(|node| is_named(*node, "measure"))
            .count(),
        _ => unreachable!("root name was validated above"),
    };

    if part_count == 0 {
        warnings.push("No score parts were found.".to_owned());
    }

    if measure_count == 0 {
        warnings.push("No measures were found.".to_owned());
    }

    Ok(ScoreDocument {
        source_path: source_path.map(Path::to_path_buf),
        title,
        composer,
        part_count,
        measure_count,
        warnings,
    })
}

pub fn format_summary(score: &ScoreDocument) -> String {
    let source = score
        .source_path
        .as_ref()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "<in-memory fixture>".to_owned());

    let composer = score.composer.as_deref().unwrap_or("Unknown");

    let mut lines = vec![
        format!("Title: {}", score.title),
        format!("Composer: {composer}"),
        format!("Parts: {}", score.part_count),
        format!("Measures: {}", score.measure_count),
        format!("Source: {source}"),
    ];

    if score.warnings.is_empty() {
        lines.push("Warnings: none".to_owned());
    } else {
        lines.push(format!("Warnings: {}", score.warnings.join(" | ")));
    }

    lines.join("\n")
}

fn import_plain_musicxml(path: &Path) -> Result<ScoreDocument> {
    let xml = fs::read_to_string(path)
        .with_context(|| format!("could not read MusicXML file {}", path.display()))?;

    parse_musicxml_text(Some(path), &xml)
}

fn import_compressed_musicxml(path: &Path) -> Result<ScoreDocument> {
    let archive_file = fs::File::open(path).with_context(|| {
        format!(
            "could not open compressed MusicXML archive {}",
            path.display()
        )
    })?;

    let mut archive = ZipArchive::new(archive_file)
        .with_context(|| format!("could not read ZIP archive {}", path.display()))?;

    if archive.len() > MAX_ARCHIVE_ENTRIES {
        bail!(
            "compressed MusicXML archive has {} entries; maximum supported is {MAX_ARCHIVE_ENTRIES}",
            archive.len()
        )
    }

    let container_bytes = read_archive_entry(
        &mut archive,
        "META-INF/container.xml",
        MAX_CONTAINER_BYTES,
        "MusicXML container metadata",
    )?;

    let container_xml = std::str::from_utf8(&container_bytes)
        .context("META-INF/container.xml is not valid UTF-8 XML")?;

    let rootfile_path = parse_container_rootfile(container_xml)?;

    let score_bytes = read_archive_entry(
        &mut archive,
        &rootfile_path,
        MAX_SCORE_BYTES,
        "MusicXML root score",
    )?;

    let score_xml = std::str::from_utf8(&score_bytes)
        .context("compressed MusicXML root score is not valid UTF-8 XML")?;

    let mut score = parse_musicxml_text(Some(path), score_xml)?;
    score.warnings.insert(
        0,
        format!("Imported compressed MusicXML root file: {rootfile_path}"),
    );

    Ok(score)
}

fn parse_container_rootfile(container_xml: &str) -> Result<String> {
    let document =
        Document::parse(container_xml).context("META-INF/container.xml is not well-formed XML")?;

    let root = document.root_element();

    if !is_named(root, "container") {
        bail!(
            "META-INF/container.xml has invalid root element {}; expected container",
            root.tag_name().name()
        )
    }

    let rootfile = root
        .descendants()
        .find(|node| is_named(*node, "rootfile"))
        .context("META-INF/container.xml does not declare a rootfile")?;

    if let Some(media_type) = rootfile.attribute("media-type") {
        if !MUSICXML_ROOTFILE_MEDIA_TYPES.contains(&media_type) {
            bail!("META-INF/container.xml rootfile has unsupported media-type {media_type}")
        }
    }

    let full_path = rootfile
        .attribute("full-path")
        .context("META-INF/container.xml rootfile is missing required full-path")?;

    if !is_safe_archive_path(full_path) {
        bail!("META-INF/container.xml rootfile full-path is unsafe: {full_path}")
    }

    Ok(full_path.to_owned())
}

fn read_archive_entry(
    archive: &mut ZipArchive<fs::File>,
    entry_name: &str,
    maximum_size: u64,
    description: &str,
) -> Result<Vec<u8>> {
    if !is_safe_archive_path(entry_name) {
        bail!("unsafe archive entry path requested: {entry_name}")
    }

    let mut entry = archive
        .by_name(entry_name)
        .with_context(|| format!("{description} entry {entry_name} was not found in archive"))?;

    if entry.size() > maximum_size {
        bail!(
            "{description} entry {entry_name} is {} bytes after decompression; maximum supported is {maximum_size} bytes",
            entry.size()
        )
    }

    let mut bytes = Vec::with_capacity(entry.size() as usize);
    entry
        .read_to_end(&mut bytes)
        .with_context(|| format!("could not read {description} entry {entry_name}"))?;

    if bytes.len() as u64 > maximum_size {
        bail!(
            "{description} entry {entry_name} exceeded the {maximum_size}-byte limit while reading"
        )
    }

    Ok(bytes)
}

fn is_safe_archive_path(entry_name: &str) -> bool {
    if entry_name.is_empty() || entry_name.contains('\\') {
        return false;
    }

    let path = Path::new(entry_name);

    !path.is_absolute()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

fn count_partwise_parts(root: Node<'_, '_>) -> usize {
    let declared_parts = root
        .descendants()
        .filter(|node| is_named(*node, "score-part"))
        .count();

    let body_parts = root
        .children()
        .filter(|node| is_named(*node, "part"))
        .count();

    declared_parts.max(body_parts)
}

fn count_timewise_parts(root: Node<'_, '_>) -> usize {
    let declared_parts = root
        .descendants()
        .filter(|node| is_named(*node, "score-part"))
        .count();

    let mut body_part_ids = BTreeSet::new();

    for measure in root.children().filter(|node| is_named(*node, "measure")) {
        for part in measure.children().filter(|node| is_named(*node, "part")) {
            if let Some(id) = part.attribute("id") {
                body_part_ids.insert(id.to_owned());
            }
        }
    }

    declared_parts.max(body_part_ids.len())
}

fn first_descendant_text(root: Node<'_, '_>, element_name: &str) -> Option<String> {
    root.descendants()
        .find(|node| is_named(*node, element_name))
        .and_then(text_of)
}

fn is_named(node: Node<'_, '_>, expected_name: &str) -> bool {
    node.is_element() && node.tag_name().name() == expected_name
}

fn text_of(node: Node<'_, '_>) -> Option<String> {
    node.text()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

// M4B_TIMELINE_EXTENSION
//
// This loader intentionally reuses the same ZIP/container validation rules as
// the existing importer. Timeline extraction uses this function to obtain the
// original uncompressed MusicXML document for either plain or compressed input.

pub fn load_musicxml_text(path: impl AsRef<Path>) -> Result<String> {
    let path = path.as_ref();
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();

    match extension.as_str() {
        "xml" | "musicxml" => fs::read_to_string(path)
            .with_context(|| format!("could not read MusicXML file {}", path.display())),
        "mxl" => load_compressed_musicxml_text(path),
        _ => bail!(
            "unsupported score file extension for {}; expected .xml, .musicxml, or .mxl",
            path.display()
        ),
    }
}

fn load_compressed_musicxml_text(path: &Path) -> Result<String> {
    let archive_file = fs::File::open(path).with_context(|| {
        format!(
            "could not open compressed MusicXML archive {}",
            path.display()
        )
    })?;

    let mut archive = ZipArchive::new(archive_file)
        .with_context(|| format!("could not read ZIP archive {}", path.display()))?;

    if archive.len() > MAX_ARCHIVE_ENTRIES {
        bail!(
            "compressed MusicXML archive has {} entries; maximum supported is {MAX_ARCHIVE_ENTRIES}",
            archive.len()
        )
    }

    let container_bytes = read_archive_entry(
        &mut archive,
        "META-INF/container.xml",
        MAX_CONTAINER_BYTES,
        "MusicXML container metadata",
    )?;

    let container_xml = std::str::from_utf8(&container_bytes)
        .context("META-INF/container.xml is not valid UTF-8 XML")?;

    let rootfile_path = parse_container_rootfile(container_xml)?;

    let score_bytes = read_archive_entry(
        &mut archive,
        &rootfile_path,
        MAX_SCORE_BYTES,
        "MusicXML root score",
    )?;

    String::from_utf8(score_bytes).context("compressed MusicXML root score is not valid UTF-8 XML")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn parses_title_composer_parts_and_measures() {
        let score = parse_musicxml_text(
            Some(Path::new("fixtures/title-composer.musicxml")),
            include_str!("../fixtures/title-composer.musicxml"),
        )
        .expect("fixture should parse");

        assert_eq!(score.title, "Northbound Overture");
        assert_eq!(score.composer.as_deref(), Some("A. Composer"));
        assert_eq!(score.part_count, 2);
        assert_eq!(score.measure_count, 2);
        assert!(score.warnings.is_empty());
    }

    #[test]
    fn uses_placeholder_title_when_metadata_is_missing() {
        let score = parse_musicxml_text(None, include_str!("../fixtures/minimal.musicxml"))
            .expect("fixture should parse");

        assert_eq!(score.title, "Untitled Score");
        assert_eq!(score.part_count, 1);
        assert_eq!(score.measure_count, 1);
        assert_eq!(score.warnings.len(), 1);
    }

    #[test]
    fn rejects_non_musicxml_root() {
        let error = parse_musicxml_text(None, include_str!("../fixtures/not-musicxml.xml"))
            .expect_err("non-MusicXML XML should fail");

        assert!(error.to_string().contains("not a MusicXML score"));
    }

    #[test]
    fn rejects_malformed_xml() {
        let error = parse_musicxml_text(None, include_str!("../fixtures/malformed.musicxml"))
            .expect_err("malformed XML should fail");

        assert!(error.to_string().contains("not well-formed XML"));
    }

    #[test]
    fn imports_compressed_mxl() {
        let score =
            import_file("fixtures/title-composer.mxl").expect("compressed fixture should import");

        assert_eq!(score.title, "Northbound Overture");
        assert_eq!(score.composer.as_deref(), Some("A. Composer"));
        assert_eq!(score.part_count, 2);
        assert_eq!(score.measure_count, 2);
        assert!(score
            .warnings
            .iter()
            .any(|warning| warning.contains("Imported compressed MusicXML root file")));
    }

    #[test]
    fn rejects_mxl_without_container_metadata() {
        let error = import_file("fixtures/missing-container.mxl")
            .expect_err("missing container metadata should fail");

        assert!(error.to_string().contains("META-INF/container.xml"));
    }

    #[test]
    fn rejects_unsafe_mxl_rootfile_path() {
        let error = import_file("fixtures/traversal-rootfile.mxl")
            .expect_err("traversal rootfile path should fail");

        assert!(error.to_string().contains("rootfile full-path is unsafe"));
    }

    #[test]
    fn rejects_non_musicxml_mxl_rootfile_media_type() {
        let error = import_file("fixtures/bad-media-type.mxl")
            .expect_err("non-MusicXML media type should fail");

        assert!(error.to_string().contains("unsupported media-type"));
    }

    #[test]
    fn supports_timewise_scores() {
        let xml = r#"
            <score-timewise version="4.0">
              <work><work-title>Timewise Example</work-title></work>
              <part-list>
                <score-part id="P1"><part-name>Piano</part-name></score-part>
                <score-part id="P2"><part-name>Violin</part-name></score-part>
              </part-list>
              <measure number="1">
                <part id="P1"/>
                <part id="P2"/>
              </measure>
            </score-timewise>
        "#;

        let score = parse_musicxml_text(None, xml).expect("timewise score should parse");

        assert_eq!(score.title, "Timewise Example");
        assert_eq!(score.part_count, 2);
        assert_eq!(score.measure_count, 1);
    }
}
