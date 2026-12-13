//! Help's Settings tab (F52, `UX.md` §1.29): every setting of `settings.toml` with its value,
//! the one being typed, and what happened to the last change.

use super::*;
use crate::{app::SettingsTab, settings};

pub(in crate::ui) fn render_settings(frame: &mut Frame, tab: Option<&SettingsTab>, area: Rect) {
    let Some(tab) = tab else {
        return;
    };
    let muted = Style::default().fg(MUTED);
    let entries = settings::entries(&tab.settings);
    let message = match &tab.message {
        Some(message) if message.starts_with("Could not") || message.contains("takes") => {
            Line::from(Span::styled(
                message.clone(),
                Style::default().fg(Color::Red),
            ))
        }
        Some(message) => Line::from(Span::styled(message.clone(), muted)),
        None => Line::from(Span::styled(
            "Changed at once and written to settings.toml",
            muted,
        )),
    };
    let mut lines = vec![message];
    let room = usize::from(area.height).saturating_sub(1).max(1);
    let first = (tab.selected + 1).saturating_sub(room);
    for (index, (name, value)) in entries.iter().enumerate().skip(first).take(room) {
        let shown = match (&tab.editing, index == tab.selected) {
            (Some(text), true) => format!("{text}\u{258f}"),
            _ => match value {
                toml::Value::String(text) => text.clone(),
                other => other.to_string(),
            },
        };
        let mut spans = vec![
            Span::styled(format!("{name:<24}"), Style::default().fg(TEXT)),
            Span::styled(shown, Style::default().fg(ACTIVE)),
        ];
        if let Some(variable) = settings::forced(name) {
            spans.push(Span::styled(format!("   {variable} decides"), muted));
        }
        let mut line = Line::from(spans);
        if index == tab.selected {
            line = line.style(Style::default().add_modifier(Modifier::REVERSED));
        }
        lines.push(line);
    }
    frame.render_widget(Paragraph::new(lines), area);
}
