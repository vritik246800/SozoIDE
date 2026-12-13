//! The local hooks of `.githooks/`, run by a real `git` in a throwaway repository (TODO 0.4.2).
#![cfg(unix)]

use std::path::Path;
use std::process::Command;

fn git(repo: &Path, args: &[&str]) -> std::process::Output {
    Command::new("git")
        .args(args)
        .current_dir(repo)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap()
}

/// A repository whose only hook is the project's `commit-msg`.
fn repository() -> tempfile::TempDir {
    let repo = tempfile::tempdir().unwrap();
    let hooks = repo.path().join("hooks");
    std::fs::create_dir(&hooks).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join(".githooks/commit-msg"),
        hooks.join("commit-msg"),
    )
    .unwrap();
    for args in [
        &["init", "-q"][..],
        &["config", "core.hooksPath", "hooks"],
        &["config", "user.name", "Test"],
        &["config", "user.email", "test@example.com"],
    ] {
        assert!(git(repo.path(), args).status.success());
    }
    repo
}

fn commits(repo: &Path, message: &str) -> bool {
    std::fs::write(repo.join("message.txt"), message).unwrap();
    git(
        repo,
        &["commit", "-q", "--allow-empty", "-F", "message.txt"],
    )
    .status
    .success()
}

#[test]
fn a_commit_never_carries_a_claude_session_link() {
    let repo = repository();
    let path = repo.path();
    let author = "Co-Authored-By: Claude <noreply@anthropic.com>";
    assert!(commits(path, &format!("update: a change\n\n{author}\n")));
    for refused in [
        format!(
            "update: a change\n\n{author}\nClaude-Session: https://claude.ai/code/session_01ab\n"
        ),
        format!("update: a change\n\n{author}\nclaude-session: anything\n"),
        format!("update: a change\n\n{author}\nCLAUDE-SESSION: anything\n"),
        "fix: see https://claude.ai/code/session_01AB for the details\n".to_owned(),
        "fix: Unicode é ü and a link claude.ai/code/session_x\n".to_owned(),
    ] {
        assert!(!commits(path, &refused), "accepted: {refused:?}");
    }
    // Only the accepted commit is in the history.
    let log = git(path, &["rev-list", "--count", "HEAD"]);
    assert_eq!(String::from_utf8_lossy(&log.stdout).trim(), "1");
}
