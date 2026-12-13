//! Tasks of a Markdown list (F40, TODO 5.1.9, 1.1.4): `- [ ]` to do, `- [/]` half done and
//! `- [x]` done. Only a done task is struck through; a click on a box moves it on.

/// How far a task is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Task {
    Open,
    Half,
    Done,
}

impl Task {
    /// The glyph the box is drawn with.
    pub fn glyph(self) -> char {
        match self {
            Self::Open => '☐',
            Self::Half => '◧',
            Self::Done => '☑',
        }
    }

    /// Whether the text of the task is struck through: only when it is done.
    pub fn struck(self) -> bool {
        self == Self::Done
    }
}

/// Where the box of a task starts (`[`) and how far it is: `- [ ] `, `* [/] `, `1. [X] `.
pub fn task_box(characters: &[char]) -> Option<(usize, Task)> {
    let indent = characters.iter().take_while(|c| c.is_whitespace()).count();
    let rest = &characters[indent..];
    let marker = match rest {
        ['-' | '*' | '+', ' ', ..] => 2,
        _ => {
            let digits = rest.iter().take_while(|c| c.is_ascii_digit()).count();
            match rest.get(digits..digits + 2) {
                Some(['.' | ')', ' ']) if digits > 0 => digits + 2,
                _ => return None,
            }
        }
    };
    let open = indent + marker;
    let task = match characters.get(open..open + 4)? {
        ['[', ' ', ']', ' '] => Task::Open,
        ['[', '/', ']', ' '] => Task::Half,
        ['[', 'x' | 'X', ']', ' '] => Task::Done,
        _ => return None,
    };
    Some((open, task))
}

/// The line with the task box at character `column` clicked, when there is one there: to do
/// and half done become done, done becomes to do.
pub fn toggle_task(line: &str, column: usize) -> Option<String> {
    let characters: Vec<char> = line.chars().collect();
    let (open, task) = task_box(&characters)?;
    if !(open..open + 3).contains(&column) {
        return None;
    }
    let mut changed = characters;
    changed[open + 1] = if task == Task::Done { ' ' } else { 'x' };
    Some(changed.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(line: &str) -> Option<(usize, Task)> {
        task_box(&line.chars().collect::<Vec<_>>())
    }

    #[test]
    fn a_task_half_done_is_marked_but_not_struck() {
        assert_eq!(task("- [/] half"), Some((2, Task::Half)));
        assert_eq!(task("  3) [/] half"), Some((5, Task::Half)));
        assert!(!Task::Half.struck() && !Task::Open.struck() && Task::Done.struck());
        assert_ne!(Task::Half.glyph(), Task::Open.glyph());
        assert_ne!(Task::Half.glyph(), Task::Done.glyph());
        // A click on the box of a half-done task makes it done; outside the box, nothing.
        assert_eq!(toggle_task("- [/] half", 3).as_deref(), Some("- [x] half"));
        assert_eq!(toggle_task("- [/] half", 7), None);
        // Hostile: not a box, or not a list.
        for line in [
            "- [/ ] no",
            "- [//] no",
            "[/] no list",
            "| - [/] | in a table |",
            "-[/] no space",
            "- [/]",
            "- [\u{0}] control",
            "- [é] unicode",
            "",
            "-",
        ] {
            assert_eq!(task(line), None, "{line:?}");
            assert_eq!(toggle_task(line, 3), None, "{line:?}");
        }
        let long = format!("- [/] {}", "x".repeat(100_000));
        assert_eq!(task(&long), Some((2, Task::Half)));
    }
}
