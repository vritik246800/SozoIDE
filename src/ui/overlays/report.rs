//! «Report issue» (F53, `UX.md` §1.30): the title, the text, the box of the diagnosis; then
//! the preview of what leaves and by which way; then the sending.

use super::*;
use crate::{
    app::{ReportDialog, ReportField},
    update::report::Way,
};

pub(in crate::ui) fn render_report(frame: &mut Frame, dialog: Option<&ReportDialog>, area: Rect) {
    let Some(dialog) = dialog else {
        return;
    };
    let muted = Style::default().fg(MUTED);
    let chosen = |field: ReportField| {
        if dialog.field == field && dialog.preview.is_none() {
            Style::default().fg(ACTIVE).add_modifier(Modifier::REVERSED)
        } else {
            Style::default().fg(TEXT)
        }
    };
    let cursor = |field: ReportField| {
        if dialog.field == field {
            "\u{258f}"
        } else {
            ""
        }
    };
    let mut lines: Vec<Line> = Vec::new();
    if dialog.sending.is_some() {
        lines.push(Line::from(Span::styled(
            "Sending\u{2026}",
            Style::default().fg(ACTIVE),
        )));
    } else if let Some(ready) = &dialog.preview {
        lines.push(Line::from(Span::styled("This is what leaves:", muted)));
        lines.push(Line::from(vec![
            Span::styled("Title: ", muted),
            Span::styled(ready.title.clone(), Style::default().fg(TEXT)),
        ]));
        let room = usize::from(area.height).saturating_sub(12).max(2);
        for text in ready.body.lines().take(room) {
            lines.push(Line::from(Span::styled(
                format!("  {text}"),
                Style::default().fg(TEXT),
            )));
        }
        if ready.body.lines().count() > room {
            lines.push(Line::from(Span::styled("  \u{2026}", muted)));
        }
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            match ready.way {
                Way::Gh => "By gh issue create, to the SozoIDE repository on GitHub".to_owned(),
                Way::Browser if ready.cut => {
                    "In your browser, on the SozoIDE issues page (the text cut to fit)".to_owned()
                }
                Way::Browser => "In your browser, on the SozoIDE issues page".to_owned(),
            },
            Style::default().fg(ACTIVE),
        )));
        lines.push(Line::from(Span::styled(
            "Enter sends   Esc goes back",
            Style::default().fg(ACTIVE),
        )));
    } else {
        let report = &dialog.report;
        lines.push(Line::from(vec![
            Span::styled("Title ", muted),
            Span::styled(
                format!("{}{}", report.title, cursor(ReportField::Title)),
                chosen(ReportField::Title),
            ),
        ]));
        lines.push(Line::from(Span::styled("What happened", muted)));
        let text_lines: Vec<&str> = report.text.split('\n').collect();
        let room = usize::from(area.height).saturating_sub(12).max(3);
        let first = text_lines.len().saturating_sub(room);
        for (index, text) in text_lines.iter().enumerate().skip(first) {
            let last = index + 1 == text_lines.len();
            lines.push(Line::from(Span::styled(
                format!(
                    "  {text}{}",
                    if last { cursor(ReportField::Text) } else { "" }
                ),
                chosen(ReportField::Text),
            )));
        }
        lines.push(Line::from(Span::styled(
            format!(
                "{} Attach sozo --diagnose (no personal paths)",
                if report.diagnostics { "[x]" } else { "[ ]" }
            ),
            chosen(ReportField::Attach),
        )));
        lines.push(Line::from(match &dialog.error {
            Some(error) => Span::styled(error.clone(), Style::default().fg(Color::Red)),
            None => Span::styled(
                match dialog.gh {
                    None => "Checking gh\u{2026}",
                    Some(true) => "It will go by gh, signed in as you",
                    Some(false) => "It will open the GitHub page in your browser",
                },
                muted,
            ),
        }));
        lines.push(Line::from(Span::styled(
            "Tab next field   Space ticks   Enter on the box: preview   Esc",
            Style::default().fg(ACTIVE),
        )));
    }
    let height = lines.len() as u16 + 2;
    render_dialog(
        frame,
        dialog_area(area, 76, height),
        1.0,
        " Report an issue ".to_owned(),
        |frame, inner| frame.render_widget(Paragraph::new(lines), inner),
    );
}
