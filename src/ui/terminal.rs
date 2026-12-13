//! A terminal panel: the shell of the tab on screen (two side by side when split), its tabs on
//! the right of the top border (F04, Q59, TODO 5.2.4), the text chosen with the mouse in reverse
//! (Q57), and the search of its history (`F3`, TODO 5.1.2).

use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::Line,
};
use tui_term::widget::{Cursor, PseudoTerminal};

use crate::app::{Action, App, BOTTOM_TERMINALS, Focus, Regions, terminal_panes};

use super::{ACTIVE, MATCH, MUTED, TEXT, panel_block};

pub(super) fn render_terminal(
    frame: &mut Frame,
    app: &App,
    regions: &mut Regions,
    area: Rect,
    panel: Focus,
) {
    let bottom = panel == Focus::BottomTerminal;
    let (terminals, name, action) = if bottom {
        (
            &app.bottom_terminal,
            "Bottom terminal",
            Action::BottomTerminal,
        )
    } else {
        (&app.right_terminal, "Right terminal", Action::RightTerminal)
    };
    let focused = app.focus == panel;
    let terminal = terminals.current();
    // ` 1 x `, ` 2 vim x ` and ` + ` (three at most), and ` | ` to split; the split tab is one,
    // ` 1 zsh | 2 vim x ` (Q120).
    let count = terminals.tabs.len();
    let closable = count > 1;
    let groups = terminals.tab_groups();
    let labels = groups
        .iter()
        .map(|group| {
            let label = group
                .iter()
                .map(|&index| match &terminals.renaming {
                    Some(typed) if index == terminals.active => format!("{} {typed}_", index + 1),
                    _ => terminals.label(index),
                })
                .collect::<Vec<_>>()
                .join(" | ");
            if closable {
                format!(" {label} x ")
            } else {
                format!(" {label} ")
            }
        })
        .collect::<Vec<_>>();
    let add = count < BOTTOM_TERMINALS;
    let tabs_width = labels
        .iter()
        .map(|label| Line::from(label.as_str()).width() as u16 + 1)
        .sum::<u16>()
        + if add { 4 } else { 0 }
        + 4;
    let scrollback = terminal.scrollback();
    let icon = app.icon("dev-terminal");
    let history = if scrollback > 0 {
        format!(" [history: {scrollback}]")
    } else {
        String::new()
    };
    // The title gives way to the tabs: without its key, then only the icon.
    let room = usize::from(area.width.saturating_sub(tabs_width + 3));
    let title = [
        format!(" {icon} {name} [{}]{history} ", app.keys.label(action)),
        format!(" {icon} {name}{history} "),
        format!(" {icon} "),
    ]
    .into_iter()
    .find(|title| Line::from(title.as_str()).width() <= room)
    .unwrap_or_default();
    let block = panel_block(title, focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    // The split tab: its two shells one above the other when the panel is on a side
    // (`stacked`), else side by side (F04); the cursor only in the one with the focus.
    let shown = terminal_panes(terminals, inner);
    for (index, place) in &shown {
        let shell = &terminals.tabs[*index];
        let on_screen = *index == terminals.active;
        if let Ok(parser) = shell.parser.read() {
            let cursor =
                Cursor::default().visibility(focused && on_screen && shell.scrollback() == 0);
            frame.render_widget(PseudoTerminal::new(parser.screen()).cursor(cursor), *place);
        }
    }
    if shown.len() == 2 && terminals.stacked {
        let y = shown[1].1.y.saturating_sub(1);
        let line = "─".repeat(usize::from(inner.width));
        frame
            .buffer_mut()
            .set_string(inner.x, y, line, Style::default().fg(MUTED));
    } else if shown.len() == 2 {
        let x = shown[1].1.x.saturating_sub(1);
        for y in inner.y..inner.bottom() {
            frame
                .buffer_mut()
                .set_string(x, y, "│", Style::default().fg(MUTED));
        }
    }
    // The shell with the focus: where its chosen text and its search are drawn.
    let screen = shown
        .iter()
        .find(|(index, _)| *index == terminals.active)
        .map_or(inner, |(_, place)| *place);
    if let Some(selection) = app
        .terminal_selection
        .filter(|chosen| chosen.panel == panel)
    {
        let inner = screen;
        let (start, end) = selection.bounds();
        let buffer = frame.buffer_mut();
        for row in start.0..=end.0.min(inner.height.saturating_sub(1)) {
            let from = if row == start.0 { start.1 } else { 0 };
            let to = if row == end.0 { end.1 } else { inner.width };
            for column in from..=to.min(inner.width.saturating_sub(1)) {
                buffer[(inner.x + column, inner.y + row)]
                    .modifier
                    .toggle(Modifier::REVERSED);
            }
        }
    }
    if let Some(search) = &terminals.search {
        render_search(frame, search, screen);
    }
    if area.height == 0 || area.width < tabs_width + 4 {
        return;
    }
    let mut x = area.right() - 1 - tabs_width;
    let button = Style::default().fg(TEXT).add_modifier(Modifier::REVERSED);
    let current = Style::default()
        .fg(ACTIVE)
        .add_modifier(Modifier::BOLD | Modifier::REVERSED);
    for (group, label) in groups.iter().zip(&labels) {
        let width = Line::from(label.as_str()).width() as u16;
        let (style, index) = if group.contains(&terminals.active) {
            (current, terminals.active)
        } else {
            (button, group[0])
        };
        frame.buffer_mut().set_string(x, area.y, label, style);
        let (tab, close) = if closable {
            (
                Rect::new(x, area.y, width - 2, 1),
                Rect::new(x + width - 2, area.y, 2, 1),
            )
        } else {
            (Rect::new(x, area.y, width, 1), Rect::default())
        };
        regions.terminal_tabs.push((panel, index, tab, close));
        x += width + 1;
    }
    if add {
        frame.buffer_mut().set_string(x, area.y, " + ", button);
        regions
            .terminal_add
            .push((panel, Rect::new(x, area.y, 3, 1)));
        x += 4;
    }
    // The button shows how the shells would share the panel: columns, or one above the other.
    let split = if terminals.split_pair().is_some() {
        current
    } else {
        button
    };
    let glyph = app.icon(if terminals.stacked {
        "fa-bars"
    } else {
        "fa-columns"
    });
    frame
        .buffer_mut()
        .set_string(x, area.y, format!(" {glyph} "), split);
    regions
        .terminal_split
        .push((panel, Rect::new(x, area.y, 3, 1)));
}

/// The occurrences of the search marked on screen and its bar on the last row.
fn render_search(frame: &mut Frame, search: &crate::terminal::TerminalSearch, area: Rect) {
    if area.height == 0 || area.width < 10 {
        return;
    }
    let query: Vec<char> = search.query.to_lowercase().chars().collect();
    let buffer = frame.buffer_mut();
    if !query.is_empty() {
        for y in area.y..area.bottom() {
            let row: Vec<char> = (area.x..area.right())
                .map(|x| {
                    buffer[(x, y)]
                        .symbol()
                        .chars()
                        .next()
                        .unwrap_or(' ')
                        .to_lowercase()
                        .next()
                        .unwrap_or(' ')
                })
                .collect();
            let mut at = 0;
            while at + query.len() <= row.len() {
                if row[at..at + query.len()] == query[..] {
                    for column in at..at + query.len() {
                        buffer[(area.x + column as u16, y)].set_style(MATCH);
                    }
                    at += query.len();
                } else {
                    at += 1;
                }
            }
        }
    }
    let count = match (search.query.is_empty(), search.matches.len()) {
        (true, _) => String::new(),
        (false, 0) => "  no results".to_owned(),
        (false, total) => format!("  {}/{total}", search.index + 1),
    };
    let bar = format!(
        " Find: {}_{count}   Enter older  Shift+Enter newer  Esc ",
        search.query
    );
    let y = area.bottom() - 1;
    let line: String = bar.chars().take(usize::from(area.width)).collect();
    buffer.set_string(
        area.x,
        y,
        format!("{line:<width$}", width = usize::from(area.width)),
        Style::default().fg(TEXT).add_modifier(Modifier::REVERSED),
    );
}
