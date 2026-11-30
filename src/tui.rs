use crate::musicxml::{self, ScoreDocument};
use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use ratatui::{
    layout::Alignment,
    widgets::{Block, Paragraph},
    Frame,
};

pub fn run(preflight_summary: &str, score: Option<&ScoreDocument>) -> Result<()> {
    ratatui::run(|terminal| {
        terminal.draw(|frame| render(frame, preflight_summary, score))?;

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

fn render(frame: &mut Frame, preflight_summary: &str, score: Option<&ScoreDocument>) {
    let score_text = score
        .map(musicxml::format_summary)
        .unwrap_or_else(|| "No score file loaded. Use --open <path> to import one.".to_owned());

    let text = format!(
        "Thespis Studio\n\n\
         MusicXML import shell is active.\n\
         Press q or Esc to exit.\n\n\
         Score summary:\n{score_text}\n\n\
         Startup preflight:\n{preflight_summary}"
    );

    let panel = Paragraph::new(text)
        .block(Block::bordered().title(" Thespis Studio — TUI "))
        .alignment(Alignment::Left);

    frame.render_widget(panel, frame.area());
}
