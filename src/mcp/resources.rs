//! The Intelligent Context Engine (F55): what an AI CLI may read of the project, through
//! `sozo --mcp`. Everything is relative to the project folder and checked against it: no
//! absolute path, no `..`, no link that leads outside, no secret (`.env`, keys, `.git`), no
//! file over `MAX_FILE`, never more than `MAX_FILES` names.

use std::{
    fs,
    path::{Component, Path, PathBuf},
};

/// The largest file read whole (bytes) and the most names listed.
pub const MAX_FILE: u64 = 256 * 1024;
pub const MAX_FILES: usize = 5000;
/// The longest path a client may send.
const MAX_PATH: usize = 1024;

/// The manifests that say what a project depends on.
const MANIFESTS: [&str; 14] = [
    "Cargo.toml",
    "package.json",
    "go.mod",
    "pyproject.toml",
    "requirements.txt",
    "Pipfile",
    "Gemfile",
    "composer.json",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "CMakeLists.txt",
    "pubspec.yaml",
    "Package.swift",
];

/// Whether `relative` names a secret or a place that holds them: never listed, read or
/// written through the MCP layer (8.1.5 adds the check of the text itself).
pub fn secret(relative: &Path) -> bool {
    relative.components().any(|component| {
        let Component::Normal(name) = component else {
            return false;
        };
        let name = name.to_string_lossy().to_lowercase();
        let extension = name.rsplit_once('.').map(|(_, extension)| extension);
        matches!(
            name.as_str(),
            ".git"
                | ".ssh"
                | ".gnupg"
                | ".aws"
                | ".azure"
                | ".kube"
                | ".docker"
                | ".netrc"
                | ".npmrc"
                | ".pypirc"
                | ".git-credentials"
                | "credentials"
                | "id_rsa"
                | "id_dsa"
                | "id_ecdsa"
                | "id_ed25519"
        ) || name.ends_with("credentials.json")
            || (name == ".env" || name.starts_with(".env.")) && name != ".env.example"
            || matches!(
                extension,
                Some(
                    "pem"
                        | "key"
                        | "p12"
                        | "pfx"
                        | "keystore"
                        | "jks"
                        | "kdbx"
                        | "gpg"
                        | "asc"
                        | "db"
                        | "sqlite"
                        | "sqlite3"
                )
            )
    })
}

/// The full path of `relative` inside `root`, or why not: refused when it is absolute, climbs
/// with `..`, is too long, leads outside through a link, or is a secret. `root` itself is
/// `""` or `"."`.
pub fn inside(root: &Path, relative: &str) -> Result<PathBuf, String> {
    if relative.len() > MAX_PATH || relative.chars().any(char::is_control) {
        return Err("Refused: the path is too long or has control characters".into());
    }
    let path = Path::new(relative);
    if !path
        .components()
        .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
    {
        return Err(format!(
            "Refused: {relative} is not a path inside the project (no absolute path, no ..)"
        ));
    }
    if secret(path) {
        return Err(format!("Refused: {relative} may hold secrets"));
    }
    let root = root
        .canonicalize()
        .map_err(|error| format!("The project folder cannot be read: {error}"))?;
    let full = root.join(path);
    // A file still to be written: its folder must be inside.
    let (existing, rest) = match full.canonicalize() {
        Ok(full) => (full, None),
        Err(_) => {
            let parent = full.parent().unwrap_or(&root);
            let parent = parent
                .canonicalize()
                .map_err(|_| format!("{relative}: its folder does not exist"))?;
            (parent, full.file_name().map(PathBuf::from))
        }
    };
    if !existing.starts_with(&root) {
        return Err(format!("Refused: {relative} leads outside the project"));
    }
    let relative_found = existing.strip_prefix(&root).unwrap_or(&existing);
    if secret(relative_found) {
        return Err(format!("Refused: {relative} may hold secrets"));
    }
    Ok(match rest {
        Some(name) => existing.join(name),
        None => existing,
    })
}

/// The text of `relative`, whole, or why not.
pub fn read(root: &Path, relative: &str) -> Result<String, String> {
    let path = inside(root, relative)?;
    let metadata = fs::metadata(&path).map_err(|_| format!("{relative} does not exist"))?;
    if !metadata.is_file() {
        return Err(format!("{relative} is not a file"));
    }
    if metadata.len() > MAX_FILE {
        return Err(format!(
            "{relative} has {} bytes: over the limit of {MAX_FILE}",
            metadata.len()
        ));
    }
    let bytes = fs::read(&path).map_err(|error| format!("{relative}: {error}"))?;
    if bytes.contains(&0) {
        return Err(format!("{relative} is a binary file"));
    }
    String::from_utf8(bytes).map_err(|_| format!("{relative} is not UTF-8 text"))
}

/// The project's files, relative and sorted, without what `.gitignore` names, `.git` and
/// secrets; at most `MAX_FILES`. Links are listed, never followed.
pub fn files(root: &Path) -> Vec<String> {
    let mut names = Vec::new();
    let walk = ignore::WalkBuilder::new(root)
        .hidden(false)
        .follow_links(false)
        .require_git(false)
        .filter_entry(|entry| entry.file_name() != ".git")
        .build();
    for entry in walk.flatten() {
        if names.len() >= MAX_FILES {
            break;
        }
        if !entry.file_type().is_some_and(|kind| kind.is_file()) {
            continue;
        }
        let Ok(relative) = entry.path().strip_prefix(root) else {
            continue;
        };
        if !secret(relative) {
            names.push(relative.to_string_lossy().replace('\\', "/"));
        }
    }
    names.sort();
    names
}

/// The files with `text` in them, as `path:line: the line`; at most `limit` lines.
pub fn search(root: &Path, text: &str, limit: usize) -> Result<Vec<String>, String> {
    if text.is_empty() || text.len() > MAX_PATH || text.contains('\n') {
        return Err("Search for one line of 1 to 1024 characters".into());
    }
    let mut found = Vec::new();
    for name in files(root) {
        let Ok(contents) = read(root, &name) else {
            continue;
        };
        for (number, line) in contents.lines().enumerate() {
            if line.contains(text) {
                let line: String = line.chars().take(200).collect();
                found.push(format!("{name}:{}: {}", number + 1, line.trim()));
                if found.len() >= limit {
                    return Ok(found);
                }
            }
        }
    }
    Ok(found)
}

/// The manifests of the project and of its folders one level down, each with its text.
pub fn dependencies(root: &Path) -> String {
    let mut parts = Vec::new();
    for name in files(root) {
        let depth = name.matches('/').count();
        let file = name.rsplit('/').next().unwrap_or(&name);
        if depth <= 1
            && MANIFESTS.contains(&file)
            && let Ok(text) = read(root, &name)
        {
            parts.push(format!("== {name} ==\n{text}"));
        }
    }
    if parts.is_empty() {
        "No manifest found".into()
    } else {
        parts.join("\n\n")
    }
}

/// The documentation: every Markdown file of the project.
pub fn docs(root: &Path) -> String {
    let docs: Vec<String> = files(root)
        .into_iter()
        .filter(|name| name.to_lowercase().ends_with(".md"))
        .collect();
    if docs.is_empty() {
        "No Markdown file".into()
    } else {
        docs.join("\n")
    }
}

/// The last commits, newest first.
pub fn history(root: &Path) -> String {
    let lines = crate::git::history(root, 50);
    if lines.is_empty() {
        "Not a Git repository, or no commit yet".into()
    } else {
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mcp_server_lists_the_project_resources_and_nothing_outside_it() {
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("private.txt"), "not yours").unwrap();
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
        fs::write(root.join("README.md"), "# Hello\n").unwrap();
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        fs::write(root.join(".env"), "TOKEN=1").unwrap();
        fs::write(root.join(".env.example"), "TOKEN=").unwrap();
        fs::write(root.join("server.pem"), "key").unwrap();
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join(".git/config"), "[remote]").unwrap();
        fs::write(root.join(".gitignore"), "target/\n").unwrap();
        fs::create_dir_all(root.join("target")).unwrap();
        fs::write(root.join("target/built"), "x").unwrap();
        fs::write(root.join("big.txt"), "a".repeat(MAX_FILE as usize + 1)).unwrap();
        fs::write(root.join("blob.bin"), [0_u8, 1, 2]).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.path(), root.join("out")).unwrap();
            std::os::unix::fs::symlink(root.join("src/main.rs"), root.join("main-link.rs"))
                .unwrap();
        }

        let names = files(root);
        assert!(names.contains(&"src/main.rs".to_string()));
        assert!(names.contains(&".env.example".to_string()));
        for hidden in [".env", "server.pem", ".git/config", "target/built"] {
            assert!(!names.contains(&hidden.to_string()), "{hidden} was listed");
        }
        assert!(!names.iter().any(|name| name.contains("private")));
        assert_eq!(read(root, "src/main.rs").unwrap(), "fn main() {}\n");
        assert!(read(root, "./src/../src/main.rs").is_err());
        assert!(dependencies(root).contains("name = \"x\""));
        assert_eq!(docs(root), "README.md");
        assert_eq!(
            search(root, "fn main", 10).unwrap(),
            ["src/main.rs:1: fn main() {}"]
        );

        // Hostile: up and out, absolute, secrets, too large, binary, control characters,
        // a link to outside, a name far too long, empty searches.
        let hostile = [
            "../private.txt",
            "src/../../private.txt",
            "/etc/passwd",
            ".env",
            "src/../.env",
            ".git/config",
            "server.pem",
            "big.txt",
            "blob.bin",
            "src/\u{1b}[31m.rs",
            "missing.rs",
            "src",
        ];
        for path in hostile {
            assert!(read(root, path).is_err(), "{path} was read");
        }
        assert!(read(root, &"a/".repeat(2000)).is_err());
        #[cfg(unix)]
        {
            assert!(
                read(root, "out/private.txt")
                    .unwrap_err()
                    .contains("outside")
            );
            assert!(inside(root, "out/new.txt").is_err());
            // A link that stays inside is read as what it points at.
            assert_eq!(read(root, "main-link.rs").unwrap(), "fn main() {}\n");
        }
        #[cfg(windows)]
        assert!(read(root, "C:\\Windows\\win.ini").is_err());
        assert!(search(root, "", 10).is_err());
        assert!(search(root, "a\nb", 10).is_err());
        assert!(
            search(root, "TOKEN", 10)
                .unwrap()
                .iter()
                .all(|line| line.starts_with(".env.example"))
        );
        // A file to be written goes inside only, into a folder that is there.
        assert_eq!(
            inside(root, "src/new.rs").unwrap(),
            root.canonicalize().unwrap().join("src/new.rs")
        );
        assert!(inside(root, "nowhere/new.rs").is_err());
        assert!(inside(root, ".env.local").is_err());
        assert!(inside(root, ".ssh/id_ed25519").is_err());
    }

    #[test]
    fn secrets_are_known_by_their_names() {
        for name in [
            ".env",
            ".env.production",
            "config/.aws/credentials",
            "id_rsa",
            "keys/server.KEY",
            "data.sqlite",
            ".git/config",
        ] {
            assert!(secret(Path::new(name)), "{name}");
        }
        for name in [
            "src/main.rs",
            ".env.example",
            "environment.ts",
            "keyboard.rs",
            "id_rsa.pub",
        ] {
            assert!(!secret(Path::new(name)), "{name}");
        }
    }
}
