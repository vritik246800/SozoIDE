//! Sozo Core (F55): the MCP server of `sozo --mcp`. Resources of the Intelligent Context
//! Engine, the tools of `tools::TOOLS` the role allows (and the gateway's, from the open
//! SozoIDE), and the five roles as prompts (F56). Everything that comes from the client is
//! untrusted: arguments are checked, paths stay in the project, answers lose their secrets.

use std::{path::PathBuf, time::Duration};

use anyhow::Result;
use rmcp::{
    ErrorData, RoleServer, ServerHandler, ServiceExt,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock,
        GetPromptRequestParams, GetPromptResponse, GetPromptResult, Implementation,
        ListPromptsResult, ListResourceTemplatesResult, ListResourcesResult, ListToolsResult,
        PaginatedRequestParams, Prompt, PromptArgument, PromptMessage, ReadResourceRequestParams,
        ReadResourceResponse, ReadResourceResult, Resource, ResourceContents, ResourceTemplate,
        Role as Speaker, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
    },
    service::{NotificationContext, RequestContext},
    transport::async_rw::AsyncRwTransport,
};
use serde_json::{Map, Value};

use super::{
    Options,
    bridge::{self, Answer, Ask, Endpoint, External},
    resources,
    tools::{self, Kind},
};
use crate::agents::{Role, guard, knowledge, roles};

/// How long the gateway's list may take, and a tool the user must agree to.
const LIST_TIME: Duration = Duration::from_secs(5);
const CALL_TIME: Duration = Duration::from_secs(16 * 60);

pub struct SozoServer {
    root: PathBuf,
    role: Option<Role>,
    allow: Vec<PathBuf>,
    bridge: Option<Endpoint>,
}

impl SozoServer {
    pub fn new(options: Options, bridge: Option<Endpoint>) -> Self {
        Self {
            root: options.root,
            role: options.role,
            allow: options.allow,
            bridge,
        }
    }

    /// The other servers' tools this role gets, from the open SozoIDE.
    async fn external(&self) -> Vec<External> {
        let Some(endpoint) = &self.bridge else {
            return Vec::new();
        };
        let tools = bridge::ask(endpoint, &Ask::Tools, LIST_TIME)
            .await
            .map(|answer| answer.tools)
            .unwrap_or_default();
        tools
            .into_iter()
            .filter(|tool| {
                self.role
                    .is_none_or(|role| role.allows_external(tool.read_only))
            })
            .collect()
    }

    fn tools(&self) -> Vec<Tool> {
        tools::TOOLS
            .iter()
            .filter(|spec| roles::allowed(self.role, spec.kind, spec.name))
            .map(|spec| {
                let schema: Map<String, Value> =
                    serde_json::from_str(spec.schema).unwrap_or_default();
                Tool::new(spec.name, spec.description, schema).with_annotations(
                    ToolAnnotations::new()
                        .read_only(matches!(spec.kind, Kind::Read | Kind::Ide))
                        .destructive(false)
                        .open_world(false),
                )
            })
            .collect()
    }

    /// The answer to a tool: its text (without secrets), or why not.
    async fn call(
        &self,
        name: &str,
        arguments: Map<String, Value>,
        client: String,
    ) -> Result<String, String> {
        let role = self.role.map(Role::name);
        if let Some(spec) = tools::spec(name) {
            if !roles::allowed(self.role, spec.kind, spec.name) {
                return Err(format!(
                    "The {} role cannot use {name}",
                    self.role.map_or("", Role::title)
                ));
            }
            if spec.name == "write_file" && !self.allow.is_empty() {
                let path = resources::inside(&self.root, tools::text(&arguments, "path")?)?;
                if !self.allow.iter().any(|folder| path.starts_with(folder)) {
                    return Err(format!(
                        "The {} role writes only in its folders",
                        self.role.map_or("", Role::title)
                    ));
                }
            }
            if spec.kind == Kind::Read {
                return tools::read(&self.root, name, &arguments);
            }
        } else if !self.external().await.iter().any(|tool| tool.name == name) {
            return Err(format!("There is no tool {name} here"));
        }
        let Some(endpoint) = &self.bridge else {
            return Err(format!(
                "{name} needs SozoIDE: run your AI CLI in a SozoIDE terminal, with the agents on for the folder (Alt+A). Without it, only reading works."
            ));
        };
        let ask = Ask::Call {
            tool: name.to_owned(),
            arguments,
            client,
            role: role.map(String::from),
        };
        let Answer { ok, text, .. } = bridge::ask(endpoint, &ask, CALL_TIME).await?;
        if ok { Ok(text) } else { Err(text) }
    }

    fn resource(&self, uri: &str) -> Result<String, String> {
        match uri {
            "sozo://project/structure" => Ok(resources::files(&self.root).join("\n")),
            "sozo://project/dependencies" => Ok(resources::dependencies(&self.root)),
            "sozo://project/docs" => Ok(resources::docs(&self.root)),
            "sozo://project/history" => Ok(resources::history(&self.root)),
            "sozo://project/knowledge" => Ok(knowledge::summary(&self.root)),
            _ => match uri.strip_prefix("sozo://file/") {
                Some(path) => resources::read(&self.root, path),
                None => Err(format!("No resource {}", tools::clean(uri))),
            },
        }
    }
}

const RESOURCES: [(&str, &str, &str); 5] = [
    (
        "sozo://project/structure",
        "structure",
        "The project's files, without ignored files and secrets",
    ),
    (
        "sozo://project/dependencies",
        "dependencies",
        "The manifests of the project and their text",
    ),
    (
        "sozo://project/docs",
        "docs",
        "The project's Markdown files",
    ),
    (
        "sozo://project/history",
        "history",
        "The last 50 commits (no e-mail addresses)",
    ),
    (
        "sozo://project/knowledge",
        "knowledge",
        "Notes kept by earlier tasks (.sozo/knowledge)",
    ),
];

fn text_result(result: Result<String, String>) -> CallToolResponse {
    match result {
        Ok(text) => CallToolResult::success(vec![ContentBlock::text(guard::redact(&text))]),
        Err(why) => CallToolResult::error(vec![ContentBlock::text(guard::redact(&why))]),
    }
    .into()
}

impl ServerHandler for SozoServer {
    fn get_info(&self) -> ServerConfig {
        let role = self
            .role
            .map_or(String::new(), |role| format!(" Role: {}.", role.title()));
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_prompts()
                .enable_resources()
                .enable_tools()
                .enable_tool_list_changed()
                .build(),
        )
        .with_server_info(Implementation::new("sozo", env!("CARGO_PKG_VERSION")))
        .with_instructions(format!(
            "SozoIDE's project tools.{role} Reading works alone; writing, building, testing and running wait for the user's Enter in SozoIDE. Paths are relative to the project."
        ))
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let mut tools = self.tools();
        for external in self.external().await {
            tools.push(
                Tool::new(external.name, external.description, external.schema)
                    .with_annotations(ToolAnnotations::new().read_only(external.read_only)),
            );
        }
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let client = context
            .peer
            .peer_info()
            .map(|info| tools::clean(&info.client_info.name))
            .unwrap_or_else(|| "an MCP client".into());
        let client: String = client.chars().take(40).collect();
        let arguments = request.arguments.unwrap_or_default();
        Ok(text_result(
            self.call(&request.name, arguments, client).await,
        ))
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        Ok(ListResourcesResult::with_all_items(
            RESOURCES
                .iter()
                .map(|(uri, name, description)| {
                    Resource::new(*uri, *name)
                        .with_description(*description)
                        .with_mime_type("text/plain")
                })
                .collect(),
        ))
    }

    async fn list_resource_templates(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, ErrorData> {
        Ok(ListResourceTemplatesResult::with_all_items(vec![
            ResourceTemplate::new("sozo://file/{path}", "file")
                .with_description("A project file, by its path relative to the project"),
        ]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        match self.resource(&request.uri) {
            Ok(text) => Ok(ReadResourceResult::new(vec![ResourceContents::text(
                guard::redact(&text),
                request.uri,
            )])
            .into()),
            Err(why) => Err(ErrorData::invalid_params(guard::redact(&why), None)),
        }
    }

    async fn list_prompts(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, ErrorData> {
        Ok(ListPromptsResult::with_all_items(
            Role::ALL
                .iter()
                .map(|role| {
                    Prompt::new(
                        role.name(),
                        Some(role.duty()),
                        Some(vec![
                            PromptArgument::new("task").with_description("What to do"),
                        ]),
                    )
                })
                .collect(),
        ))
    }

    async fn get_prompt(
        &self,
        request: GetPromptRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, ErrorData> {
        let Some(role) = Role::parse(&request.name) else {
            return Err(ErrorData::invalid_params("No such prompt", None));
        };
        let task = request
            .arguments
            .as_ref()
            .and_then(|arguments| arguments.get("task"))
            .and_then(Value::as_str)
            .map(|task| task.chars().take(4000).collect::<String>())
            .unwrap_or_default();
        Ok(GetPromptResult::new(vec![PromptMessage::new_text(
            Speaker::User,
            format!(
                "{}\nUse the sozo tools for the project; never ask SozoIDE to skip the user's Enter.\n\nTask: {task}",
                role.duty()
            ),
        )])
        .with_description(role.title())
        .into())
    }

    async fn on_initialized(&self, context: NotificationContext<RoleServer>) {
        // The gateway's tools come and go with the servers of the open SozoIDE: the client is
        // told, every 5 seconds at most.
        let Some(endpoint) = self.bridge.clone() else {
            return;
        };
        let role = self.role;
        tokio::spawn(async move {
            let mut known: Option<Vec<String>> = None;
            loop {
                let names: Vec<String> = bridge::ask(&endpoint, &Ask::Tools, LIST_TIME)
                    .await
                    .map(|answer| answer.tools)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|tool| role.is_none_or(|role| role.allows_external(tool.read_only)))
                    .map(|tool| tool.name)
                    .collect();
                if known.as_ref().is_some_and(|known| *known != names)
                    && context.peer.notify_tool_list_changed().await.is_err()
                {
                    return;
                }
                known = Some(names);
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });
    }
}

/// `sozo --mcp`: serves on stdin and stdout until the client leaves.
pub async fn serve_stdio(options: Options) -> Result<()> {
    if guard::turned_off(std::env::var(guard::OFF).ok().as_deref()) {
        anyhow::bail!("The agents are turned off ({}=1)", guard::OFF);
    }
    let bridge = std::env::var(bridge::VARIABLE)
        .ok()
        .and_then(|value| Endpoint::parse(&value));
    let transport = AsyncRwTransport::new_server(tokio::io::stdin(), tokio::io::stdout())
        .with_max_line_length(super::MAX_LINE);
    let running = SozoServer::new(options, bridge)
        .serve(transport)
        .await
        .map_err(|error| anyhow::anyhow!("MCP: {error}"))?;
    running.waiting().await?;
    Ok(())
}

/// A server and a client joined by a pipe, for the tests.
#[cfg(test)]
pub async fn connected(
    options: Options,
    bridge: Option<Endpoint>,
) -> rmcp::service::RunningService<rmcp::RoleClient, ()> {
    let (server, client) = tokio::io::duplex(1024 * 1024);
    let server_side = SozoServer::new(options, bridge);
    tokio::spawn(async move {
        if let Ok(running) = server_side.serve(server).await {
            let _ = running.waiting().await;
        }
    });
    ().serve(client).await.expect("the client starts")
}

#[cfg(test)]
pub fn answer_text(result: &CallToolResult) -> String {
    result
        .content
        .iter()
        .filter_map(|content| content.as_text().map(|text| text.text.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(root: &std::path::Path, role: Option<Role>) -> Options {
        Options {
            root: root.canonicalize().unwrap(),
            role,
            allow: Vec::new(),
        }
    }

    fn arguments(pairs: &[(&str, &str)]) -> Map<String, Value> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), Value::String((*value).to_owned())))
            .collect()
    }

    #[tokio::test]
    async fn without_the_ide_open_mcp_tools_only_read() {
        let project = tempfile::tempdir().unwrap();
        std::fs::write(
            project.path().join("main.rs"),
            "fn main() {}\nlet token = \"abcdefgh123\";\n",
        )
        .unwrap();
        let client = connected(options(project.path(), None), None).await;
        let tools = client.list_all_tools().await.unwrap();
        assert_eq!(tools.len(), tools::TOOLS.len());
        let read = client
            .call_tool(
                CallToolRequestParams::new("read_file")
                    .with_arguments(arguments(&[("path", "main.rs")])),
            )
            .await
            .unwrap();
        let text = answer_text(&read);
        assert!(text.contains("fn main()"));
        assert!(!text.contains("abcdefgh123"), "secrets are hidden");
        for (tool, pairs) in [
            ("write_file", vec![("path", "main.rs"), ("content", "")]),
            ("build", vec![]),
            ("open_in_editor", vec![("path", "main.rs")]),
        ] {
            let answer = client
                .call_tool(CallToolRequestParams::new(tool).with_arguments(arguments(&pairs)))
                .await
                .unwrap();
            assert_eq!(answer.is_error, Some(true), "{tool}");
            assert!(answer_text(&answer).contains("needs SozoIDE"), "{tool}");
        }
        assert_eq!(
            std::fs::read_to_string(project.path().join("main.rs"))
                .unwrap()
                .lines()
                .count(),
            2
        );
        // Hostile: a tool that is not on the list, a path outside, a resource that is not.
        let unknown = client
            .call_tool(CallToolRequestParams::new("delete_everything"))
            .await
            .unwrap();
        assert_eq!(unknown.is_error, Some(true));
        let outside = client
            .call_tool(
                CallToolRequestParams::new("read_file")
                    .with_arguments(arguments(&[("path", "../../etc/passwd")])),
            )
            .await
            .unwrap();
        assert_eq!(outside.is_error, Some(true));
        assert!(
            client
                .read_resource(ReadResourceRequestParams::new("file:///etc/passwd"))
                .await
                .is_err()
        );
        assert!(
            client
                .read_resource(ReadResourceRequestParams::new("sozo://file/../x"))
                .await
                .is_err()
        );
        let structure = client
            .read_resource(ReadResourceRequestParams::new("sozo://project/structure"))
            .await
            .unwrap();
        assert!(format!("{structure:?}").contains("main.rs"));
        assert_eq!(client.list_all_prompts().await.unwrap().len(), 5);
        client.cancel().await.unwrap();
    }

    #[tokio::test]
    async fn each_role_server_offers_and_runs_only_what_its_role_allows() {
        let project = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(project.path().join("api")).unwrap();
        std::fs::write(project.path().join("a.txt"), "a\n").unwrap();
        let reviewer = connected(options(project.path(), Some(Role::Reviewer)), None).await;
        let names: Vec<String> = reviewer
            .list_all_tools()
            .await
            .unwrap()
            .into_iter()
            .map(|tool| tool.name.into_owned())
            .collect();
        assert_eq!(
            names,
            [
                "list_files",
                "read_file",
                "search",
                "open_in_editor",
                "diagnostics"
            ]
        );
        // Called anyway, the server refuses: it never trusts the client to keep to the list.
        for tool in ["write_file", "build", "test", "run", "remember"] {
            let answer = reviewer
                .call_tool(
                    CallToolRequestParams::new(tool)
                        .with_arguments(arguments(&[("path", "a.txt"), ("content", "x")])),
                )
                .await
                .unwrap();
            assert!(
                answer_text(&answer).contains("Reviewer role cannot"),
                "{tool}"
            );
        }
        // Backend writes only in its folders.
        let mut backend = options(project.path(), Some(Role::Backend));
        backend.allow = vec![backend.root.join("api")];
        let backend = connected(backend, None).await;
        let answer = backend
            .call_tool(
                CallToolRequestParams::new("write_file")
                    .with_arguments(arguments(&[("path", "a.txt"), ("content", "x")])),
            )
            .await
            .unwrap();
        assert!(answer_text(&answer).contains("only in its folders"));
        let answer = backend
            .call_tool(CallToolRequestParams::new("run").with_arguments(Map::new()))
            .await
            .unwrap();
        assert!(answer_text(&answer).contains("cannot use run"));
        assert_eq!(
            std::fs::read_to_string(project.path().join("a.txt")).unwrap(),
            "a\n"
        );
        reviewer.cancel().await.unwrap();
        backend.cancel().await.unwrap();
    }

    #[tokio::test]
    async fn two_roles_work_at_once() {
        let project = tempfile::tempdir().unwrap();
        std::fs::write(project.path().join("a.txt"), "alpha\n").unwrap();
        let architect = connected(options(project.path(), Some(Role::Architect)), None).await;
        let testing = connected(options(project.path(), Some(Role::Testing)), None).await;
        let ask =
            || CallToolRequestParams::new("search").with_arguments(arguments(&[("text", "alpha")]));
        let (first, second) = tokio::join!(architect.call_tool(ask()), testing.call_tool(ask()));
        assert_eq!(answer_text(&first.unwrap()), "a.txt:1: alpha");
        assert_eq!(answer_text(&second.unwrap()), "a.txt:1: alpha");
        let prompt = testing
            .get_prompt(
                GetPromptRequestParams::new("testing")
                    .with_arguments(arguments(&[("task", "check")])),
            )
            .await
            .unwrap();
        assert!(format!("{prompt:?}").contains("Tester"));
        architect.cancel().await.unwrap();
        testing.cancel().await.unwrap();
    }
}
