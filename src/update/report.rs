//! Reporting a problem (F53, Q112): a title, a text and — only when the person ticks it — the
//! `sozo --diagnose` report (no personal paths), sent to the project's own repository only:
//! by `gh issue create` when `gh` has a session, else by the `issues/new` page filled in, in
//! the browser. SozoIDE never keeps a token, and nothing leaves before Enter on what is shown.

use std::{path::Path, process::Command, time::Duration};

/// The longest title GitHub keeps.
const TITLE: usize = 256;
/// A body GitHub takes (65 536 characters), with room to spare.
const BODY: usize = 60_000;
/// The longest address browsers and GitHub open without trouble.
const ADDRESS: usize = 8_000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub title: String,
    pub text: String,
    pub diagnostics: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// `gh issue create`, with the body in a private file.
    Gh,
    /// The `issues/new` page filled in.
    Browser,
}

/// What leaves, and how: shown before Enter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ready {
    pub title: String,
    pub body: String,
    pub way: Way,
    /// The page of the browser way, its body cut to fit.
    pub address: String,
    /// The body had to be cut for the address (said in the preview).
    pub cut: bool,
}

/// `owner/name` of the `repository` of `Cargo.toml` (its path after the host), only with plain
/// names. No host is written here: the only one SozoIDE reaches is that of `Cargo.toml`
/// (`security-check.sh` §2b).
pub fn repository() -> Option<&'static str> {
    let (_host, slug) = crate::branding::REPOSITORY
        .strip_prefix("https://")?
        .split_once('/')?;
    let (owner, name) = slug.split_once('/')?;
    let plain = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    (plain(owner) && plain(name) && !name.contains('/')).then_some(slug)
}

/// Text without control characters (a new line and a tab stay in the body), at most `most`.
fn clean(text: &str, most: usize, lines: bool) -> String {
    text.chars()
        .filter(|c| !c.is_control() || (lines && matches!(c, '\n' | '\t')))
        .take(most)
        .collect()
}

/// The report ready to go, or why not.
pub fn prepare(report: &Report, diagnosis: &str, gh: bool) -> Result<Ready, String> {
    let title = clean(report.title.trim(), TITLE, false);
    if title.is_empty() {
        return Err("Write a title first".into());
    }
    let mut body = clean(report.text.trim(), BODY, true);
    if report.diagnostics {
        body.push_str(&format!(
            "\n\n<details><summary>sozo --diagnose</summary>\n\n```\n{}\n```\n</details>",
            clean(diagnosis, 4_000, true)
        ));
    }
    let (address, cut) = issue_address(&title, &body).ok_or("No GitHub repository to send to")?;
    Ok(Ready {
        title,
        body,
        way: if gh { Way::Gh } else { Way::Browser },
        address,
        cut,
    })
}

/// Every byte but the unreserved ones as `%XX`, for a query of an address.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// The `issues/new` page with `title` and `body`, the body cut (on a character) until the
/// address fits; whether it was cut.
pub fn issue_address(title: &str, body: &str) -> Option<(String, bool)> {
    repository()?;
    let start = format!(
        "{}/issues/new?title={}&body=",
        crate::branding::REPOSITORY.trim_end_matches('/'),
        encode(title)
    );
    let mut room = body.len();
    loop {
        while !body.is_char_boundary(room) {
            room -= 1;
        }
        let address = format!("{start}{}", encode(&body[..room]));
        if address.len() <= ADDRESS || room == 0 {
            return Some((address, room < body.len()));
        }
        room = room * 9 / 10;
    }
}

/// Whether `gh` is there with a session for github.com.
pub fn gh_ready() -> bool {
    crate::process::succeeds(
        Command::new("gh").args(["auth", "status", "--hostname", "github.com"]),
        crate::process::QUICK,
    )
}

/// The `gh` command that sends `ready`, with its body in `file`.
pub fn gh_command(ready: &Ready, file: &Path) -> Option<Command> {
    let mut command = Command::new("gh");
    command
        .args(["issue", "create", "--repo", repository()?, "--title"])
        .arg(&ready.title)
        .arg("--body-file")
        .arg(file);
    Some(command)
}

/// Sends `ready` by `gh`: the body in a file of the user's private folder, gone after; the
/// address of the new issue, or why not.
pub fn send_by_gh(ready: &Ready) -> Result<String, String> {
    let folder = crate::storage::private_folder("report");
    let file = folder.join(format!("issue-{}.md", std::process::id()));
    std::fs::write(&file, &ready.body)
        .map_err(|error| format!("Could not write the report: {error}"))?;
    let output = gh_command(ready, &file)
        .and_then(|mut command| crate::process::output(&mut command, Duration::from_secs(60)));
    let _ = std::fs::remove_file(&file);
    match output {
        Some(output) if output.status.success() => {
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
        }
        Some(output) => Err(format!(
            "gh could not send it: {}",
            clean(String::from_utf8_lossy(&output.stderr).trim(), 200, false)
        )),
        None => Err("gh did not answer".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_goes_by_gh_or_a_prefilled_page_and_never_elsewhere() {
        assert_eq!(repository(), Some("vritik246800/SozoIDE"));
        let report = Report {
            title: "  Crash & burn #1 ação\u{1b}[31m  ".into(),
            text: "It broke\nhere\u{7}".into(),
            diagnostics: false,
        };
        let ready = prepare(&report, "SozoIDE 0.9.4", false).unwrap();
        assert_eq!(
            ready.title, "Crash & burn #1 ação[31m",
            "no control characters"
        );
        assert_eq!(ready.body, "It broke\nhere");
        assert_eq!(ready.way, Way::Browser);
        assert!(!ready.cut);
        assert!(
            ready.address.starts_with(
                "https://github.com/vritik246800/SozoIDE/issues/new?title=Crash%20%26%20burn%20%231%20a%C3%A7%C3%A3o"
            ),
            "{}",
            ready.address
        );
        assert!(ready.address.ends_with("&body=It%20broke%0Ahere"));
        // Only one `&` and one `#`-free address: what the text says never adds a parameter.
        assert_eq!(ready.address.matches('&').count(), 1);
        assert!(!ready.address.contains('#'));
        assert_eq!(prepare(&report, "", true).unwrap().way, Way::Gh);

        // The diagnosis only when ticked.
        assert!(!ready.body.contains("SozoIDE 0.9.4"));
        let with = Report {
            diagnostics: true,
            ..report.clone()
        };
        assert!(
            prepare(&with, "SozoIDE 0.9.4", false)
                .unwrap()
                .body
                .contains("SozoIDE 0.9.4")
        );

        // No title: nothing to send.
        for title in ["", "   ", "\u{1b}\u{7}"] {
            let empty = Report {
                title: title.into(),
                ..report.clone()
            };
            assert!(prepare(&empty, "", false).is_err(), "{title:?}");
        }

        // An enormous body: cut to the address limit, and said.
        let huge = Report {
            text: "é".repeat(100_000),
            ..report.clone()
        };
        let ready = prepare(&huge, "", false).unwrap();
        assert!(ready.cut && ready.address.len() <= ADDRESS);
        assert!(
            ready.body.chars().count() <= BODY,
            "the body itself is limited too"
        );

        // The gh command: the project's repository, the title as one argument.
        let file = std::path::Path::new("/private/report.md");
        let command = gh_command(&ready, file).unwrap();
        let arguments: Vec<String> = command
            .get_args()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect();
        assert_eq!(command.get_program(), "gh");
        assert_eq!(
            arguments[..5],
            [
                "issue",
                "create",
                "--repo",
                "vritik246800/SozoIDE",
                "--title"
            ]
        );
        assert_eq!(arguments[5], ready.title);
        assert_eq!(arguments[6..], ["--body-file", "/private/report.md"]);
    }
}
