use std::{
    io::{Read, Write},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use portable_pty::{Child, CommandBuilder, PtySize, native_pty_system};

struct ChildGuard(Box<dyn Child>);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

/// SozoIDE in a real terminal of 150 by 42, opened on `project`, past its splash.
struct Session {
    child: ChildGuard,
    /// The home of the run, gone with the session.
    _home: tempfile::TempDir,
    output: Arc<Mutex<Vec<u8>>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
}

impl Session {
    fn start(project: &std::path::Path) -> Self {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 42,
                cols: 150,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        let binary = std::env::var("SOZO_TEST_BIN")
            .unwrap_or_else(|_| env!("CARGO_BIN_EXE_sozo").to_string());
        let mut command = CommandBuilder::new(binary);
        command.cwd(project);
        command.arg(".");
        // A release build writes its settings: never in the ones of whoever runs the tests. A
        // home of its own, beside the project: what tools put in the home (a language server's
        // `~/.rustup`) never shows up in the Explorer under the clicks (E95).
        let home = tempfile::tempdir().unwrap();
        if cfg!(unix) {
            command.env("HOME", home.path());
            command.env("XDG_CONFIG_HOME", home.path());
        }
        let child = pair.slave.spawn_command(command).unwrap();
        drop(pair.slave);
        let child = ChildGuard(child);

        let output = Arc::new(Mutex::new(Vec::new()));
        let reader_output = Arc::clone(&output);
        let mut reader = pair.master.try_clone_reader().unwrap();
        let writer = Arc::new(Mutex::new(pair.master.take_writer().unwrap()));
        let reader_writer = Arc::clone(&writer);
        thread::spawn(move || {
            let mut buffer = [0_u8; 8192];
            while let Ok(count) = reader.read(&mut buffer) {
                if count == 0 {
                    break;
                }
                let data = &buffer[..count];
                reader_output.lock().unwrap().extend_from_slice(data);
                // ratatui-image keeps a thread reading stdin until the device status reply
                // arrives.
                if data.windows(4).any(|window| window == b"\x1b[5n") {
                    let mut writer = reader_writer.lock().unwrap();
                    let _ = writer.write_all(b"\x1b[0n");
                    let _ = writer.flush();
                }
                if data.windows(4).any(|window| window == b"\x1b[6n") {
                    let mut writer = reader_writer.lock().unwrap();
                    let _ = writer.write_all(b"\x1b[1;1R");
                    let _ = writer.flush();
                }
            }
        });
        let session = Self {
            child,
            _home: home,
            output,
            writer,
        };
        session.wait("Starting...");
        session.send(b" ");
        session.wait("main.rs");
        session
    }

    fn send(&self, bytes: &[u8]) {
        let mut writer = self.writer.lock().unwrap();
        writer.write_all(bytes).unwrap();
        writer.flush().unwrap();
        drop(writer);
        thread::sleep(Duration::from_millis(200));
    }

    fn wait(&self, expected: &str) {
        wait_for_output(&self.output, expected);
    }

    /// Ctrl+Q, and the program ends well.
    fn quit(mut self) {
        self.send(b"\x11");
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(status) = self.child.0.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            if Instant::now() >= deadline {
                panic!("Application did not quit after Ctrl+Q");
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
}

fn project() -> tempfile::TempDir {
    let project = tempfile::tempdir().unwrap();
    std::fs::write(
        project.path().join("main.rs"),
        "fn main() { println!(\"FIRST_FILE_MARK\"); }\n",
    )
    .unwrap();
    std::fs::write(project.path().join("other.rs"), "// OTHER_FILE_MARK\n").unwrap();
    project
}

#[test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "a release build opens the tutorial in its new home; tests/workspace.rs covers it"
)]
fn keyboard_mouse_tabs_and_panels_work_in_a_real_pty() {
    let project = project();
    let sozo = Session::start(project.path());
    let (output, send) = (&sozo.output, |bytes: &[u8]| sozo.send(bytes));

    // Mouse: open two files, select the first tab and close the second tab.
    send(b"\x1b[<0;3;3M\x1b[<0;3;3m");
    wait_for_output(output, "FIRST_FILE_MARK");
    send(b"\x1b[<0;3;4M\x1b[<0;3;4m");
    wait_for_output(output, "OTHER_FILE_MARK");
    send(b"\x1b[<0;35;2M\x1b[<0;35;2m");
    send(b"\x1b[<0;59;2M\x1b[<0;59;2m");

    // Edit the active file (after `I`, F48) and wait for the two-second idle autosave.
    send(b"i");
    wait_for_output(output, " EDIT ");
    send(b"EDITED_MARK ");
    let saved = || {
        std::fs::read_to_string(project.path().join("main.rs"))
            .unwrap()
            .starts_with("EDITED_MARK fn main()")
    };
    // Not before the two seconds without typing, and then within a few more.
    assert!(!saved(), "saved before the idle delay");
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !saved() {
        assert!(
            std::time::Instant::now() < deadline,
            "the autosave never came"
        );
        thread::sleep(Duration::from_millis(50));
    }
    send(b"\x1b");

    // Global panels and search.
    send(b"\x07");
    wait_for_output(output, "Source Control");
    send(b"\x04");
    wait_for_output(output, "Add Connection");
    send(b"\x1b");
    send(b"\x10");
    wait_for_output(output, "Find in file");
    send(b"FIRST");
    send(b"\x1b");

    send(b"\x1bOP");
    wait_for_output(output, "Help - all commands");
    send(b"\x1b");
    // F2 renames in the editor and the Explorer (Q94): About from Source Control. Not from the
    // bottom terminal: Ctrl+J is a line feed, which Windows reads as Enter (E85).
    send(b"\x07");
    send(b"\x1bOQ");
    wait_for_output(output, "Valabdas");
    send(b"\x1b");

    // Mouse drag on the Explorer divider.
    send(b"\x1b[<0;31;5M\x1b[<32;41;5M\x1b[<0;41;5m");
    sozo.quit();
}

#[test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "a release build opens the tutorial in its new home; tests/workspace.rs covers it"
)]
fn typing_before_i_changes_nothing_in_a_real_pty() {
    let project = project();
    let sozo = Session::start(project.path());
    sozo.send(b"\x1b[<0;3;3M\x1b[<0;3;3m");
    sozo.wait(" VIEW ");
    // Keys that type, delete, paste and undo, before `I`: the file stays as it was.
    sozo.send(b"xyz\r\x7f\x16\x1a");
    // `I` edits. Keys arrive in order: with EDIT shown, every key before it was handled. The
    // status line is not waited for: another message (a missing language server on a runner)
    // can take its place.
    sozo.send(b"I");
    sozo.wait(" EDIT ");
    let text = || std::fs::read_to_string(project.path().join("main.rs")).unwrap();
    assert_eq!(text(), "fn main() { println!(\"FIRST_FILE_MARK\"); }\n");
    // Esc reads again and the next keys change nothing more.
    sozo.send(b"ok ");
    sozo.send(b"\x1b");
    sozo.wait(" VIEW ");
    sozo.send(b"zz");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !text().starts_with("ok fn main()") {
        assert!(
            Instant::now() < deadline,
            "the edit was never saved: {}",
            text()
        );
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(text(), "ok fn main() { println!(\"FIRST_FILE_MARK\"); }\n");
    sozo.quit();
}

fn wait_for_output(output: &Arc<Mutex<Vec<u8>>>, expected: &str) {
    let deadline = Instant::now() + Duration::from_secs(12);
    while Instant::now() < deadline {
        if String::from_utf8_lossy(&output.lock().unwrap()).contains(expected)
            || rendered_output(output).contains(expected)
        {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!(
        "Output {expected:?} not found:\n{}",
        rendered_output(output)
    );
}

fn rendered_output(output: &Arc<Mutex<Vec<u8>>>) -> String {
    let data = output.lock().unwrap().clone();
    let mut parser = vt100::Parser::new(42, 150, 0);
    parser.process(&data);
    parser.screen().contents()
}
