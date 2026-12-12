//! The Knowledge Engine (TODO 8.1.4): notes earlier tasks kept for the next ones — summaries,
//! decisions, what was done — offered to any AI CLI as the resource `sozo://project/knowledge`.
//! They live in `.sozo/knowledge/` of the project, which tells Git to ignore it; a note is
//! written only after the user's `Enter` in SozoIDE (a planted note would be an instruction
//! that stays), never holds a secret, and is forgotten from the Agents panel.

use std::{
    fs,
    path::{Path, PathBuf},
};

use super::guard;

pub const FOLDER: &str = ".sozo/knowledge";
const MAX_NOTE: usize = 16 * 1024;
const MAX_TITLE: usize = 120;
const MAX_NOTES: usize = 200;

/// The folder of the notes, if it is a real folder inside the project (no link anywhere).
fn folder(root: &Path, create: bool) -> Result<PathBuf, String> {
    let mut path = root.to_path_buf();
    for part in [".sozo", "knowledge"] {
        path.push(part);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err(format!("Refused: {} is not a plain folder", path.display()));
            }
            Ok(_) => {}
            Err(_) if create => fs::create_dir(&path).map_err(|error| error.to_string())?,
            Err(_) => return Err("No notes yet".into()),
        }
    }
    let ignore = path.join(".gitignore");
    if create && !ignore.exists() {
        fs::write(
            &ignore,
            "# Notes of SozoIDE's agents: kept on this machine only\n*\n",
        )
        .map_err(|error| error.to_string())?;
    }
    Ok(path)
}

/// The notes, by file name, sorted.
pub fn list(root: &Path) -> Vec<String> {
    let Ok(folder) = folder(root, false) else {
        return Vec::new();
    };
    let mut names: Vec<String> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".md"))
        .take(MAX_NOTES)
        .collect();
    names.sort();
    names
}

/// Every note, one after the other.
pub fn summary(root: &Path) -> String {
    let Ok(folder) = folder(root, false) else {
        return "No notes yet".into();
    };
    let notes: Vec<String> = list(root)
        .iter()
        .filter_map(|name| fs::read_to_string(folder.join(name)).ok())
        .map(|text| text.chars().take(MAX_NOTE).collect())
        .collect();
    if notes.is_empty() {
        "No notes yet".into()
    } else {
        notes.join("\n\n")
    }
}

/// Keeps a note; the name comes from its title and never writes over another.
pub fn remember(root: &Path, title: &str, text: &str) -> Result<String, String> {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > MAX_TITLE || title.chars().any(char::is_control)
    {
        return Err("Refused: a title of 1 to 120 characters, on one line".into());
    }
    if text.len() > MAX_NOTE {
        return Err("Refused: a note is at most 16 KiB".into());
    }
    if guard::has_secret(title) || guard::has_secret(text) {
        return Err("Refused: the note looks like it holds a secret".into());
    }
    if list(root).len() >= MAX_NOTES {
        return Err("Refused: 200 notes already; forget some in the Agents panel".into());
    }
    let folder = folder(root, true)?;
    let slug: String = title
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let slug = if slug.is_empty() {
        "note".to_owned()
    } else {
        slug.chars().take(60).collect()
    };
    for number in 1..1000 {
        let name = if number == 1 {
            format!("{slug}.md")
        } else {
            format!("{slug}-{number}.md")
        };
        let created = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(folder.join(&name));
        if let Ok(mut file) = created {
            use std::io::Write;
            write!(file, "# {title}\n\n{text}\n").map_err(|error| error.to_string())?;
            return Ok(name);
        }
    }
    Err("Refused: too many notes with that title".into())
}

/// Forgets the note `name`.
pub fn forget(root: &Path, name: &str) -> Result<(), String> {
    if !list(root).iter().any(|known| known == name) {
        return Err(format!("No note {}", crate::mcp::tools::clean(name)));
    }
    fs::remove_file(folder(root, false)?.join(name)).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knowledge_is_kept_where_chosen_and_forgotten_on_request() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        assert_eq!(summary(root), "No notes yet");
        let name = remember(root, "Auth decision", "Sessions live in Redis.").unwrap();
        assert_eq!(name, "auth-decision.md");
        assert_eq!(
            remember(root, "Auth decision", "Again").unwrap(),
            "auth-decision-2.md"
        );
        assert!(summary(root).contains("Sessions live in Redis."));
        assert_eq!(
            fs::read_to_string(root.join(".sozo/knowledge/.gitignore"))
                .unwrap()
                .lines()
                .last(),
            Some("*")
        );
        forget(root, "auth-decision.md").unwrap();
        assert_eq!(list(root), ["auth-decision-2.md"]);
        // Hostile: secrets, a title over lines, empty, enormous, names that climb out.
        let token = format!("ghp_{}", "Z9".repeat(20));
        for (title, text) in [
            ("key", token.as_str()),
            ("line\nbreak", "x"),
            ("", "x"),
            ("big", &"a".repeat(MAX_NOTE + 1)),
        ] {
            assert!(remember(root, title, text).is_err(), "{title}");
        }
        assert!(
            remember(root, "../../outside", "x")
                .unwrap()
                .starts_with("outside")
        );
        for name in ["../x.md", "/etc/passwd", ".gitignore", "missing.md"] {
            assert!(forget(root, name).is_err(), "{name}");
        }
        #[cfg(unix)]
        {
            let other = tempfile::tempdir().unwrap();
            let linked = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(other.path(), linked.path().join(".sozo")).unwrap();
            assert!(remember(linked.path(), "title", "text").is_err());
            assert_eq!(fs::read_dir(other.path()).unwrap().count(), 0);
        }
    }
}
