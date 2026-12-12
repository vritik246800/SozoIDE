//! The Agents panel and an AI CLI's request on screen (F55, F56, `UX.md` §1.32).

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::*;
use crate::{
    app::{Pending, ServerState, ServerView},
    mcp::{bridge::External, client::Config},
};

fn server(name: &str, state: ServerState, tools: usize) -> ServerView {
    ServerView {
        config: Config {
            name: name.into(),
            command: "x".into(),
            args: Vec::new(),
            project: false,
        },
        state,
        tools: (0..tools)
            .map(|index| External {
                name: format!("{name}__t{index}"),
                description: String::new(),
                schema: Default::default(),
                read_only: true,
            })
            .collect(),
    }
}

#[test]
fn the_mcp_panel_lists_servers_and_their_tools() {
    let directory = tempfile::tempdir().unwrap();
    let mut app = App::new(directory.path().to_path_buf()).unwrap();
    app.mcp.has_program = |program| program == "claude";
    app.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::ALT));
    app.mcp.servers = vec![
        server("docker", ServerState::Ready, 12),
        server(
            "broken",
            ServerState::Failed("it did not answer in time".into()),
            0,
        ),
    ];
    for (width, height) in [(100, 30), (80, 24), (60, 20)] {
        let text = frame(&mut app, width, height);
        for expected in [
            " MCP and AI agents",
            "Agents: OFF",
            "docker",
            "ready, 12 tools",
        ] {
            assert!(
                text.contains(expected),
                "{width}x{height}: {expected}\n{text}"
            );
        }
    }
    let text = frame(&mut app, 120, 40);
    for expected in [
        "failed: it did not answer in time",
        "Claude Code",
        "claude mcp add --scope local --transport stdio sozo -- sozo --mcp",
        "The five roles as subagents",
        "Requests",
    ] {
        assert!(text.contains(expected), "{expected}\n{text}");
    }
    app.trust = Some(true);
    app.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
    assert!(frame(&mut app, 120, 40).contains("Agents: ON"));
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(!frame(&mut app, 120, 40).contains(" MCP and AI agents"));
}

#[test]
fn a_tool_waits_for_its_consent_dialog() {
    let directory = tempfile::tempdir().unwrap();
    let mut app = App::new(directory.path().to_path_buf()).unwrap();
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    app.mcp.consent = Some(Pending {
        client: "claude-code\u{1b}[2J".into(),
        role: Some("backend".into()),
        tool: "write_file".into(),
        arguments: Default::default(),
        rows: vec![
            ("File", "src/api.rs".into()),
            ("Change", "new file, 3 lines (40 bytes)".into()),
        ],
        reply: Some(reply),
    });
    let text = frame(&mut app, 100, 30);
    for expected in [
        "claude-code [2J [backend] asks to write_file",
        "src/api.rs",
        "new file, 3 lines (40 bytes)",
        "Enter: allow once   Esc: refuse",
    ] {
        assert!(text.contains(expected), "{expected}\n{text}");
    }
    assert!(!text.contains('\u{1b}'));
    // Every other key leaves it waiting; Esc refuses.
    for code in [
        KeyCode::Char('y'),
        KeyCode::Char('a'),
        KeyCode::Tab,
        KeyCode::Down,
    ] {
        app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    }
    assert!(answer.try_recv().is_err());
    assert!(frame(&mut app, 60, 20).contains("allow once"));
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(!answer.try_recv().unwrap().ok);
    assert!(!frame(&mut app, 100, 30).contains("asks to"));
}

#[test]
fn the_agents_panel_lists_connected_clis_and_waits_for_enter_on_a_write() {
    let directory = tempfile::tempdir().unwrap();
    let mut app = App::new(directory.path().to_path_buf()).unwrap();
    app.mcp.has_program = |program| program == "gemini" || program == "codex";
    app.mcp
        .log
        .push_back("2026-12-12 10:00:00 gemini [reviewer] read_file src/a.rs -> read".into());
    app.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::ALT));
    let text = frame(&mut app, 120, 40);
    for expected in [
        "Codex CLI",
        "Gemini CLI",
        "gemini [reviewer] read_file src/a.rs -> read",
    ] {
        assert!(text.contains(expected), "{expected}\n{text}");
    }
    assert!(
        !text.contains("Claude Code  claude"),
        "only the CLIs found are listed"
    );
    // Enter on Codex CLI: the command and what it needs, in the dialog that waits for Enter.
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let text = frame(&mut app, 120, 40);
    for expected in [
        "Add SozoIDE's tools to Codex CLI",
        "codex mcp add sozo -- sozo --mcp",
        "env_vars",
    ] {
        assert!(text.contains(expected), "{expected}\n{text}");
    }
}
