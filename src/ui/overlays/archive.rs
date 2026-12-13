//! The archive dialogs of the Explorer (F50, `UX.md` §1.27): the question before extracting,
//! the list and the folder of «Compress…», the question before writing over a `.zip`, and the
//! work in progress.

use std::sync::atomic::Ordering;

use super::*;
use crate::{
    app::{ArchiveStep, human_size},
    archive::Destination,
};

pub(in crate::ui) fn render_archive(frame: &mut Frame, app: &mut App, area: Rect) {
    app.regions.archive_rows.clear();
    app.regions.archive_name = Rect::default();
    let Some(dialog) = &app.archive else {
        return;
    };
    // The list rows drawn (their index and line in the dialog) and the line of the name.
    let mut placed: Vec<(usize, u16)> = Vec::new();
    let mut name_line = None;
    let shown = |path: &std::path::Path| {
        path.strip_prefix(&app.root)
            .ok()
            .filter(|inside| !inside.as_os_str().is_empty())
            .map_or_else(
                || path.display().to_string(),
                |inside| inside.display().to_string(),
            )
    };
    let muted = |text: String| Line::from(Span::styled(text, Style::default().fg(MUTED)));
    let (title, lines, height): (&str, Vec<Line>, u16) = match &dialog.step {
        ArchiveStep::Extract {
            archive,
            destination,
        } => {
            let parent = archive.parent().unwrap_or(&app.root);
            let into = match destination {
                Destination::Here => shown(parent),
                Destination::Folder => {
                    let folder =
                        crate::archive::free_name(parent, &crate::archive::folder_name(archive));
                    format!("{}/", shown(&folder))
                }
            };
            let lines = vec![
                Line::from(vec![
                    Span::styled("Extract ", Style::default().fg(TEXT)),
                    Span::styled(shown(archive), Style::default().fg(ACTIVE)),
                ]),
                Line::from(vec![
                    Span::styled("into    ", Style::default().fg(TEXT)),
                    Span::styled(into, Style::default().fg(ACTIVE)),
                ]),
                Line::from(""),
                muted("Nothing is written over a file that exists; links out and".into()),
                muted("special files are left out.".into()),
                Line::from(""),
                Line::from(Span::styled(
                    "Enter extracts   Esc cancels",
                    Style::default().fg(ACTIVE),
                )),
            ];
            (" Extract ", lines, 9)
        }
        ArchiveStep::Choose {
            rows,
            whole,
            selected,
            include_ignored,
        } => {
            let room = area.height.saturating_sub(10).clamp(3, 20) as usize;
            let first = selected.saturating_sub(room - 1);
            let mark = |on: bool| if on { "[x] " } else { "[ ] " };
            let mut lines = vec![muted(format!(
                "Space/click marks  A all  I ignored: {}  Enter next  Esc",
                if *include_ignored { "in" } else { "out" }
            ))];
            let all = std::iter::once((mark(*whole), "Whole project".to_owned(), 0, true, ACTIVE))
                .chain(rows.iter().map(|row| {
                    let name = row
                        .path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let (icon, colour) = if row.folder {
                        (app.icon("custom-folder"), ACTIVE)
                    } else {
                        file_icon(&row.path)
                    };
                    // «Whole project» chooses every row, and every row says so.
                    (
                        mark(row.marked || *whole),
                        format!("{icon} {name}"),
                        row.depth + 1,
                        false,
                        colour,
                    )
                }));
            for (index, (mark, name, depth, bold, colour)) in all.enumerate().skip(first).take(room)
            {
                let mut line = Line::from(vec![
                    Span::raw("  ".repeat(depth)),
                    Span::styled(mark, Style::default().fg(ACTIVE)),
                    Span::styled(
                        name,
                        Style::default().fg(if bold { ACTIVE } else { colour }),
                    ),
                ]);
                if index == *selected {
                    line = line.style(Style::default().add_modifier(Modifier::REVERSED));
                }
                placed.push((index, lines.len() as u16));
                lines.push(line);
            }
            let height = lines.len() as u16 + 2;
            (" Compress: choose ", lines, height)
        }
        ArchiveStep::Save {
            folder,
            folders,
            selected,
            name,
            typing,
            error,
            ..
        } => {
            let room = area.height.saturating_sub(12).clamp(3, 16) as usize;
            let first = selected.saturating_sub(room - 1);
            let mut lines = vec![
                Line::from(vec![
                    Span::styled("Save to ", Style::default().fg(TEXT)),
                    Span::styled(folder.display().to_string(), Style::default().fg(ACTIVE)),
                ]),
                muted("Enter/click opens  Backspace goes up  Tab the name  Esc back".into()),
            ];
            let rows = std::iter::once(". (save here)".to_owned()).chain(folders.iter().map(|f| {
                format!(
                    "{} {}",
                    app.icon("custom-folder"),
                    f.file_name().unwrap_or_default().to_string_lossy()
                )
            }));
            for (index, row) in rows.enumerate().skip(first).take(room) {
                let mut line = Line::from(Span::styled(row, Style::default().fg(ACTIVE)));
                if index == *selected && !typing {
                    line = line.style(Style::default().add_modifier(Modifier::REVERSED));
                }
                placed.push((index, lines.len() as u16));
                lines.push(line);
            }
            lines.push(Line::from(""));
            name_line = Some(lines.len() as u16);
            let mut field = Line::from(vec![
                Span::styled("Name: ", Style::default().fg(TEXT)),
                Span::styled(
                    format!("{name}{}", if *typing { "\u{258f}" } else { "" }),
                    Style::default().fg(ACTIVE),
                ),
            ]);
            if *typing {
                field = field.style(Style::default().add_modifier(Modifier::REVERSED));
            }
            lines.push(field);
            lines.push(match error {
                Some(error) => {
                    Line::from(Span::styled(error.clone(), Style::default().fg(Color::Red)))
                }
                None => muted("Enter on the name compresses".into()),
            });
            let height = lines.len() as u16 + 2;
            (" Compress: save to ", lines, height)
        }
        ArchiveStep::Replace { job } => {
            let name = job.target.file_name().unwrap_or_default().to_string_lossy();
            let folder = job.target.parent().unwrap_or(&job.target).display();
            let lines = vec![
                Line::from(format!("{name} is already in {folder}.")),
                Line::from(""),
                Line::from(Span::styled(
                    "Enter writes over it   Esc keeps it",
                    Style::default().fg(ACTIVE),
                )),
            ];
            (" Replace? ", lines, 5)
        }
        ArchiveStep::Working { what, progress, .. } => {
            let files = progress.files.load(Ordering::Relaxed);
            let bytes = progress.bytes.load(Ordering::Relaxed);
            let lines = vec![
                busy(spinner(app.motion.elapsed()), &format!("{what}\u{2026}")),
                muted(format!(
                    "{files} file{}, {}",
                    if files == 1 { "" } else { "s" },
                    human_size(bytes)
                )),
                Line::from(""),
                Line::from(Span::styled(
                    if progress.cancel.load(Ordering::Relaxed) {
                        "Stopping\u{2026}"
                    } else {
                        "Esc stops"
                    },
                    Style::default().fg(ACTIVE),
                )),
            ];
            (" Working ", lines, 6)
        }
    };
    let area = dialog_area(area, 72, height);
    let mut body = Rect::default();
    render_dialog(frame, area, 1.0, title.to_owned(), |frame, inner| {
        body = inner;
        frame.render_widget(Paragraph::new(lines), inner);
    });
    let row = |line: u16| Rect::new(body.x, body.y + line, body.width, 1);
    app.regions.archive_rows = placed
        .into_iter()
        .filter(|(_, line)| *line < body.height)
        .map(|(index, line)| (index, row(line)))
        .collect();
    if let Some(line) = name_line.filter(|line| *line < body.height) {
        app.regions.archive_name = row(line);
    }
}
