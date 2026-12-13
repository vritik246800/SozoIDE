//! The AI CLIs SozoIDE knows (TODO 8.1.1, F56): found on the `PATH`, each with the command
//! that adds `sozo --mcp` to it, as their documentation gives it (read on 2026-12-12). The
//! command is shown and typed into the bottom terminal only after `Enter`, where the user's
//! shell runs it; SozoIDE never starts an AI CLI session and never reads a CLI's credentials.
//! None is required: any CLI with MCP works with `sozo --mcp` added by hand.

use crate::agents::Role;

pub struct Client {
    /// The product's name, as its maker writes it (never a name for a SozoIDE feature).
    pub name: &'static str,
    pub program: &'static str,
    /// How the command looks for the server `server` that runs `sozo --mcp …words`.
    add: fn(&str, &str) -> String,
    /// What else the CLI needs for the tools that need SozoIDE, if anything.
    pub note: &'static str,
}

pub const CLIENTS: [Client; 4] = [
    Client {
        name: "Claude Code",
        program: "claude",
        add: |server, words| {
            format!("claude mcp add --scope local --transport stdio {server} -- {words}")
        },
        note: "",
    },
    Client {
        name: "Codex CLI",
        program: "codex",
        add: |server, words| format!("codex mcp add {server} -- {words}"),
        note: "For the tools that need SozoIDE, add env_vars = [\"SOZO_BRIDGE\"] to its [mcp_servers] entry in ~/.codex/config.toml",
    },
    Client {
        name: "Gemini CLI",
        program: "gemini",
        add: |server, words| format!("gemini mcp add --scope project {server} {words}"),
        note: "",
    },
    Client {
        name: "OpenCode",
        program: "opencode",
        add: |server, words| format!("opencode mcp add {server} -- {words}"),
        note: "",
    },
];

/// The server's name in the CLI: `sozo`, or `sozo-<role>`.
pub fn server_name(role: Option<Role>) -> String {
    role.map_or_else(|| "sozo".to_owned(), |role| format!("sozo-{}", role.name()))
}

impl Client {
    /// The line that adds `sozo --mcp` (with `role`) to this CLI.
    pub fn command(&self, role: Option<Role>) -> String {
        let words = match role {
            Some(role) => format!("sozo --mcp --role {}", role.name()),
            None => "sozo --mcp".to_owned(),
        };
        (self.add)(&server_name(role), &words)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_known_ai_cli_has_the_mcp_command_of_its_documentation() {
        assert_eq!(
            CLIENTS
                .iter()
                .map(|client| client.program)
                .collect::<Vec<_>>(),
            ["claude", "codex", "gemini", "opencode"]
        );
        assert_eq!(
            CLIENTS[0].command(None),
            "claude mcp add --scope local --transport stdio sozo -- sozo --mcp"
        );
        assert_eq!(
            CLIENTS[0].command(Some(Role::Reviewer)),
            "claude mcp add --scope local --transport stdio sozo-reviewer -- sozo --mcp --role reviewer"
        );
        assert_eq!(CLIENTS[1].command(None), "codex mcp add sozo -- sozo --mcp");
        assert_eq!(
            CLIENTS[2].command(None),
            "gemini mcp add --scope project sozo sozo --mcp"
        );
        // The lines carry no token, path or credential: only names and words of this file.
        for client in &CLIENTS {
            let line = client.command(Some(Role::Backend));
            assert!(
                line.chars()
                    .all(|c| c.is_ascii_alphanumeric() || " -_".contains(c)),
                "{line}"
            );
        }
    }
}
