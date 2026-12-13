//! The mode of the editor (F48, Q104): `View` reads, `Edit` writes. In `View` the cursor moves,
//! text is selected, copied, searched and followed (definitions, links), and the keys that
//! would type, paste, cut, delete, undo, redo or move lines change nothing. The commands with a
//! dialog of their own (replace, rename, format, code actions) and the clicks on a task box
//! work in both. A file too large to edit (`read_only`) takes no key in either.

use super::OpenFile;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    View,
    /// The engine starts here: only the app, with `modal_editing` on, puts a file in `View`.
    #[default]
    Edit,
}

impl Mode {
    /// The word the title and the status bar show.
    pub fn label(self) -> &'static str {
        match self {
            Self::View => "VIEW",
            Self::Edit => "EDIT",
        }
    }
}

impl OpenFile {
    /// Whether the keys of the editor may change the text.
    pub fn takes_keys(&self) -> bool {
        !self.read_only && self.mode == Mode::Edit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_mode_refuses_every_edit_and_edit_mode_takes_them() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("main.rs");
        let text = "fn main() {\n    let a = 1;\n    let b = 2;\n}\n";
        std::fs::write(&path, text).unwrap();
        let picker = ratatui_image::picker::Picker::halfblocks();
        let open = |mode| {
            let mut file = OpenFile::load(path.clone(), &mut picker.clone()).unwrap();
            file.mode = mode;
            file.move_cursor_to(1, 4);
            file
        };
        // Every edit a key makes, from `editor/mod.rs` and `editor/edit.rs`.
        type Edit = fn(&mut OpenFile);
        let edits: [(&str, Edit); 18] = [
            ("insert", |file| file.insert('x')),
            ("paste", |file| file.insert_str("pasted\ntext")),
            ("backspace", OpenFile::backspace),
            ("delete", OpenFile::delete),
            ("cut", |file| {
                file.select_all();
                file.delete_selection();
            }),
            ("new line", OpenFile::new_line),
            ("indent", OpenFile::indent_lines),
            ("indent the selection", |file| {
                file.select_all();
                file.indent_lines();
            }),
            ("outdent", OpenFile::outdent_lines),
            ("pair", |file| file.insert_pair('(')),
            ("closing", |file| file.insert_closing(')')),
            ("comment", |file| {
                file.toggle_comment();
            }),
            ("move down", |file| file.move_lines(true)),
            ("move up", |file| file.move_lines(false)),
            ("duplicate", OpenFile::duplicate_lines),
            ("delete lines", OpenFile::delete_lines),
            ("delete a word", |file| file.delete_word(false)),
            ("delete the next word", |file| file.delete_word(true)),
        ];
        for (name, edit) in edits {
            let mut viewed = open(Mode::View);
            edit(&mut viewed);
            assert_eq!(
                viewed.lines.join("\n") + "\n",
                text,
                "{name} changed a viewed file"
            );
            assert!(!viewed.dirty, "{name}");
            let mut edited = open(Mode::Edit);
            edit(&mut edited);
            assert_ne!(
                edited.lines.join("\n") + "\n",
                text,
                "{name} did nothing in Edit"
            );
        }
        // Undo and redo: what was typed in Edit stays when the file goes to View.
        let mut file = open(Mode::Edit);
        file.insert('x');
        file.mode = Mode::View;
        assert!(!file.undo());
        assert_eq!(file.lines[1], "    xlet a = 1;");
        file.mode = Mode::Edit;
        assert!(file.undo());
        file.mode = Mode::View;
        assert!(!file.redo());
        assert_eq!(file.lines[1], "    let a = 1;");
        // A view moves, selects and copies.
        let mut viewed = open(Mode::View);
        viewed.move_cursor(1, 0);
        viewed.select_word();
        assert_eq!(viewed.selected_text().as_deref(), Some("let"));
        // The dialogs' own edits (replace, format) still go through in View.
        viewed.replace_range(0, 3, 4, "start");
        assert_eq!(viewed.lines[0], "fn start() {");
        assert_eq!((Mode::View.label(), Mode::Edit.label()), ("VIEW", "EDIT"));
        assert_eq!(Mode::default(), Mode::Edit);
    }
}
