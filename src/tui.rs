use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use ratatui::{
    layout::Alignment,
    widgets::{Block, Paragraph},
    Frame,
};

pub fn run(summary: &str) -> Result<()> {
    ratatui::run(|terminal| {
        terminal.draw(|frame| render(frame, summary))?;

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

fn render(frame: &mut Frame, summary: &str) {
    let text = format!(
        "Thespis Studio\n\n\
         Minimal terminal interface is active.\n\
         Press q or Esc to exit.\n\n\
         Startup preflight:\n{summary}"
    );

    let panel = Paragraph::new(text)
        .block(Block::bordered().title(" Thespis Studio — TUI "))
        .alignment(Alignment::Center);

    frame.render_widget(panel, frame.area());
}
