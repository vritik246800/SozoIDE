//! A diagram with the focus (F49, Q107): a click on a drawn Mermaid diagram opens it in a
//! viewer over its panel — the wheel zooms, a drag pans, `+`/`-`/`0`/arrows and `F` (Show
//! all) from the keyboard — and `Esc` goes back to the document. A double click on a diagram,
//! with the viewer open or not, shows its code or draws it again.

use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use super::App;
use crate::editor::Viewer;

const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// The diagram the viewer shows: which tab, the first row of its block, where it is looked at
/// and the point a drag holds.
pub struct DiagramFocus {
    pub tab: usize,
    pub start: usize,
    pub viewer: Viewer,
    pub drag: Option<(u16, u16)>,
    /// The last click, to see a double click.
    clicked: Option<(Instant, (u16, u16))>,
}

impl App {
    /// The cells of the diagram in the viewer, and the room it has (inside the panel's border).
    pub fn diagram_shown(&self) -> Option<(Vec<Vec<Option<char>>>, Rect)> {
        let focus = self.diagram_view.as_ref()?;
        let file = self.open_files.get(focus.tab)?;
        let (_, lines) = file.diagram_at(focus.start)?;
        let area = self.regions.pane_bodies.get(file.pane).copied()?;
        let inner = Rect::new(
            area.x.saturating_add(1),
            area.y.saturating_add(1),
            area.width.saturating_sub(2),
            area.height.saturating_sub(2),
        );
        Some((crate::editor::diagram_cells(&lines), inner))
    }

    /// A click on a drawn diagram at source row `row`: the viewer opens on it at real size;
    /// a second click in the same place soon after shows its code instead.
    pub(in crate::app) fn click_diagram(&mut self, row: usize, point: (u16, u16)) {
        let Some(tab) = self.active_tab else {
            return;
        };
        let Some((start, _)) = self.open_files[tab].diagram_at(row) else {
            return;
        };
        self.diagram_view = Some(DiagramFocus {
            tab,
            start,
            viewer: Viewer::default(),
            drag: None,
            clicked: Some((Instant::now(), point)),
        });
        self.status = "Diagram: wheel or +/- zoom, drag pans, F shows all, Esc goes back".into();
    }

    /// The keys of the viewer; true when it took the key.
    pub(in crate::app) fn handle_diagram_key(&mut self, key: KeyEvent) -> bool {
        let Some((cells, area)) = self.diagram_shown() else {
            self.diagram_view = None;
            return false;
        };
        let Some(focus) = self.diagram_view.as_mut() else {
            return false;
        };
        let (width, height) = (usize::from(area.width), usize::from(area.height));
        let step = if key.modifiers.contains(KeyModifiers::SHIFT) {
            10
        } else {
            1
        };
        let viewer = &mut focus.viewer;
        match key.code {
            KeyCode::Esc => {
                self.diagram_view = None;
                return true;
            }
            KeyCode::Char('+' | '=') => viewer.zoom_by(1, &cells, width, height),
            KeyCode::Char('-' | '_') => viewer.zoom_by(-1, &cells, width, height),
            KeyCode::Char('0') => *viewer = Viewer::default(),
            KeyCode::Char('f' | 'F') => *viewer = Viewer::show_all(&cells, width, height),
            KeyCode::Up => viewer.pan(-step, 0, &cells, width, height),
            KeyCode::Down => viewer.pan(step, 0, &cells, width, height),
            KeyCode::Left => viewer.pan(0, -step, &cells, width, height),
            KeyCode::Right => viewer.pan(0, step, &cells, width, height),
            // Every other key stays here: the document behind does not move.
            _ => {}
        }
        true
    }

    /// The mouse over the viewer; true when it took the event. A click outside its panel
    /// closes it and goes on as a click there.
    pub(in crate::app) fn handle_diagram_mouse(&mut self, mouse: MouseEvent) -> bool {
        let Some((cells, area)) = self.diagram_shown() else {
            self.diagram_view = None;
            return false;
        };
        let Some(focus) = self.diagram_view.as_mut() else {
            return false;
        };
        let point = (mouse.column, mouse.row);
        let inside = point.0 >= area.x
            && point.0 < area.right()
            && point.1 >= area.y
            && point.1 < area.bottom();
        let (width, height) = (usize::from(area.width), usize::from(area.height));
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) if !inside => {
                self.diagram_view = None;
                return false;
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let now = Instant::now();
                let double = focus.clicked.is_some_and(|(at, place)| {
                    place == point && now.duration_since(at) < DOUBLE_CLICK
                });
                focus.clicked = Some((now, point));
                if double {
                    let (tab, start) = (focus.tab, focus.start);
                    self.diagram_view = None;
                    self.open_files[tab].toggle_diagram_code(start);
                    return true;
                }
                focus.drag = Some(point);
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if let Some(from) = focus.drag {
                    let rows = isize::from(from.1 as i16) - isize::from(point.1 as i16);
                    let columns = isize::from(from.0 as i16) - isize::from(point.0 as i16);
                    focus.viewer.pan(rows, columns, &cells, width, height);
                    focus.drag = Some(point);
                }
            }
            MouseEventKind::Up(MouseButton::Left) => focus.drag = None,
            MouseEventKind::ScrollUp if inside => focus.viewer.zoom_by(1, &cells, width, height),
            MouseEventKind::ScrollDown if inside => {
                focus.viewer.zoom_by(-1, &cells, width, height);
            }
            MouseEventKind::Moved => return inside,
            _ => return inside,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn mouse(app: &mut App, kind: MouseEventKind, point: (u16, u16)) {
        app.handle_mouse(MouseEvent {
            kind,
            column: point.0,
            row: point.1,
            modifiers: KeyModifiers::NONE,
        });
    }

    fn key(app: &mut App, code: KeyCode) {
        app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    #[test]
    fn a_click_focuses_a_diagram_the_wheel_zooms_a_drag_pans_and_esc_leaves() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("flow.md");
        let edges = (0..12)
            .map(|index| format!("  Node{index} --> Node{}", index + 1))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(
            &path,
            format!("# Flow\n\n```mermaid\ngraph LR\n{edges}\n```\n"),
        )
        .unwrap();
        let mut app = App::new(PathBuf::from(directory.path())).unwrap();
        app.show_explorer = false;
        app.open_file(path).unwrap();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        // Every transition run to its end before the frame is read.
        let mut draw = |app: &mut App| {
            let later = Instant::now() + Duration::from_secs(2);
            app.tick_at(later);
            app.tick_at(later + Duration::from_secs(2));
            terminal.draw(|frame| crate::ui::draw(frame, app)).unwrap();
            terminal.backend().to_string()
        };
        draw(&mut app);
        let screen = draw(&mut app);
        let row = screen
            .lines()
            .position(|line| line.contains("Node0"))
            .expect("the diagram is drawn") as u16;
        let column = screen
            .lines()
            .nth(row as usize)
            .unwrap()
            .find("Node0")
            .unwrap() as u16;
        let point = (column, row);
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), point);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), point);
        assert!(app.diagram_view.is_some(), "a click focuses the diagram");
        let (cells, area) = app.diagram_shown().unwrap();
        assert!(!Viewer::fits(
            &cells,
            0,
            area.width.into(),
            area.height.into()
        ));
        // The wheel zooms in and out; `F` shows all; `0` is real size again.
        mouse(&mut app, MouseEventKind::ScrollUp, point);
        assert_eq!(app.diagram_view.as_ref().unwrap().viewer.zoom, 1);
        mouse(&mut app, MouseEventKind::ScrollDown, point);
        mouse(&mut app, MouseEventKind::ScrollDown, point);
        assert_eq!(app.diagram_view.as_ref().unwrap().viewer.zoom, -1);
        key(&mut app, KeyCode::Char('0'));
        // A drag pans the other way, never past the edges.
        let held = (area.x + 30, area.y + 2);
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), held);
        mouse(
            &mut app,
            MouseEventKind::Drag(MouseButton::Left),
            (held.0 - 20, held.1),
        );
        mouse(
            &mut app,
            MouseEventKind::Up(MouseButton::Left),
            (held.0 - 20, held.1),
        );
        assert_eq!(app.diagram_view.as_ref().unwrap().viewer.left, 20);
        key(&mut app, KeyCode::Left);
        key(&mut app, KeyCode::Right);
        key(&mut app, KeyCode::Right);
        assert_eq!(app.diagram_view.as_ref().unwrap().viewer.left, 21);
        for _ in 0..usize::from(u16::MAX) / 100 {
            app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
        }
        let viewer = app.diagram_view.as_ref().unwrap().viewer;
        let (width, _) = crate::editor::diagram_size(&cells, 0);
        assert_eq!(viewer.left, width - usize::from(area.width));
        key(&mut app, KeyCode::Char('f'));
        let viewer = app.diagram_view.as_ref().unwrap().viewer;
        assert!(viewer.zoom < 0 && (viewer.top, viewer.left) == (0, 0));
        // Keys stay in the viewer: typing does nothing to the document.
        key(&mut app, KeyCode::Char('x'));
        assert!(!app.open_files[0].dirty);
        // Esc leaves; the document is drawn as before.
        key(&mut app, KeyCode::Esc);
        assert!(app.diagram_view.is_none());
        // A double click shows the code; another one draws it again.
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), point);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), point);
        assert!(app.diagram_view.is_some(), "the first click opens it");
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), point);
        assert!(app.diagram_view.is_none());
        let shown = draw(&mut app);
        assert_eq!(app.open_files[0].diagram_code, [2], "{shown}");
        let shown = draw(&mut app);
        assert!(shown.contains("Node0 --> Node1"), "{shown}");
        app.open_files[0].toggle_diagram_code(3);
        assert!(!draw(&mut app).contains("Node0 --> Node1"));
        // A click outside the panel closes the viewer.
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), point);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), point);
        assert!(app.diagram_view.is_some());
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), (0, 0));
        assert!(app.diagram_view.is_none());
    }
}
