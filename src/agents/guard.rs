//! The guards of the agents (TODO 8.1.5, «no backdoors»): nothing that comes from a file, an
//! MCP server or the AI CLI is an instruction to SozoIDE; secrets never leave in an answer
//! (the same patterns as `packaging/security-check.sh`); every request is written to a local
//! audit log closed to other users, without secrets or file contents; the agents are off in
//! every folder until the user turns them on, and `SOZO_NO_AGENTS=1` keeps them off.

use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::OnceLock,
};

use regex::Regex;

/// The variable that turns the agents off everywhere.
pub const OFF: &str = "SOZO_NO_AGENTS";

/// Whether `SOZO_NO_AGENTS` turns the agents off.
pub fn turned_off(value: Option<&str>) -> bool {
    value.is_some_and(|value| !value.is_empty() && value != "0")
}

/// Keys and tokens, as `packaging/security-check.sh` looks for them, and assignments of
/// passwords, secrets and tokens.
fn patterns() -> &'static [Regex; 2] {
    static PATTERNS: OnceLock<[Regex; 2]> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        [
            Regex::new(
                r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(-----END [A-Z ]*PRIVATE KEY-----|\z)|AKIA[0-9A-Z]{16}|gh[pousr]_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{30,}|xox[baprs]-[A-Za-z0-9-]{10,}|sk-[A-Za-z0-9_-]{32,}|AIza[0-9A-Za-z_-]{35}",
            )
            .expect("a valid pattern"),
            Regex::new(
                r#"(?i)((?:password|passwd|secret|api_key|apikey|token|private_key)[A-Za-z_]*[ \t]*[:=][ \t]*)(["']?)[^"'\s\[();,]{6,}["']?"#,
            )
            .expect("a valid pattern"),
        ]
    })
}

/// `text` with every secret replaced by `[secret hidden by SozoIDE]`.
pub fn redact(text: &str) -> String {
    let [keys, assigned] = patterns();
    let text = keys.replace_all(text, "[secret hidden by SozoIDE]");
    assigned
        .replace_all(&text, "${1}${2}[secret hidden by SozoIDE]${2}")
        .into_owned()
}

/// Whether `text` holds a secret.
pub fn has_secret(text: &str) -> bool {
    patterns().iter().any(|pattern| pattern.is_match(text))
}

/// The audit log of the agents: in the data folder of this user, `0600`.
pub fn audit_path() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    directories::ProjectDirs::from("", "", "SozoIDE")
        .map(|directories| directories.data_dir().join("agents-audit.log"))
}

/// The line the audit log keeps of a request: when, who, what and how it ended. Never the
/// arguments' values beyond a path, and never a secret.
pub fn audit_line(
    time: &str,
    client: &str,
    role: Option<&str>,
    tool: &str,
    target: &str,
    result: &str,
) -> String {
    let clean = |text: &str| crate::mcp::tools::clean(&redact(text));
    format!(
        "{time} {} [{}] {} {} -> {}",
        clean(client),
        role.unwrap_or("all"),
        clean(tool),
        clean(target),
        clean(result)
    )
}

/// Adds `line` to the log at `path`, created closed to other users; a log over 1 MiB starts
/// again (the old one kept as `.1`).
pub fn append(path: &Path, line: &str) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    if std::fs::metadata(path).is_ok_and(|metadata| metadata.len() > 1024 * 1024) {
        let _ = std::fs::rename(path, path.with_extension("log.1"));
    }
    let mut options = std::fs::OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    writeln!(file, "{line}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_never_leave_in_resources_or_tool_answers() {
        let key = format!(
            "-----BEGIN OPENSSH {}-----\nb3BlbnNzaC1rZXk\n-----END OPENSSH PRIVATE KEY-----",
            "PRIVATE KEY"
        );
        let token = format!("ghp_{}", "a1B2".repeat(9));
        let text = format!(
            "fn main() {{}}\n{key}\nlet t = \"{token}\";\npassword = \"hunter2hunter2\"\nAPI_KEY: sk-{}\nnothing here\n",
            "x".repeat(40)
        );
        assert!(has_secret(&text));
        let redacted = redact(&text);
        for leaked in [
            &key[..30],
            &token,
            "hunter2hunter2",
            "b3BlbnNzaC1rZXk",
            &"x".repeat(40),
        ] {
            assert!(!redacted.contains(leaked), "{leaked} left in {redacted}");
        }
        assert!(redacted.contains("fn main() {}"));
        assert!(redacted.contains("nothing here"));
        assert!(!has_secret(&redacted), "{redacted}");
        // An unfinished key is hidden to the end, and ordinary code is left alone.
        assert!(!redact(&key[..60]).contains("b3Blbn"));
        assert_eq!(redact("let token = get();\n"), "let token = get();\n");
        // The audit line keeps a path, never a secret nor a control character.
        let line = audit_line(
            "12:00",
            "claude\u{1b}[2J",
            Some("backend"),
            "write_file",
            &format!("src/a.rs {token}"),
            "allowed",
        );
        assert!(!line.contains(&token) && !line.contains('\u{1b}'));
        assert!(line.contains("[backend] write_file src/a.rs"));
        assert!(turned_off(Some("1")) && turned_off(Some("yes")));
        assert!(!turned_off(None) && !turned_off(Some("")) && !turned_off(Some("0")));
    }

    #[test]
    fn the_audit_log_is_closed_to_other_users_and_does_not_grow_forever() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("deep/audit.log");
        append(&path, "first").unwrap();
        append(&path, "second").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "first\nsecond\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
            append(&path, "third").unwrap();
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::write(&path, "a".repeat(1024 * 1024 + 1)).unwrap();
        append(&path, "new").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new\n");
        assert!(path.with_extension("log.1").exists());
    }
}
