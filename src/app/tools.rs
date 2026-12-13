//! Help's Settings and Tools tabs (F52, F51; Q111). Settings: every setting of `settings.toml`
//! with its value, changed at once and written. Tools: every tool besides the Dependencies, in
//! groups, filtered, marked and installed, updated or uninstalled several at once — each batch
//! after the command dialog and Enter, in the bottom terminal; uninstall only for what SozoIDE
//! installed (`installed.toml`).

use std::{
    path::PathBuf,
    sync::mpsc::{Receiver, TryRecvError},
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{App, tasks::Confirm};
use crate::{
    run::shell_line,
    settings::{self, Settings},
    update::{
        deps::{self, Component, Found},
        installed::{self, Installed},
        tools::{self, Action, Group, Pack, State},
    },
};

/// The Settings tab: what the file says (never the `SOZO_*` on top), the row and a value
/// being typed.
pub struct SettingsTab {
    pub settings: Settings,
    pub selected: usize,
    pub editing: Option<String>,
    pub message: Option<String>,
    path: Option<PathBuf>,
}

impl SettingsTab {
    fn new(path: Option<PathBuf>) -> Self {
        Self {
            settings: settings::in_file(path.as_deref()),
            selected: 0,
            editing: None,
            message: None,
            path,
        }
    }

    /// For the tests: the tab over a file of the test.
    #[cfg(test)]
    pub fn at(path: PathBuf) -> Self {
        Self::new(Some(path))
    }
}

/// The Tools tab.
pub struct ToolsTab {
    pub packs: Vec<Pack>,
    /// What was found of each part, in the order of the packs and their parts.
    pub found: Option<Vec<Found>>,
    reader: Option<Receiver<Vec<Found>>>,
    /// Whether each part's package manager has a newer one; none unknown.
    pub outdated: Vec<Option<bool>>,
    outdated_reader: Option<Receiver<Vec<Option<bool>>>>,
    pub marked: Vec<bool>,
    /// The row with the cursor, among the visible ones.
    pub selected: usize,
    pub filter: String,
    pub filtering: bool,
    pub group: Option<Group>,
    pub state: Option<State>,
    pub installed: Installed,
    installed_path: Option<PathBuf>,
    /// The batch in the command dialog and, after Enter, what waits for the next check to be
    /// written down or taken off the list: (name, installed or uninstalled).
    asked: Option<(String, Vec<(&'static str, bool)>)>,
    pending: Vec<(&'static str, bool)>,
}

impl ToolsTab {
    pub fn new(components: &[Component], installed_path: Option<PathBuf>) -> Self {
        let packs = tools::packs(components);
        Self {
            marked: vec![false; packs.len()],
            packs,
            found: None,
            reader: None,
            outdated: Vec::new(),
            outdated_reader: None,
            selected: 0,
            filter: String::new(),
            filtering: false,
            group: None,
            state: None,
            installed: installed_path
                .as_deref()
                .map(installed::load)
                .unwrap_or_default(),
            installed_path,
            asked: None,
            pending: Vec::new(),
        }
    }

    /// Every part, flat, as the check sees them.
    pub fn parts(&self) -> Vec<&Component> {
        self.packs.iter().flat_map(|pack| &pack.parts).collect()
    }

    /// Where the parts of pack `index` start in the flat list.
    fn first_part(&self, index: usize) -> usize {
        self.packs[..index]
            .iter()
            .map(|pack| pack.parts.len())
            .sum()
    }

    /// What was found of each part of pack `index`, once checked.
    pub fn found_of(&self, index: usize) -> Option<&[Found]> {
        let first = self.first_part(index);
        self.found
            .as_ref()
            .map(|found| &found[first..first + self.packs[index].parts.len()])
    }

    pub fn state_of(&self, index: usize) -> Option<State> {
        let found = self.found_of(index)?;
        let first = self.first_part(index);
        let newer = (first..first + found.len())
            .any(|part| self.outdated.get(part).copied().flatten() == Some(true));
        Some(if found.contains(&Found::Missing) {
            State::Missing
        } else if newer {
            State::UpdateAvailable
        } else {
            State::Installed
        })
    }

    /// The packs the filter shows, by index.
    pub fn visible(&self) -> Vec<usize> {
        (0..self.packs.len())
            .filter(|index| {
                tools::shown(
                    &self.packs[*index],
                    &self.filter,
                    self.group,
                    self.state,
                    self.state_of(*index),
                )
            })
            .collect()
    }

    /// The marked packs that are visible, or the one with the cursor when none is.
    fn chosen(&self) -> Vec<usize> {
        let visible = self.visible();
        let marked: Vec<usize> = visible
            .iter()
            .copied()
            .filter(|index| self.marked[*index])
            .collect();
        if marked.is_empty() {
            visible.get(self.selected).copied().into_iter().collect()
        } else {
            marked
        }
    }

    /// The parts of the chosen packs `action` applies to, runtimes first: missing ones to
    /// install, found ones to update, and to uninstall only those SozoIDE installed.
    pub fn batch(&self, action: Action) -> Vec<&Component> {
        let Some(found) = &self.found else {
            return Vec::new();
        };
        let mut parts: Vec<(&Component, usize)> = Vec::new();
        for index in self.chosen() {
            let first = self.first_part(index);
            for (offset, part) in self.packs[index].parts.iter().enumerate() {
                let there = matches!(found[first + offset], Found::Installed(_));
                let wanted = match action {
                    Action::Install => !there,
                    Action::Update => there,
                    Action::Uninstall => {
                        there
                            && !self
                                .installed
                                .uninstallable(std::slice::from_ref(part))
                                .is_empty()
                    }
                };
                if wanted && action.command(part).is_some() {
                    parts.push((part, tools::order(part.kind)));
                }
            }
        }
        parts.sort_by_key(|(_, order)| *order);
        parts.into_iter().map(|(part, _)| part).collect()
    }

    /// After a check: what was installed is written down, what was uninstalled taken off.
    fn settle(&mut self, today: &str) {
        let Some(found) = self.found.clone() else {
            return;
        };
        let parts: Vec<Component> = self.parts().into_iter().cloned().collect();
        let mut changed = false;
        self.pending.retain(|(name, installing)| {
            let Some(index) = parts.iter().position(|part| part.name == *name) else {
                return false;
            };
            let there = matches!(found[index], Found::Installed(_));
            match (*installing, there) {
                (true, true) => self.installed.add(&parts[index], today),
                (false, false) => self.installed.remove(name),
                _ => return true,
            }
            changed = true;
            false
        });
        if changed && let Some(path) = &self.installed_path {
            let _ = self.installed.save(path);
        }
    }

    /// For the tests: what was found, as if checked.
    #[cfg(test)]
    pub fn checked(mut self, found: Vec<Found>) -> Self {
        self.found = Some(found);
        self
    }
}

/// The open Settings and Tools tabs.
#[derive(Default)]
pub struct HelpTabs {
    pub settings: Option<SettingsTab>,
    pub tools: Option<ToolsTab>,
}

impl HelpTabs {
    /// Enter on the command dialog: a batch of the Tools tab waits for the next check.
    pub fn entered(&mut self, line: &str) {
        if let Some(tab) = &mut self.tools
            && let Some((asked, names)) = tab.asked.take()
            && asked == line
        {
            tab.pending.extend(names);
        }
    }
}

/// Opens `address` in the default browser (a report's GitHub page, F53).
pub fn open_in_browser(address: &str) -> Result<(), String> {
    super::opener(std::env::consts::OS, address)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|error| format!("Could not open the browser: {error}"))
}

/// A check of the machine on a thread; in the tests none (a dead channel), so they never run
/// the tools of whoever runs them.
fn check(parts: &[Component]) -> Receiver<Vec<Found>> {
    if cfg!(test) {
        std::sync::mpsc::channel().1
    } else {
        deps::check(parts)
    }
}

impl App {
    pub(super) fn open_settings(&mut self) {
        self.help_tab = super::HelpTab::Settings;
        if self.tabs.settings.is_none() {
            self.tabs.settings = Some(SettingsTab::new(settings::file()));
        }
    }

    /// The Tools tab opens: checked again every time, from what was found before.
    pub(super) fn open_tools(&mut self) {
        self.help_tab = super::HelpTab::Tools;
        let tab = self.tabs.tools.get_or_insert_with(|| {
            let path = installed::path().filter(|_| !cfg!(debug_assertions));
            ToolsTab::new(&Self::all_components(), path)
        });
        if tab.reader.is_none() {
            let parts: Vec<Component> = tab.parts().into_iter().cloned().collect();
            tab.reader = Some(check(&parts));
            if !cfg!(test) && tab.outdated_reader.is_none() {
                tab.outdated_reader = Some(deps::check_outdated(&parts));
            }
        }
    }

    /// In the tick: the check's results, and the batches it settles.
    pub(super) fn tick_tools(&mut self) {
        let Some(tab) = &mut self.tabs.tools else {
            return;
        };
        if let Some(Ok(outdated)) = tab.outdated_reader.as_ref().map(Receiver::try_recv) {
            tab.outdated = outdated;
            tab.outdated_reader = None;
        }
        match tab.reader.as_ref().map(Receiver::try_recv) {
            Some(Ok(found)) => {
                tab.found = Some(found);
                tab.reader = None;
                tab.settle(&chrono::Local::now().format("%Y-%m-%d").to_string());
            }
            Some(Err(TryRecvError::Disconnected)) => tab.reader = None,
            _ => {}
        }
    }

    /// The keys of the Tools tab; false for those Help keeps (Esc, the tabs).
    pub(super) fn handle_tools_key(&mut self, key: KeyEvent) -> bool {
        let Some(tab) = &mut self.tabs.tools else {
            return false;
        };
        if tab.filtering {
            match key.code {
                KeyCode::Esc | KeyCode::Enter => tab.filtering = false,
                KeyCode::Backspace => {
                    tab.filter.pop();
                }
                KeyCode::Char(character)
                    if !character.is_control()
                        && !key.modifiers.contains(KeyModifiers::CONTROL)
                        && tab.filter.chars().count() < 40 =>
                {
                    tab.filter.push(character);
                }
                _ => return false,
            }
            tab.selected = 0;
            return true;
        }
        let count = tab.visible().len();
        match key.code {
            KeyCode::Up => tab.selected = tab.selected.saturating_sub(1),
            KeyCode::Down => tab.selected = (tab.selected + 1).min(count.saturating_sub(1)),
            KeyCode::PageUp => tab.selected = tab.selected.saturating_sub(10),
            KeyCode::PageDown => tab.selected = (tab.selected + 10).min(count.saturating_sub(1)),
            KeyCode::Char(' ') => {
                if let Some(index) = tab.visible().get(tab.selected).copied() {
                    tab.marked[index] = !tab.marked[index];
                }
            }
            KeyCode::Char('a' | 'A') => {
                let visible = tab.visible();
                let all = visible.iter().all(|index| tab.marked[*index]);
                for index in visible {
                    tab.marked[index] = !all;
                }
            }
            KeyCode::Char('/') => tab.filtering = true,
            KeyCode::Char('g' | 'G') => {
                tab.group = match tab.group {
                    None => Some(Group::Languages),
                    Some(Group::Languages) => Some(Group::Databases),
                    Some(Group::Databases) => Some(Group::Other),
                    Some(Group::Other) => None,
                };
                tab.selected = 0;
            }
            KeyCode::Char('s' | 'S') => {
                tab.state = match tab.state {
                    None => Some(State::Missing),
                    Some(State::Missing) => Some(State::Installed),
                    Some(State::Installed) => Some(State::UpdateAvailable),
                    Some(State::UpdateAvailable) => None,
                };
                tab.selected = 0;
            }
            KeyCode::Char('r' | 'R') => {
                tab.found = None;
                tab.reader = None;
                tab.outdated_reader = None;
                self.open_tools();
            }
            KeyCode::Char('i' | 'I') => self.ask_batch(Action::Install),
            KeyCode::Char('u' | 'U') => self.ask_batch(Action::Update),
            KeyCode::Char('d' | 'D') => self.ask_batch(Action::Uninstall),
            _ => return false,
        }
        true
    }

    /// The command dialog with the batch: one command per package manager, runtimes first.
    fn ask_batch(&mut self, action: Action) {
        let Some(tab) = &mut self.tabs.tools else {
            return;
        };
        if tab.found.is_none() {
            self.status = "Still checking...".into();
            return;
        }
        let parts = tab.batch(action);
        if parts.is_empty() {
            self.status = match action {
                Action::Install => {
                    "Nothing to install: what is chosen is there, or has no package here"
                }
                Action::Update => "Nothing to update: install it first",
                Action::Uninstall => {
                    "Only what SozoIDE installed can be uninstalled here: none of these"
                }
            }
            .into();
            return;
        }
        let commands: Vec<Vec<String>> = parts
            .iter()
            .filter_map(|part| action.command(part))
            .collect();
        let os = std::env::consts::OS;
        let line = tools::batch(&commands)
            .iter()
            .map(|command| shell_line(command, os))
            .collect::<Vec<_>>()
            .join(" && ");
        let names: Vec<&'static str> = parts.iter().map(|part| part.name).collect();
        let list = names.join(", ");
        let verb = action.verb();
        if action != Action::Update {
            tab.asked = Some((
                line.clone(),
                names
                    .iter()
                    .map(|name| (*name, action == Action::Install))
                    .collect(),
            ));
        }
        self.confirm = Some(Confirm {
            title: format!(
                "{verb} {} tool{}",
                names.len(),
                if names.len() == 1 { "" } else { "s" }
            ),
            rows: vec![("Tools", list.clone()), ("Command", line.clone())],
            running: format!("{verb}: {list}"),
            line,
            task: false,
            server: None,
            component: None,
        });
    }

    /// The keys of the Settings tab; false for those Help keeps.
    pub(super) fn handle_settings_key(&mut self, key: KeyEvent) -> bool {
        let Some(tab) = &mut self.tabs.settings else {
            return false;
        };
        let entries = settings::entries(&tab.settings);
        if let Some(text) = &mut tab.editing {
            match key.code {
                KeyCode::Esc => tab.editing = None,
                KeyCode::Backspace => {
                    text.pop();
                }
                KeyCode::Char(character) if !character.is_control() && text.len() < 64 => {
                    text.push(character);
                }
                KeyCode::Enter => {
                    let typed = tab.editing.take().unwrap_or_default();
                    let Some((name, old)) = entries.get(tab.selected) else {
                        return true;
                    };
                    let value = match old {
                        toml::Value::Integer(_) => match typed.trim().parse::<i64>() {
                            Ok(number) => toml::Value::Integer(number),
                            Err(_) => {
                                tab.message = Some(format!("{name} takes a whole number"));
                                return true;
                            }
                        },
                        _ => toml::Value::String(typed.trim().to_owned()),
                    };
                    let name = name.clone();
                    self.change_setting(&name, value);
                }
                _ => {}
            }
            return true;
        }
        let count = entries.len();
        match key.code {
            KeyCode::Up => tab.selected = tab.selected.saturating_sub(1),
            KeyCode::Down => tab.selected = (tab.selected + 1).min(count.saturating_sub(1)),
            KeyCode::Enter | KeyCode::Char(' ' | '+' | '-') => {
                let Some((name, value)) = entries.get(tab.selected).cloned() else {
                    return true;
                };
                match (value, key.code) {
                    (toml::Value::Boolean(on), _) => {
                        self.change_setting(&name, toml::Value::Boolean(!on));
                    }
                    (toml::Value::Integer(number), KeyCode::Char('+')) => {
                        self.change_setting(&name, toml::Value::Integer(number.saturating_add(1)));
                    }
                    (toml::Value::Integer(number), KeyCode::Char('-')) => {
                        self.change_setting(&name, toml::Value::Integer((number - 1).max(0)));
                    }
                    (value, KeyCode::Enter) => {
                        tab.editing = Some(match value {
                            toml::Value::String(text) => text,
                            other => other.to_string(),
                        });
                    }
                    _ => {}
                }
            }
            _ => return false,
        }
        true
    }

    /// A setting changed in the tab: written, in use at once, and the open tabs follow the
    /// line wrap; the reason when the value is refused.
    fn change_setting(&mut self, name: &str, value: toml::Value) {
        let Some(tab) = &mut self.tabs.settings else {
            return;
        };
        let new = match settings::changed(&tab.settings, name, value) {
            Ok(new) => new,
            Err(why) => {
                tab.message = Some(why);
                return;
            }
        };
        tab.message = Some(match &tab.path {
            Some(path) => match settings::save(path, &new) {
                Ok(()) => format!("{name} saved"),
                Err(error) => format!("Could not save {}: {error}", path.display()),
            },
            None => format!("{name} changed for this run (a development build keeps no file)"),
        });
        if let Some(variable) = settings::forced(name) {
            tab.message = Some(format!("Saved; {variable} is set and still decides {name}"));
        }
        settings::apply(&new);
        tab.settings = new;
        let (wrap, wrap_markdown) = (tab.settings.wrap, tab.settings.wrap_markdown);
        for file in &mut self.open_files {
            let wanted = if crate::editor::is_markdown(&file.path) {
                wrap_markdown
            } else {
                wrap
            };
            if file.wrap != wanted {
                file.toggle_wrap();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    use super::*;
    use crate::update::deps::components;

    fn key(app: &mut App, code: KeyCode) -> bool {
        app.handle_tools_key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn tools_app(installed: Option<PathBuf>) -> (App, tempfile::TempDir) {
        let directory = tempfile::tempdir().unwrap();
        let mut app = App::new(directory.path().to_path_buf()).unwrap();
        let table = components("macos", |tool| tool == "brew" || tool == "npm", &[]);
        let mut tab = ToolsTab::new(&table, installed);
        let found: Vec<Found> = tab
            .parts()
            .iter()
            .map(|part| {
                if matches!(part.name, "Docker" | "CMake" | "Node.js") {
                    Found::Installed(Some("1.0".into()))
                } else {
                    Found::Missing
                }
            })
            .collect();
        tab = tab.checked(found);
        app.tabs.tools = Some(tab);
        app.help_tab = super::super::HelpTab::Tools;
        (app, directory)
    }

    #[test]
    fn the_tools_tab_filters_marks_and_installs_a_batch_after_enter() {
        let (mut app, _directory) = tools_app(None);
        // `/` and text: only what has it; Esc ends the typing, not the filter.
        assert!(key(&mut app, KeyCode::Char('/')));
        for character in "script".chars() {
            key(&mut app, KeyCode::Char(character));
        }
        key(&mut app, KeyCode::Esc);
        let tab = app.tabs.tools.as_ref().unwrap();
        let names: Vec<&str> = tab.visible().iter().map(|i| tab.packs[*i].name).collect();
        assert_eq!(names, ["JavaScript / TypeScript"]);
        assert!(!key(&mut app, KeyCode::Esc), "Esc then closes Help");
        // Groups and states.
        app.tabs.tools.as_mut().unwrap().filter.clear();
        key(&mut app, KeyCode::Char('g'));
        key(&mut app, KeyCode::Char('g'));
        let tab = app.tabs.tools.as_ref().unwrap();
        assert!(
            tab.visible()
                .iter()
                .all(|i| tab.packs[*i].group == Group::Databases)
        );
        key(&mut app, KeyCode::Char('g'));
        key(&mut app, KeyCode::Char('g'));
        key(&mut app, KeyCode::Char('s'));
        let tab = app.tabs.tools.as_ref().unwrap();
        assert!(
            tab.visible()
                .iter()
                .all(|i| tab.state_of(*i) == Some(State::Missing))
        );
        key(&mut app, KeyCode::Char('s'));
        let tab = app.tabs.tools.as_ref().unwrap();
        let installed: Vec<&str> = tab.visible().iter().map(|i| tab.packs[*i].name).collect();
        assert!(
            installed.contains(&"Docker") && installed.contains(&"CMake"),
            "{installed:?}"
        );
        key(&mut app, KeyCode::Char('s'));
        key(&mut app, KeyCode::Char('s'));

        // Mark Rust and MySQL, install: one command per manager, after the dialog.
        let tab = app.tabs.tools.as_mut().unwrap();
        for name in ["Rust", "MySQL", "Docker"] {
            let index = tab.packs.iter().position(|pack| pack.name == name).unwrap();
            tab.marked[index] = true;
        }
        key(&mut app, KeyCode::Char('i'));
        let confirm = app
            .confirm
            .as_ref()
            .expect("nothing runs before the dialog");
        assert_eq!(
            confirm.line, "brew install rust mysql rust-analyzer",
            "runtimes before servers; Docker is there: not installed again"
        );
        assert!(
            app.tabs.tools.as_ref().unwrap().pending.is_empty(),
            "not before Enter"
        );
        let line = confirm.line.clone();
        app.tabs.entered(&line);
        assert_eq!(app.tabs.tools.as_ref().unwrap().pending.len(), 3);
        // An update of the marked: only what is there.
        app.confirm = None;
        key(&mut app, KeyCode::Char('u'));
        assert_eq!(
            app.confirm.as_ref().unwrap().line,
            "brew upgrade --cask docker"
        );
        app.confirm = None;
        // `A` marks every visible row, and again none.
        key(&mut app, KeyCode::Char('a'));
        assert!(app.tabs.tools.as_ref().unwrap().marked.iter().all(|m| *m));
        key(&mut app, KeyCode::Char('a'));
        assert!(app.tabs.tools.as_ref().unwrap().marked.iter().all(|m| !*m));
        // A hostile filter finds nothing and breaks nothing.
        key(&mut app, KeyCode::Char('/'));
        for character in "\u{7}../'\"".chars() {
            key(&mut app, KeyCode::Char(character));
        }
        assert!(app.tabs.tools.as_ref().unwrap().visible().is_empty());
        key(&mut app, KeyCode::Char('i'));
        assert!(app.confirm.is_none());
    }

    #[test]
    fn uninstall_is_offered_only_for_what_sozoide_installed() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("installed.toml");
        let (mut app, _project) = tools_app(Some(file.clone()));
        let tab = app.tabs.tools.as_mut().unwrap();
        for name in ["Docker", "CMake"] {
            let index = tab.packs.iter().position(|pack| pack.name == name).unwrap();
            tab.marked[index] = true;
        }
        // Both were there before SozoIDE: nothing to uninstall.
        key(&mut app, KeyCode::Char('d'));
        assert!(app.confirm.is_none());
        assert!(
            app.status.contains("Only what SozoIDE installed"),
            "{}",
            app.status
        );

        // Docker installed by SozoIDE: once a check finds it, it is written down.
        let tab = app.tabs.tools.as_mut().unwrap();
        let docker = tab
            .parts()
            .iter()
            .position(|part| part.name == "Docker")
            .unwrap();
        tab.found.as_mut().unwrap()[docker] = Found::Missing;
        tab.marked.iter_mut().for_each(|marked| *marked = false);
        let index = tab
            .packs
            .iter()
            .position(|pack| pack.name == "Docker")
            .unwrap();
        tab.marked[index] = true;
        key(&mut app, KeyCode::Char('i'));
        let line = app.confirm.take().unwrap().line;
        app.tabs.entered(&line);
        let tab = app.tabs.tools.as_mut().unwrap();
        tab.found.as_mut().unwrap()[docker] = Found::Installed(None);
        tab.settle("2026-12-12");
        assert!(installed::load(&file).has("Docker"));
        assert!(!installed::load(&file).has("CMake"));
        // Now uninstall offers Docker, never CMake, with the table's command.
        let cmake = tab
            .packs
            .iter()
            .position(|pack| pack.name == "CMake")
            .unwrap();
        tab.marked[cmake] = true;
        key(&mut app, KeyCode::Char('d'));
        let confirm = app.confirm.take().unwrap();
        assert_eq!(confirm.line, "brew uninstall --cask docker");
        assert_eq!(confirm.rows[0].1, "Docker");
        // Esc on the dialog: nothing waits; Enter and a check that finds it gone: off the list.
        app.tabs.entered("another line");
        assert!(app.tabs.tools.as_ref().unwrap().pending.is_empty());
        key(&mut app, KeyCode::Char('d'));
        let line = app.confirm.take().unwrap().line;
        app.tabs.entered(&line);
        let tab = app.tabs.tools.as_mut().unwrap();
        tab.found.as_mut().unwrap()[docker] = Found::Missing;
        tab.settle("2026-12-12");
        assert!(!installed::load(&file).has("Docker"));
    }

    #[test]
    fn a_setting_changed_in_the_help_applies_at_once_and_is_saved() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("project");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("long.rs"), "fn main() {}\n").unwrap();
        let file = directory.path().join("settings.toml");
        let mut app = App::new(root.clone()).unwrap();
        app.open_file(root.join("long.rs")).unwrap();
        assert!(!app.open_files[0].wrap);
        app.tabs.settings = Some(SettingsTab::at(file.clone()));
        let press =
            |app: &mut App, code| app.handle_settings_key(KeyEvent::new(code, KeyModifiers::NONE));
        let row = |app: &App, name: &str| {
            settings::entries(&app.tabs.settings.as_ref().unwrap().settings)
                .iter()
                .position(|(known, _)| known == name)
                .unwrap()
        };
        // `wrap`: Space turns it on — the open file wraps, it is in use and in the file.
        app.tabs.settings.as_mut().unwrap().selected = row(&app, "wrap");
        assert!(press(&mut app, KeyCode::Char(' ')));
        assert!(app.open_files[0].wrap, "the open tab follows at once");
        assert!(settings::get().wrap, "in use from now on");
        assert!(settings::in_file(Some(&file)).wrap, "written");
        // A number: typed, refused when it is not one, within range when it is.
        app.tabs.settings.as_mut().unwrap().selected = row(&app, "tab_width");
        press(&mut app, KeyCode::Enter);
        for _ in 0..4 {
            press(&mut app, KeyCode::Backspace);
        }
        for character in "abc".chars() {
            press(&mut app, KeyCode::Char(character));
        }
        press(&mut app, KeyCode::Enter);
        let tab = app.tabs.settings.as_ref().unwrap();
        assert!(tab.message.as_ref().unwrap().contains("whole number"));
        assert_eq!(tab.settings.tab_width, 4);
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Backspace);
        for character in "999".chars() {
            press(&mut app, KeyCode::Char(character));
        }
        press(&mut app, KeyCode::Enter);
        assert_eq!(settings::in_file(Some(&file)).tab_width, 16);
        press(&mut app, KeyCode::Char('-'));
        assert_eq!(app.tabs.settings.as_ref().unwrap().settings.tab_width, 15);
        press(&mut app, KeyCode::Char('+'));
        assert_eq!(settings::get().tab_width, 16);
        // A text: what is not allowed comes back to its default.
        app.tabs.settings.as_mut().unwrap().selected = row(&app, "update_channel");
        press(&mut app, KeyCode::Enter);
        for _ in 0..10 {
            press(&mut app, KeyCode::Backspace);
        }
        for character in "nightly; rm -rf ~".chars() {
            press(&mut app, KeyCode::Char(character));
        }
        press(&mut app, KeyCode::Enter);
        assert_eq!(settings::in_file(Some(&file)).update_channel, "stable");
        // Esc while typing keeps the value; Esc otherwise is Help's.
        press(&mut app, KeyCode::Enter);
        assert!(press(&mut app, KeyCode::Esc));
        assert!(!press(&mut app, KeyCode::Esc));
    }
}
