use anyhow::Result;
use roxmltree::Document;
use serde::{Deserialize, Serialize};
use std::io::{Cursor, Write};
use zip::write::SimpleFileOptions;

#[derive(Debug, Serialize, Deserialize)]
struct StarterProject {
    title: String,
    source_kind: String,
    schema_version: u8,
}

pub fn starter_project_preflight() -> Result<String> {
    let document = Document::parse(r#"<score title="Untitled Thespis Project"/>"#)?;
    let title = document
        .root_element()
        .attribute("title")
        .unwrap_or("Untitled Thespis Project")
        .to_owned();

    let project = StarterProject {
        title: title.clone(),
        source_kind: "musicxml".to_owned(),
        schema_version: 1,
    };

    let project_json = serde_json::to_vec(&project)?;

    let cursor = Cursor::new(Vec::new());
    let mut archive = zip::ZipWriter::new(cursor);
    archive.start_file("project.json", SimpleFileOptions::default())?;
    archive.write_all(&project_json)?;
    let archive_bytes = archive.finish()?.into_inner().len();

    Ok(format!(
        "title={title}; source_kind={}; archive_bytes={archive_bytes}",
        project.source_kind
    ))
}
