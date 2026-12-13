//! Each folder opens as it was left, as VS Code does (F28): the folders open in the Explorer,
//! the tabs with their cursors, the active tab and the panels, kept per folder in
//! `sessions.toml` in the settings folder. Written within a second of a change and on quit.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::{App, Focus, Tile};

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub(super) struct Session {
    expanded: Vec<PathBuf>,
    active: Option<PathBuf>,
    explorer: bool,
    bottom_terminal: bool,
    right_terminal: bool,
    explorer_width: u16,
    right_terminal_width: u16,
    bottom_terminal_height: u16,
    tabs: Vec<Tab>,
    /// The layout (F39) and the lengths of the panels moved to another side; a session from
    /// before them has none.
    #[serde(default)]
    tiles: Option<Tile>,
    #[serde(default)]
    other_lengths: Option<[u16; 3]>,
    /// Whether the user trusts this folder to run its code (F45); none until it is asked.
    #[serde(default)]
    trusted: Option<bool>,
    /// The editor in two panes as sessions before the grid kept it, by the direction and the
    /// tab of the other pane (TODO 2.2.5): read, never written.
    #[serde(default, skip_serializing)]
    split: Option<(super::SplitDirection, PathBuf)>,
    /// The editor's panes (F19, TODO 4.2.2) and the tab on screen in each, by its place in
    /// `tabs`; a tree that cannot be used is left out.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient"
    )]
    panes: Option<super::PaneTree>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    shown: Vec<usize>,
    /// The text of the search of the file, when it was open.
    #[serde(default)]
    search: Option<String>,
    /// The breakpoints with what each waits for (TODO 3.2.2).
    #[serde(default)]
    breakpoints: Vec<SavedBreakpoint>,
    /// Whether the AI CLIs may reach this SozoIDE for this folder (F56): off until turned on.
    #[serde(default)]
    agents: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
struct SavedBreakpoint {
    path: PathBuf,
    row: usize,
    #[serde(default)]
    condition: Option<String>,
    #[serde(default)]
    hits: Option<String>,
    #[serde(default)]
    log: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
struct Tab {
    path: PathBuf,
    row: usize,
    column: usize,
    /// The first row on screen (TODO 2.2.5).
    #[serde(default)]
    scroll: u16,
    /// The pane of the tab (F19); 0 in a session from before the grid.
    #[serde(default, skip_serializing_if = "is_zero")]
    pane: usize,
    /// Where a video or a song was left, in seconds (TODO 5.1.7).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    position: Option<f64>,
}

/// A tree of the wrong shape or type is left out, not the whole session with it.
fn lenient<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<super::PaneTree>, D::Error> {
    Ok(toml::Value::deserialize(deserializer)
        .ok()
        .and_then(|value| value.try_into().ok()))
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

/// Where the sessions are kept. Debug builds (tests, `cargo run`) neither read nor write them,
/// like the updater's settings; the tests set their own file.
pub(super) fn sessions_path() -> Option<PathBuf> {
    if cfg!(debug_assertions) || cfg!(test) {
        return None;
    }
    directories::ProjectDirs::from("", "", "SozoIDE")
        .map(|directories| directories.config_dir().join("sessions.toml"))
}

/// Every folder's session, by its full path; none when the file is missing, and a file that
/// cannot be read is kept aside (`storage`).
fn load(path: &Path) -> BTreeMap<String, Session> {
    crate::storage::read(path)
}

fn key(root: &Path) -> String {
    root.canonicalize()
        .unwrap_or_else(|_| root.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

impl App {
    fn session(&self) -> Session {
        Session {
            expanded: self
                .entries
                .iter()
                .filter(|entry| entry.expanded)
                .map(|entry| entry.path.clone())
                .collect(),
            active: self
                .active_tab
                .and_then(|index| self.open_files.get(index))
                .map(|file| file.path.clone()),
            explorer: self.show_explorer,
            bottom_terminal: self.show_bottom_terminal,
            right_terminal: self.show_right_terminal,
            explorer_width: self.explorer_width,
            right_terminal_width: self.right_terminal_width,
            bottom_terminal_height: self.bottom_terminal_height,
            tabs: self
                .open_files
                .iter()
                .map(|file| Tab {
                    path: file.path.clone(),
                    row: file.cursor_row,
                    column: file.cursor_column,
                    scroll: file.scroll,
                    pane: file.pane,
                    position: file
                        .media
                        .as_ref()
                        .and_then(|media| media.video())
                        .map(|video| video.position().as_secs_f64())
                        .filter(|seconds| *seconds > 0.0),
                })
                .collect(),
            tiles: Some(self.tiles.clone()),
            other_lengths: Some([
                self.explorer_height,
                self.right_terminal_height,
                self.bottom_terminal_width,
            ]),
            trusted: self.trust,
            agents: self.mcp.on,
            split: None,
            panes: self.grid.as_ref().map(|grid| grid.tree.clone()),
            shown: self.grid.as_ref().map_or_else(Vec::new, |_| {
                (0..self.pane_count())
                    .filter_map(|pane| self.shown_tab(pane))
                    .collect()
            }),
            search: self
                .search
                .as_ref()
                .filter(|search| search.scope == crate::editor::SearchScope::CurrentFile)
                .filter(|search| search.title.is_none() && !search.query.is_empty())
                .map(|search| search.query.clone()),
            // In the order of the files: the session compares equal when nothing changed.
            breakpoints: self
                .breakpoints
                .iter()
                .collect::<BTreeMap<_, _>>()
                .into_iter()
                .flat_map(|(path, rows)| rows.iter().map(move |row| (path, *row)))
                .map(|(path, row)| {
                    let options = self
                        .breakpoint_options
                        .get(&(path.clone(), row))
                        .cloned()
                        .unwrap_or_default();
                    SavedBreakpoint {
                        path: path.clone(),
                        row,
                        condition: options.condition,
                        hits: options.hits,
                        log: options.log,
                    }
                })
                .collect(),
        }
    }

    /// Writes this folder's session when it changed since it was last written; the other
    /// folders' sessions in the file stay.
    pub(super) fn save_session(&mut self) {
        let Some(path) = self.sessions.clone() else {
            return;
        };
        let session = self.session();
        if self.saved_session.as_ref() == Some(&session) {
            return;
        }
        let mut sessions = load(&path);
        sessions.insert(key(&self.root), session.clone());
        let written = toml::to_string(&sessions)
            .ok()
            .is_some_and(|text| crate::storage::write(&path, &text).is_ok());
        if written {
            self.saved_session = Some(session);
        }
    }

    /// Puts back the folder as it was left: what no longer exists is skipped.
    pub(super) fn restore_session(&mut self) -> Result<()> {
        let Some(session) = self
            .sessions
            .as_deref()
            .map(load)
            .and_then(|mut sessions| sessions.remove(&key(&self.root)))
        else {
            return Ok(());
        };
        // Before any tab opens: a language server starts with the first file of its language.
        if session.trusted.is_some() {
            self.trust = session.trusted;
        }
        if session.agents {
            self.turn_agents(true);
        }
        self.entries.clear();
        Self::collect_entries(&self.root, 0, &session.expanded, &mut self.entries)?;
        self.folders = self.folder_times();
        let mut gone = Vec::new();
        // Where each saved tab opened, by its place in `tabs`.
        let mut opened = Vec::new();
        for (saved, tab) in session.tabs.iter().enumerate() {
            if !tab.path.is_file() {
                gone.push(
                    tab.path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                );
                continue;
            }
            let before = self.open_files.len();
            // A file already open, or one waiting for its question, has no new tab.
            if self.open_file(tab.path.clone()).is_err() || self.open_files.len() == before {
                continue;
            }
            opened.push((saved, before));
            let Some(file) = self.open_files.last_mut() else {
                continue;
            };
            file.move_cursor_to(tab.row, tab.column);
            file.scroll = tab.scroll;
            file.follow_cursor = false;
            // A video waits for Space instead of playing as the folder opens.
            if let Some(media) = file.media.as_mut()
                && media.video().is_some()
            {
                media.control(crate::media::Control::Play);
                if let Some(seconds) = tab
                    .position
                    .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
                {
                    media.resume_at(std::time::Duration::from_secs_f64(seconds.min(1e7)));
                }
            }
        }
        self.restore_panes(&session, &opened);
        if let Some(index) = session
            .active
            .and_then(|active| self.open_files.iter().position(|file| file.path == active))
        {
            // Not the tab opened last: the panes show what they showed.
            self.active_tab = None;
            self.select_tab(index);
        }
        self.focus = if self.open_files.is_empty() {
            Focus::Explorer
        } else {
            Focus::Editor
        };
        self.show_explorer = session.explorer;
        self.show_bottom_terminal = session.bottom_terminal;
        self.show_right_terminal = session.right_terminal;
        self.explorer_width = session.explorer_width.max(10);
        self.right_terminal_width = session.right_terminal_width.max(10);
        self.bottom_terminal_height = session.bottom_terminal_height.max(3);
        if let Some(tiles) = session.tiles.filter(Tile::is_complete) {
            self.tiles = tiles;
        }
        if let Some([explorer, right, bottom]) = session.other_lengths {
            self.explorer_height = explorer.max(3);
            self.right_terminal_height = right.max(3);
            self.bottom_terminal_width = bottom.max(10);
        }
        for saved in session.breakpoints {
            if !saved.path.is_file() {
                continue;
            }
            self.breakpoints
                .entry(saved.path.clone())
                .or_default()
                .insert(saved.row);
            let options = crate::debug::Breakpoint {
                condition: saved.condition,
                hits: saved.hits,
                log: saved.log,
            };
            if options != crate::debug::Breakpoint::default() {
                self.breakpoint_options
                    .insert((saved.path, saved.row), options);
            }
        }
        if let Some(query) = session.search {
            self.open_search(crate::editor::SearchScope::CurrentFile);
            let active = self.active_tab.and_then(|index| self.open_files.get(index));
            if let Some(search) = &mut self.search {
                search.push_str(&query, &self.root, active);
            }
        }
        // Tabs whose files are gone say so instead of going without a word (TODO 2.2.5).
        self.status = match gone.as_slice() {
            [] => "Ready".into(),
            [one] => format!("{one} was deleted since the last time: its tab is not open"),
            many => format!(
                "{} files were deleted since the last time: {}",
                many.len(),
                many.join(", ")
            ),
        };
        self.saved_session = Some(self.session());
        Ok(())
    }

    /// The panes as they were (F19): each tab back in its pane and each pane showing its tab;
    /// a pane whose tabs are all gone closes. A session from before the grid with the editor
    /// split opens in two panes, its other tab alone in the second. A tree that cannot be
    /// used (too many panes, too deep, numbered wrong) leaves the editor whole.
    fn restore_panes(&mut self, session: &Session, opened: &[(usize, usize)]) {
        let tab = |saved: usize| {
            opened
                .iter()
                .find(|(place, _)| *place == saved)
                .map(|(_, index)| *index)
        };
        let (tree, wanted) = match (&session.panes, &session.split) {
            (Some(tree), _) if tree.is_valid() => {
                let count = tree.panes().len();
                // A pane the tree does not have becomes the first (`number_panes`).
                for (saved, index) in opened {
                    self.open_files[*index].pane = session.tabs[*saved].pane;
                }
                let wanted = (0..count)
                    .map(|pane| session.shown.get(pane).and_then(|saved| tab(*saved)))
                    .collect::<Vec<_>>();
                (tree.clone(), wanted)
            }
            (None, Some((direction, other))) if self.open_files.len() > 1 => {
                let Some(other) = self.open_files.iter().position(|file| file.path == *other)
                else {
                    return;
                };
                self.open_files[other].pane = 1;
                let tree = super::PaneTree::split(
                    *direction,
                    super::PaneTree::Pane(0),
                    super::PaneTree::Pane(1),
                );
                (tree, vec![None, Some(other)])
            }
            _ => return,
        };
        self.grid = Some(super::Grid {
            shown: vec![0; wanted.len()],
            tree,
        });
        for (pane, shown) in wanted.into_iter().enumerate().rev() {
            self.refill(pane, shown);
        }
        self.number_panes();
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::super::PaneTree;
    use super::*;

    #[test]
    fn a_session_keeps_the_scroll_the_split_and_the_search_and_says_what_was_deleted() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().join("project");
        fs::create_dir_all(&project).unwrap();
        let long = "line\n".repeat(300);
        for name in ["a.txt", "b.txt", "gone.txt"] {
            fs::write(project.join(name), &long).unwrap();
        }
        let sessions = directory.path().join("sessions.toml");
        let mut app = App::new(project.clone()).unwrap();
        app.sessions = Some(sessions.clone());
        for name in ["a.txt", "b.txt", "gone.txt"] {
            app.open_file(project.join(name)).unwrap();
        }
        app.open_files[0].scroll = 120;
        let drag = super::super::TabDrag {
            tab: 1,
            previous: Some(0),
            zone: None,
        };
        app.drop_tab(drag, 0, super::super::DropZone::Right);
        app.select_tab(0);
        app.open_search(crate::editor::SearchScope::CurrentFile);
        app.search.as_mut().unwrap().query = "line".into();
        app.save_session();
        fs::remove_file(project.join("gone.txt")).unwrap();

        let mut again = App::new(project.clone()).unwrap();
        again.sessions = Some(sessions);
        again.restore_session().unwrap();
        assert_eq!(again.open_files.len(), 2);
        assert_eq!(again.open_files[0].scroll, 120);
        assert_eq!(again.pane_count(), 2);
        let other = again.shown_tab(1).unwrap();
        assert_eq!(again.open_files[other].name, "b.txt");
        assert_eq!(again.active_file().unwrap().name, "a.txt");
        assert_eq!(again.search.as_ref().unwrap().query, "line");
        assert!(
            again.status.contains("gone.txt was deleted"),
            "{}",
            again.status
        );
    }

    /// A folder with `names` open, its session written and read back as a TOML table.
    fn saved(names: &[&str]) -> (tempfile::TempDir, PathBuf, PathBuf, toml::Table) {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().join("project");
        fs::create_dir_all(&project).unwrap();
        let sessions = directory.path().join("sessions.toml");
        let mut app = App::new(project.clone()).unwrap();
        app.sessions = Some(sessions.clone());
        for name in names {
            fs::write(project.join(name), *name).unwrap();
            app.open_file(project.join(name)).unwrap();
        }
        app.select_tab(0);
        app.save_session();
        let table = toml::from_str(&fs::read_to_string(&sessions).unwrap()).unwrap();
        (directory, project, sessions, table)
    }

    fn reopened(project: &Path, sessions: &Path, table: &toml::Table) -> App {
        fs::write(sessions, toml::to_string(table).unwrap()).unwrap();
        let mut app = App::new(project.to_path_buf()).unwrap();
        app.sessions = Some(sessions.to_path_buf());
        app.restore_session().unwrap();
        app
    }

    fn folder(table: &mut toml::Table) -> &mut toml::Table {
        table.iter_mut().next().unwrap().1.as_table_mut().unwrap()
    }

    #[test]
    fn an_old_session_with_two_panes_opens_in_the_new_tree() {
        // The format of 0.9.3: no pane in the tabs, the split as its direction and the path
        // of the other pane's tab.
        let (_directory, project, sessions, mut table) = saved(&["a.txt", "b.txt", "c.txt"]);
        let other = project.join("b.txt").to_string_lossy().into_owned();
        let split = toml::Value::Array(vec!["Rows".into(), other.into()]);
        folder(&mut table).insert("split".into(), split);
        let again = reopened(&project, &sessions, &table);
        let names = |pane| {
            again
                .pane_tabs(pane)
                .iter()
                .map(|tab| again.open_files[*tab].name.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(again.open_files.len(), 3, "no tab is lost");
        let tree = PaneTree::split(
            super::super::SplitDirection::Rows,
            PaneTree::Pane(0),
            PaneTree::Pane(1),
        );
        assert_eq!(again.grid.as_ref().unwrap().tree, tree);
        assert_eq!(
            (names(0), names(1)),
            (vec!["a.txt", "c.txt"], vec!["b.txt"])
        );
        assert_eq!(again.active_file().unwrap().name, "a.txt");
        assert_eq!(again.open_files[again.shown_tab(1).unwrap()].name, "b.txt");
        // Written again, it is in the new form and reads the same.
        let mut written = again;
        written.saved_session = None;
        written.save_session();
        let text = fs::read_to_string(&sessions).unwrap();
        assert!(
            text.contains("panes") && !text.contains("split ="),
            "{text}"
        );
        let table = toml::from_str(&text).unwrap();
        let third = reopened(&project, &sessions, &table);
        assert_eq!(third.grid, written.grid);
        assert_eq!(third.pane_tabs(1), written.pane_tabs(1));
    }

    #[test]
    fn a_saved_tab_that_opens_no_new_tab_moves_no_other_cursor() {
        // The same file twice (the two copies of Alt+S): the second opens no tab, and its
        // cursor went to the tab opened before it.
        let (_directory, project, sessions, mut table) = saved(&["a.txt", "b.txt"]);
        for name in ["a.txt", "b.txt"] {
            fs::write(project.join(name), "one\ntwo\nthree\n").unwrap();
        }
        let tabs = folder(&mut table)["tabs"].as_array_mut().unwrap();
        tabs[1]
            .as_table_mut()
            .unwrap()
            .insert("row".into(), 2.into());
        let mut twin = tabs[0].clone();
        twin.as_table_mut().unwrap().insert("pane".into(), 1.into());
        tabs.push(twin);
        let again = reopened(&project, &sessions, &table);
        assert_eq!(again.open_files.len(), 2);
        assert_eq!(again.open_files[1].cursor_row, 2, "b.txt keeps its cursor");
    }

    #[test]
    fn a_broken_or_too_deep_pane_tree_is_left_out() {
        use super::super::SplitDirection::Columns;
        let (_directory, project, sessions, table) = saved(&["a.txt", "b.txt", "c.txt"]);
        let tree = |tree: &PaneTree| toml::Value::try_from(tree).unwrap();
        // Ten panes in a row: more than the editor has and deeper than allowed.
        let deep = (1..10).fold(PaneTree::Pane(0), |tree, pane| {
            PaneTree::split(Columns, tree, PaneTree::Pane(pane))
        });
        let twice = PaneTree::split(Columns, PaneTree::Pane(0), PaneTree::Pane(0));
        let gap = PaneTree::split(Columns, PaneTree::Pane(0), PaneTree::Pane(5));
        let hostile = [
            tree(&deep),
            tree(&twice),
            tree(&gap),
            tree(&PaneTree::Pane(0)),
            toml::Value::String("Split\u{0}../../".into()),
            toml::Value::Integer(-1),
            toml::Value::Array(vec![]),
        ];
        for panes in hostile {
            let mut table = table.clone();
            let session = folder(&mut table);
            session.insert("panes".into(), panes.clone());
            session.insert("shown".into(), vec![99, 0, 7].into());
            // Tabs in panes past the eighth, as a tree of ten would have them.
            let tabs = session["tabs"].as_array_mut().unwrap();
            for (tab, pane) in tabs.iter_mut().zip([0, 8, 9]) {
                tab.as_table_mut()
                    .unwrap()
                    .insert("pane".into(), pane.into());
            }
            let again = reopened(&project, &sessions, &table);
            assert!(again.grid.is_none(), "{panes:?}");
            assert_eq!(again.open_files.len(), 3, "the rest of the session stays");
            assert_eq!(again.pane_tabs(0).len(), 3);
        }
        // A good tree with tabs in panes that do not exist and shown tabs out of range:
        // those tabs go to the first pane, each pane shows one of its own.
        let mut table = table.clone();
        let session = folder(&mut table);
        let two = PaneTree::split(Columns, PaneTree::Pane(0), PaneTree::Pane(1));
        session.insert("panes".into(), tree(&two));
        session.insert("shown".into(), vec![99, 99].into());
        let tabs = session["tabs"].as_array_mut().unwrap();
        tabs[1]
            .as_table_mut()
            .unwrap()
            .insert("pane".into(), 1.into());
        tabs[2]
            .as_table_mut()
            .unwrap()
            .insert("pane".into(), i64::MAX.into());
        let again = reopened(&project, &sessions, &table);
        assert_eq!(
            (again.pane_tabs(0), again.pane_tabs(1)),
            (vec![0, 2], vec![1])
        );
        assert_eq!(again.shown_tab(1), Some(1));
        // All the tabs of a pane gone: the pane closes.
        fs::remove_file(project.join("b.txt")).unwrap();
        let again = reopened(&project, &sessions, &table);
        assert!(again.grid.is_none());
        // A tree too deep for the parser breaks the file: it is kept aside, nothing panics.
        let key = toml::Value::String(table.keys().next().unwrap().clone()).to_string();
        let deep = format!("[{key}.panes{}]\n", ".Split.first".repeat(4000));
        fs::write(&sessions, deep).unwrap();
        let mut fresh = App::new(project.clone()).unwrap();
        fresh.sessions = Some(sessions.clone());
        fresh.restore_session().unwrap();
        assert!(fresh.grid.is_none());
    }

    #[test]
    fn a_session_from_before_the_layout_still_opens() {
        let text = r#"
expanded = []
explorer = true
bottom_terminal = false
right_terminal = false
explorer_width = 30
right_terminal_width = 42
bottom_terminal_height = 12
tabs = []
"#;
        let session: Session = toml::from_str(text).unwrap();
        assert_eq!(session.tiles, None);
        assert_eq!(session.other_lengths, None);
    }

    #[test]
    fn a_folder_opens_with_its_folders_tabs_cursors_and_panels_as_it_was_left() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().join("project");
        fs::create_dir_all(project.join("src/deep")).unwrap();
        fs::write(project.join("src/main.rs"), "fn main() {\n    run();\n}\n").unwrap();
        fs::write(project.join("src/deep/gone.txt"), "soon deleted\n").unwrap();
        fs::write(project.join("README.md"), "# Read me\n").unwrap();
        image::RgbaImage::new(2, 2)
            .save(project.join("dot.png"))
            .unwrap();
        let sessions = directory.path().join("settings/sessions.toml");
        // Another folder's session in the file stays when this one is written.
        fs::create_dir_all(sessions.parent().unwrap()).unwrap();
        let other = BTreeMap::from([("/elsewhere".to_owned(), Session::default())]);
        fs::write(&sessions, toml::to_string(&other).unwrap()).unwrap();

        let mut app = App::new(project.clone()).unwrap();
        app.sessions = Some(sessions.clone());
        for folder in ["src", "src/deep"] {
            let index = app
                .entries
                .iter()
                .position(|entry| entry.path == project.join(folder))
                .unwrap();
            app.selected_entry = index;
            app.activate_selected();
        }
        app.open_file(project.join("src/deep/gone.txt")).unwrap();
        app.open_file(project.join("src/main.rs")).unwrap();
        app.open_files[1].move_cursor_to(1, 4);
        app.open_file(project.join("README.md")).unwrap();
        // A picture or a video has no lines: its saved cursor must not panic (E34).
        app.open_file(project.join("dot.png")).unwrap();
        app.select_tab(1);
        app.show_bottom_terminal = true;
        app.explorer_width = 44;
        app.save_session();
        let written = fs::read_to_string(&sessions).unwrap();
        app.save_session();
        assert_eq!(fs::read_to_string(&sessions).unwrap(), written, "unchanged");
        assert!(load(&sessions).contains_key("/elsewhere"));

        fs::remove_file(project.join("src/deep/gone.txt")).unwrap();
        let mut again = App::new(project.clone()).unwrap();
        again.sessions = Some(sessions);
        again.restore_session().unwrap();
        let expanded = again
            .entries
            .iter()
            .filter(|entry| entry.expanded)
            .map(|entry| entry.path.clone())
            .collect::<Vec<_>>();
        assert_eq!(expanded, [project.join("src"), project.join("src/deep")]);
        let tabs = again
            .open_files
            .iter()
            .map(|file| file.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            tabs,
            ["main.rs", "README.md", "dot.png"],
            "the deleted file is skipped"
        );
        let active = again.active_file().unwrap();
        assert_eq!(active.name, "main.rs");
        assert_eq!((active.cursor_row, active.cursor_column), (1, 4));
        assert_eq!(again.focus, Focus::Editor);
        assert!(again.show_bottom_terminal && again.show_explorer);
        assert_eq!(again.explorer_width, 44);

        // A folder never opened before opens as always.
        let mut fresh = App::new(directory.path().join("settings")).unwrap();
        fresh.sessions = again.sessions.clone();
        fresh.restore_session().unwrap();
        assert!(fresh.open_files.is_empty() && fresh.focus == Focus::Explorer);
    }
}
