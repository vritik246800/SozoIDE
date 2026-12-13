//! `sozo -U` (F54, Q113): SozoIDE taken off the machine the way it was installed, with its
//! own folders and the tools it installed (`installed.toml`) — everything listed first, two
//! answers `y`, and never without a terminal. Declining offers to report a problem (F53) and
//! thanks for going on with SozoIDE with the About flower, in bright red; «Thank you for trying
//! SozoIDE» is only for uninstalling.
//!
//! Debug builds (the tests, `cargo run`) only say what they would remove.

use std::{
    io::{self, BufRead, IsTerminal, Write},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use super::{
    deps::Component,
    install::Package,
    installed::Installed,
    report::{self, Report, Way},
    tools::Action,
};

/// One thing `sozo -U` does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// A file or folder of SozoIDE (the app, the binary, a settings folder).
    Remove(PathBuf),
    /// A command, run in this terminal (a package manager, which may ask for a password).
    Run(Vec<String>),
    /// What has no command: said, for the person to do.
    ByHand(String),
}

impl Step {
    pub fn describe(&self) -> String {
        match self {
            Self::Remove(path) => format!("remove {}", path.display()),
            Self::Run(command) => format!("run {}", command.join(" ")),
            Self::ByHand(what) => what.clone(),
        }
    }
}

/// A folder SozoIDE owns: one of its path's parts is `SozoIDE` (any case), and it is not a
/// folder of everyone (`/`, the home, a drive).
pub fn is_sozo_folder(path: &Path) -> bool {
    path.components().count() >= 3
        && path.components().any(|part| {
            part.as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case("sozoide")
        })
}

/// The folder named SozoIDE at or above `path` (`%APPDATA%\SozoIDE\config` → `…\SozoIDE`).
fn sozo_root(path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .find(|folder| {
            folder
                .file_name()
                .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case("sozoide"))
        })
        .map(Path::to_path_buf)
        .filter(|folder| is_sozo_folder(folder))
}

/// The settings, cache and data folders of SozoIDE on this machine.
pub fn folders() -> Vec<PathBuf> {
    let Some(project) = directories::ProjectDirs::from("", "", "SozoIDE") else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = [
        project.config_dir(),
        project.cache_dir(),
        project.data_dir(),
    ]
    .iter()
    .filter_map(|folder| sozo_root(folder))
    .collect();
    found.sort();
    found.dedup();
    found
}

/// The product code of SozoIDE's MSI in what `reg query … /s /f SozoIDE` printed.
pub fn product_code(printed: &str) -> Option<String> {
    printed.lines().find_map(|line| {
        let key = line.trim().rsplit('\\').next()?;
        let code = key.strip_prefix('{')?.strip_suffix('}')?;
        (code.len() == 36 && code.chars().all(|c| c.is_ascii_hexdigit() || c == '-'))
            .then(|| format!("{{{code}}}"))
    })
}

/// What `sozo -U` will do, in order: the package the way it was installed, the tools SozoIDE
/// installed (by the table's commands), then its folders.
pub(super) fn plan(
    package: Package,
    exe: &Path,
    link: Option<PathBuf>,
    msi: Option<String>,
    tools: &[(&str, Option<Vec<String>>)],
    folders: &[PathBuf],
) -> Vec<Step> {
    let mut steps = Vec::new();
    match package {
        Package::Dmg => {
            if let Some(app) = super::install::app_bundle(exe) {
                steps.push(Step::Remove(app.to_path_buf()));
            }
            if let Some(link) = link {
                steps.push(Step::Remove(link));
            }
        }
        Package::Deb => steps.push(Step::Run(words(&["sudo", "dpkg", "-r", "sozoide"]))),
        Package::Rpm => steps.push(Step::Run(words(&["sudo", "rpm", "-e", "sozoide"]))),
        Package::Msi => steps.push(match msi {
            Some(code) => Step::Run(vec!["msiexec".into(), "/x".into(), code]),
            None => Step::ByHand("remove SozoIDE in Settings > Apps".into()),
        }),
        Package::Archive => steps.push(Step::Remove(exe.to_path_buf())),
    }
    for (name, command) in tools {
        steps.push(match command {
            Some(command) => Step::Run(command.clone()),
            None => Step::ByHand(format!("remove {name} by hand")),
        });
    }
    steps.extend(
        folders
            .iter()
            .filter(|folder| is_sozo_folder(folder))
            .map(|folder| Step::Remove(folder.clone())),
    );
    steps
}

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|word| (*word).to_owned()).collect()
}

/// The tools of `installed` with their uninstall command from `table`.
pub fn tools<'a>(
    installed: &Installed,
    table: &'a [Component],
) -> Vec<(&'a str, Option<Vec<String>>)> {
    installed
        .uninstallable(table)
        .into_iter()
        .map(|component| (component.name, Action::Uninstall.command(component)))
        .collect()
}

/// `/usr/local/bin/sozo` when it is the link the app made to itself (macOS).
fn app_link(exe: &Path) -> Option<PathBuf> {
    let link = PathBuf::from("/usr/local/bin/sozo");
    let target = std::fs::read_link(&link).ok()?;
    let app = super::install::app_bundle(exe)?;
    target.starts_with(app).then_some(link)
}

/// Carries out `steps`, or only says them in a debug build.
fn carry_out(steps: &[Step], out: &mut dyn Write) -> bool {
    let mut all = true;
    for step in steps {
        if cfg!(debug_assertions) {
            let _ = writeln!(
                out,
                "Would {} (a development build removes nothing)",
                step.describe()
            );
            continue;
        }
        let done = match step {
            Step::Remove(path) => {
                let data = std::fs::symlink_metadata(path);
                let removed = match &data {
                    Ok(data) if data.is_dir() => std::fs::remove_dir_all(path),
                    Ok(_) => std::fs::remove_file(path),
                    Err(_) => Ok(()),
                };
                match removed {
                    // The link in /usr/local/bin needs an administrator: sudo asks here.
                    Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                        sudo_remove(path, data.as_ref().is_ok_and(|data| data.is_dir()))
                            .status()
                            .is_ok_and(|status| status.success())
                    }
                    removed => removed.is_ok(),
                }
            }
            Step::Run(command) => Command::new(&command[0])
                .args(&command[1..])
                .status()
                .is_ok_and(|status| status.success()),
            Step::ByHand(_) => true,
        };
        let _ = writeln!(
            out,
            "{} {}",
            if done { "Done:" } else { "Failed:" },
            step.describe()
        );
        all &= done;
    }
    all
}

/// `sudo rm` for what needs an administrator: `-r` only for a folder (the app), never a link's
/// target.
fn sudo_remove(path: &Path, folder: bool) -> Command {
    let mut command = Command::new("sudo");
    command
        .args(["rm", if folder { "-rf" } else { "-f" }, "--"])
        .arg(path);
    command
}

/// A `[y/N]` question: only `y` or `yes` (any case) is yes; the end of the input is no.
fn yes(input: &mut dyn BufRead, out: &mut dyn Write, question: &str) -> bool {
    let _ = write!(out, "{question} [y/N] ");
    let _ = out.flush();
    let mut answer = String::new();
    input.read_line(&mut answer).is_ok()
        && matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

/// A line typed by the person, without its end.
fn line(input: &mut dyn BufRead, out: &mut dyn Write, prompt: &str) -> String {
    let _ = write!(out, "{prompt}");
    let _ = out.flush();
    let mut text = String::new();
    let _ = input.read_line(&mut text);
    text.trim_end_matches(['\r', '\n']).to_owned()
}

/// What the conversation needs from the machine; the tests give their own.
pub struct Machine<'a> {
    pub steps: Vec<Step>,
    pub carry_out: &'a mut dyn FnMut(&[Step], &mut dyn Write) -> bool,
    pub send: &'a mut dyn FnMut(&report::Ready) -> Result<String, String>,
    pub gh: bool,
    pub diagnosis: String,
    pub flower: &'a mut dyn FnMut(&mut dyn Write),
}

/// The whole conversation of `sozo -U`; the exit code.
pub fn conversation(input: &mut dyn BufRead, out: &mut dyn Write, machine: Machine) -> i32 {
    let Machine {
        steps,
        carry_out,
        send,
        gh,
        diagnosis,
        flower,
    } = machine;
    if yes(input, out, "Uninstall SozoIDE?") {
        let _ = writeln!(out, "This removes:");
        for step in &steps {
            let _ = writeln!(out, "  - {}", step.describe());
        }
        if !yes(input, out, "Remove all of it?") {
            let _ = writeln!(out, "Nothing was removed.");
            return 0;
        }
        return if carry_out(&steps, out) {
            let _ = writeln!(out, "SozoIDE is uninstalled. Thank you for trying SozoIDE.");
            0
        } else {
            let _ = writeln!(out, "Some steps failed: see above.");
            1
        };
    }
    if yes(input, out, "Report an issue?") {
        let report = Report {
            title: line(input, out, "Title: "),
            text: {
                let _ = writeln!(out, "What happened? (an empty line ends)");
                let mut text = String::new();
                loop {
                    let next = line(input, out, "> ");
                    if next.is_empty() || text.len() > 60_000 {
                        break;
                    }
                    text.push_str(&next);
                    text.push('\n');
                }
                text
            },
            diagnostics: yes(input, out, "Attach `sozo --diagnose` (no personal paths)?"),
        };
        match report::prepare(&report, &diagnosis, gh) {
            Err(why) => {
                let _ = writeln!(out, "{why}: nothing was sent.");
                return 1;
            }
            Ok(ready) => {
                let _ = writeln!(out, "\nTitle: {}\n\n{}\n", ready.title, ready.body);
                let _ = writeln!(
                    out,
                    "{}",
                    match ready.way {
                        Way::Gh => "It goes to GitHub by `gh issue create`.".to_owned(),
                        Way::Browser if ready.cut => {
                            "It opens the GitHub page filled in; the text was cut to fit the address.".to_owned()
                        }
                        Way::Browser =>
                            "It opens the GitHub page filled in, to send there.".to_owned(),
                    }
                );
                if !yes(input, out, "Send it?") {
                    let _ = writeln!(out, "Nothing was sent.");
                    return 0;
                }
                return match send(&ready) {
                    Ok(said) => {
                        let _ = writeln!(out, "{said}\nThank you.");
                        0
                    }
                    Err(why) => {
                        let _ = writeln!(out, "{why}");
                        1
                    }
                };
            }
        }
    }
    flower(out);
    0
}

/// The About flower in bright red (ANSI 91), line by line for a moment; still and in one go
/// with `NO_COLOR`, `SOZO_REDUCED_MOTION` or without a terminal. Ctrl+C or Esc stop it, and the
/// terminal is always given back (cursor, colours).
fn red_flower(out: &mut dyn Write, animate: bool, colour: bool) {
    use crossterm::event::{Event, KeyCode, KeyModifiers, poll, read};
    let (on, off) = if colour {
        ("\x1b[91m", "\x1b[0m")
    } else {
        ("", "")
    };
    let raw = animate && crossterm::terminal::enable_raw_mode().is_ok();
    let end = if raw { "\r\n" } else { "\n" };
    let _ = write!(out, "Thank you for continuing to use SozoIDE.{end}");
    for art in crate::branding::ASCII_LOGO {
        let _ = write!(out, "{on}{art}{off}{end}");
        let _ = out.flush();
        if raw
            && poll(Duration::from_millis(70)).unwrap_or(false)
            && let Ok(Event::Key(key)) = read()
            && (key.code == KeyCode::Esc
                || (key.code == KeyCode::Char('c')
                    && key.modifiers.contains(KeyModifiers::CONTROL)))
        {
            break;
        }
    }
    if raw {
        let _ = crossterm::terminal::disable_raw_mode();
    }
    let _ = write!(out, "\x1b[0m\x1b[?25h");
    let _ = out.flush();
}

/// `sozo -U` from the command line: never without a terminal.
pub fn run() -> i32 {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        eprintln!("sozo -U needs a terminal: it shows what it removes and asks twice first.");
        return 1;
    }
    let exe = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .unwrap_or_default();
    let package = Package::detect().unwrap_or(Package::Archive);
    let msi = (package == Package::Msi)
        .then(windows_product_code)
        .flatten();
    let table = crate::app::App::all_components();
    let installed = super::installed::path()
        .map(|path| super::installed::load(&path))
        .unwrap_or_default();
    let steps = plan(
        package,
        &exe,
        app_link(&exe),
        msi,
        &tools(&installed, &table),
        &folders(),
    );
    let variable = |name: &str| std::env::var_os(name).is_some();
    let colour = !variable("NO_COLOR");
    let animate = colour && !variable("SOZO_REDUCED_MOTION");
    let stdin = io::stdin();
    let mut input = stdin.lock();
    let mut out = io::stdout();
    conversation(
        &mut input,
        &mut out,
        Machine {
            steps,
            carry_out: &mut carry_out,
            send: &mut |ready| match ready.way {
                Way::Gh => report::send_by_gh(ready),
                Way::Browser => crate::app::open_in_browser(&ready.address)
                    .map(|()| "The GitHub page is open in your browser.".to_owned()),
            },
            gh: report::gh_ready(),
            diagnosis: crate::cli::diagnosis(),
            flower: &mut |out| red_flower(out, animate, colour),
        },
    )
}

/// The MSI product code from the registry (`reg query`), on Windows.
fn windows_product_code() -> Option<String> {
    ["HKCU", "HKLM"].iter().find_map(|hive| {
        let output = crate::process::output(
            Command::new("reg").args([
                "query",
                &format!(r"{hive}\Software\Microsoft\Windows\CurrentVersion\Uninstall"),
                "/s",
                "/f",
                "SozoIDE",
            ]),
            Duration::from_secs(10),
        )?;
        product_code(&String::from_utf8_lossy(&output.stdout))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conversation_with(answers: &str, steps: Vec<Step>) -> (String, usize, usize, usize, i32) {
        let (mut carried, mut sent, mut flowers) = (0, 0, 0);
        let mut out = Vec::new();
        let code = conversation(
            &mut answers.as_bytes(),
            &mut out,
            Machine {
                steps,
                carry_out: &mut |_, _| {
                    carried += 1;
                    true
                },
                send: &mut |_| {
                    sent += 1;
                    Ok("https://github.com/x/y/issues/1".into())
                },
                gh: false,
                diagnosis: "SozoIDE 0.9.4".into(),
                flower: &mut |_| flowers += 1,
            },
        );
        (
            String::from_utf8(out).unwrap(),
            carried,
            sent,
            flowers,
            code,
        )
    }

    #[test]
    fn uninstall_lists_the_package_folders_and_tools_before_asking() {
        let home = Path::new("/home/dev/Library/Application Support/SozoIDE");
        let exe = Path::new("/Applications/SozoIDE.app/Contents/MacOS/sozo");
        let steps = plan(
            Package::Dmg,
            exe,
            Some(PathBuf::from("/usr/local/bin/sozo")),
            None,
            &[
                (
                    "Docker",
                    Some(words(&["brew", "uninstall", "--cask", "docker"])),
                ),
                ("gopls", None),
            ],
            &[
                home.to_path_buf(),
                PathBuf::from("/home/dev"),
                PathBuf::from("/"),
            ],
        );
        let described: Vec<String> = steps.iter().map(Step::describe).collect();
        assert_eq!(
            described,
            [
                "remove /Applications/SozoIDE.app",
                "remove /usr/local/bin/sozo",
                "run brew uninstall --cask docker",
                "remove gopls by hand",
                "remove /home/dev/Library/Application Support/SozoIDE",
            ],
            "never the home nor /"
        );
        // Each way of installing.
        let one = |package| plan(package, Path::new("/opt/a b'c/sozo"), None, None, &[], &[]);
        assert_eq!(
            one(Package::Deb),
            [Step::Run(words(&["sudo", "dpkg", "-r", "sozoide"]))]
        );
        assert_eq!(
            one(Package::Rpm),
            [Step::Run(words(&["sudo", "rpm", "-e", "sozoide"]))]
        );
        assert_eq!(
            one(Package::Archive),
            [Step::Remove(PathBuf::from("/opt/a b'c/sozo"))]
        );
        assert!(matches!(&one(Package::Msi)[0], Step::ByHand(_)));
        let msi = plan(
            Package::Msi,
            Path::new("C:/sozo.exe"),
            None,
            Some("{1}".into()),
            &[],
            &[],
        );
        assert_eq!(msi, [Step::Run(words(&["msiexec", "/x", "{1}"]))]);
        assert!(
            one(Package::Dmg).is_empty(),
            "a binary outside an app: nothing of an app"
        );

        // Listed before the second question; `n` there removes nothing.
        let (said, carried, _, _, code) = conversation_with("y\nn\n", steps.clone());
        assert!(
            said.contains("This removes:\n  - remove /Applications/SozoIDE.app"),
            "{said}"
        );
        assert!(said.contains("Remove all of it? [y/N]") && said.contains("Nothing was removed."));
        assert_eq!((carried, code), (0, 0));
        // Anything but y is no; the end of the input is no.
        for answers in ["y\nY es\n", "y\n\n", "y\n", "", "yes please\n"] {
            assert_eq!(
                conversation_with(answers, steps.clone()).1,
                0,
                "{answers:?}"
            );
        }
        let (said, carried, ..) = conversation_with("Y\nyes\n", steps);
        assert_eq!(carried, 1);
        assert!(said.contains("SozoIDE is uninstalled. Thank you for trying SozoIDE."));
        assert!(!said.contains("continuing"), "{said}");
    }

    #[test]
    fn the_flower_thanks_for_staying_and_trying_is_only_for_uninstalling() {
        // Declined and nothing reported: the flower thanks for going on with SozoIDE.
        let mut out = Vec::new();
        red_flower(&mut out, false, false);
        let said = String::from_utf8(out).unwrap();
        assert!(
            said.starts_with("Thank you for continuing to use SozoIDE.\n"),
            "{said}"
        );
        assert!(!said.contains("trying"), "{said}");
        let (said, ..) = conversation_with("n\nn\n", Vec::new());
        assert!(!said.contains("trying"), "{said}");
    }

    #[test]
    fn declining_offers_a_report_and_sends_it_only_after_yes() {
        let (said, carried, sent, flowers, _) = conversation_with("n\nn\n", Vec::new());
        assert_eq!((carried, sent, flowers), (0, 0, 1), "{said}");
        assert!(said.contains("Report an issue? [y/N]"));
        let (said, _, sent, flowers, _) =
            conversation_with("n\ny\nIt froze\nwhen I\n\ny\ny\n", Vec::new());
        assert_eq!((sent, flowers), (1, 0));
        assert!(
            said.contains("Title: It froze") && said.contains("when I"),
            "{said}"
        );
        assert!(said.contains("SozoIDE 0.9.4"), "the diagnosis, ticked");
        assert!(said.contains("filled in"));
        // Shown, then no: nothing leaves. No title: nothing either.
        assert_eq!(
            conversation_with("n\ny\nTitle\ntext\n\nn\nn\n", Vec::new()).2,
            0
        );
        let (said, _, sent, _, code) = conversation_with("n\ny\n\n\nn\n", Vec::new());
        assert_eq!((sent, code), (0, 1));
        assert!(said.contains("Write a title first"));
    }

    #[test]
    fn sudo_removes_a_folder_with_r_and_a_file_without() {
        let args = |folder| {
            sudo_remove(Path::new("-odd/SozoIDE.app"), folder)
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(args(true), ["rm", "-rf", "--", "-odd/SozoIDE.app"]);
        assert_eq!(args(false), ["rm", "-f", "--", "-odd/SozoIDE.app"]);
    }

    #[test]
    fn only_folders_of_sozoide_and_the_msi_code_are_taken() {
        for folder in [
            "/home/dev/Library/Caches/SozoIDE",
            "/home/dev/.config/sozoide",
            "D:/Profiles/dev/AppData/Roaming/SozoIDE/config",
        ] {
            assert!(is_sozo_folder(Path::new(folder)), "{folder}");
        }
        for folder in [
            "/",
            "/home/dev",
            "/SozoIDE",
            "C:/",
            "/home/dev/.config/sozoide-other",
        ] {
            assert!(!is_sozo_folder(Path::new(folder)), "{folder}");
        }
        assert_eq!(
            sozo_root(Path::new("D:/Profiles/dev/AppData/Roaming/SozoIDE/config")),
            Some(PathBuf::from("D:/Profiles/dev/AppData/Roaming/SozoIDE"))
        );
        let printed = "\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{3F9E0D5A-129C-4B27-805A-FC829F4A0F31}\n    DisplayName    REG_SZ    SozoIDE\n";
        assert_eq!(
            product_code(printed).as_deref(),
            Some("{3F9E0D5A-129C-4B27-805A-FC829F4A0F31}")
        );
        assert_eq!(product_code("HKEY\\Uninstall\\{not-a-code; rm}\n"), None);
        assert_eq!(product_code(""), None);
        // A debug build never removes anything: it says what it would.
        let mut out = Vec::new();
        assert!(carry_out(
            &[Step::Remove(PathBuf::from("/nowhere/SozoIDE"))],
            &mut out
        ));
        assert!(
            String::from_utf8(out)
                .unwrap()
                .contains("Would remove /nowhere/SozoIDE")
        );
    }
}
