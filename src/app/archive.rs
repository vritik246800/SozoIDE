//! Archives from the Explorer's menu (F50): «Extract Here» and «Extract to Folder» after a
//! question, and «Compress…» — a list of the project to choose from, then a folder from the
//! home folder and the name of the `.zip`. The work runs on a thread; the dialog shows how far
//! it is, Esc stops it, and the end or the error goes to the status bar.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering, mpsc},
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

use crate::archive::{self, Compress, Destination, Progress};

use super::{App, explorer::checked_name};

/// At most this many rows in the list of the project: the rest goes with its folder.
const MOST_ROWS: usize = 5_000;

/// A file or folder of the project in the list of «Compress…».
pub struct ChoiceRow {
    pub path: PathBuf,
    pub depth: usize,
    pub folder: bool,
    pub marked: bool,
}

pub enum ArchiveStep {
    /// What is extracted, and where; Enter goes on.
    Extract {
        archive: PathBuf,
        destination: Destination,
    },
    /// The first row is «Whole project», then the project's tree.
    Choose {
        rows: Vec<ChoiceRow>,
        whole: bool,
        selected: usize,
        include_ignored: bool,
    },
    /// The folder to save in, from the home folder; the name of the `.zip` below it.
    Save {
        job: Box<Compress>,
        folder: PathBuf,
        folders: Vec<PathBuf>,
        /// 0 is «Save here»; then each folder.
        selected: usize,
        name: String,
        typing: bool,
        error: Option<String>,
    },
    /// The `.zip` is there already: Enter writes over it.
    Replace { job: Box<Compress> },
    /// The thread at work.
    Working {
        what: String,
        progress: Arc<Progress>,
        done: mpsc::Receiver<Result<String, String>>,
    },
}

pub struct ArchiveDialog {
    pub step: ArchiveStep,
    /// The list of «Compress…», kept to come back to it with Esc.
    choose: Option<ArchiveStep>,
}

impl App {
    /// «Extract Here» or «Extract to Folder» from the menu: the question first.
    pub(super) fn ask_extract(&mut self, archive: PathBuf, destination: Destination) {
        self.archive = Some(ArchiveDialog {
            step: ArchiveStep::Extract {
                archive,
                destination,
            },
            choose: None,
        });
    }

    /// «Compress…»: the project's tree with what was clicked (or marked) already chosen; the
    /// empty space of the Explorer chooses the whole project.
    pub(super) fn open_compress(&mut self, target: &Path) {
        let chosen = if target == self.root {
            Vec::new()
        } else if self.marked.contains(target) {
            self.chosen_entries()
        } else {
            vec![target.to_path_buf()]
        };
        let rows = project_rows(&self.root, &chosen);
        self.archive = Some(ArchiveDialog {
            step: ArchiveStep::Choose {
                rows,
                whole: chosen.is_empty(),
                selected: 0,
                include_ignored: false,
            },
            choose: None,
        });
    }

    pub(super) fn handle_archive_key(&mut self, key: KeyEvent) {
        let Some(dialog) = self.archive.take() else {
            return;
        };
        self.archive = self.archive_key(dialog, key);
    }

    fn archive_key(&mut self, mut dialog: ArchiveDialog, key: KeyEvent) -> Option<ArchiveDialog> {
        match &mut dialog.step {
            ArchiveStep::Extract {
                archive,
                destination,
            } => match key.code {
                KeyCode::Esc => return None,
                KeyCode::Enter => {
                    let (archive, destination) = (archive.clone(), *destination);
                    let name = file_name(&archive);
                    dialog.step = working(format!("Extracting {name}"), move |progress| {
                        archive::extract(&archive, destination, archive::LIMITS, progress).map(
                            |done| {
                                let mut said = format!(
                                    "Extracted {} file{} into {}",
                                    done.files,
                                    if done.files == 1 { "" } else { "s" },
                                    done.folder.display()
                                );
                                if done.left_out > 0 {
                                    said.push_str(&format!(
                                        " ({} links or special files left out)",
                                        done.left_out
                                    ));
                                }
                                said
                            },
                        )
                    });
                }
                _ => {}
            },
            ArchiveStep::Choose {
                rows,
                whole,
                selected,
                include_ignored,
            } => match key.code {
                KeyCode::Esc => return None,
                KeyCode::Up => *selected = selected.saturating_sub(1),
                KeyCode::Down => *selected = (*selected + 1).min(rows.len()),
                KeyCode::PageUp => *selected = selected.saturating_sub(10),
                KeyCode::PageDown => *selected = (*selected + 10).min(rows.len()),
                KeyCode::Char(' ') if *selected == 0 => {
                    // Off again, nothing is left chosen: what showed chosen was the project.
                    if *whole {
                        rows.iter_mut().for_each(|row| row.marked = false);
                    }
                    *whole = !*whole;
                }
                // With «Whole project» every row shows chosen: Space takes only this one out
                // (D19).
                KeyCode::Char(' ') => {
                    if *whole {
                        rows.iter_mut().for_each(|row| row.marked = true);
                        *whole = false;
                    }
                    let row = &mut rows[*selected - 1];
                    row.marked = !row.marked;
                }
                KeyCode::Char('a' | 'A') => {
                    let all = *whole || rows.iter().all(|row| row.marked);
                    rows.iter_mut().for_each(|row| row.marked = !all);
                    *whole = false;
                }
                KeyCode::Char('i' | 'I') => *include_ignored = !*include_ignored,
                KeyCode::Enter => {
                    let chosen: Vec<PathBuf> = rows
                        .iter()
                        .filter(|row| row.marked)
                        .map(|row| row.path.clone())
                        .collect();
                    if !*whole && chosen.is_empty() {
                        self.status = "Choose something to compress (Space)".into();
                        return Some(dialog);
                    }
                    let name = if *whole || chosen.len() > 1 {
                        file_name(&self.root)
                    } else {
                        file_name(&chosen[0])
                    };
                    let job = Box::new(Compress {
                        root: self.root.clone(),
                        chosen,
                        whole: *whole,
                        include_ignored: *include_ignored,
                        target: PathBuf::new(),
                        replace: false,
                    });
                    let folder = home();
                    let step = ArchiveStep::Save {
                        job,
                        folders: subfolders(&folder),
                        folder,
                        selected: 0,
                        name: format!("{name}.zip"),
                        typing: false,
                        error: None,
                    };
                    dialog.choose = Some(std::mem::replace(&mut dialog.step, step));
                }
                _ => {}
            },
            ArchiveStep::Save {
                job,
                folder,
                folders,
                selected,
                name,
                typing,
                error,
            } => {
                *error = None;
                match key.code {
                    KeyCode::Esc => {
                        dialog.step = dialog.choose.take()?;
                    }
                    KeyCode::Tab | KeyCode::BackTab => *typing = !*typing,
                    KeyCode::Up if !*typing => *selected = selected.saturating_sub(1),
                    KeyCode::Down if !*typing => {
                        *selected = (*selected + 1).min(folders.len());
                    }
                    KeyCode::Backspace if *typing => {
                        name.pop();
                    }
                    KeyCode::Char(character)
                        if *typing
                            && !character.is_control()
                            && !key.modifiers.contains(KeyModifiers::CONTROL) =>
                    {
                        name.push(character);
                    }
                    KeyCode::Backspace => {
                        if let Some(parent) = folder.parent() {
                            let left = folder.clone();
                            *folder = parent.to_path_buf();
                            *folders = subfolders(folder);
                            *selected =
                                folders.iter().position(|f| *f == left).map_or(0, |i| i + 1);
                        }
                    }
                    KeyCode::Enter if !*typing && *selected > 0 => {
                        if let Some(inside) = folders.get(*selected - 1).cloned() {
                            *folder = inside;
                            *folders = subfolders(folder);
                            *selected = 0;
                        }
                    }
                    KeyCode::Enter if !*typing => *typing = true,
                    KeyCode::Enter => match zip_name(name) {
                        Err(problem) => *error = Some(problem),
                        Ok(file) => {
                            let mut job = std::mem::take(job);
                            job.target = folder.join(file);
                            dialog.step = if job.target.symlink_metadata().is_ok() {
                                ArchiveStep::Replace { job }
                            } else {
                                compressing(job)
                            };
                        }
                    },
                    _ => {}
                }
            }
            ArchiveStep::Replace { job } => match key.code {
                KeyCode::Esc => return None,
                KeyCode::Enter => {
                    let mut job = std::mem::take(job);
                    job.replace = true;
                    dialog.step = compressing(job);
                }
                _ => {}
            },
            ArchiveStep::Working { progress, .. } => {
                if key.code == KeyCode::Esc {
                    progress.cancel.store(true, Ordering::Relaxed);
                }
            }
        }
        Some(dialog)
    }

    /// The mouse over the dialog, which takes all of it (F50, ciclo 49): the wheel moves the
    /// choice 3 rows; a click on a row of the list chooses and marks it, on a folder chooses it
    /// and a second click goes in, on the name starts typing it.
    pub(super) fn handle_archive_mouse(&mut self, mouse: MouseEvent) {
        use super::input::contains;
        let point = (mouse.column, mouse.row);
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        match mouse.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let code = if mouse.kind == MouseEventKind::ScrollUp {
                    KeyCode::Up
                } else {
                    KeyCode::Down
                };
                if let Some(ArchiveStep::Save { typing, .. }) =
                    self.archive.as_mut().map(|dialog| &mut dialog.step)
                {
                    *typing = false;
                }
                for _ in 0..3 {
                    self.handle_archive_key(key(code));
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let row = self
                    .regions
                    .archive_rows
                    .iter()
                    .find(|(_, area)| contains(*area, point))
                    .map(|(row, _)| *row);
                let on_name = contains(self.regions.archive_name, point);
                let Some(dialog) = &mut self.archive else {
                    return;
                };
                match (&mut dialog.step, row) {
                    (ArchiveStep::Choose { selected, .. }, Some(row)) => {
                        *selected = row;
                        self.handle_archive_key(key(KeyCode::Char(' ')));
                    }
                    (
                        ArchiveStep::Save {
                            selected, typing, ..
                        },
                        Some(row),
                    ) => {
                        let again = *selected == row && !*typing;
                        (*selected, *typing) = (row, false);
                        if again {
                            self.handle_archive_key(key(KeyCode::Enter));
                        }
                    }
                    (ArchiveStep::Save { typing, .. }, None) if on_name => *typing = true,
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// In the tick: the end of the thread's work, said in the status bar.
    pub(super) fn tick_archive(&mut self) {
        let Some(ArchiveDialog {
            step: ArchiveStep::Working { done, .. },
            ..
        }) = &self.archive
        else {
            return;
        };
        let result = match done.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("The work stopped".into()),
        };
        self.archive = None;
        self.status = result.unwrap_or_else(|error| error);
        if let Err(error) = self.refresh_entries() {
            self.status = error.to_string();
        }
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "archive".into())
}

/// The work on a thread, with its progress for the dialog.
fn working(
    what: String,
    work: impl FnOnce(&Progress) -> anyhow::Result<String> + Send + 'static,
) -> ArchiveStep {
    let progress = Arc::new(Progress::default());
    let (sender, done) = mpsc::channel();
    let shared = Arc::clone(&progress);
    std::thread::spawn(move || {
        let _ = sender.send(work(&shared).map_err(|error| format!("{error:#}")));
    });
    ArchiveStep::Working {
        what,
        progress,
        done,
    }
}

fn compressing(job: Box<Compress>) -> ArchiveStep {
    let name = file_name(&job.target);
    working(format!("Compressing into {name}"), move |progress| {
        archive::compress(&job, progress).map(|done| {
            let mut said = format!(
                "Compressed {} file{} into {}",
                done.files,
                if done.files == 1 { "" } else { "s" },
                job.target.display()
            );
            if done.left_out > 0 {
                said.push_str(&format!(" ({} left out)", done.left_out));
            }
            said
        })
    })
}

/// The name typed for the archive, with `.zip` at the end; never a path.
fn zip_name(name: &str) -> Result<String, String> {
    let name = checked_name(name).map_err(|error| error.to_string())?;
    Ok(if name.to_ascii_lowercase().ends_with(".zip") {
        name.to_owned()
    } else {
        format!("{name}.zip")
    })
}

/// The home folder (`%USERPROFILE%` on Windows), where «Save to…» starts.
fn home() -> PathBuf {
    directories::BaseDirs::new()
        .map(|base| base.home_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The folders inside `folder`, by name, without the hidden ones.
fn subfolders(folder: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(folder)
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
                .map(|entry| entry.path())
                .collect()
        })
        .unwrap_or_default();
    found.sort_by_key(|path| file_name(path).to_lowercase());
    found
}

/// The project's tree in the order of the Explorer, without what `.gitignore` leaves out;
/// `chosen` already marked.
fn project_rows(root: &Path, chosen: &[PathBuf]) -> Vec<ChoiceRow> {
    let walk = ignore::WalkBuilder::new(root)
        .hidden(false)
        .require_git(false)
        .filter_entry(|entry| entry.file_name() != ".git")
        .sort_by_file_path(|a, b| a.cmp(b))
        .build();
    walk.flatten()
        .filter(|entry| entry.depth() > 0)
        .take(MOST_ROWS)
        .map(|entry| ChoiceRow {
            folder: entry.file_type().is_some_and(|kind| kind.is_dir()),
            marked: chosen.iter().any(|chosen| chosen == entry.path()),
            depth: entry.depth() - 1,
            path: entry.into_path(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    use super::*;

    fn key(app: &mut App, code: KeyCode) {
        app.handle_archive_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    /// Until the thread is done and its end is in the status bar.
    fn finish(app: &mut App) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while app.archive.is_some() {
            assert!(Instant::now() < deadline, "the work never ended");
            std::thread::sleep(Duration::from_millis(10));
            app.tick_archive();
        }
    }

    #[test]
    fn the_menu_extracts_an_archive_and_compress_opens_its_list() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        std::fs::create_dir(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/a.txt"), "A").unwrap();
        let mut zip = zip::ZipWriter::new(std::fs::File::create(root.join("pack.zip")).unwrap());
        zip.start_file("inside.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut zip, b"IN").unwrap();
        zip.finish().unwrap();
        let mut app = App::new(root.to_path_buf()).unwrap();

        // An archive gets both Extract entries and Compress; a folder only Compress.
        let row = app
            .entries
            .iter()
            .position(|entry| entry.path == root.join("pack.zip"))
            .unwrap();
        app.open_entry_menu(Some(row), (1, 1));
        let actions = &app.entry_menu.as_ref().unwrap().actions;
        assert!(actions.contains(&super::super::EntryAction::ExtractHere));
        assert!(actions.contains(&super::super::EntryAction::ExtractFolder));
        assert!(actions.contains(&super::super::EntryAction::Compress));
        app.choose_entry_action(super::super::EntryAction::ExtractFolder);
        // Nothing is written before Enter; Esc writes nothing at all.
        assert!(matches!(
            app.archive.as_ref().unwrap().step,
            ArchiveStep::Extract { .. }
        ));
        assert!(!root.join("pack").exists());
        key(&mut app, KeyCode::Esc);
        assert!(app.archive.is_none() && !root.join("pack").exists());
        app.ask_extract(root.join("pack.zip"), Destination::Folder);
        key(&mut app, KeyCode::Enter);
        finish(&mut app);
        assert_eq!(
            std::fs::read_to_string(root.join("pack/inside.txt")).unwrap(),
            "IN"
        );
        assert!(
            app.status.starts_with("Extracted 1 file into"),
            "{}",
            app.status
        );
        assert!(
            app.entries
                .iter()
                .any(|entry| entry.path == root.join("pack"))
        );

        let docs = app
            .entries
            .iter()
            .position(|entry| entry.path == root.join("docs"))
            .unwrap();
        app.open_entry_menu(Some(docs), (1, 1));
        let actions = &app.entry_menu.as_ref().unwrap().actions;
        assert!(!actions.contains(&super::super::EntryAction::ExtractHere));
        app.choose_entry_action(super::super::EntryAction::Compress);
        let Some(ArchiveDialog {
            step: ArchiveStep::Choose { rows, whole, .. },
            ..
        }) = &app.archive
        else {
            panic!("the list of Compress");
        };
        assert!(!whole);
        assert!(
            rows.iter()
                .any(|row| row.path == root.join("docs") && row.marked)
        );
        assert!(
            rows.iter()
                .any(|row| row.path == root.join("docs/a.txt") && !row.marked)
        );

        // A broken archive: the error in the status bar, nothing written.
        std::fs::write(root.join("broken.zip"), "no").unwrap();
        app.archive = None;
        app.ask_extract(root.join("broken.zip"), Destination::Folder);
        key(&mut app, KeyCode::Enter);
        finish(&mut app);
        assert!(app.status.contains("Not a valid .zip"), "{}", app.status);
        assert!(!root.join("broken").exists());
    }

    fn project() -> (tempfile::TempDir, App) {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("proj");
        std::fs::create_dir_all(root.join("src")).unwrap();
        for name in ["src/main.rs", "a.txt", "b.txt", "c.txt"] {
            std::fs::write(root.join(name), "x").unwrap();
        }
        let mut app = App::new(root.clone()).unwrap();
        app.open_compress(&root);
        (directory, app)
    }

    fn list(app: &App) -> (Vec<bool>, bool, usize) {
        let ArchiveStep::Choose {
            rows,
            whole,
            selected,
            ..
        } = &app.archive.as_ref().unwrap().step
        else {
            panic!("the list of Compress");
        };
        (
            rows.iter().map(|row| row.marked).collect(),
            *whole,
            *selected,
        )
    }

    fn drawn(app: &mut App) -> Vec<String> {
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
        terminal.draw(|frame| crate::ui::draw(frame, app)).unwrap();
        terminal
            .backend()
            .to_string()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn whole_project_shows_every_row_chosen_and_space_takes_one_out() {
        let (_directory, mut app) = project();
        let (marked, whole, _) = list(&app);
        assert!(whole && marked.iter().all(|on| !on));
        // Drawn: every row of the project says it is chosen (`[x]`), none `[ ]`.
        let screen = drawn(&mut app).join("\n");
        assert_eq!(screen.matches("[x]").count(), marked.len() + 1, "{screen}");
        assert!(!screen.contains("[ ]"), "{screen}");
        // Space on a row takes out only that one; the rest stay chosen.
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Char(' '));
        let (marked, whole, _) = list(&app);
        assert!(!whole);
        assert_eq!(
            marked
                .iter()
                .enumerate()
                .filter(|(_, on)| !**on)
                .map(|(row, _)| row)
                .collect::<Vec<_>>(),
            [1]
        );
        // `A` with everything chosen lets go of everything; Whole project on and off again
        // leaves nothing chosen.
        key(&mut app, KeyCode::Up);
        key(&mut app, KeyCode::Up);
        key(&mut app, KeyCode::Char(' '));
        key(&mut app, KeyCode::Char('a'));
        assert_eq!(list(&app).0, vec![false; marked.len()]);
        key(&mut app, KeyCode::Char(' '));
        key(&mut app, KeyCode::Char(' '));
        assert_eq!(list(&app), (vec![false; marked.len()], false, 0));
        // Conformance vector of LEAN_ALGORITHMS (D19): 5 rows, whole, Space on row 3 (index 2).
        let (_directory, mut app) = project();
        for _ in 0..3 {
            key(&mut app, KeyCode::Down);
        }
        key(&mut app, KeyCode::Char(' '));
        assert_eq!(list(&app).0, [true, true, false, true, true]);
    }

    #[test]
    fn the_mouse_scrolls_and_chooses_in_compress() {
        let (_directory, mut app) = project();
        drawn(&mut app);
        let mouse = |app: &mut App, kind, (column, row): (u16, u16)| {
            app.handle_mouse(MouseEvent {
                kind,
                column,
                row,
                modifiers: KeyModifiers::NONE,
            });
        };
        let place = |app: &App, index: usize| {
            let (_, area) = app
                .regions
                .archive_rows
                .iter()
                .find(|(row, _)| *row == index)
                .unwrap();
            (area.x + 4, area.y)
        };
        assert_eq!(
            app.regions.archive_rows.len(),
            6,
            "Whole project and 5 rows"
        );
        // The wheel moves the choice 3 rows at a time, never past the ends.
        let at = place(&app, 0);
        mouse(&mut app, MouseEventKind::ScrollDown, at);
        assert_eq!(list(&app).2, 3);
        let at = place(&app, 0);
        mouse(&mut app, MouseEventKind::ScrollDown, at);
        assert_eq!(list(&app).2, 5);
        let at = place(&app, 0);
        mouse(&mut app, MouseEventKind::ScrollUp, at);
        assert_eq!(list(&app).2, 2);
        // A click on «Whole project» turns it off; a click on a row chooses and marks it.
        let at = place(&app, 0);
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), at);
        assert!(!list(&app).1);
        let at = place(&app, 4);
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), at);
        let (marked, _, selected) = list(&app);
        assert_eq!((selected, marked[3]), (4, true));
        // A click outside the dialog closes nothing and chooses nothing.
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), (0, 0));
        assert_eq!(list(&app).0, marked);

        // Save to: a click chooses a folder, a second click goes in; a click on the name types.
        key(&mut app, KeyCode::Enter);
        let Some(ArchiveDialog {
            step: ArchiveStep::Save {
                folder, folders, ..
            },
            ..
        }) = &mut app.archive
        else {
            panic!("Save to");
        };
        let out = _directory.path().join("out");
        std::fs::create_dir_all(out.join("inner")).unwrap();
        *folder = out.clone();
        *folders = subfolders(&out);
        drawn(&mut app);
        let inner = place(&app, 1);
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), inner);
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), inner);
        let ArchiveStep::Save { folder, .. } = &app.archive.as_ref().unwrap().step else {
            panic!();
        };
        assert_eq!(*folder, out.join("inner"));
        drawn(&mut app);
        let name = app.regions.archive_name;
        mouse(
            &mut app,
            MouseEventKind::Down(MouseButton::Left),
            (name.x + 2, name.y),
        );
        let ArchiveStep::Save { typing, .. } = &app.archive.as_ref().unwrap().step else {
            panic!();
        };
        assert!(*typing);
    }

    #[test]
    fn compress_chooses_files_then_a_folder_from_home_and_writes_the_zip() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("proj");
        let out = directory.path().join("out");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(out.join("inner")).unwrap();
        std::fs::write(root.join("src/main.rs"), "fn main() {}").unwrap();
        std::fs::write(root.join("notes.txt"), "n").unwrap();
        let mut app = App::new(root.clone()).unwrap();
        app.open_compress(&root);
        let ArchiveStep::Choose { whole, rows, .. } = &app.archive.as_ref().unwrap().step else {
            panic!();
        };
        assert!(*whole, "the empty space chooses the whole project");
        assert_eq!(rows.len(), 3);

        // Space on «Whole project» turns it off; Enter with nothing chosen stays.
        key(&mut app, KeyCode::Char(' '));
        key(&mut app, KeyCode::Enter);
        assert!(app.status.contains("Choose something"));
        // `A` chooses every row; Space on notes.txt takes it out again.
        key(&mut app, KeyCode::Char('a'));
        let notes = {
            let ArchiveStep::Choose { rows, .. } = &app.archive.as_ref().unwrap().step else {
                panic!();
            };
            rows.iter()
                .position(|row| row.path.ends_with("notes.txt"))
                .unwrap()
        };
        for _ in 0..=notes {
            key(&mut app, KeyCode::Down);
        }
        key(&mut app, KeyCode::Char(' '));
        key(&mut app, KeyCode::Enter);

        // The folder starts at home; point it at `out` as if Backspace and Enter got there.
        let Some(ArchiveDialog {
            step: ArchiveStep::Save {
                folder, folders, ..
            },
            ..
        }) = &mut app.archive
        else {
            panic!("Save to");
        };
        assert_eq!(*folder, home());
        *folder = out.clone();
        *folders = subfolders(&out);
        assert_eq!(*folders, [out.join("inner")]);
        // Into `inner`, Backspace back up with `inner` chosen, then Esc returns to the list
        // and Enter to here again.
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Enter);
        key(&mut app, KeyCode::Backspace);
        let ArchiveStep::Save {
            folder, selected, ..
        } = &app.archive.as_ref().unwrap().step
        else {
            panic!();
        };
        assert_eq!((folder.clone(), *selected), (out.clone(), 1));
        key(&mut app, KeyCode::Up);
        // «Save here», then the name: a path is refused, a plain name gets `.zip`.
        key(&mut app, KeyCode::Enter);
        for _ in 0..8 {
            key(&mut app, KeyCode::Backspace);
        }
        for character in "../x".chars() {
            key(&mut app, KeyCode::Char(character));
        }
        key(&mut app, KeyCode::Enter);
        let ArchiveStep::Save { error, .. } = &app.archive.as_ref().unwrap().step else {
            panic!();
        };
        assert!(error.is_some(), "a name with / is refused");
        for _ in 0..4 {
            key(&mut app, KeyCode::Backspace);
        }
        for character in "code".chars() {
            key(&mut app, KeyCode::Char(character));
        }
        key(&mut app, KeyCode::Enter);
        finish(&mut app);
        let target = out.join("code.zip");
        assert!(
            app.status.starts_with("Compressed 1 file into"),
            "{}",
            app.status
        );
        let names: Vec<String> = {
            let mut zip = zip::ZipArchive::new(std::fs::File::open(&target).unwrap()).unwrap();
            (0..zip.len())
                .map(|index| zip.by_index(index).unwrap().name().unwrap().into_owned())
                .collect()
        };
        assert!(names.contains(&"src/main.rs".to_owned()));
        assert!(!names.iter().any(|name| name.contains("notes")));

        // Again into the same name: the question, and Esc leaves the first as it was.
        let before = std::fs::read(&target).unwrap();
        app.archive = Some(ArchiveDialog {
            step: ArchiveStep::Replace {
                job: Box::new(Compress {
                    root: root.clone(),
                    chosen: vec![root.join("notes.txt")],
                    whole: false,
                    include_ignored: false,
                    target: target.clone(),
                    replace: false,
                }),
            },
            choose: None,
        });
        key(&mut app, KeyCode::Esc);
        assert_eq!(std::fs::read(&target).unwrap(), before);
    }
}
