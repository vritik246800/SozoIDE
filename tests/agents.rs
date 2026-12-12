//! The MCP layer and the agents from the outside (TODO 7.1.4, «no backdoors»): nothing of
//! SozoIDE listens on the network — neither `sozo --mcp` nor the app with the agents on — and
//! the security gate refuses a network host written into the program.
#![cfg(unix)]

mod common;

use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Command, Stdio},
};

use common::Home;

/// The internet sockets (TCP or UDP, listening or not) of the process `pid`, by `lsof`.
fn internet_sockets(pid: u32) -> String {
    let output = Command::new("lsof")
        .args(["-nP", "-a", "-i", "-p", &pid.to_string()])
        .output()
        .expect("lsof is installed (macOS, the Linux runners)");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn no_network_port_listens() {
    let home = Home::new();
    // `sozo --mcp`, answering a client.
    let mut server = Command::new(env!("CARGO_BIN_EXE_sozo"))
        .args(["--mcp", "."])
        .current_dir(home.project())
        .env("TMPDIR", home.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = server.stdin.take().unwrap();
    writeln!(
        stdin,
        r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"2025-06-18","capabilities":{{}},"clientInfo":{{"name":"test","version":"1"}}}}}}"#
    )
    .unwrap();
    let mut answer = String::new();
    BufReader::new(server.stdout.take().unwrap())
        .read_line(&mut answer)
        .unwrap();
    assert!(answer.contains("\"sozo\""), "{answer}");
    assert_eq!(
        internet_sockets(server.id()),
        "",
        "sozo --mcp has an internet socket"
    );
    let _ = server.kill();
    let _ = server.wait();

    // The app with the agents on: the bridge is a Unix socket in a private folder.
    let app = home.start();
    app.past_splash();
    app.send("\x1ba");
    app.wait_for("MCP and AI agents");
    app.send(" ");
    app.wait_for("Agents: ON");
    let socket = std::fs::read_dir(home.path())
        .unwrap()
        .flatten()
        .find(|entry| entry.file_name().to_string_lossy().starts_with("sozo-mcp-"))
        .map(|entry| entry.path().join("s.sock"))
        .expect("the bridge folder is in the temporary folder");
    assert!(socket.exists());
    assert_eq!(
        internet_sockets(app.pid().unwrap()),
        "",
        "the app has an internet socket"
    );
}

/// Runs the gate on a new repository with the file `src/added.rs` staged.
fn gate_with(text: &str) -> (bool, String) {
    let repository = tempfile::tempdir().unwrap();
    let root = repository.path();
    std::fs::create_dir_all(root.join("packaging")).unwrap();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("packaging/security-check.sh"),
        root.join("packaging/security-check.sh"),
    )
    .unwrap();
    std::fs::write(root.join("src/added.rs"), text).unwrap();
    let git = |words: &[&str]| {
        Command::new("git")
            .args(words)
            .current_dir(root)
            .output()
            .unwrap()
    };
    git(&["init", "-q"]);
    git(&["add", "src/added.rs"]);
    let output = Command::new("bash")
        .args(["packaging/security-check.sh", "--staged"])
        .current_dir(root)
        .output()
        .unwrap();
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn a_new_host_in_the_source_fails_the_check() {
    let (passed, said) =
        gate_with("const MODELS: &str = \"https://api.models-provider.ai/v1/chat\";\n");
    assert!(!passed);
    assert!(said.contains("api.models-provider.ai"), "{said}");
    // The repository's host and the reserved test hosts stay allowed.
    for allowed in [
        "// https://github.com/owner/repository\n",
        "// https://example.com and https://evil.example and http://127.0.0.1\n",
    ] {
        let (passed, said) = gate_with(allowed);
        assert!(passed, "{allowed}: {said}");
    }
}

/// An MCP client run in a SozoIDE terminal (as an AI CLI is) reaches the app over the bridge:
/// its write waits for the dialog and happens only after `Enter`.
#[test]
fn an_ai_cli_in_a_sozoide_terminal_writes_only_after_enter() {
    let home = Home::new();
    home.write("notes.txt", "before\n");
    let app = home.start();
    app.past_splash();
    app.send("\x1ba");
    app.wait_for("MCP and AI agents");
    app.send(" ");
    app.wait_for("Agents: ON");
    app.send("\x1b");
    // A client of three lines, kept open: initialize, initialized, the write.
    let script = home.write(
        "client.sh",
        concat!(
            "printf '%s\\n' ",
            r#"'{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"fake-cli","version":"1"}}}' "#,
            r#"'{"jsonrpc":"2.0","method":"notifications/initialized"}' "#,
            r#"'{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"write_file","arguments":{"path":"notes.txt","content":"after\n"}}}'; sleep 20"#,
            "\n"
        ),
    );
    app.send("\x0a"); // Ctrl+J: the bottom terminal.
    app.wait_for("Bottom terminal");
    app.wait_still();
    app.send(format!(
        "sh '{}' | '{}' --mcp > answer.txt\r",
        script.display(),
        env!("CARGO_BIN_EXE_sozo")
    ));
    app.wait_for("fake-cli asks to write_file");
    assert_eq!(
        std::fs::read_to_string(home.project().join("notes.txt")).unwrap(),
        "before\n"
    );
    app.wait_for("replaces 1 lines with 1 lines");
    app.send("\r");
    common::wait_for_file(&home.project().join("notes.txt"), |bytes| {
        bytes == b"after\n"
    });
}
