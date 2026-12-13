//! Help's Tools tab (F51, `UX.md` §1.29): the filter, then one row per pack with its mark, its
//! group, its state and its parts.

use super::help::DependencyTable;
use super::*;
use crate::{
    app::ToolsTab,
    update::{deps::Found, tools::State},
};

pub(in crate::ui) fn render_tools(frame: &mut Frame, tab: Option<&ToolsTab>, area: Rect) {
    let Some(tab) = tab else {
        return;
    };
    let muted = Style::default().fg(MUTED);
    let filter = if tab.filtering {
        format!("/{}\u{258f}", tab.filter)
    } else if tab.filter.is_empty() {
        "/ to filter".to_owned()
    } else {
        format!("/{}", tab.filter)
    };
    let mut lines = vec![Line::from(vec![
        Span::styled(filter, Style::default().fg(ACTIVE)),
        Span::styled(
            format!(
                "   Group: {} [G]   State: {} [S]",
                tab.group.map_or("All", |group| group.label()),
                tab.state.map_or("All", State::label)
            ),
            muted,
        ),
    ])];
    let visible = tab.visible();
    if visible.is_empty() {
        lines.push(Line::from(Span::styled(
            "Nothing matches the filter",
            muted,
        )));
    }
    let room = usize::from(area.height).saturating_sub(1).max(1);
    let first = (tab.selected + 1).saturating_sub(room);
    let width = usize::from(area.width);
    for (row, index) in visible.iter().enumerate().skip(first).take(room) {
        let pack = &tab.packs[*index];
        let (state, colour) = match tab.state_of(*index) {
            None => ("Checking", MUTED),
            Some(State::Missing) => ("Missing", Color::Yellow),
            Some(State::Installed) => ("Installed", Color::Green),
            Some(State::UpdateAvailable) => ("Update available", Color::Cyan),
        };
        let found = tab.found_of(*index);
        let parts = pack
            .parts
            .iter()
            .enumerate()
            .map(|(part, component)| {
                let missing = found.is_some_and(|found| found[part] == Found::Missing);
                let mine = tab.installed.has(component.name);
                format!(
                    "{}{}{}",
                    component.program,
                    if missing { " (missing)" } else { "" },
                    if mine { " (by SozoIDE)" } else { "" }
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let mut line = Line::from(vec![
            Span::styled(
                if tab.marked[*index] { "[x] " } else { "[ ] " },
                Style::default().fg(ACTIVE),
            ),
            Span::styled(format!("{:<24}", pack.name), Style::default().fg(TEXT)),
            Span::styled(format!("{:<10}", pack.group.label()), muted),
            Span::styled(format!("{state:<17}"), Style::default().fg(colour)),
            Span::styled(
                parts
                    .chars()
                    .take(width.saturating_sub(55))
                    .collect::<String>(),
                muted,
            ),
        ]);
        if row == tab.selected {
            line = line.style(Style::default().add_modifier(Modifier::REVERSED));
        }
        lines.push(line);
    }
    frame.render_widget(Paragraph::new(lines), area);
}

/// The summary, the header and the rows of the Dependencies tab in `area`; where each row is.
pub(super) fn render_dependencies(
    frame: &mut Frame,
    table: Option<&DependencyTable>,
    area: Rect,
    places: &mut Vec<(usize, Rect)>,
) {
    let Some(table) = table else {
        return;
    };
    let width = usize::from(area.width);
    let cut = |text: &str, room: usize| {
        let text = text
            .chars()
            .take(room.saturating_sub(1))
            .collect::<String>();
        format!("{text:<room$}")
    };
    let (name, kind, status, action) = (28, 16, 18, 8);
    let installed = width.saturating_sub(name + kind + status + action);
    let mut lines = vec![
        table.summary.clone(),
        Line::from(Span::styled(
            format!(
                "{}{}{}{}{}",
                cut("Component", name),
                cut("Kind", kind),
                cut("Installed", installed),
                cut("Status", status),
                cut("Action", action)
            ),
            Style::default().fg(MUTED).add_modifier(Modifier::BOLD),
        )),
    ];
    let room = usize::from(area.height).saturating_sub(lines.len());
    let first = (table.selected + 1).saturating_sub(room);
    for (index, row) in table.rows.iter().enumerate().skip(first).take(room) {
        let (text, colour) = &table.status[index];
        let mut line = Line::from(vec![
            Span::styled(cut(&row[0], name), Style::default().fg(TEXT)),
            Span::styled(cut(&row[1], kind), Style::default().fg(MUTED)),
            Span::styled(cut(&row[2], installed), Style::default().fg(TEXT)),
            Span::styled(cut(text, status), Style::default().fg(*colour)),
            Span::styled(cut(&row[3], action), Style::default().fg(ACTIVE)),
        ]);
        if index == table.selected {
            line = line.style(Style::default().add_modifier(Modifier::REVERSED));
        }
        let y = area.y + lines.len() as u16;
        places.push((index, Rect::new(area.x, y, area.width, 1)));
        lines.push(line);
    }
    frame.render_widget(Paragraph::new(lines), area);
}
