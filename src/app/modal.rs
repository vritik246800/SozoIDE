//! Reading and editing (F48, Q104): one mode for every tab. With `modal_editing` on (the
//! default) the editor opens in `VIEW`; the key of `Action::EditMode` (`I`) starts `EDIT` and
//! `Esc` stops it after closing what is open (suggestions and the search close first, then the
//! selection). A file just made opens in `EDIT`. Off, the editor always edits, as before.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{Action, App, keys::Binding};
use crate::editor::Mode;

/// Turns the mode on or off, for the drawing tests (the unit tests' app always edits).
#[cfg(test)]
pub fn modal_for_tests(app: &mut App, enabled: bool) {
    app.modal = Modal::new(enabled);
    app.set_mode(app.modal.mode);
}

pub struct Modal {
    pub enabled: bool,
    pub mode: Mode,
}

impl Modal {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            mode: if enabled { Mode::View } else { Mode::Edit },
        }
    }
}

impl App {
    /// The mode of every tab, and of the ones that open after.
    pub(super) fn set_mode(&mut self, mode: Mode) {
        let mode = if self.modal.enabled { mode } else { Mode::Edit };
        self.modal.mode = mode;
        for file in &mut self.open_files {
            file.mode = mode;
        }
    }

    /// The cursor of the editor: a bar while editing (`Some(true)`), a block while reading;
    /// `None` with `modal_editing` off, which leaves the terminal's own.
    pub fn cursor_shape(&self) -> Option<bool> {
        self.modal.enabled.then_some(self.modal.mode == Mode::Edit)
    }

    /// In `VIEW`, says how to edit and is true: the caller changes nothing.
    pub(super) fn viewing(&mut self) -> bool {
        let viewing = self.modal.enabled && self.modal.mode == Mode::View;
        if viewing {
            self.status = format!("Press {} to edit", self.keys.label(Action::EditMode));
        }
        viewing
    }

    /// The keys of the mode, before the editor's own: true when one was taken.
    pub(super) fn handle_mode_key(&mut self, active: usize, key: KeyEvent) -> bool {
        if !self.modal.enabled {
            return false;
        }
        if key.code == KeyCode::Esc && key.modifiers.is_empty() {
            let file = &mut self.open_files[active];
            if file.selection().is_some() {
                file.anchor = None;
                return true;
            }
            if self.modal.mode == Mode::Edit {
                self.set_mode(Mode::View);
                self.status = format!(
                    "Reading: press {} to edit",
                    self.keys.label(Action::EditMode)
                );
                return true;
            }
            return false;
        }
        if self.modal.mode == Mode::Edit {
            return false;
        }
        if self.edit_key(key) {
            self.set_mode(Mode::Edit);
            self.status = "Editing: Esc stops".into();
            return true;
        }
        self.edits(key) && self.viewing()
    }

    /// The key of `Action::EditMode`; a letter with no modifier also in upper case (`I`).
    fn edit_key(&self, key: KeyEvent) -> bool {
        let binding = self.keys.binding(Action::EditMode);
        let pressed = Binding::from_key(key);
        pressed == binding || binding.letter_alone() && pressed.without_shift() == binding
    }

    /// Whether `key` would change the text: typing, pasting, cutting, deleting, undo, redo,
    /// moving, duplicating or commenting lines, and the suggestions that insert one.
    fn edits(&self, key: KeyEvent) -> bool {
        if matches!(
            self.keys.action(key),
            Some(Action::Redo | Action::ToggleComment | Action::Suggestions)
        ) {
            return true;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        match key.code {
            KeyCode::Char('v' | 'V' | 'x' | 'X' | 'z' | 'Z') if ctrl => true,
            KeyCode::Char('k' | 'K') if ctrl && shift => true,
            KeyCode::Backspace | KeyCode::Delete if ctrl => true,
            KeyCode::Char(_) => !ctrl && !alt,
            KeyCode::Up | KeyCode::Down => alt,
            KeyCode::Enter | KeyCode::Tab | KeyCode::BackTab | KeyCode::Backspace => true,
            KeyCode::Delete => true,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    use super::*;
    use crate::app::EntryAction;

    fn press(app: &mut App, code: KeyCode, modifiers: KeyModifiers) {
        app.handle_key(KeyEvent::new(code, modifiers));
    }

    fn type_text(app: &mut App, text: &str) {
        for character in text.chars() {
            press(app, KeyCode::Char(character), KeyModifiers::NONE);
        }
    }

    /// An app with `main.rs` open, the editor with the focus and the mode as the user has it.
    fn opened(modal: bool) -> (tempfile::TempDir, App) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("main.rs");
        std::fs::write(&path, "fn main() {}\n").unwrap();
        let mut app = App::new(PathBuf::from(directory.path())).unwrap();
        app.modal = Modal::new(modal);
        app.open_file(path).unwrap();
        (directory, app)
    }

    #[test]
    fn i_starts_editing_esc_stops_and_view_mode_keeps_the_file_untouched() {
        let (_directory, mut app) = opened(true);
        assert_eq!(app.open_files[0].mode, Mode::View);
        // Every key that would edit changes nothing in VIEW, and says how to edit.
        type_text(&mut app, "xyz");
        assert_eq!(app.status, "Press I to edit");
        app.status.clear();
        for (code, modifiers) in [
            (KeyCode::Enter, KeyModifiers::NONE),
            (KeyCode::Backspace, KeyModifiers::NONE),
            (KeyCode::Delete, KeyModifiers::NONE),
            (KeyCode::Tab, KeyModifiers::NONE),
            (KeyCode::Char('z'), KeyModifiers::CONTROL),
            (KeyCode::Char('y'), KeyModifiers::CONTROL),
            (KeyCode::Char('x'), KeyModifiers::CONTROL),
            (KeyCode::Char('v'), KeyModifiers::CONTROL),
            (KeyCode::Down, KeyModifiers::ALT),
            (KeyCode::Char('/'), KeyModifiers::CONTROL),
            (
                KeyCode::Char('K'),
                KeyModifiers::CONTROL | KeyModifiers::SHIFT,
            ),
        ] {
            press(&mut app, code, modifiers);
            assert_eq!(app.status, "Press I to edit", "{code:?}");
            app.status.clear();
        }
        app.editor_paste("pasted");
        app.editor_action(EntryAction::Paste);
        assert_eq!(app.open_files[0].lines, ["fn main() {}"]);
        assert!(!app.open_files[0].dirty);
        assert_eq!(app.status, "Press I to edit");
        // Reading still moves and selects; Esc drops the selection before anything else.
        press(&mut app, KeyCode::Right, KeyModifiers::SHIFT);
        assert!(app.open_files[0].selection().is_some());
        press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert!(app.open_files[0].selection().is_none());
        // `I` (or `i`) edits; Esc goes back to reading, for every tab.
        press(&mut app, KeyCode::Char('I'), KeyModifiers::SHIFT);
        assert_eq!(
            (app.modal.mode, app.open_files[0].mode),
            (Mode::Edit, Mode::Edit)
        );
        assert_eq!(app.cursor_shape(), Some(true));
        type_text(&mut app, "ab");
        assert_eq!(app.open_files[0].lines, ["fabn main() {}"]);
        press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(
            (app.modal.mode, app.open_files[0].mode),
            (Mode::View, Mode::View)
        );
        assert_eq!(app.cursor_shape(), Some(false));
        type_text(&mut app, "q");
        assert_eq!(app.open_files[0].lines, ["fabn main() {}"]);
        press(&mut app, KeyCode::Char('i'), KeyModifiers::NONE);
        assert_eq!(app.modal.mode, Mode::Edit);
        app.open_files[0].move_cursor_to(0, 3);
        // A tab opened now is in the same mode; Esc with suggestions open closes them first.
        app.completion = Some(crate::app::Completion {
            items: vec![crate::lsp::Item {
                label: "fabulous".into(),
                detail: String::new(),
                insert: "fabulous".into(),
            }],
            selected: 0,
            row: 0,
            start: 0,
        });
        press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        assert!(app.completion.is_none());
        assert_eq!(app.modal.mode, Mode::Edit);
    }

    #[test]
    fn with_modal_editing_off_the_editor_always_edits() {
        let (_directory, mut app) = opened(false);
        assert_eq!(app.open_files[0].mode, Mode::Edit);
        assert_eq!(app.cursor_shape(), None);
        type_text(&mut app, "i");
        assert_eq!(app.open_files[0].lines, ["ifn main() {}"]);
        press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        type_text(&mut app, "x");
        assert_eq!(app.open_files[0].lines, ["ixfn main() {}"]);
        app.set_mode(Mode::View);
        assert_eq!(app.open_files[0].mode, Mode::Edit, "off, nothing reads");
    }

    #[test]
    fn a_file_just_made_opens_to_be_written() {
        let (directory, mut app) = opened(true);
        app.name_prompt = Some(crate::app::NamePrompt {
            action: EntryAction::NewFile,
            target: directory.path().to_path_buf(),
            name: String::new(),
            error: None,
        });
        for character in "new.rs".chars() {
            app.handle_name_key(KeyCode::Char(character));
        }
        app.handle_name_key(KeyCode::Enter);
        let file = app.open_files.last().unwrap();
        assert!(file.path.ends_with("new.rs"), "{}", app.status);
        assert_eq!((app.modal.mode, file.mode), (Mode::Edit, Mode::Edit));
    }
}
