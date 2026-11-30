use crate::{
    musicxml::{self, ScoreDocument},
    script::{self, ScriptDocument},
};
use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use ratatui::{
    layout::Alignment,
    widgets::{Block, Paragraph},
    Frame,
};

pub fn run(
    preflight_summary: &str,
    score: Option<&ScoreDocument>,
    script_document: Option<&ScriptDocument>,
) -> Result<()> {
    ratatui::run(|terminal| {
        terminal.draw(|frame| render(frame, preflight_summary, score, script_document))?;

        loop {
            if let Event::Key(key) = event::read()? {
                let exit_requested = key.kind == KeyEventKind::Press
                    && matches!(key.code, KeyCode::Char('q') | KeyCode::Esc);

                if exit_requested {
                    return Ok::<(), std::io::Error>(());
                }
            }
        }
    })?;

    Ok(())
}

fn render(
    frame: &mut Frame,
    preflight_summary: &str,
    score: Option<&ScoreDocument>,
    script_document: Option<&ScriptDocument>,
) {
    let score_text = score
        .map(musicxml::format_summary)
        .unwrap_or_else(|| "No score file loaded. Use --open <path> to import one.".to_owned());

    let script_text = script_document
        .map(|script_document| {
            format!(
                "{}\n\nInline reader preview:\n{}",
                script::format_script_summary(script_document),
                script::format_script_preview(script_document, 8)
            )
        })
        .unwrap_or_else(|| {
            "No script loaded. Use --script <path> to import a rehearsal script.".to_owned()
        });

    let text = format!(
        "Thespis Studio\n\n\
         Script-reader foundation is active.\n\
         Press q or Esc to exit.\n\n\
         Score summary:\n{score_text}\n\n\
         Script summary:\n{script_text}\n\n\
         Startup preflight:\n{preflight_summary}"
    );

    let panel = Paragraph::new(text)
        .block(Block::bordered().title(" Thespis Studio — TUI "))
        .alignment(Alignment::Left);

    frame.render_widget(panel, frame.area());
}
