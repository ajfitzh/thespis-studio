use anyhow::{bail, Context, Result};
use roxmltree::{Document, Node};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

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
        "xml" | "musicxml" => {}
        "mxl" => {
            bail!(
                "compressed MusicXML (.mxl) is not supported yet; use an unpacked .xml or .musicxml file"
            )
        }
        _ => {
            bail!(
                "unsupported score file extension for {}; expected .xml or .musicxml",
                path.display()
            )
        }
    }

    let xml = fs::read_to_string(path)
        .with_context(|| format!("could not read MusicXML file {}", path.display()))?;

    parse_musicxml_text(Some(path), &xml)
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
    fn rejects_compressed_mxl_until_zip_import_is_implemented() {
        let error = import_file("fixtures/example.mxl").expect_err(".mxl should be rejected");

        assert!(error.to_string().contains("compressed MusicXML"));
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
