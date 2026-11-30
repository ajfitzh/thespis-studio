use crate::{
    musicxml::{self, ScoreDocument},
    script::{self, ScriptDocument},
    timeline::{self, ScoreTimeline},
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
    timeline: Option<&ScoreTimeline>,
    script_document: Option<&ScriptDocument>,
) -> Result<()> {
    ratatui::run(|terminal| {
        terminal
            .draw(|frame| render(frame, preflight_summary, score, timeline, script_document))?;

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
    timeline: Option<&ScoreTimeline>,
    script_document: Option<&ScriptDocument>,
) {
    let score_text = score
        .map(musicxml::format_summary)
        .unwrap_or_else(|| "No score file loaded. Use --open <path> to import one.".to_owned());

    let timeline_text = timeline
        .map(|timeline| {
            format!(
                "{}\n{}",
                timeline::format_timeline_summary(timeline),
                timeline::format_event_preview(timeline, 4)
            )
        })
        .unwrap_or_else(|| {
            "No partwise event timeline is available for the selected score.".to_owned()
        });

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

    let cue_text = match (script_document, timeline) {
        (Some(script_document), Some(timeline)) => {
            script::format_cue_resolution_preview(script_document, timeline, 8)
        }
        _ => "Load both a partwise MusicXML score and rehearsal script to resolve cues.".to_owned(),
    };

    let text = format!(
        "Thespis Studio\n\n\
         Script-reader and MusicXML timeline foundation is active.\n\
         Press q or Esc to exit.\n\n\
         Score summary:\n{score_text}\n\n\
         Event timeline:\n{timeline_text}\n\n\
         Script summary:\n{script_text}\n\n\
         Script-to-measure cue resolution:\n{cue_text}\n\n\
         Startup preflight:\n{preflight_summary}"
    );

    let panel = Paragraph::new(text)
        .block(Block::bordered().title(" Thespis Studio — TUI "))
        .alignment(Alignment::Left);

    frame.render_widget(panel, frame.area());
}
