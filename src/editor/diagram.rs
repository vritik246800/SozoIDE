//! A drawn diagram looked at closely (F49, Q107): the viewer of a Mermaid block or a `.mmd`
//! file — real size, «Show all» (fit in the panel), zoom and pan within its edges — and the
//! rule of when a block shows its code. Grid of characters in, grid of characters out; no
//! Ratatui. Zooming out cannot make text smaller in a terminal: below 1:1 the diagram becomes
//! its shape in Braille, 2×4 dots a cell, with no text to read; above, every cell repeats.

use super::{
    OpenFile,
    markdown::{Fence, MarkdownDocument, render_diagram},
    text::char_width,
};

/// The largest diagram the viewer takes, in cells each way: the rest is left out.
pub const MOST_CELLS: usize = 4_000;
/// Zoom levels: below 0, each Braille dot stands for 2^(-zoom-1) cells each way; above 0,
/// every cell is drawn `zoom + 1` times each way.
pub const ZOOM_OUT: i8 = -3;
pub const ZOOM_IN: i8 = 3;

/// The lines of a diagram as cells: a wide character takes two (the second is `None`),
/// control characters become spaces, and nothing goes past `MOST_CELLS`.
pub fn cells(diagram: &[String]) -> Vec<Vec<Option<char>>> {
    diagram
        .iter()
        .take(MOST_CELLS)
        .map(|line| {
            let mut row = Vec::new();
            for character in line.chars() {
                let character = if character.is_control() {
                    ' '
                } else {
                    character
                };
                let width = char_width(character).max(1);
                if row.len() + width > MOST_CELLS {
                    break;
                }
                row.push(Some(character));
                if width == 2 {
                    row.push(None);
                }
            }
            row
        })
        .collect()
}

/// Columns and rows the diagram takes at `zoom`.
pub fn size(cells: &[Vec<Option<char>>], zoom: i8) -> (usize, usize) {
    let width = cells.iter().map(Vec::len).max().unwrap_or(0);
    let height = cells.len();
    match zoom {
        0 => (width, height),
        zoom if zoom > 0 => {
            let factor = zoom as usize + 1;
            (width * factor, height * factor)
        }
        zoom => {
            let dot = 1usize << (-zoom - 1);
            (width.div_ceil(2 * dot), height.div_ceil(4 * dot))
        }
    }
}

/// Where a viewer is: its zoom and the cell at its top left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Viewer {
    pub zoom: i8,
    pub top: usize,
    pub left: usize,
}

impl Viewer {
    /// «Show all»: the largest zoom, at most 1:1, at which the diagram fits in `width` by
    /// `height`; the smallest when nothing fits.
    pub fn show_all(cells: &[Vec<Option<char>>], width: usize, height: usize) -> Self {
        let zoom = (ZOOM_OUT..=0)
            .rev()
            .find(|zoom| Self::fits(cells, *zoom, width, height))
            .unwrap_or(ZOOM_OUT);
        Self {
            zoom,
            top: 0,
            left: 0,
        }
    }

    /// Whether the diagram at `zoom` fits in `width` by `height`.
    pub fn fits(cells: &[Vec<Option<char>>], zoom: i8, width: usize, height: usize) -> bool {
        let (w, h) = size(cells, zoom);
        w <= width && h <= height
    }

    /// One step in (`step > 0`) or out, keeping the middle of the view where it was.
    pub fn zoom_by(&mut self, step: i8, cells: &[Vec<Option<char>>], width: usize, height: usize) {
        let zoom = self.zoom.saturating_add(step).clamp(ZOOM_OUT, ZOOM_IN);
        if zoom == self.zoom {
            return;
        }
        let (old_w, old_h) = size(cells, self.zoom);
        let (new_w, new_h) = size(cells, zoom);
        let middle = |start: usize, view: usize, old: usize, new: usize| {
            let centre = (start + view / 2) as f64 / old.max(1) as f64;
            ((centre * new as f64) as usize).saturating_sub(view / 2)
        };
        self.top = middle(self.top, height, old_h, new_h);
        self.left = middle(self.left, width, old_w, new_w);
        self.zoom = zoom;
        self.pan(0, 0, cells, width, height);
    }

    /// Moves by `rows` and `columns`, never past the edges of the diagram.
    pub fn pan(
        &mut self,
        rows: isize,
        columns: isize,
        cells: &[Vec<Option<char>>],
        width: usize,
        height: usize,
    ) {
        let (w, h) = size(cells, self.zoom);
        self.top = self
            .top
            .saturating_add_signed(rows)
            .min(h.saturating_sub(height));
        self.left = self
            .left
            .saturating_add_signed(columns)
            .min(w.saturating_sub(width));
    }

    /// The zoom as people say it.
    pub fn label(&self) -> String {
        match self.zoom {
            zoom if zoom >= 0 => format!("{}%", (zoom as usize + 1) * 100),
            zoom => format!("{}%", 100 >> -zoom),
        }
    }

    /// What the viewer shows in `width` by `height`: one string per row.
    pub fn view(&self, cells: &[Vec<Option<char>>], width: usize, height: usize) -> Vec<String> {
        let cell = |row: usize, column: usize| -> Option<char> {
            cells.get(row).and_then(|line| line.get(column)).copied()?
        };
        let ink = |row: usize, column: usize| cell(row, column).is_some_and(|c| c != ' ');
        (self.top..self.top + height)
            .map(|y| {
                let mut line = String::new();
                for x in self.left..self.left + width {
                    match self.zoom {
                        0 => match cells.get(y).and_then(|row| row.get(x)) {
                            Some(Some(character))
                                if x + 1 == self.left + width && char_width(*character) == 2 =>
                            {
                                line.push(' ');
                            }
                            Some(Some(character)) => line.push(*character),
                            // The second half of a wide character: drawn by the first, or a
                            // space where the view starts on it.
                            Some(None) if x == self.left => line.push(' '),
                            Some(None) => {}
                            None => line.push(' '),
                        },
                        zoom if zoom > 0 => {
                            let factor = zoom as usize + 1;
                            let character = cell(y / factor, x / factor)
                                .filter(|c| char_width(*c) == 1)
                                .unwrap_or(' ');
                            line.push(character);
                        }
                        zoom => {
                            let dot = 1usize << (-zoom - 1);
                            line.push(braille(|dx, dy| {
                                let (column, row) = ((x * 2 + dx) * dot, (y * 4 + dy) * dot);
                                (0..dot).any(|i| (0..dot).any(|j| ink(row + i, column + j)))
                            }));
                        }
                    }
                }
                line
            })
            .collect()
    }
}

/// The Braille cell whose dot (`dx` 0–1, `dy` 0–3) is on where `on` says.
fn braille(on: impl Fn(usize, usize) -> bool) -> char {
    const BITS: [[u32; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];
    let mut bits = 0;
    for (dx, column) in BITS.iter().enumerate() {
        for (dy, bit) in column.iter().enumerate() {
            if on(dx, dy) {
                bits |= bit;
            }
        }
    }
    char::from_u32(0x2800 + bits).unwrap_or(' ')
}

/// The rows whose Mermaid block shows its code (Q107): the blocks opened with a double click
/// (`toggled`, their first rows) and, only while editing, the one the cursor is in. The mouse
/// over a diagram no longer shows its code.
pub fn code_rows(cursor: usize, editing: bool, toggled: &[usize]) -> Vec<usize> {
    let mut rows = toggled.to_vec();
    if editing {
        rows.push(cursor);
    }
    rows
}

impl MarkdownDocument {
    /// A `.mmd`/`.mermaid` file drawn whole (F49): one diagram of all its lines, or every line
    /// as code when the diagram does not draw.
    pub fn whole_diagram(lines: &[String]) -> Self {
        let fences = render_diagram(lines).map(|diagram| Fence {
            start: 0,
            end: lines.len(),
            language: "mermaid".into(),
            width: 0,
            diagram: Some(diagram),
        });
        Self {
            tables: Vec::new(),
            fences: fences.into_iter().filter(|fence| fence.end > 0).collect(),
            code: vec![true; lines.len()],
            images: Vec::new(),
        }
    }

    /// The source rows of the drawn diagram that `row` is in, and its lines.
    pub fn diagram_at(&self, row: usize) -> Option<(std::ops::Range<usize>, &[String])> {
        let fence = self.fence(row)?;
        Some((fence.start..fence.end, fence.diagram.as_deref()?))
    }
}

impl OpenFile {
    /// Rows that show their Markdown source, by the rule of diagrams: the cursor, the mouse
    /// and the selection inside a drawn diagram leave it drawn; its code shows after a double
    /// click on it or, while editing, with the cursor in it (Q107).
    pub(super) fn diagram_rule(&self, rows: Vec<usize>) -> Vec<usize> {
        let Some(document) = &self.markdown else {
            return rows;
        };
        let mut rows: Vec<usize> = rows
            .into_iter()
            .filter(|row| document.diagram_at(*row).is_none())
            .collect();
        let editing = self.mode == super::Mode::Edit && !self.read_only;
        rows.extend(code_rows(self.cursor_row, editing, &self.diagram_code));
        rows
    }

    /// The diagram at source row `row` and its first row, when it is drawn.
    pub fn diagram_at(&self, row: usize) -> Option<(usize, Vec<String>)> {
        let (rows, lines) = self.markdown.as_ref()?.diagram_at(row)?;
        Some((rows.start, lines.to_vec()))
    }

    /// The first row of the diagram at `row` while it is drawn (not showing its code).
    pub fn drawn_diagram_at(&self, row: usize) -> Option<usize> {
        let (start, _) = self.diagram_at(row)?;
        let code = self.source_rows().into_iter().any(|shown| {
            self.diagram_at(shown)
                .is_some_and(|(other, _)| other == start)
        });
        (!code).then_some(start)
    }

    /// A double click on a diagram: its code, or its drawing again. False when `row` is not in
    /// a Mermaid block that draws.
    pub fn toggle_diagram_code(&mut self, row: usize) -> bool {
        let Some((start, _)) = self.diagram_at(row) else {
            return false;
        };
        match self.diagram_code.iter().position(|shown| *shown == start) {
            Some(index) => drop(self.diagram_code.remove(index)),
            None => self.diagram_code.push(start),
        }
        true
    }

    /// A `.mmd` file whose diagram does not draw: its code is shown, and this says why.
    pub fn diagram_broken(&self) -> bool {
        super::highlight::is_mermaid_path(&self.path)
            && self
                .markdown
                .as_ref()
                .is_some_and(|document| document.fences.is_empty())
            && self.lines.iter().any(|line| !line.trim().is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &[&str]) -> Vec<String> {
        text.iter().map(|line| (*line).to_owned()).collect()
    }

    #[test]
    fn a_diagram_fits_zooms_and_pans_within_its_edges() {
        let diagram = lines(&["┌──────┐", "│ Start│", "└──┬───┘", "   ▼    ", "  End   "]);
        let grid = cells(&diagram);
        assert_eq!(size(&grid, 0), (8, 5));
        // 1:1 shows the text as it is; a small view is a window on it.
        let mut viewer = Viewer::default();
        assert_eq!(viewer.view(&grid, 8, 2), ["┌──────┐", "│ Start│"]);
        assert_eq!(viewer.label(), "100%");
        // Pan stops at the edges.
        viewer.pan(100, 100, &grid, 4, 2);
        assert_eq!((viewer.top, viewer.left), (3, 4));
        assert_eq!(viewer.view(&grid, 4, 2), ["    ", "d   "]);
        viewer.pan(-100, -100, &grid, 4, 2);
        assert_eq!((viewer.top, viewer.left), (0, 0));
        // Show all: 1:1 when it fits, Braille when it does not.
        assert!(Viewer::fits(&grid, 0, 8, 5));
        assert_eq!(Viewer::show_all(&grid, 8, 5).zoom, 0);
        assert!(!Viewer::fits(&grid, 0, 4, 2));
        let all = Viewer::show_all(&grid, 4, 2);
        assert_eq!((all.zoom, all.label()), (-1, "50%".to_owned()));
        let shape = all.view(&grid, 4, 2);
        assert!(
            shape
                .iter()
                .flat_map(|row| row.chars())
                .all(|c| ('\u{2800}'..='\u{28FF}').contains(&c))
        );
        assert_ne!(shape[0], "\u{2800}".repeat(4), "the box is drawn as dots");
        // Zoom in repeats each cell; never past the levels.
        let mut viewer = Viewer::default();
        viewer.zoom_by(1, &grid, 8, 5);
        assert_eq!((viewer.zoom, size(&grid, 1)), (1, (16, 10)));
        // Zooming keeps the middle of the view where it was.
        assert_eq!((viewer.top, viewer.left), (2, 4));
        let corner = Viewer {
            zoom: 1,
            ..Viewer::default()
        };
        assert!(
            corner
                .view(&grid, 16, 2)
                .iter()
                .all(|row| row.starts_with("┌┌──"))
        );
        for _ in 0..10 {
            viewer.zoom_by(1, &grid, 8, 5);
        }
        assert_eq!((viewer.zoom, viewer.label()), (ZOOM_IN, "400%".to_owned()));
        for _ in 0..20 {
            viewer.zoom_by(-1, &grid, 8, 5);
        }
        assert_eq!((viewer.zoom, viewer.label()), (ZOOM_OUT, "12%".to_owned()));
    }

    #[test]
    fn hostile_diagrams_stay_within_their_limits() {
        // Nothing at all.
        let empty = cells(&[]);
        assert_eq!(size(&empty, 0), (0, 0));
        let mut viewer = Viewer::show_all(&empty, 10, 5);
        viewer.pan(5, 5, &empty, 10, 5);
        assert_eq!(viewer.view(&empty, 3, 1), ["   "]);
        // Ten thousand columns, cut at the limit.
        let wide = cells(&["─".repeat(10_000)]);
        assert_eq!(size(&wide, 0).0, MOST_CELLS);
        assert_eq!(Viewer::show_all(&wide, 80, 20).zoom, ZOOM_OUT);
        // Wide and control characters: two cells, a space.
        let mixed = cells(&lines(&["表\u{1b}x\u{7}"]));
        assert_eq!(
            mixed[0],
            [Some('表'), None, Some(' '), Some('x'), Some(' ')]
        );
        let viewer = Viewer::default();
        assert_eq!(viewer.view(&mixed, 5, 1), ["表 x "]);
        // A view that starts or ends on half of a wide character draws a space there.
        let half = Viewer {
            left: 1,
            ..Viewer::default()
        };
        assert_eq!(half.view(&mixed, 2, 1), ["  "]);
        assert_eq!(viewer.view(&mixed, 1, 1), [" "]);
        // Many rows, cut at the limit.
        let tall = cells(&vec!["x".to_owned(); 10_000]);
        assert_eq!(size(&tall, 0).1, MOST_CELLS);
    }

    fn open(name: &str, text: &str) -> (tempfile::TempDir, OpenFile) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(name);
        std::fs::write(&path, text).unwrap();
        let file = OpenFile::load(path, &mut ratatui_image::picker::Picker::halfblocks()).unwrap();
        (directory, file)
    }

    /// What the editor draws, one string per row.
    fn screen(file: &OpenFile) -> String {
        (0..file.display_rows())
            .map(|display| {
                file.display_line(display, 80)
                    .1
                    .iter()
                    .map(|span| span.content.to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn the_mouse_over_a_diagram_keeps_it_drawn_and_a_double_click_shows_its_code() {
        let (_directory, mut file) = open(
            "notes.md",
            "# Notes\n\n```mermaid\ngraph TD\n  Key --> App\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n",
        );
        file.mode = super::super::Mode::View;
        let drawn = |file: &OpenFile| screen(file).contains("│ Key │");
        assert!(drawn(&file));
        // The mouse, the cursor in VIEW and a selection over it: still drawn.
        file.hover_row = Some(4);
        file.move_cursor_to(3, 0);
        assert!(drawn(&file), "{}", screen(&file));
        file.anchor = Some((2, 0));
        assert!(drawn(&file));
        file.anchor = None;
        // A double click shows the code; another one draws it again.
        assert!(file.toggle_diagram_code(4));
        assert!(!drawn(&file) && screen(&file).contains("Key --> App"));
        assert!(file.toggle_diagram_code(3));
        assert!(drawn(&file));
        // Editing with the cursor in it shows the code; outside it, the drawing.
        file.mode = super::super::Mode::Edit;
        assert!(!drawn(&file));
        file.move_cursor_to(0, 0);
        assert!(drawn(&file));
        // Tables stay as they were: the mouse over one shows its source.
        file.hover_row = Some(8);
        assert!(screen(&file).contains("|---|---|"));
        // Not in a diagram: nothing to toggle.
        assert!(!file.toggle_diagram_code(0));
    }

    #[test]
    fn an_mmd_file_opens_drawn_whole_and_a_broken_one_says_why() {
        let (_directory, mut file) = open("flow.mmd", "graph TD\n  Key --> App\n");
        file.mode = super::super::Mode::View;
        let text = screen(&file);
        assert!(text.contains("│ Key │") && !text.contains("-->"), "{text}");
        assert!(!file.diagram_broken());
        assert!(file.toggle_diagram_code(0));
        assert!(screen(&file).contains("Key --> App"));
        let (_directory, broken) = open("broken.mermaid", "notADiagram {{{\n");
        assert!(broken.diagram_broken());
        assert!(screen(&broken).contains("notADiagram"));
        let (_directory, empty) = open("empty.mmd", "");
        assert!(!empty.diagram_broken());
        // A Markdown file is never a broken diagram.
        let (_directory, markdown) = open("a.md", "notADiagram\n");
        assert!(!markdown.diagram_broken());
    }

    #[test]
    fn only_a_double_click_or_editing_shows_the_code_of_a_diagram() {
        assert_eq!(code_rows(4, false, &[]), Vec::<usize>::new());
        assert_eq!(code_rows(4, true, &[]), [4]);
        assert_eq!(code_rows(4, false, &[10]), [10]);
    }
}
