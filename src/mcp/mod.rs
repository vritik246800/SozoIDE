//! The MCP layer (F55, Q114): `sozo --mcp [FOLDER] [--role ROLE] [--allow FOLDER]…` is a
//! Model Context Protocol server over stdio for the AI CLI the user runs in a terminal; the
//! app is a client of the servers of `mcp.toml` and offers their tools again (gateway). The
//! server only reads by itself: whatever writes, runs or needs the editor goes over the local
//! bridge to the SozoIDE that is open, which asks the user first (`bridge`, `SECURITY.md`
//! «Agentes e MCP»). Nothing listens on the network and nothing talks to a model provider.

pub mod bridge;
pub mod client;
pub mod resources;
pub mod server;
pub mod tools;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

/// The longest line either side of a pipe or the bridge may send (bytes): a peer that sends
/// more is cut off instead of filling the memory.
pub const MAX_LINE: usize = 1024 * 1024;

/// What `sozo --mcp` was asked for.
#[derive(Debug, PartialEq, Eq)]
pub struct Options {
    pub root: PathBuf,
    pub role: Option<crate::agents::Role>,
    /// The folders a role that writes may write in; none is the whole project.
    pub allow: Vec<PathBuf>,
}

/// The words after `--mcp`: an optional folder, `--role ROLE` and `--allow FOLDER` (repeated).
pub fn parse(words: &[String], current: &Path) -> Result<Options> {
    let mut root = None;
    let mut role = None;
    let mut allow = Vec::new();
    let mut words = words.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--role" => {
                let name = words.next().context("--role needs a role")?;
                role = Some(crate::agents::Role::parse(name).with_context(|| {
                    format!("Unknown role {name}: {}", crate::agents::Role::NAMES)
                })?);
            }
            "--allow" => allow.push(PathBuf::from(
                words.next().context("--allow needs a folder")?,
            )),
            flag if flag.starts_with('-') => bail!("Unknown option {flag} for --mcp"),
            folder if root.is_none() => root = Some(current.join(folder)),
            _ => bail!("--mcp takes one folder"),
        }
    }
    let root = root
        .unwrap_or_else(|| current.to_path_buf())
        .canonicalize()
        .context("The folder for --mcp does not exist")?;
    if !root.is_dir() {
        bail!("{} is not a folder", root.display());
    }
    // A folder to write in is checked now, against the project, like any other path.
    let allow = allow
        .iter()
        .map(|folder| {
            resources::inside(&root, &folder.to_string_lossy())
                .map_err(anyhow::Error::msg)
                .and_then(|full| {
                    full.is_dir()
                        .then(|| full.clone())
                        .with_context(|| format!("{} is not a folder", folder.display()))
                })
        })
        .collect::<Result<_>>()?;
    Ok(Options { root, role, allow })
}

/// Serves `options` on stdin and stdout until the client leaves. Nothing else may print to
/// stdout: it is the protocol.
pub fn serve(options: Options) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(server::serve_stdio(options))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mcp_options_are_read_and_hostile_ones_refused() {
        let project = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(project.path().join("api")).unwrap();
        let words =
            |text: &str| -> Vec<String> { text.split_whitespace().map(String::from).collect() };
        let root = project.path().canonicalize().unwrap();
        let options = parse(&[], project.path()).unwrap();
        assert_eq!(options.root, root);
        assert_eq!(options.role, None);
        let options = parse(&words(". --role backend --allow api"), project.path()).unwrap();
        assert_eq!(options.role, Some(crate::agents::Role::Backend));
        assert_eq!(options.allow, [root.join("api")]);
        for hostile in [
            "--role",
            "--role root",
            "--allow",
            "--allow ../",
            "--allow /",
            "--allow missing",
            "--allow .git",
            "missing-folder",
            ". other",
            "--port 8080",
        ] {
            assert!(parse(&words(hostile), project.path()).is_err(), "{hostile}");
        }
    }
}
