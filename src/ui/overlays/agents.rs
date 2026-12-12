//! The Agents panel (`Alt+A`, F55, F56) and the consent dialog of an AI CLI's request
//! (`UX.md` §1.32).

use super::*;
use crate::{
    agents::clients::CLIENTS,
    app::{McpItem, ServerState},
};

/// The panel: the folder's switch, the servers, the AI CLIs, the subagents, the notes and the
/// last requests.
pub(in crate::ui) fn render_agents(frame: &mut Frame, app: &App, area: Rect) {
    let Some(panel) = &app.mcp.panel else {
        return;
    };
    let items = app.agents_items();
    let selected = panel.selected.min(items.len().saturating_sub(1));
    let heading = |text: &str| {
        Line::from(Span::styled(
            text.to_owned(),
            Style::default().add_modifier(Modifier::BOLD),
        ))
    };
    let mut lines = vec![Line::from(vec![
        Span::styled("Agents: ", Style::default().fg(MUTED)),
        if app.mcp.on {
            Span::styled("ON", Style::default().fg(ACTIVE))
        } else {
            Span::styled("OFF", Style::default().fg(MUTED))
        },
        Span::styled(
            "   Space on/off   S stop   Enter act   Esc close",
            Style::default().fg(MUTED),
        ),
    ])];
    let row = |index: usize, spans: Vec<Span<'static>>| {
        let line = Line::from(spans);
        if index == selected {
            line.style(Style::default().add_modifier(Modifier::REVERSED))
        } else {
            line
        }
    };
    lines.push(heading("Servers (mcp.toml)"));
    if app.mcp.servers.is_empty() {
        lines.push(Line::from(Span::styled(
            "  None: add [servers.<name>] command = \"…\" to mcp.toml in the settings folder",
            Style::default().fg(MUTED),
        )));
    }
    for (index, item) in items.iter().enumerate() {
        match item {
            McpItem::Server(server) => {
                let view = &app.mcp.servers[*server];
                let (state, colour) = match &view.state {
                    ServerState::Off => ("off".to_owned(), MUTED),
                    ServerState::Starting => ("starting".to_owned(), MUTED),
                    ServerState::Ready => (format!("ready, {} tools", view.tools.len()), ACTIVE),
                    ServerState::Failed(why) => (format!("failed: {why}"), Color::Red),
                };
                let from = if view.config.project {
                    " (project)"
                } else {
                    ""
                };
                lines.push(row(
                    index,
                    vec![
                        Span::raw(format!("  {}{from}  ", view.config.name)),
                        Span::styled(state, Style::default().fg(colour)),
                    ],
                ));
            }
            McpItem::Client(client) => {
                if items
                    .iter()
                    .position(|item| matches!(item, McpItem::Client(_)))
                    == Some(index)
                {
                    lines.push(heading("AI CLIs (Enter adds sozo --mcp)"));
                }
                let client = &CLIENTS[*client];
                lines.push(row(
                    index,
                    vec![
                        Span::raw(format!("  {}  ", client.name)),
                        Span::styled(client.command(None), Style::default().fg(MUTED)),
                    ],
                ));
            }
            McpItem::Subagents => {
                lines.push(heading("Claude Code"));
                lines.push(row(
                    index,
                    vec![Span::raw(
                        "  The five roles as subagents (.claude/agents/sozo-*.md)",
                    )],
                ));
            }
            McpItem::Note(note) => {
                if items
                    .iter()
                    .position(|item| matches!(item, McpItem::Note(_)))
                    == Some(index)
                {
                    lines.push(heading("Knowledge (Enter opens, Delete forgets)"));
                }
                lines.push(row(index, vec![Span::raw(format!("  {note}"))]));
            }
        }
    }
    lines.push(heading("Requests"));
    if app.mcp.log.is_empty() {
        lines.push(Line::from(Span::styled(
            "  None yet: run an AI CLI in a SozoIDE terminal with sozo --mcp added",
            Style::default().fg(MUTED),
        )));
    }
    for line in app.mcp.log.iter().rev().take(8) {
        lines.push(Line::from(Span::styled(
            format!("  {line}"),
            Style::default().fg(MUTED),
        )));
    }
    let width = 100.min(area.width.saturating_sub(4));
    let height = (lines.len() as u16 + 2).min(area.height.saturating_sub(2));
    let title = format!(
        " MCP and AI agents: {} ",
        crate::app::agents_folder(&app.root)
    );
    render_dialog(
        frame,
        dialog_area(area, width, height),
        1.0,
        title,
        |frame, inner| {
            let inner = Rect::new(
                inner.x + 1,
                inner.y,
                inner.width.saturating_sub(2),
                inner.height,
            );
            frame.render_widget(Paragraph::new(lines), inner);
        },
    );
}

/// An AI CLI's request that writes or runs: its exact effect, `Enter` once or `Esc`.
pub(in crate::ui) fn render_consent(frame: &mut Frame, app: &App, area: Rect) {
    let Some(pending) = &app.mcp.consent else {
        return;
    };
    let width = 100.min(area.width.saturating_sub(4));
    let label = pending
        .rows
        .iter()
        .map(|(label, _)| label.len())
        .max()
        .unwrap_or(0)
        + 2;
    let mut lines: Vec<Line> = pending
        .rows
        .iter()
        .map(|(name, value)| {
            let colour = if matches!(*name, "Command" | "File") {
                ACTIVE
            } else {
                TEXT
            };
            Line::from(vec![
                Span::styled(format!("{name:<label$}"), Style::default().fg(MUTED)),
                Span::styled(value.clone(), Style::default().fg(colour)),
            ])
        })
        .collect();
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Enter: allow once   Esc: refuse",
        Style::default().fg(MUTED),
    )));
    let paragraph = Paragraph::new(lines).wrap(Wrap { trim: false });
    let height = (paragraph.line_count(width.saturating_sub(4)) as u16 + 2)
        .min(area.height.saturating_sub(2));
    let role = pending
        .role
        .as_deref()
        .map_or(String::new(), |role| format!(" [{role}]"));
    let title = format!(
        " {}{role} asks to {} ",
        crate::mcp::tools::clean(&pending.client),
        crate::mcp::tools::clean(&pending.tool)
    );
    render_dialog(
        frame,
        dialog_area(area, width, height),
        1.0,
        title,
        |frame, inner| {
            let inner = Rect::new(
                inner.x + 1,
                inner.y,
                inner.width.saturating_sub(2),
                inner.height,
            );
            frame.render_widget(paragraph, inner);
        },
    );
}
