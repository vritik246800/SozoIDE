//! The diagram viewer (F49, `UX.md` §1.30): the diagram over its panel in a double border of
//! the accent colour, the zoom in the title, «Show all [F]» while it is larger than the panel,
//! and the keys at the bottom. Box drawing and the Braille shape in the accent colour, text in
//! the terminal's.

use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, Paragraph},
};

use super::{ACTIVE, MUTED, TEXT};
use crate::{app::App, editor::Viewer};

pub(super) fn render_viewer(frame: &mut Frame, app: &App, area: Rect) {
    let (Some((cells, inner)), Some(focus)) = (app.diagram_shown(), app.diagram_view.as_ref())
    else {
        return;
    };
    let viewer = focus.viewer;
    let (width, height) = (usize::from(inner.width), usize::from(inner.height));
    let lines: Vec<Line> = viewer
        .view(&cells, width, height)
        .into_iter()
        .map(|row| {
            Line::from(
                row.chars()
                    .map(|character| {
                        let accent =
                            matches!(u32::from(character), 0x2500..=0x25FF | 0x2800..=0x28FF);
                        let colour = if accent { ACTIVE } else { TEXT };
                        Span::styled(character.to_string(), Style::default().fg(colour))
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    let mut block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(ACTIVE))
        .title(Span::styled(
            format!(" Diagram {} ", viewer.label()),
            Style::default().fg(ACTIVE).add_modifier(Modifier::BOLD),
        ))
        .title_bottom(Line::from(Span::styled(
            " Wheel/+/- zoom  Drag pan  0 1:1  Esc back ",
            Style::default().fg(MUTED),
        )));
    if !Viewer::fits(&cells, viewer.zoom, width, height) {
        block = block.title_top(
            Line::from(Span::styled(" Show all [F] ", Style::default().fg(ACTIVE))).right_aligned(),
        );
    }
    frame.render_widget(Clear, area);
    frame.render_widget(Paragraph::new(lines).block(block), area);
}
