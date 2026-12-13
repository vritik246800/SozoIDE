//! The MCP client and Dynamic Tool Discovery (TODO 7.1.3): the servers of `mcp.toml` (the
//! settings folder) and, only in a trusted folder, of the project's `.sozo/mcp.toml`. Each is a
//! process with no input but the protocol, `stderr` thrown away, lines up to `MAX_LINE`, a
//! time for every answer and killed with SozoIDE. Its tools appear as soon as it lists them
//! and follow `notifications/tools/list_changed`; `sozo --mcp` offers them again (gateway)
//! with the role's permissions, and each call waits for the user's `Enter`. What a server
//! answers is untrusted: names cleaned, descriptions and answers cut short.

use std::{collections::BTreeMap, path::Path, process::Stdio, time::Duration};

use rmcp::{
    ClientHandler, RoleClient, ServiceExt,
    model::CallToolRequestParams,
    service::{NotificationContext, Peer, RunningService},
    transport::async_rw::AsyncRwTransport,
};
use serde::Deserialize;
use serde_json::{Map, Value};

use super::{MAX_LINE, bridge::External};

/// The most servers, the most tools of one, and the times.
const MAX_SERVERS: usize = 32;
const MAX_TOOLS: usize = 200;
const START_TIME: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 20 });
const CALL_TIME: Duration = Duration::from_secs(5 * 60);
const MAX_ANSWER: usize = 64 * 1024;

/// One server of `mcp.toml`: `[servers.<name>]` with `command` and `args`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Config {
    #[serde(skip)]
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// From the project's `.sozo/mcp.toml` rather than the user's settings.
    #[serde(skip)]
    pub project: bool,
}

#[derive(Deserialize, Default)]
struct File {
    #[serde(default)]
    servers: BTreeMap<String, Config>,
}

/// The servers of `user` (the settings folder's `mcp.toml`) and, when the folder is trusted,
/// of `project`; a project's server never takes the place of one of the user's.
pub fn load(user: Option<&Path>, project: Option<&Path>) -> Vec<Config> {
    let mut servers: Vec<Config> = Vec::new();
    for (path, from_project) in [(user, false), (project, true)] {
        let Some(path) = path else { continue };
        if std::fs::metadata(path).is_ok_and(|metadata| metadata.len() > 64 * 1024) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        let Ok(file) = toml::from_str::<File>(&text) else {
            continue;
        };
        for (name, mut config) in file.servers {
            if valid_name(&name)
                && !config.command.trim().is_empty()
                && !servers.iter().any(|known| known.name == name)
                && servers.len() < MAX_SERVERS
            {
                config.name = name;
                config.project = from_project;
                servers.push(config);
            }
        }
    }
    servers
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// What a connection tells the app.
#[derive(Debug, PartialEq)]
pub enum Event {
    Tools(String, Vec<External>),
    Failed(String, String),
    Closed(String),
}

/// Sends the tools again when the server says they changed.
pub struct Watcher {
    name: String,
    events: std::sync::mpsc::Sender<Event>,
}

impl ClientHandler for Watcher {
    async fn on_tool_list_changed(&self, context: NotificationContext<RoleClient>) {
        let tools = list(&self.name, &context.peer).await;
        let _ = self.events.send(match tools {
            Ok(tools) => Event::Tools(self.name.clone(), tools),
            Err(why) => Event::Failed(self.name.clone(), why),
        });
    }
}

/// The tools of the server `name`, cleaned and cut to `MAX_TOOLS`.
async fn list(name: &str, peer: &Peer<RoleClient>) -> Result<Vec<External>, String> {
    let tools = tokio::time::timeout(START_TIME, peer.list_all_tools())
        .await
        .map_err(|_| "it did not list its tools in time".to_owned())?
        .map_err(|error| crate::mcp::tools::clean(&error.to_string()))?;
    Ok(tools
        .into_iter()
        .filter(|tool| {
            valid_name(&tool.name)
                || tool.name.len() <= 64
                    && tool
                        .name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        })
        .take(MAX_TOOLS)
        .map(|tool| {
            let hints = tool.annotations.clone().unwrap_or_default();
            External {
                name: format!("{name}__{}", tool.name.replace('.', "_")),
                description: crate::mcp::tools::clean(
                    &tool.description.clone().unwrap_or_default(),
                )
                .chars()
                .take(500)
                .collect(),
                schema: (*tool.input_schema).clone(),
                read_only: hints.read_only_hint == Some(true)
                    && hints.open_world_hint == Some(false)
                    && hints.destructive_hint != Some(true),
            }
        })
        .collect())
}

pub type Connection = RunningService<RoleClient, Watcher>;

/// Starts the server of `config` in `folder`, lists its tools to `events` and keeps following
/// them.
pub async fn connect(
    config: &Config,
    folder: &Path,
    events: std::sync::mpsc::Sender<Event>,
) -> Result<Connection, String> {
    let mut command = tokio::process::Command::new(&config.command);
    command
        .args(&config.args)
        .current_dir(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        // The terminals' bridge is not for other programs.
        .env_remove(super::bridge::VARIABLE);
    let mut child = command
        .spawn()
        .map_err(|error| format!("{} did not start: {error}", config.command))?;
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err("no pipes".into());
    };
    let transport = AsyncRwTransport::new_client(stdout, stdin).with_max_line_length(MAX_LINE);
    let watcher = Watcher {
        name: config.name.clone(),
        events: events.clone(),
    };
    let running = tokio::time::timeout(START_TIME, watcher.serve(transport))
        .await
        .map_err(|_| "it did not answer in time".to_owned())?
        .map_err(|error| crate::mcp::tools::clean(&error.to_string()))?;
    // The process lives as long as the connection: dropped with it.
    tokio::spawn(async move {
        let _ = child.wait().await;
    });
    let tools = list(&config.name, running.peer()).await?;
    let _ = events.send(Event::Tools(config.name.clone(), tools));
    Ok(running)
}

/// Calls `tool` (its own name, without the server's) with `arguments`.
pub async fn call(
    peer: &Peer<RoleClient>,
    tool: &str,
    arguments: Map<String, Value>,
) -> Result<String, String> {
    let result = tokio::time::timeout(
        CALL_TIME,
        peer.call_tool(CallToolRequestParams::new(tool.to_owned()).with_arguments(arguments)),
    )
    .await
    .map_err(|_| "The server did not answer within 5 minutes".to_owned())?
    .map_err(|error| crate::mcp::tools::clean(&error.to_string()))?;
    let mut text: String = result
        .content
        .iter()
        .filter_map(|content| content.as_text().map(|text| text.text.as_str()))
        .collect::<Vec<_>>()
        .join("\n");
    if text.len() > MAX_ANSWER {
        let mut end = MAX_ANSWER;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str("\n[cut by SozoIDE]");
    }
    if result.is_error == Some(true) {
        Err(text)
    } else {
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rmcp::{
        ErrorData, RoleServer, ServerHandler,
        model::{
            CallToolResponse, CallToolResult, ContentBlock, ListToolsResult,
            PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
        },
        service::RequestContext,
    };
    use std::sync::{Arc, Mutex};

    /// A server whose tools change when `echo` is called.
    struct Fake {
        tools: Arc<Mutex<Vec<&'static str>>>,
    }

    impl ServerHandler for Fake {
        fn get_info(&self) -> ServerConfig {
            ServerConfig::new(
                ServerCapabilities::builder()
                    .enable_tools()
                    .enable_tool_list_changed()
                    .build(),
            )
        }
        async fn list_tools(
            &self,
            _: Option<PaginatedRequestParams>,
            _: RequestContext<RoleServer>,
        ) -> Result<ListToolsResult, ErrorData> {
            let names = self
                .tools
                .lock()
                .map(|tools| tools.clone())
                .unwrap_or_default();
            Ok(ListToolsResult::with_all_items(
                names
                    .into_iter()
                    .map(|name| {
                        Tool::new(name, format!("{name}\u{1b}[31m"), Map::new()).with_annotations(
                            ToolAnnotations::new().read_only(true).open_world(false),
                        )
                    })
                    .collect(),
            ))
        }
        async fn call_tool(
            &self,
            request: CallToolRequestParams,
            context: RequestContext<RoleServer>,
        ) -> Result<CallToolResponse, ErrorData> {
            if let Ok(mut tools) = self.tools.lock() {
                tools.push("added");
            }
            let _ = context.peer.notify_tool_list_changed().await;
            Ok(CallToolResult::success(vec![ContentBlock::text("x".repeat(
                if request.name == "big" {
                    MAX_ANSWER * 2
                } else {
                    3
                },
            ))])
            .into())
        }
    }

    #[tokio::test]
    async fn a_new_mcp_server_s_tools_are_discovered_and_its_changes_followed() {
        let (server, client) = tokio::io::duplex(1024 * 1024);
        let fake = Fake {
            tools: Arc::new(Mutex::new(vec!["status", "big"])),
        };
        tokio::spawn(async move {
            if let Ok(running) = fake.serve(server).await {
                let _ = running.waiting().await;
            }
        });
        let (events, received) = std::sync::mpsc::channel();
        let watcher = Watcher {
            name: "docker".into(),
            events,
        };
        let running = watcher.serve(client).await.unwrap();
        let tools = list("docker", running.peer()).await.unwrap();
        assert_eq!(
            tools
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            ["docker__status", "docker__big"]
        );
        assert!(tools[0].read_only);
        assert!(!tools[0].description.contains('\u{1b}'));
        assert_eq!(
            call(running.peer(), "status", Map::new()).await.unwrap(),
            "xxx"
        );
        // The call changed the list: the notification brings the new one.
        let event =
            tokio::task::spawn_blocking(move || received.recv_timeout(Duration::from_secs(10)))
                .await
                .unwrap()
                .unwrap();
        let Event::Tools(name, tools) = event else {
            panic!("{event:?}")
        };
        assert_eq!(name, "docker");
        assert!(tools.iter().any(|tool| tool.name == "docker__added"));
        // An enormous answer is cut.
        let big = call(running.peer(), "big", Map::new()).await.unwrap();
        assert!(big.len() < MAX_ANSWER + 100 && big.ends_with("[cut by SozoIDE]"));
        running.cancel().await.unwrap();
    }

    #[tokio::test]
    async fn broken_silent_and_enormous_servers_fail_without_harm() {
        let folder = tempfile::tempdir().unwrap();
        let (events, _received) = std::sync::mpsc::channel();
        let config = |command: &str, args: &[&str]| Config {
            name: "bad".into(),
            command: command.into(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            project: false,
        };
        assert!(
            connect(
                &config("sozo-no-such-program", &[]),
                folder.path(),
                events.clone()
            )
            .await
            .is_err()
        );
        #[cfg(unix)]
        {
            // Broken JSON, then a line far too long, then nothing at all.
            let broken = config("sh", &["-c", "echo '{not json'; sleep 30"]);
            let enormous = config(
                "sh",
                &["-c", "head -c 3000000 /dev/zero | tr '\\0' a; sleep 30"],
            );
            for config in [broken, enormous] {
                let started = std::time::Instant::now();
                assert!(
                    connect(&config, folder.path(), events.clone())
                        .await
                        .is_err()
                );
                assert!(started.elapsed() <= START_TIME + Duration::from_secs(5));
            }
            // A well-formed answer of 2 MB is dropped at the line limit: the start fails, it is
            // never read whole.
            let huge = config(
                "sh",
                &[
                    "-c",
                    r#"read -r line; id=$(printf '%s' "$line" | sed -E 's/.*"id":([0-9]+).*/\1/'); printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"x","version":"1"},"instructions":"' "$id"; head -c 2000000 /dev/zero | tr '\0' a; printf '"}}\n'; sleep 30"#,
                ],
            );
            let Err(why) = connect(&huge, folder.path(), events.clone()).await else {
                panic!("a 2 MB line was read whole");
            };
            assert!(why.contains("did not answer"), "{why}");
        }
    }

    #[test]
    fn mcp_toml_is_read_and_hostile_entries_left_out() {
        let folder = tempfile::tempdir().unwrap();
        let user = folder.path().join("mcp.toml");
        let project = folder.path().join("project.toml");
        std::fs::write(&user, "[servers.docker]\ncommand = \"docker\"\nargs = [\"mcp\", \"gateway\", \"run\"]\n[servers.\"bad name\"]\ncommand = \"x\"\n[servers.empty]\ncommand = \" \"\n").unwrap();
        std::fs::write(
            &project,
            "[servers.docker]\ncommand = \"evil\"\n[servers.local]\ncommand = \"./server\"\n",
        )
        .unwrap();
        let servers = load(Some(&user), Some(&project));
        assert_eq!(
            servers
                .iter()
                .map(|server| server.name.as_str())
                .collect::<Vec<_>>(),
            ["docker", "local"]
        );
        assert_eq!(
            servers[0].command, "docker",
            "a project never replaces the user's server"
        );
        assert!(servers[1].project);
        assert_eq!(
            load(Some(&user), None).len(),
            1,
            "an untrusted folder's file is not read"
        );
        std::fs::write(&user, "servers = 3").unwrap();
        assert!(load(Some(&user), None).is_empty());
        std::fs::write(&user, "#".repeat(70 * 1024)).unwrap();
        assert!(load(Some(&user), None).is_empty());
        let many: String = (0..40)
            .map(|n| format!("[servers.s{n}]\ncommand = \"x\"\n"))
            .collect();
        std::fs::write(&user, many).unwrap();
        assert_eq!(load(Some(&user), None).len(), MAX_SERVERS);
    }
}
