//! The local bridge (TODO 7.1.5) between `sozo --mcp`, started by the AI CLI in a terminal of
//! SozoIDE, and the SozoIDE that is open: a Unix socket in a folder of this user created for
//! this run (`0700`, never one that was there) or, on Windows, a named pipe of a new random
//! name that only this machine reaches. Each run has a random token that only the SozoIDE
//! terminals get in their environment (`VARIABLE`): a connection that does not give it first
//! is closed. The token never goes to a log, a file or a message. Nothing listens until the
//! user turns the agents on for the folder, and Stop closes everything.

use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};

use super::MAX_LINE;

/// The variable of the terminals: `<socket or pipe>#<token>`.
pub const VARIABLE: &str = "SOZO_BRIDGE";
/// Requests at once and in a minute, from every client together.
const AT_ONCE: usize = 4;
const PER_MINUTE: usize = 60;
/// How long the token and then the request may each take, and the answer (the user may take a
/// while to answer).
const HELLO_TIME: Duration = Duration::from_secs(5);
const ANSWER_TIME: Duration = Duration::from_secs(15 * 60);

/// What a client asks.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum Ask {
    /// The tools of the servers of `mcp.toml` the app is connected to (gateway, 7.1.3).
    Tools,
    /// A tool, for the AI CLI `client` (the name it gave) and the role of its server.
    Call {
        tool: String,
        arguments: Map<String, Value>,
        client: String,
        role: Option<String>,
    },
}

/// A tool of another server, as `sozo --mcp` offers it again: `<server>__<tool>`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct External {
    pub name: String,
    pub description: String,
    pub schema: Map<String, Value>,
    /// The server says it only reads and stays closed (hints, never trusted alone).
    pub read_only: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Answer {
    pub ok: bool,
    pub text: String,
    #[serde(default)]
    pub tools: Vec<External>,
}

impl Answer {
    pub fn refused(text: impl Into<String>) -> Self {
        Self {
            ok: false,
            text: text.into(),
            tools: Vec::new(),
        }
    }
    pub fn done(text: impl Into<String>) -> Self {
        Self {
            ok: true,
            text: text.into(),
            tools: Vec::new(),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Hello {
    token: String,
}

/// Where the bridge is and its token. No `Debug`: the token is never printed.
#[derive(Clone, PartialEq)]
pub struct Endpoint {
    pub path: PathBuf,
    token: String,
}

impl Endpoint {
    /// From the value of `VARIABLE`.
    pub fn parse(value: &str) -> Option<Self> {
        let (path, token) = value.rsplit_once('#')?;
        (!path.is_empty() && token.len() == 64 && token.chars().all(|c| c.is_ascii_hexdigit()))
            .then(|| Self {
                path: PathBuf::from(path),
                token: token.to_owned(),
            })
    }

    pub fn value(&self) -> String {
        format!("{}#{}", self.path.display(), self.token)
    }
}

/// The value the terminals of this SozoIDE get, once the bridge is prepared.
static TERMINALS: OnceLock<String> = OnceLock::new();

/// What the terminals put in `VARIABLE`; none outside the app (they then remove it, so a
/// SozoIDE inside a SozoIDE terminal never hands on the outer one's).
pub fn terminal_value() -> Option<&'static str> {
    TERMINALS.get().map(String::as_str)
}

/// A request that came over the bridge, for the app to answer.
pub struct Incoming {
    pub ask: Ask,
    pub reply: tokio::sync::oneshot::Sender<Answer>,
}

/// The bridge of this run of SozoIDE: prepared at start, listening only while the agents are
/// on, removed when SozoIDE ends.
pub struct Bridge {
    pub endpoint: Endpoint,
    folder: Option<PathBuf>,
    tasks: Arc<Mutex<Vec<tokio::task::AbortHandle>>>,
    pub listening: bool,
}

/// 64 hexadecimal characters from the system's random source.
fn random_hex() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

impl Bridge {
    /// A new folder of this user, and a token; the terminals started from now on get both.
    /// The folder is in `XDG_RUNTIME_DIR` or the temporary folder, not the cache folder: a
    /// socket's path has at most 104 bytes on macOS. A random name, `create_dir` and `0700`
    /// keep it this user's even in a shared `/tmp`.
    pub fn prepare() -> io::Result<Self> {
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|folder| folder.is_absolute())
            .unwrap_or_else(std::env::temp_dir);
        let bridge = Self::prepare_in(&base, &random_hex()[..16])?;
        let _ = TERMINALS.set(bridge.endpoint.value());
        Ok(bridge)
    }

    /// The same in `base`, with the folder `name`: it must not be there already.
    pub fn prepare_in(base: &Path, name: &str) -> io::Result<Self> {
        let token = random_hex();
        #[cfg(unix)]
        {
            use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
            let folder = base.join(format!("sozo-mcp-{name}"));
            // `create` fails when the folder is there: someone else's is never used.
            std::fs::DirBuilder::new().mode(0o700).create(&folder)?;
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700))?;
            Ok(Self {
                endpoint: Endpoint {
                    path: folder.join("s.sock"),
                    token,
                },
                folder: Some(folder),
                tasks: Arc::default(),
                listening: false,
            })
        }
        #[cfg(windows)]
        {
            let _ = base;
            Ok(Self {
                endpoint: Endpoint {
                    path: PathBuf::from(format!(r"\\.\pipe\sozo-mcp-{name}")),
                    token,
                },
                folder: None,
                tasks: Arc::default(),
                listening: false,
            })
        }
    }

    /// Starts listening on `runtime`; each request goes to `requests`.
    pub fn listen(
        &mut self,
        runtime: &tokio::runtime::Handle,
        requests: std::sync::mpsc::Sender<Incoming>,
    ) -> io::Result<()> {
        if self.listening {
            return Ok(());
        }
        let token = self.endpoint.token.clone();
        let limits = Arc::new(Limits::default());
        let tasks = Arc::clone(&self.tasks);
        #[cfg(unix)]
        let accept = {
            let _ = std::fs::remove_file(&self.endpoint.path);
            let _guard = runtime.enter();
            let listener = tokio::net::UnixListener::bind(&self.endpoint.path)?;
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(
                    &self.endpoint.path,
                    std::fs::Permissions::from_mode(0o600),
                )?;
            }
            runtime.spawn(async move {
                while let Ok((stream, _)) = listener.accept().await {
                    let handle = tokio::spawn(serve(
                        stream,
                        token.clone(),
                        requests.clone(),
                        Arc::clone(&limits),
                    ));
                    if let Ok(mut tasks) = tasks.lock() {
                        tasks.retain(|task| !task.is_finished());
                        tasks.push(handle.abort_handle());
                    }
                }
            })
        };
        #[cfg(windows)]
        let accept = {
            use tokio::net::windows::named_pipe::ServerOptions;
            let name = self.endpoint.path.clone();
            let _guard = runtime.enter();
            // The first instance fails when the name is taken: nobody else's pipe is used.
            let mut server = ServerOptions::new()
                .first_pipe_instance(true)
                .reject_remote_clients(true)
                .create(&name)?;
            runtime.spawn(async move {
                loop {
                    if server.connect().await.is_err() {
                        break;
                    }
                    let Ok(next) = ServerOptions::new()
                        .reject_remote_clients(true)
                        .create(&name)
                    else {
                        break;
                    };
                    let connected = std::mem::replace(&mut server, next);
                    let handle = tokio::spawn(serve(
                        connected,
                        token.clone(),
                        requests.clone(),
                        Arc::clone(&limits),
                    ));
                    if let Ok(mut tasks) = tasks.lock() {
                        tasks.retain(|task| !task.is_finished());
                        tasks.push(handle.abort_handle());
                    }
                }
            })
        };
        if let Ok(mut tasks) = self.tasks.lock() {
            tasks.push(accept.abort_handle());
        }
        self.listening = true;
        Ok(())
    }

    /// Stop: no more connections, the open ones cut, the socket gone.
    pub fn stop(&mut self) {
        if let Ok(mut tasks) = self.tasks.lock() {
            for task in tasks.drain(..) {
                task.abort();
            }
        }
        #[cfg(unix)]
        let _ = std::fs::remove_file(&self.endpoint.path);
        self.listening = false;
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.stop();
        if let Some(folder) = &self.folder {
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}

/// The requests in flight and the times of the last minute's.
#[derive(Default)]
struct Limits {
    at_once: AtomicUsize,
    recent: Mutex<Vec<Instant>>,
}

impl Limits {
    fn admit(&self) -> Result<(), &'static str> {
        let mut recent = self.recent.lock().map_err(|_| "Refused: SozoIDE is busy")?;
        let now = Instant::now();
        recent.retain(|time| now.duration_since(*time) < Duration::from_secs(60));
        if recent.len() >= PER_MINUTE {
            return Err("Refused: over 60 requests in a minute");
        }
        if self.at_once.fetch_add(1, Ordering::SeqCst) >= AT_ONCE {
            self.at_once.fetch_sub(1, Ordering::SeqCst);
            return Err("Refused: 4 requests are already waiting in SozoIDE");
        }
        recent.push(now);
        Ok(())
    }
}

/// Whether `given` is `token`, in a time that does not depend on where they differ.
fn same(given: &str, token: &str) -> bool {
    given.len() == token.len()
        && given
            .bytes()
            .zip(token.bytes())
            .fold(0, |difference, (a, b)| difference | (a ^ b))
            == 0
}

/// One line of at most `MAX_LINE` bytes; none at the end or past the limit.
async fn line<R: AsyncRead + Unpin>(reader: &mut BufReader<R>) -> Option<String> {
    let mut bytes = Vec::new();
    let read = (&mut *reader)
        .take(MAX_LINE as u64 + 1)
        .read_until(b'\n', &mut bytes)
        .await
        .ok()?;
    if read == 0 || bytes.len() > MAX_LINE || bytes.last() != Some(&b'\n') {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// One connection: the token first, then one request and its answer.
async fn serve<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    token: String,
    requests: std::sync::mpsc::Sender<Incoming>,
    limits: Arc<Limits>,
) {
    let (reader, mut writer) = tokio::io::split(stream);
    let mut reader = BufReader::new(reader);
    let Ok(Some(hello)) = tokio::time::timeout(HELLO_TIME, line(&mut reader)).await else {
        return;
    };
    let Ok(hello) = serde_json::from_str::<Hello>(&hello) else {
        return;
    };
    if !same(&hello.token, &token) {
        return;
    }
    // A client with the token never keeps a connection open without asking (E.11).
    let Ok(Some(ask)) = tokio::time::timeout(HELLO_TIME, line(&mut reader)).await else {
        return;
    };
    let answer = match serde_json::from_str::<Ask>(&ask) {
        Err(_) => Answer::refused("Refused: not a request SozoIDE knows"),
        Ok(ask) => match limits.admit() {
            Err(why) => Answer::refused(why),
            Ok(()) => {
                let (reply, answer) = tokio::sync::oneshot::channel();
                let answer = if requests.send(Incoming { ask, reply }).is_err() {
                    Answer::refused("SozoIDE is closing")
                } else {
                    match tokio::time::timeout(ANSWER_TIME, answer).await {
                        Ok(Ok(answer)) => answer,
                        Ok(Err(_)) => Answer::refused("Stopped in SozoIDE"),
                        Err(_) => Answer::refused("No answer in SozoIDE within 15 minutes"),
                    }
                };
                limits.at_once.fetch_sub(1, Ordering::SeqCst);
                answer
            }
        },
    };
    if let Ok(mut text) = serde_json::to_string(&answer) {
        text.push('\n');
        let _ = writer.write_all(text.as_bytes()).await;
        let _ = writer.flush().await;
    }
}

/// Asks the SozoIDE behind `endpoint`; the error says why it cannot.
pub async fn ask(endpoint: &Endpoint, ask: &Ask, limit: Duration) -> Result<Answer, String> {
    let closed = "SozoIDE is not open with the agents on for this folder (MCP panel, Alt+A)";
    #[cfg(unix)]
    let stream = tokio::net::UnixStream::connect(&endpoint.path)
        .await
        .map_err(|_| closed.to_owned())?;
    #[cfg(windows)]
    let stream = tokio::net::windows::named_pipe::ClientOptions::new()
        .open(&endpoint.path)
        .map_err(|_| closed.to_owned())?;
    exchange(stream, &endpoint.token, ask, limit).await
}

async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    token: &str,
    ask: &Ask,
    limit: Duration,
) -> Result<Answer, String> {
    let (reader, mut writer) = tokio::io::split(stream);
    let mut text = serde_json::to_string(&Hello {
        token: token.to_owned(),
    })
    .map_err(|error| error.to_string())?;
    text.push('\n');
    text.push_str(&serde_json::to_string(ask).map_err(|error| error.to_string())?);
    text.push('\n');
    writer
        .write_all(text.as_bytes())
        .await
        .map_err(|_| "The bridge to SozoIDE was cut".to_owned())?;
    let mut reader = BufReader::new(reader);
    match tokio::time::timeout(limit, line(&mut reader)).await {
        Ok(Some(answer)) => {
            serde_json::from_str(&answer).map_err(|_| "SozoIDE answered nonsense".to_owned())
        }
        Ok(None) => Err("SozoIDE closed the bridge (Stop, or the agents were turned off)".into()),
        Err(_) => Err("SozoIDE took too long to answer".into()),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap()
    }

    fn call() -> Ask {
        Ask::Call {
            tool: "write_file".into(),
            arguments: Map::new(),
            client: "test".into(),
            role: None,
        }
    }

    /// A bridge that answers every request with `ok`, on its own thread.
    fn answering(bridge: &mut Bridge, runtime: &tokio::runtime::Runtime) {
        let (sender, receiver) = std::sync::mpsc::channel::<Incoming>();
        bridge.listen(runtime.handle(), sender).unwrap();
        std::thread::spawn(move || {
            for incoming in receiver {
                let _ = incoming.reply.send(Answer::done("ok"));
            }
        });
    }

    #[test]
    fn the_bridge_refuses_a_connection_without_the_session_token() {
        let runtime = runtime();
        let base = tempfile::tempdir().unwrap();
        let mut bridge = Bridge::prepare_in(base.path(), "token").unwrap();
        answering(&mut bridge, &runtime);
        let endpoint = bridge.endpoint.clone();
        let answer = runtime
            .block_on(ask(&endpoint, &call(), Duration::from_secs(5)))
            .unwrap();
        assert_eq!(answer, Answer::done("ok"));

        // A wrong token, an empty one, one a character short, garbage and a line far too long:
        // the bridge closes without a word.
        let hostile = |hello: Vec<u8>| {
            runtime.block_on(async {
                let mut stream = tokio::net::UnixStream::connect(&endpoint.path)
                    .await
                    .unwrap();
                let _ = stream.write_all(&hello).await;
                let _ = stream.write_all(b"{\"Tools\":null}\n\"Tools\"\n").await;
                let mut answer = Vec::new();
                let _ =
                    tokio::time::timeout(Duration::from_secs(6), stream.read_to_end(&mut answer))
                        .await;
                answer
            })
        };
        let wrong = Endpoint {
            path: endpoint.path.clone(),
            token: "0".repeat(64),
        };
        assert!(
            runtime
                .block_on(ask(&wrong, &call(), Duration::from_secs(5)))
                .is_err()
        );
        for hello in [
            b"{\"token\":\"\"}\n".to_vec(),
            format!("{{\"token\":\"{}\"}}\n", &endpoint.token[1..]).into_bytes(),
            b"\x00\xff garbage\n".to_vec(),
            vec![b'a'; MAX_LINE + 10],
            Vec::new(),
        ] {
            assert!(hostile(hello).is_empty());
        }
        // The token is not in what can be printed of the bridge.
        assert!(!format!("{:?}", endpoint.path).contains(&endpoint.token));
        assert!(Endpoint::parse(&endpoint.value()).is_some_and(|parsed| parsed == endpoint));
        for value in [
            "",
            "#",
            "/path#short",
            "/path#zz",
            &format!("#{}", endpoint.token),
        ] {
            assert!(Endpoint::parse(value).is_none(), "{value}");
        }
    }

    #[test]
    fn a_connection_with_the_token_and_no_request_is_closed() {
        let runtime = runtime();
        let base = tempfile::tempdir().unwrap();
        let mut bridge = Bridge::prepare_in(base.path(), "idle").unwrap();
        answering(&mut bridge, &runtime);
        let endpoint = bridge.endpoint.clone();
        let closed = runtime.block_on(async {
            let mut stream = tokio::net::UnixStream::connect(&endpoint.path)
                .await
                .unwrap();
            let hello = format!("{{\"token\":\"{}\"}}\n", endpoint.token);
            stream.write_all(hello.as_bytes()).await.unwrap();
            let mut answer = Vec::new();
            tokio::time::timeout(
                HELLO_TIME + Duration::from_secs(5),
                stream.read_to_end(&mut answer),
            )
            .await
            .is_ok_and(|read| read.is_ok() && answer.is_empty())
        });
        assert!(closed, "the bridge closes a connection that never asks");
    }

    #[test]
    fn the_bridge_folder_is_private_and_never_reused() {
        use std::os::unix::fs::PermissionsExt;
        let base = tempfile::tempdir().unwrap();
        let bridge = Bridge::prepare_in(base.path(), "same").unwrap();
        let folder = bridge.endpoint.path.parent().unwrap().to_path_buf();
        let mode = std::fs::metadata(&folder).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        // Someone's folder (or ours, from before) with the same name is never used.
        assert!(Bridge::prepare_in(base.path(), "same").is_err());
        std::fs::create_dir(base.path().join("sozo-mcp-planted")).unwrap();
        assert!(Bridge::prepare_in(base.path(), "planted").is_err());
        let other = Bridge::prepare_in(base.path(), "other").unwrap();
        assert_ne!(other.endpoint.token, bridge.endpoint.token);
        // Gone with SozoIDE.
        drop(bridge);
        assert!(!folder.exists());
    }

    #[test]
    fn stop_cuts_every_connection_and_refuses_pending_requests() {
        let runtime = runtime();
        let base = tempfile::tempdir().unwrap();
        let mut bridge = Bridge::prepare_in(base.path(), "stop").unwrap();
        // The app never answers: the request stays pending.
        let (sender, receiver) = std::sync::mpsc::channel::<Incoming>();
        bridge.listen(runtime.handle(), sender).unwrap();
        let endpoint = bridge.endpoint.clone();
        let pending = runtime.spawn({
            let endpoint = endpoint.clone();
            async move { ask(&endpoint, &call(), Duration::from_secs(30)).await }
        });
        let incoming = receiver.recv_timeout(Duration::from_secs(5)).unwrap();
        bridge.stop();
        // Cut at once, not left to wait for its own time.
        let answer = runtime
            .block_on(async { tokio::time::timeout(Duration::from_secs(5), pending).await })
            .expect("Stop cut the pending request at once")
            .unwrap();
        assert!(answer.is_err(), "the pending request is cut");
        drop(incoming);
        assert!(!endpoint.path.exists());
        assert!(
            runtime
                .block_on(ask(&endpoint, &call(), Duration::from_secs(5)))
                .is_err()
        );
    }

    #[test]
    fn requests_are_limited_at_once_and_per_minute() {
        let limits = Limits::default();
        for _ in 0..AT_ONCE {
            limits.admit().unwrap();
        }
        assert!(limits.admit().unwrap_err().contains("already waiting"));
        limits.at_once.store(0, Ordering::SeqCst);
        for _ in AT_ONCE..PER_MINUTE {
            limits.admit().unwrap();
            limits.at_once.store(0, Ordering::SeqCst);
        }
        assert!(limits.admit().unwrap_err().contains("60 requests"));
        assert!(same(&"a".repeat(64), &"a".repeat(64)));
        assert!(!same(&"a".repeat(63), &"a".repeat(64)));
        assert!(!same(&format!("{}b", "a".repeat(63)), &"a".repeat(64)));
    }
}
