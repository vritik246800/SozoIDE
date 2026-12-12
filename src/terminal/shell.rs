//! The shell of the terminals on Windows (F04, Q110): the one of the program that opened
//! `sozo` — CMD, PowerShell 7 or Windows PowerShell — instead of `%ComSpec%`, which is always
//! `cmd.exe`. macOS and Linux keep `$SHELL`.
#![cfg_attr(not(windows), allow(dead_code))]

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowsShell {
    Cmd,
    PowerShell7,
    WindowsPowerShell,
}

impl WindowsShell {
    /// The program, found on the `PATH` like a person would type it.
    pub fn program(self) -> &'static str {
        match self {
            Self::Cmd => "cmd.exe",
            Self::PowerShell7 => "pwsh.exe",
            Self::WindowsPowerShell => "powershell.exe",
        }
    }
}

/// How many processes above `sozo` are looked at.
const DEPTH: usize = 4;

/// The shell from the names (or paths) of the processes above `sozo`, the nearest first. The
/// `sozo*.exe` shims and the console hosts in between are passed over; the first other program
/// decides: one of the three shells is itself, anything else (the Explorer, a shortcut, Windows
/// Terminal) gets PowerShell 7 when it is installed, else Windows PowerShell.
pub fn windows_shell(chain: &[String], pwsh_found: bool) -> WindowsShell {
    for name in chain.iter().take(DEPTH) {
        let file = name
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(name)
            .trim()
            .to_ascii_lowercase();
        if file.starts_with("sozo") || file == "conhost.exe" || file == "openconsole.exe" {
            continue;
        }
        match file.as_str() {
            "cmd.exe" => return WindowsShell::Cmd,
            "pwsh.exe" => return WindowsShell::PowerShell7,
            "powershell.exe" => return WindowsShell::WindowsPowerShell,
            _ => break,
        }
    }
    if pwsh_found {
        WindowsShell::PowerShell7
    } else {
        WindowsShell::WindowsPowerShell
    }
}

/// The names of the processes above this one, the nearest first, read once from the system's
/// process list (no `unsafe`); empty when it cannot be read.
#[cfg(windows)]
pub fn parents() -> Vec<String> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
    let Ok(mut system) = System::new() else {
        return Vec::new();
    };
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    let mut chain = Vec::new();
    let mut pid = sysinfo::get_current_pid().ok();
    // A parent that is gone, or a loop of reused ids, ends the chain.
    while chain.len() < DEPTH {
        let Some(parent) = pid
            .and_then(|pid| system.process(pid))
            .and_then(|process| process.parent())
        else {
            break;
        };
        let Some(process) = system.process(parent) else {
            break;
        };
        chain.push(process.name().to_string_lossy().into_owned());
        pid = Some(parent);
    }
    chain
}

/// Whether PowerShell 7 is on the `PATH`.
#[cfg(windows)]
pub fn pwsh_found() -> bool {
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|folder| folder.join("pwsh.exe").is_file())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chain(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn the_windows_shell_follows_the_program_that_opened_sozo() {
        use WindowsShell::*;
        for (names, pwsh, shell) in [
            (&["cmd.exe"][..], true, Cmd),
            (&["CMD.EXE"], false, Cmd),
            (&["pwsh.exe", "explorer.exe"], false, PowerShell7),
            (&["powershell.exe"], true, WindowsPowerShell),
            (
                &["C:\\Program Files\\PowerShell\\7\\pwsh.exe"],
                false,
                PowerShell7,
            ),
            // A shim and the console host between the shell and sozo.
            (&["sozo-shim.exe", "conhost.exe", "cmd.exe"], true, Cmd),
            (
                &["Sozo.exe", "OpenConsole.exe", "powershell.exe"],
                true,
                WindowsPowerShell,
            ),
            // Not a shell: PowerShell 7 if it is there, else Windows PowerShell.
            (&["explorer.exe", "cmd.exe"], true, PowerShell7),
            (&["WindowsTerminal.exe"], false, WindowsPowerShell),
            // Nothing known (the parent is gone): the same.
            (&[], true, PowerShell7),
            (&[""], false, WindowsPowerShell),
            (&["cmd.exe\u{0}"], false, WindowsPowerShell),
            // Deeper than four processes is not looked at.
            (
                &["sozo.exe", "sozo.exe", "conhost.exe", "sozo.exe", "cmd.exe"],
                false,
                WindowsPowerShell,
            ),
        ] {
            assert_eq!(windows_shell(&chain(names), pwsh), shell, "{names:?}");
        }
        assert_eq!(Cmd.program(), "cmd.exe");
        assert_eq!(PowerShell7.program(), "pwsh.exe");
        assert_eq!(WindowsPowerShell.program(), "powershell.exe");
    }

    #[cfg(windows)]
    #[test]
    fn the_parents_of_the_tests_are_read() {
        // The test runner has a parent (cargo, nextest or a shell), and reading never panics.
        assert!(!parents().is_empty());
        let _ = pwsh_found();
    }
}
