//! The state of the MCP layer (TODO 7.2.1, F55): the servers of `mcp.toml` and their tools,
//! the bridge to the AI CLIs, the requests waiting and the one being asked. Everything that
//! waits — processes, sockets, answers — runs on its own Tokio runtime, never on the thread
//! of the interface: the app only takes what arrived, at each tick.

use std::{
    collections::{HashMap, VecDeque},
    path::Path,
    sync::{
        Arc,
        mpsc::{Receiver, Sender, TryRecvError, channel},
    },
};

use serde_json::{Map, Value};

use super::App;
use crate::mcp::{
    bridge::{Answer, Bridge, External, Incoming},
    client,
};

/// The state of one server of `mcp.toml`.
#[derive(Clone, Debug, PartialEq)]
pub enum ServerState {
    Off,
    Starting,
    Ready,
    Failed(String),
}

pub struct ServerView {
    pub config: client::Config,
    pub state: ServerState,
    pub tools: Vec<External>,
}

/// A request of an AI CLI that waits for the user's `Enter` (or a write of the panel's own).
pub struct Pending {
    pub client: String,
    pub role: Option<String>,
    pub tool: String,
    pub arguments: Map<String, Value>,
    pub rows: Vec<(&'static str, String)>,
    /// None for the panel's own (the Claude Code subagents).
    pub reply: Option<tokio::sync::oneshot::Sender<Answer>>,
}

/// What the Agents panel has rows for.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Server(usize),
    Client(usize),
    Subagents,
    Note(String),
}

pub struct Panel {
    pub selected: usize,
    /// A note waiting for Enter to be forgotten.
    pub forget: Option<String>,
}

type Connections = Arc<tokio::sync::Mutex<HashMap<String, client::Connection>>>;

pub struct Mcp {
    runtime: Option<tokio::runtime::Runtime>,
    pub bridge: Option<Bridge>,
    incoming: Option<Receiver<Incoming>>,
    events: Receiver<client::Event>,
    event_sender: Sender<client::Event>,
    connections: Connections,
    pub servers: Vec<ServerView>,
    /// The agents are on for this folder: the bridge listens.
    pub on: bool,
    pub panel: Option<Panel>,
    /// The request on screen, and those behind it.
    pub consent: Option<Pending>,
    pub queue: VecDeque<Pending>,
    /// The last lines of the audit log, for the panel.
    pub log: VecDeque<String>,
    /// Whether a program is on the `PATH` (the AI CLIs); the tests answer themselves.
    pub has_program: fn(&str) -> bool,
    /// A test's own bridge requests, without a socket.
    #[cfg(test)]
    pub test_sender: Option<Sender<Incoming>>,
}

impl Mcp {
    /// The bridge is prepared only in a real run (the tests prepare their own).
    pub fn new(bridge: bool) -> Self {
        let (event_sender, events) = channel();
        Self {
            runtime: None,
            bridge: if bridge { Bridge::prepare().ok() } else { None },
            incoming: None,
            events,
            event_sender,
            connections: Arc::default(),
            servers: Vec::new(),
            on: false,
            panel: None,
            consent: None,
            queue: VecDeque::new(),
            log: VecDeque::new(),
            has_program: if cfg!(test) {
                |_| false
            } else {
                crate::update::deps::on_path
            },
            #[cfg(test)]
            test_sender: None,
        }
    }

    /// The runtime of the layer, started the first time it is needed.
    pub fn runtime(&mut self) -> Option<&tokio::runtime::Runtime> {
        if self.runtime.is_none() {
            self.runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("sozo-mcp")
                .enable_all()
                .build()
                .ok();
        }
        self.runtime.as_ref()
    }

    /// Every tool of the servers that are ready, for the gateway.
    pub fn external(&self) -> Vec<External> {
        self.servers
            .iter()
            .filter(|server| server.state == ServerState::Ready)
            .flat_map(|server| server.tools.clone())
            .collect()
    }

    /// Reads the servers of `mcp.toml` again (the project's only when `trusted`).
    pub fn load(&mut self, root: &Path, trusted: bool) {
        let user = directories::ProjectDirs::from("", "", "SozoIDE")
            .filter(|_| !cfg!(test))
            .map(|directories| directories.config_dir().join("mcp.toml"));
        let project = trusted.then(|| root.join(".sozo/mcp.toml"));
        let configs = client::load(user.as_deref(), project.as_deref());
        self.servers
            .retain(|server| configs.contains(&server.config));
        for config in configs {
            if !self.servers.iter().any(|server| server.config == config) {
                self.servers.push(ServerView {
                    config,
                    state: ServerState::Off,
                    tools: Vec::new(),
                });
            }
        }
    }

    /// Starts or stops the server at `index`.
    pub fn toggle(&mut self, index: usize, root: &Path) {
        let Some(server) = self.servers.get(index) else {
            return;
        };
        let name = server.config.name.clone();
        let config = server.config.clone();
        let connecting = matches!(server.state, ServerState::Off | ServerState::Failed(_));
        let connections = Arc::clone(&self.connections);
        let events = self.event_sender.clone();
        let root = root.to_path_buf();
        let Some(runtime) = self.runtime() else {
            return;
        };
        if connecting {
            runtime.spawn(async move {
                match client::connect(&config, &root, events.clone()).await {
                    Ok(connection) => {
                        connections
                            .lock()
                            .await
                            .insert(config.name.clone(), connection);
                    }
                    Err(why) => {
                        let _ = events.send(client::Event::Failed(config.name.clone(), why));
                    }
                }
            });
        } else {
            runtime.spawn(async move {
                if let Some(connection) = connections.lock().await.remove(&name) {
                    let _ = connection.cancel().await;
                }
                let _ = events.send(client::Event::Closed(name));
            });
        }
        if let Some(server) = self.servers.get_mut(index) {
            server.state = if connecting {
                ServerState::Starting
            } else {
                ServerState::Off
            };
            server.tools.clear();
        }
    }

    /// Calls `tool` of the server `server` on the runtime; the answer goes to `reply`.
    pub fn call(
        &mut self,
        server: String,
        tool: String,
        arguments: Map<String, Value>,
        reply: tokio::sync::oneshot::Sender<Answer>,
    ) {
        let connections = Arc::clone(&self.connections);
        let Some(runtime) = self.runtime() else {
            let _ = reply.send(Answer::refused("SozoIDE could not start its MCP runtime"));
            return;
        };
        runtime.spawn(async move {
            let peer = connections
                .lock()
                .await
                .get(&server)
                .map(|connection| connection.peer().clone());
            let answer = match peer {
                None => Answer::refused(format!("The server {server} is not connected")),
                Some(peer) => match client::call(&peer, &tool, arguments).await {
                    Ok(text) => Answer::done(text),
                    Err(why) => Answer::refused(why),
                },
            };
            let _ = reply.send(answer);
        });
    }

    /// Turns the bridge on (it listens) or off (Stop: every connection cut).
    pub fn listen(&mut self, on: bool) -> Result<(), String> {
        if !on {
            if let Some(bridge) = &mut self.bridge {
                bridge.stop();
            }
            self.incoming = None;
            self.on = false;
            return Ok(());
        }
        let (sender, receiver) = channel();
        #[cfg(test)]
        {
            self.test_sender = Some(sender.clone());
        }
        let handle = self
            .runtime()
            .map(|runtime| runtime.handle().clone())
            .ok_or("SozoIDE could not start its MCP runtime")?;
        if let Some(bridge) = &mut self.bridge {
            bridge
                .listen(&handle, sender)
                .map_err(|error| error.to_string())?;
        }
        self.incoming = Some(receiver);
        self.on = true;
        Ok(())
    }

    /// The requests that came over the bridge since the last tick.
    pub fn take_incoming(&mut self) -> Vec<Incoming> {
        let Some(receiver) = &self.incoming else {
            return Vec::new();
        };
        let mut taken = Vec::new();
        loop {
            match receiver.try_recv() {
                Ok(incoming) => taken.push(incoming),
                Err(TryRecvError::Empty) => return taken,
                Err(TryRecvError::Disconnected) => {
                    self.incoming = None;
                    return taken;
                }
            }
        }
    }

    /// What the servers said since the last tick.
    pub fn take_events(&mut self) {
        while let Ok(event) = self.events.try_recv() {
            match event {
                client::Event::Tools(name, tools) => {
                    if let Some(server) = self
                        .servers
                        .iter_mut()
                        .find(|server| server.config.name == name)
                    {
                        server.state = ServerState::Ready;
                        server.tools = tools;
                    }
                }
                client::Event::Failed(name, why) => {
                    if let Some(server) = self
                        .servers
                        .iter_mut()
                        .find(|server| server.config.name == name)
                    {
                        server.state = ServerState::Failed(why);
                        server.tools.clear();
                    }
                }
                client::Event::Closed(name) => {
                    if let Some(server) = self
                        .servers
                        .iter_mut()
                        .find(|server| server.config.name == name)
                    {
                        server.state = ServerState::Off;
                        server.tools.clear();
                    }
                }
            }
        }
    }
}

impl App {
    /// What arrived for the MCP layer: the servers' news and the AI CLIs' requests.
    pub(super) fn tick_mcp(&mut self) {
        self.mcp.take_events();
        for incoming in self.mcp.take_incoming() {
            self.answer_agent(incoming);
        }
        if self.mcp.consent.is_none() {
            self.mcp.consent = self.mcp.queue.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    use super::*;
    use crate::mcp::bridge::Ask;

    #[test]
    fn mcp_requests_never_block_a_key() {
        let project = tempfile::tempdir().unwrap();
        let mut app = App::new(project.path().to_path_buf()).unwrap();
        app.trust = Some(true);
        app.turn_agents(true);
        // A request that waits for the user, and a server that never answers.
        let sender = app.mcp.test_sender.clone().unwrap();
        let (reply, mut answer) = tokio::sync::oneshot::channel();
        sender
            .send(Incoming {
                ask: Ask::Call {
                    tool: "build".into(),
                    arguments: Map::new(),
                    client: "cli".into(),
                    role: None,
                },
                reply,
            })
            .unwrap();
        app.mcp.servers.push(ServerView {
            config: client::Config {
                name: "silent".into(),
                command: if cfg!(windows) {
                    "cmd".into()
                } else {
                    "sleep".into()
                },
                args: if cfg!(windows) {
                    vec!["/C".into(), "pause".into()]
                } else {
                    vec!["60".into()]
                },
                project: false,
            },
            state: ServerState::Off,
            tools: Vec::new(),
        });
        app.mcp.toggle(0, project.path());
        let started = Instant::now();
        for _ in 0..50 {
            app.tick();
            app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the keys waited for the MCP layer"
        );
        assert!(app.mcp.consent.is_some(), "the request waits on screen");
        assert!(answer.try_recv().is_err(), "nothing ran without Enter");
        assert_eq!(app.mcp.servers[0].state, ServerState::Starting);
    }
}
