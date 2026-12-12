//! The Execution Engine (F55): the closed list of tools `sozo --mcp` offers. A new tool is
//! written first in `SECURITY.md` «Agentes e MCP» and in the README table, which
//! `tests/source_rules.rs` keeps equal to `TOOLS`. What reads runs in `sozo --mcp`; what needs
//! the editor goes to the open SozoIDE; what writes or runs waits there for the user's `Enter`.

use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use serde_json::{Map, Value};

use crate::run::{Project, Step, Task};

/// What a tool does, which decides where it runs and who must agree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Reads the project: answered by `sozo --mcp` alone.
    Read,
    /// Needs the open SozoIDE, changes nothing on disk: open a file, the diagnostics.
    Ide,
    /// Writes in the project: the SozoIDE shows the change and waits for `Enter`.
    Write,
    /// Runs the project's own commands: the SozoIDE shows them and waits for `Enter`.
    Run,
}

pub struct Spec {
    pub name: &'static str,
    pub kind: Kind,
    pub description: &'static str,
    /// The JSON Schema of the arguments.
    pub schema: &'static str,
}

const NOTHING: &str = r#"{"type":"object","properties":{}}"#;

pub const TOOLS: [Spec; 10] = [
    Spec {
        name: "list_files",
        kind: Kind::Read,
        description: "The project's files, relative, without ignored files, .git and secrets.",
        schema: NOTHING,
    },
    Spec {
        name: "read_file",
        kind: Kind::Read,
        description: "The text of one project file (up to 256 KiB).",
        schema: r#"{"type":"object","properties":{"path":{"type":"string","description":"Relative to the project"}},"required":["path"]}"#,
    },
    Spec {
        name: "search",
        kind: Kind::Read,
        description: "Lines of the project's files that contain the text, as path:line: text.",
        schema: r#"{"type":"object","properties":{"text":{"type":"string"}},"required":["text"]}"#,
    },
    Spec {
        name: "open_in_editor",
        kind: Kind::Ide,
        description: "Opens a project file in the SozoIDE editor, at a line.",
        schema: r#"{"type":"object","properties":{"path":{"type":"string"},"line":{"type":"integer","minimum":1}},"required":["path"]}"#,
    },
    Spec {
        name: "diagnostics",
        kind: Kind::Ide,
        description: "The language servers' errors and warnings of the files open in SozoIDE.",
        schema: NOTHING,
    },
    Spec {
        name: "write_file",
        kind: Kind::Write,
        description: "Writes a project file; the user sees the change in SozoIDE and presses Enter.",
        schema: r#"{"type":"object","properties":{"path":{"type":"string"},"content":{"type":"string"}},"required":["path","content"]}"#,
    },
    Spec {
        name: "build",
        kind: Kind::Run,
        description: "Builds the project with its own command, after the user's Enter in SozoIDE; answers with the output.",
        schema: NOTHING,
    },
    Spec {
        name: "test",
        kind: Kind::Run,
        description: "Runs the project's tests, after the user's Enter in SozoIDE; answers with the output and the problems found.",
        schema: NOTHING,
    },
    Spec {
        name: "run",
        kind: Kind::Run,
        description: "Runs the project once, after the user's Enter in SozoIDE; answers with the output.",
        schema: NOTHING,
    },
    Spec {
        name: "remember",
        kind: Kind::Write,
        description: "Keeps a note for later tasks in the project's knowledge (.sozo/knowledge), after the user's Enter in SozoIDE.",
        schema: r#"{"type":"object","properties":{"title":{"type":"string"},"text":{"type":"string"}},"required":["title","text"]}"#,
    },
];

/// The longest output a command gives back to the agent (its end is kept).
const MAX_OUTPUT: usize = 64 * 1024;
/// The longest a build, the tests or a run may take.
const RUN_LIMIT: Duration = Duration::from_secs(10 * 60);

pub fn spec(name: &str) -> Option<&'static Spec> {
    TOOLS.iter().find(|spec| spec.name == name)
}

/// The text argument `name` of `arguments`, or why not.
pub fn text<'a>(arguments: &'a Map<String, Value>, name: &str) -> Result<&'a str, String> {
    arguments
        .get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("The argument {name} is missing or not text"))
}

/// The answer of a tool of `Kind::Read`.
pub fn read(root: &Path, name: &str, arguments: &Map<String, Value>) -> Result<String, String> {
    use super::resources;
    match name {
        "list_files" => Ok(resources::files(root).join("\n")),
        "read_file" => resources::read(root, text(arguments, "path")?),
        "search" => {
            let lines = resources::search(root, text(arguments, "text")?, 200)?;
            Ok(if lines.is_empty() {
                "Nothing found".into()
            } else {
                lines.join("\n")
            })
        }
        other => Err(format!("{other} is not a tool that only reads")),
    }
}

/// The task a tool of `Kind::Run` stands for, and the steps it runs in `root`.
pub fn steps(root: &Path, name: &str) -> Result<Step, String> {
    let projects = crate::run::detect(root, std::env::consts::OS);
    let project = projects
        .first()
        .ok_or("No project found here: no manifest and no .sozo.toml")?;
    let wanted = |step: &Option<Step>, task: Task| {
        step.clone().ok_or_else(|| {
            format!(
                "This {} project has no {} command: add [tasks.{}] to .sozo.toml",
                project.kind,
                task.label().to_lowercase(),
                task.label().to_lowercase()
            )
        })
    };
    match name {
        "build" => wanted(&project.build, Task::Build),
        "run" => wanted(&project.run, Task::Run),
        "test" => test_step(project),
        other => Err(format!("{other} does not run anything")),
    }
}

/// The project's test command: its `[tasks.test]`, or the usual one of its kind.
fn test_step(project: &Project) -> Result<Step, String> {
    if let Some((_, words)) = crate::run::named_tasks(&project.folder)
        .into_iter()
        .find(|(name, _)| name == "test")
    {
        return Ok(Step {
            folder: project.folder.clone(),
            commands: vec![words],
        });
    }
    let words: &[&str] = match project.kind {
        "Cargo" => &["cargo", "test"],
        "Go" => &["go", "test", "./..."],
        "Node.js" => &["npm", "test"],
        "Python" | "Django" => &["python3", "-m", "pytest"],
        other => {
            return Err(format!(
                "No test command for this {other} project: add [tasks.test] to .sozo.toml"
            ));
        }
    };
    Ok(Step {
        folder: project.folder.clone(),
        commands: vec![words.iter().map(|word| (*word).to_owned()).collect()],
    })
}

/// Runs `step` with no input and a time limit, one command after the other; the output of each
/// (its end, when long) and how it ended. Only after the user's `Enter` in SozoIDE.
pub fn run_step(step: &Step) -> String {
    let mut report = Vec::new();
    for words in &step.commands {
        let Some((program, arguments)) = words.split_first() else {
            continue;
        };
        let line = crate::run::shell_line(words, std::env::consts::OS);
        let mut command = Command::new(program);
        command.args(arguments).current_dir(&step.folder);
        // The terminals' bridge stays with the terminals.
        command.env_remove(super::bridge::VARIABLE);
        let Some(output) = crate::process::output(&mut command, RUN_LIMIT) else {
            report.push(format!(
                "$ {line}\nDid not start, or took over 10 minutes and was stopped"
            ));
            return report.join("\n");
        };
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        report.push(format!("$ {line}\n{}\n{}", tail(&text), output.status));
        if !output.status.success() {
            break;
        }
    }
    report.join("\n")
}

/// The end of `text`, at most `MAX_OUTPUT` bytes, on a character boundary.
fn tail(text: &str) -> &str {
    let mut start = text.len().saturating_sub(MAX_OUTPUT);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

/// The rows of the consent dialog: exactly what the tool will do.
pub fn effect(
    root: &Path,
    name: &str,
    arguments: &Map<String, Value>,
) -> Vec<(&'static str, String)> {
    let mut rows = Vec::new();
    match name {
        "write_file" => {
            let path = arguments.get("path").and_then(Value::as_str).unwrap_or("?");
            let content = arguments
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or("");
            // Read only once checked, and never more than a file's limit: the path is the
            // agent's, and this runs where the keys are handled.
            let full = writable(root, path, content).ok();
            let size = full
                .as_ref()
                .and_then(|full| std::fs::metadata(full).ok())
                .map(|data| data.len());
            let before = full
                .filter(|_| size.is_some_and(|size| size <= super::resources::MAX_FILE))
                .and_then(|full| std::fs::read_to_string(full).ok());
            rows.push(("File", path.to_owned()));
            rows.push((
                "Change",
                match (&before, size) {
                    (Some(before), _) => format!(
                        "replaces {} lines with {} lines ({} bytes)",
                        before.lines().count(),
                        content.lines().count(),
                        content.len()
                    ),
                    (None, Some(size)) => format!(
                        "replaces a file of {size} bytes with {} lines ({} bytes)",
                        content.lines().count(),
                        content.len()
                    ),
                    (None, None) => format!(
                        "new file, {} lines ({} bytes)",
                        content.lines().count(),
                        content.len()
                    ),
                },
            ));
            for line in content.lines().take(6) {
                rows.push(("", clean(line)));
            }
        }
        "remember" => {
            rows.push((
                "Note",
                clean(
                    arguments
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("?"),
                ),
            ));
            rows.push(("Into", ".sozo/knowledge/ (not in Git)".into()));
        }
        "build" | "test" | "run" => match steps(root, name) {
            Ok(step) => {
                rows.push(("Folder", step.folder.display().to_string()));
                for words in &step.commands {
                    rows.push((
                        "Command",
                        crate::run::shell_line(words, std::env::consts::OS),
                    ));
                }
            }
            Err(why) => rows.push(("", why)),
        },
        _ => {
            for (key, value) in arguments.iter().take(8) {
                rows.push(("Argument", clean(&format!("{key} = {value}"))));
            }
        }
    }
    rows
}

/// A line for the screen: no control characters, at most 200 characters.
pub fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(200)
        .collect()
}

/// Where `write_file` may put `content`, or why not: inside the project, no secret, at most
/// `MAX_FILE`, and over nothing but a plain file (never a folder, a pipe or a device). Checked
/// when the request comes, before its dialog reads anything, and again at the moment of writing.
pub fn writable(root: &Path, relative: &str, content: &str) -> Result<PathBuf, String> {
    if content.len() > super::resources::MAX_FILE as usize {
        return Err(format!(
            "Refused: over {} bytes",
            super::resources::MAX_FILE
        ));
    }
    let path = super::resources::inside(root, relative)?;
    match std::fs::metadata(&path) {
        Ok(data) if data.is_dir() => Err(format!("{relative} is a folder")),
        Ok(data) if !data.is_file() => Err(format!("Refused: {relative} is not a plain file")),
        _ => Ok(path),
    }
}

/// Writes `content` to `relative`, checked again against the project at the moment of writing.
pub fn write(root: &Path, relative: &str, content: &str) -> Result<PathBuf, String> {
    let path = writable(root, relative, content)?;
    std::fs::write(&path, content).map_err(|error| format!("{relative}: {error}"))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_read_run_and_write_only_inside_the_project() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        std::fs::write(root.join("notes.txt"), "alpha\nbeta\n").unwrap();
        let arguments = |pairs: &[(&str, &str)]| -> Map<String, Value> {
            pairs
                .iter()
                .map(|(key, value)| ((*key).to_owned(), Value::String((*value).to_owned())))
                .collect()
        };
        assert_eq!(read(root, "list_files", &Map::new()).unwrap(), "notes.txt");
        assert_eq!(
            read(root, "search", &arguments(&[("text", "beta")])).unwrap(),
            "notes.txt:2: beta"
        );
        assert!(read(root, "read_file", &Map::new()).is_err());
        assert!(read(root, "write_file", &arguments(&[("path", "x")])).is_err());
        let wrong_type: Map<String, Value> =
            [("path".to_owned(), Value::from(7))].into_iter().collect();
        assert!(read(root, "read_file", &wrong_type).is_err());

        // A project without a test command says how to give it one.
        assert!(steps(root, "test").unwrap_err().contains(".sozo.toml"));
        std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        assert_eq!(steps(root, "test").unwrap().commands, [["cargo", "test"]]);
        assert!(steps(root, "delete").is_err());
        let rows = effect(root, "build", &Map::new());
        assert!(
            rows.iter()
                .any(|(label, value)| *label == "Command" && value == "cargo build")
        );

        // Writes: inside only, shown before, never a secret nor outside.
        let rows = effect(
            root,
            "write_file",
            &arguments(&[("path", "notes.txt"), ("content", "x\u{1b}[2J")]),
        );
        assert!(
            rows.iter()
                .any(|(_, value)| value.contains("replaces 2 lines with 1 lines"))
        );
        assert!(rows.iter().all(|(_, value)| !value.contains('\u{1b}')));
        write(root, "notes.txt", "gamma\n").unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("notes.txt")).unwrap(),
            "gamma\n"
        );
        for hostile in [
            "../escape.txt",
            "/tmp/escape.txt",
            ".env",
            ".git/hooks/pre-commit",
            "missing/x.rs",
        ] {
            assert!(write(root, hostile, "x").is_err(), "{hostile}");
        }
        assert!(write(root, "big.txt", &"a".repeat(300 * 1024)).is_err());
        assert!(!root.join("big.txt").exists());
        // A pipe of the project is no file to write over: writing it would wait forever.
        #[cfg(unix)]
        {
            assert!(
                Command::new("mkfifo")
                    .arg(root.join("pipe"))
                    .status()
                    .unwrap()
                    .success()
            );
            let error = writable(root, "pipe", "x").unwrap_err();
            assert!(error.contains("not a plain file"), "{error}");
            let rows = effect(root, "write_file", &arguments(&[("path", "pipe")]));
            assert!(rows.iter().any(|(_, value)| value.contains("new file")));
        }
    }

    #[test]
    fn a_command_gives_back_the_end_of_its_output_and_how_it_ended() {
        let folder = tempfile::tempdir().unwrap();
        let program = if cfg!(windows) { "cmd" } else { "sh" };
        let script = if cfg!(windows) { "/C" } else { "-c" };
        let step = Step {
            folder: folder.path().to_path_buf(),
            commands: vec![
                vec![program.into(), script.into(), "echo first && exit 3".into()],
                vec![program.into(), script.into(), "echo never".into()],
            ],
        };
        let report = run_step(&step);
        assert!(report.contains("first"));
        assert!(
            !report.contains("never"),
            "the second runs only after the first worked"
        );
        let long = "é".repeat(MAX_OUTPUT);
        assert!(tail(&long).len() <= MAX_OUTPUT);
    }
}
