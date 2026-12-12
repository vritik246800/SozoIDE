//! Rules of the project that the source itself can be asked about (`CLAUDE.md` §3.6, §7.2):
//! every external program is in the inventory, no lock or channel can bring the app down,
//! and no file grows past its limit.

use std::path::{Path, PathBuf};

/// The programs each file starts, outside its tests: the table of `SECURITY.md` §10.3. A new
/// `Command::new` goes there first, with where its arguments come from, its time limit and
/// its input, and then here.
const PROGRAMS: [(&str, usize); 18] = [
    ("src/app/marks.rs", 3),
    ("src/app/mod.rs", 5),
    ("src/budgets.rs", 1),
    ("src/debug/mod.rs", 6),
    ("src/git/operations.rs", 1),
    ("src/lsp/client.rs", 1),
    ("src/lsp/requests.rs", 1),
    ("src/main.rs", 1),
    ("src/mcp/client.rs", 1),
    ("src/mcp/tools.rs", 1),
    ("src/media/captions.rs", 1),
    ("src/media/video.rs", 3),
    ("src/terminal/mod.rs", 5),
    ("src/update/deps.rs", 5),
    ("src/update/install.rs", 12),
    ("src/update/mod.rs", 1),
    ("src/update/report.rs", 2),
    ("src/update/uninstall.rs", 3),
];

/// Files that were over the limit when it was set: they only get smaller.
const OVER_THE_LIMIT: [(&str, usize); 1] = [("site/src/pages/index.astro", 1257)];

fn files(folder: &Path, extensions: &[&str], found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap().flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if path.is_dir() {
            if name != "node_modules" && name != "dist" && name != ".astro" {
                files(&path, extensions, found);
            }
        } else if path
            .extension()
            .is_some_and(|extension| extensions.iter().any(|known| extension == *known))
        {
            found.push(path);
        }
    }
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn name(path: &Path) -> String {
    path.strip_prefix(root())
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/")
}

/// The code of a file without its tests.
fn code(path: &Path) -> String {
    let text = std::fs::read_to_string(path).unwrap();
    if name(path).contains("/tests/") {
        return String::new();
    }
    match text.find("\nmod tests {") {
        Some(tests) => text[..tests].to_string(),
        None => text,
    }
}

#[test]
fn every_program_the_app_starts_is_in_the_inventory() {
    let mut sources = Vec::new();
    files(&root().join("src"), &["rs"], &mut sources);
    let mut found: Vec<(String, usize)> = sources
        .iter()
        .map(|path| {
            let code = code(path);
            let count =
                code.matches("Command::new(").count() + code.matches("CommandBuilder::new").count();
            (name(path), count)
        })
        .filter(|(_, count)| *count > 0)
        .collect();
    found.sort();
    let known: Vec<(String, usize)> = PROGRAMS
        .iter()
        .map(|(file, count)| (file.to_string(), *count))
        .collect();
    assert_eq!(
        found, known,
        "a program is started that SECURITY.md §10.3 does not list"
    );
}

#[test]
fn no_lock_or_channel_is_unwrapped_outside_the_tests() {
    let mut sources = Vec::new();
    files(&root().join("src"), &["rs"], &mut sources);
    for path in sources {
        let code: String = code(&path).split_whitespace().collect();
        for call in ["lock()", "recv()", "read()", "write()"] {
            for end in ["unwrap()", "expect("] {
                assert!(
                    !code.contains(&format!(".{call}.{end}")),
                    "{}: .{call}.{end} would stop the app on a poisoned lock or a closed channel",
                    name(&path)
                );
            }
        }
    }
}

#[test]
fn no_file_grows_past_its_limit() {
    let mut sources = Vec::new();
    files(&root().join("src"), &["rs"], &mut sources);
    files(&root().join("tests"), &["rs"], &mut sources);
    files(&root().join("site/src"), &["astro", "ts"], &mut sources);
    for path in sources {
        let name = name(&path);
        let lines = std::fs::read_to_string(&path).unwrap().lines().count();
        let limit = OVER_THE_LIMIT
            .iter()
            .find(|(file, _)| *file == name)
            .map_or_else(
                || if name.ends_with(".rs") { 2000 } else { 800 },
                |(_, lines)| *lines,
            );
        assert!(
            lines <= limit,
            "{name} has {lines} lines: the limit is {limit}"
        );
    }
}

/// The MCP tools `sozo --mcp` offers are the closed list the README documents, which is also
/// the table of `SECURITY.md` «Agentes e MCP» (TODO 7.1.4): a new tool fails here until it is
/// written in both.
#[test]
fn the_mcp_tools_are_exactly_the_documented_ones() {
    let source = code(&root().join("src/mcp/tools.rs"));
    let offered: Vec<&str> = source
        .split("name: \"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .collect();
    let readme = std::fs::read_to_string(root().join("README.md")).unwrap();
    let table = readme
        .split("| MCP tool |")
        .nth(1)
        .expect("the README has the table of MCP tools");
    let documented: Vec<&str> = table
        .lines()
        .skip(2)
        .take_while(|line| line.starts_with('|'))
        .filter_map(|line| line.split('`').nth(1))
        .collect();
    assert!(offered.len() >= 9, "the tools were not found in tools.rs");
    assert_eq!(
        offered, documented,
        "an MCP tool is not in the README table, or the other way round"
    );
}

/// SozoIDE never reads, keeps or passes an AI CLI's credentials (TODO 8.1.1, Q115, Q116): no
/// file, keychain item or variable where they live is named in the program.
#[test]
fn sozoide_never_touches_ai_cli_credentials() {
    let mut sources = Vec::new();
    files(&root().join("src"), &["rs"], &mut sources);
    let forbidden = [
        ".credentials.json",
        "Claude Code-credentials",
        "CLAUDE_CODE_OAUTH_TOKEN",
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "OPENAI_API_KEY",
        "GEMINI_API_KEY",
        "GOOGLE_API_KEY",
        ".codex/auth.json",
        ".gemini/oauth_creds.json",
        "opencode/auth.json",
        "claude -p",
        "\"--print\"",
    ];
    for path in sources {
        let code = code(&path);
        for name in forbidden {
            assert!(
                !code.contains(name),
                "{} names {name}: SozoIDE never touches an AI CLI's credentials nor starts one",
                self::name(&path)
            );
        }
    }
}
