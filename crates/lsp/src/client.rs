//! Una connessione JSON-RPC con un server: richieste con ID e una mappa dei
//! pending, notifiche, risposte alle richieste del server.
//!
//! Il [`Client`] si usa dal thread della UI senza mai attendere: inviare è un
//! `send` su un canale non limitato, una richiesta restituisce un future
//! (un `oneshot`) che va bene con qualsiasi executor. Il lavoro vero gira sul
//! runtime tokio indicato:
//! - writer: dal canale allo stdin del server, con il framing;
//! - reader: dallo stdout, smista risposte (ai pending), richieste del server
//!   (risposte subito, senza passare dalla UI) e notifiche (eventi);
//! - stderr: svuotato nel log (una pipe piena bloccherebbe il server).

use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::io;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use lsp_types::notification::Notification;
use lsp_types::request::Request;
use lsp_types::{InitializeParams, InitializeResult, InitializedParams, WorkspaceFolder};
use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader};
use tokio::process::{Child, Command};
use tokio::runtime::Handle;
use tokio::sync::{Notify, mpsc, oneshot, watch};

use crate::jsonrpc::{self, Incoming, METHOD_NOT_FOUND, ResponseError};
use crate::log::Log;
use crate::servers;
use crate::transport::{FrameReader, write_frame};

/// Identifies a server among the running ones (never reused).
pub type ServerId = u64;

/// Time given to the server to answer `shutdown`.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);

/// Time given to the process to end after `exit` (or after closing its
/// stdout); then it is killed.
const EXIT_TIMEOUT: Duration = Duration::from_secs(1);

/// Time given to the server to answer `initialize`.
const INIT_TIMEOUT: Duration = if cfg!(test) {
    Duration::from_millis(200)
} else {
    Duration::from_secs(60)
};

/// The server has other inlay hints, or semantic tokens: also passed on as
/// notifications.
pub const INLAY_HINT_REFRESH: &str = "workspace/inlayHint/refresh";
pub const SEMANTIC_TOKENS_REFRESH: &str = "workspace/semanticTokens/refresh";

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// The connection is closed (the server exited or crashed).
    ServerGone,
    Response(ResponseError),
    /// No answer in time (only for `initialize`).
    Timeout,
    /// The result did not have the expected shape.
    Decode(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ServerGone => f.write_str(t!("the server is not running")),
            Self::Timeout => f.write_str(t!("the server does not respond")),
            Self::Response(e) => f.write_str(&tf!("server error: {e}", e)),
            Self::Decode(e) => f.write_str(&tf!("invalid response: {e}", e)),
        }
    }
}

impl std::error::Error for Error {}

/// Something the UI must know about.
#[derive(Debug, Clone)]
pub enum Event {
    /// A notification from the server (`publishDiagnostics`, `$/progress`,
    /// `window/showMessage`...).
    Notification { method: String, params: Value },
    /// A request only the UI can answer (`workspace/applyEdit`), with
    /// [`Client::respond`].
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    /// The connection ended. `expected` after a shutdown we asked for;
    /// `status` is the exit status of the process, if there was one.
    Closed {
        expected: bool,
        status: Option<String>,
    },
}

#[derive(Debug, Clone)]
pub struct ServerEvent {
    pub server: ServerId,
    /// Which process of the server (see [`Options::process`]).
    pub process: u64,
    pub event: Event,
}

pub type EventSender = mpsc::UnboundedSender<ServerEvent>;

type LastLine = Arc<Mutex<Option<String>>>;

type Pending = HashMap<i64, oneshot::Sender<Result<Value, Error>>>;

struct Inner {
    id: ServerId,
    name: String,
    out: mpsc::UnboundedSender<Vec<u8>>,
    /// `None` once the connection is closed: new requests fail at once.
    pending: Mutex<Option<Pending>>,
    next_id: AtomicI64,
    shutting_down: AtomicBool,
    /// Told after `exit`: stop reading, and kill the process if it stays.
    stop: Notify,
    /// Closed when the connection (and the process) is over.
    gone: watch::Receiver<()>,
    log: Option<Log>,
    rt: Handle,
}

/// A handle to a server connection; clones share it.
#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

/// The settings of a server, which may change while it runs.
pub type SharedSettings = Arc<RwLock<Map<String, Value>>>;

/// What the client needs besides the byte streams.
#[derive(Clone)]
pub struct Options {
    pub id: ServerId,
    /// Grows at every restart of the server: the events of an older process
    /// may still arrive after the new one started.
    pub process: u64,
    /// For the log and messages ("rust-analyzer").
    pub name: String,
    /// Answer to `workspace/workspaceFolders`.
    pub folders: Vec<WorkspaceFolder>,
    /// Answers to `workspace/configuration`.
    pub settings: SharedSettings,
    pub events: EventSender,
    pub log: Option<Log>,
    pub rt: Handle,
}

impl Client {
    /// Starts `command` with piped stdio and connects to it.
    pub fn spawn(mut command: Command, opts: Options) -> io::Result<Self> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            // No console window for the server (the release build has none).
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        // `spawn` registers the child with the runtime's reactor.
        let mut child = {
            let _guard = opts.rt.enter();
            command.spawn()?
        };
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(io::Error::other(t!("server stdio not available")));
        };
        let last_err = Arc::new(Mutex::new(None));
        if let Some(stderr) = child.stderr.take() {
            let (log, name) = (opts.log.clone(), opts.name.clone());
            let last_err = last_err.clone();
            opts.rt.spawn(async move {
                let mut stderr = BufReader::new(stderr);
                let mut bytes = Vec::new();
                // Bytes, not `lines`: that stops at the first line that is
                // not UTF-8, and a closed pipe kills the server.
                while let Ok(1..) = stderr.read_until(b'\n', &mut bytes).await {
                    let line = String::from_utf8_lossy(&bytes).trim_end().to_owned();
                    bytes.clear();
                    if let Some(log) = &log {
                        log.write(&name, "err", &line);
                    }
                    if !line.trim().is_empty()
                        && let Ok(mut last) = last_err.lock()
                    {
                        *last = Some(line);
                    }
                }
            });
        }
        Ok(Self::start(stdout, stdin, Some((child, last_err)), opts))
    }

    /// Connects to a server over any byte streams (tests use in-memory pipes).
    pub fn connect<R, W>(reader: R, writer: W, opts: Options) -> Self
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        Self::start(reader, writer, None, opts)
    }

    /// `child`: the process and the last line of its stderr, for the
    /// message when it exits.
    fn start<R, W>(
        reader: R,
        mut writer: W,
        child: Option<(Child, LastLine)>,
        opts: Options,
    ) -> Self
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (out, mut out_rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let (alive, gone) = watch::channel(());
        let inner = Arc::new(Inner {
            id: opts.id,
            name: opts.name,
            out,
            pending: Mutex::new(Some(HashMap::new())),
            next_id: AtomicI64::new(1),
            shutting_down: AtomicBool::new(false),
            stop: Notify::new(),
            gone,
            log: opts.log,
            rt: opts.rt.clone(),
        });

        let log = inner.log.clone();
        let name = inner.name.clone();
        opts.rt.spawn(async move {
            while let Some(body) = out_rx.recv().await {
                if let Some(log) = &log {
                    log.traffic(&name, "-->", &body);
                }
                if write_frame(&mut writer, &body).await.is_err() {
                    break;
                }
            }
            // Dropping the writer closes the server's stdin.
        });

        let weak = Arc::downgrade(&inner);
        let (events, folders, settings) = (opts.events, opts.folders, opts.settings);
        let (id, name, log) = (inner.id, inner.name.clone(), inner.log.clone());
        let process = opts.process;
        let out = inner.out.clone();
        let (failed, failed_events) = (weak.clone(), events.clone());
        let reading = opts.rt.spawn(async move {
            // Dropped at the end of this task, however it ends.
            let _alive = alive;
            let mut reader = FrameReader::new(reader);
            loop {
                let read = tokio::select! {
                    read = reader.read() => read,
                    () = stopped(&weak) => break,
                };
                let body = match read {
                    Ok(Some(body)) => body,
                    Ok(None) => break,
                    Err(e) => {
                        if let Some(log) = &log {
                            log.write(&name, "!!", &tf!("read failed: {e}", e));
                        }
                        break;
                    }
                };
                if let Some(log) = &log {
                    log.traffic(&name, "<--", &body);
                }
                match Incoming::parse(&body) {
                    Ok(Incoming::Response { id, result }) => {
                        let sender = weak.upgrade().and_then(|inner| {
                            let mut pending = inner.pending.lock().ok()?;
                            pending.as_mut()?.remove(&id.as_i64()?)
                        });
                        if let Some(sender) = sender {
                            // The receiver may be gone: nobody waits anymore.
                            let _ = sender.send(result.map_err(Error::Response));
                        }
                    }
                    Ok(Incoming::Request {
                        id: req_id,
                        method,
                        params,
                    }) if method == "workspace/applyEdit" => {
                        let _ = events.send(ServerEvent {
                            server: id,
                            process,
                            event: Event::Request {
                                id: req_id,
                                method,
                                params,
                            },
                        });
                    }
                    Ok(Incoming::Request {
                        id: req_id,
                        method,
                        params,
                    }) => {
                        let result = answer(&method, &params, &folders, &settings);
                        // Shown to the user like `window/showMessage`;
                        // registrations are kept by the manager (watched files).
                        let forwarded = match method.as_str() {
                            "window/showMessageRequest" => Some("window/showMessage"),
                            "client/registerCapability" => Some("client/registerCapability"),
                            "client/unregisterCapability" => Some("client/unregisterCapability"),
                            INLAY_HINT_REFRESH => Some(INLAY_HINT_REFRESH),
                            SEMANTIC_TOKENS_REFRESH => Some(SEMANTIC_TOKENS_REFRESH),
                            _ => None,
                        };
                        if let Some(method) = forwarded {
                            let _ = events.send(ServerEvent {
                                server: id,
                                process,
                                event: Event::Notification {
                                    method: method.to_owned(),
                                    params,
                                },
                            });
                        }
                        let _ = out.send(jsonrpc::response(&req_id, &result));
                    }
                    Ok(Incoming::Notification { method, params }) => {
                        if let Some(log) = &log
                            && method == "window/logMessage"
                            && let Some(text) = params["message"].as_str()
                        {
                            log.write(&name, "log", text);
                        }
                        let _ = events.send(ServerEvent {
                            server: id,
                            process,
                            event: Event::Notification { method, params },
                        });
                    }
                    Err(e) => {
                        if let Some(log) = &log {
                            log.write(&name, "!!", &tf!("invalid message: {e}", e));
                        }
                    }
                }
            }
            let expected = match weak.upgrade() {
                Some(inner) => {
                    inner.close();
                    inner.shutting_down.load(Ordering::SeqCst)
                }
                None => true,
            };
            let status = match child {
                Some((child, last_err)) => {
                    let status = wait(child).await;
                    // Give the stderr task a moment to read the last lines.
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    let last = last_err.lock().ok().and_then(|l| l.clone());
                    Some(match last {
                        Some(line) => format!("{status}: {line}"),
                        None => status,
                    })
                }
                None => None,
            };
            if let Some(log) = &log {
                log.write(
                    &name,
                    "!!",
                    &tf!(
                        "connection closed ({status})",
                        status = format!("{:?}", status)
                    ),
                );
            }
            let _ = events.send(ServerEvent {
                server: id,
                process,
                event: Event::Closed { expected, status },
            });
        });
        // The panic of a task is silent: without this the server would look
        // alive for ever. (Its process is killed: the task owned it.)
        opts.rt.spawn(async move {
            if reading.await.is_err_and(|e| e.is_panic()) {
                if let Some(inner) = failed.upgrade() {
                    inner.close();
                }
                let _ = failed_events.send(ServerEvent {
                    server: id,
                    process,
                    event: Event::Closed {
                        expected: false,
                        status: Some(t!("internal error of the editor").to_owned()),
                    },
                });
            }
        });

        Self { inner }
    }

    pub fn id(&self) -> ServerId {
        self.inner.id
    }

    pub fn name(&self) -> &str {
        &self.inner.name
    }

    /// Sends a request; returns its id (for `$/cancelRequest`) and its result.
    pub fn request_raw(
        &self,
        method: &str,
        params: Value,
    ) -> (
        i64,
        impl Future<Output = Result<Value, Error>> + Send + 'static + use<>,
    ) {
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        let registered = match self.inner.pending.lock() {
            Ok(mut pending) => pending.as_mut().map(|p| p.insert(id, tx)).is_some(),
            Err(_) => false,
        };
        if registered
            && self
                .inner
                .out
                .send(jsonrpc::request(id, method, &params))
                .is_err()
        {
            self.inner.forget(id);
        }
        // A dropped sender (connection closed) means the server is gone.
        (
            id,
            async move { rx.await.unwrap_or(Err(Error::ServerGone)) },
        )
    }

    pub fn request<R: Request>(
        &self,
        params: R::Params,
    ) -> (
        i64,
        impl Future<Output = Result<R::Result, Error>> + Send + 'static + use<R>,
    ) {
        let params = serde_json::to_value(params).unwrap_or(Value::Null);
        let (id, result) = self.request_raw(R::METHOD, params);
        (id, async move {
            let value = result.await?;
            serde_json::from_value(value).map_err(|e| Error::Decode(e.to_string()))
        })
    }

    pub fn notify_raw(&self, method: &str, params: Value) {
        // Closed: the `Closed` event already told the UI.
        let _ = self.inner.out.send(jsonrpc::notification(method, &params));
    }

    pub fn notify<N: Notification>(&self, params: N::Params) {
        let params = serde_json::to_value(params).unwrap_or(Value::Null);
        self.notify_raw(N::METHOD, params);
    }

    /// Answers request `id` of the server (see [`Event::Request`]).
    pub fn respond(&self, id: &Value, result: Value) {
        let _ = self.inner.out.send(jsonrpc::response(id, &Ok(result)));
    }

    /// Asks the server to drop request `id`; its answer, if any, is ignored.
    pub fn cancel(&self, id: i64) {
        self.inner.forget(id);
        self.notify_raw("$/cancelRequest", json!({ "id": id }));
    }

    /// `initialize`, then `initialized` once the server answered.
    pub fn initialize(
        &self,
        params: InitializeParams,
    ) -> impl Future<Output = Result<InitializeResult, Error>> + Send + 'static + use<> {
        let (_, result) = self.request::<lsp_types::request::Initialize>(params);
        let this = self.clone();
        // On our runtime: the timer needs it.
        let result = self
            .inner
            .rt
            .spawn(async move { tokio::time::timeout(INIT_TIMEOUT, result).await });
        async move {
            let result = match result.await {
                Ok(Ok(result)) => result?,
                Ok(Err(_)) => return Err(Error::Timeout),
                Err(_) => return Err(Error::ServerGone),
            };
            this.notify::<lsp_types::notification::Initialized>(InitializedParams {});
            Ok(result)
        }
    }

    /// `shutdown` (with a timeout), then `exit`, and waits for the end of
    /// the process, which is killed if it does not come. Runs on the client's
    /// runtime, so it can be awaited from any executor.
    pub fn shutdown(&self) -> impl Future<Output = ()> + Send + 'static + use<> {
        self.inner.shutting_down.store(true, Ordering::SeqCst);
        let this = self.clone();
        let task = self.inner.rt.spawn(async move {
            let (_, result) = this.request_raw("shutdown", Value::Null);
            let _ = tokio::time::timeout(SHUTDOWN_TIMEOUT, result).await;
            this.notify_raw("exit", Value::Null);
            this.inner.stop.notify_one();
            // An error: its sender is gone, the reader task is over.
            let mut gone = this.inner.gone.clone();
            while gone.changed().await.is_ok() {}
        });
        async move {
            let _ = task.await;
        }
    }
}

impl Inner {
    fn forget(&self, id: i64) {
        if let Ok(mut pending) = self.pending.lock()
            && let Some(pending) = pending.as_mut()
        {
            pending.remove(&id);
        }
    }

    /// Fails every pending request (their senders are dropped).
    fn close(&self) {
        if let Ok(mut pending) = self.pending.lock() {
            *pending = None;
        }
    }
}

/// Completes when the client was told to stop; never without a client.
async fn stopped(client: &std::sync::Weak<Inner>) {
    match client.upgrade() {
        Some(inner) => inner.stop.notified().await,
        None => std::future::pending().await,
    }
}

/// The exit status of a server whose stdout closed; killed if it does not
/// exit on its own.
async fn wait(mut child: Child) -> String {
    let status = match tokio::time::timeout(EXIT_TIMEOUT, child.wait()).await {
        Ok(status) => status,
        Err(_) => {
            let _ = child.kill().await;
            child.wait().await
        }
    };
    match status {
        Ok(s) => s.to_string(),
        Err(e) => e.to_string(),
    }
}

/// Answers a request from the server that does not concern the documents.
/// We declare no capability that needs
/// more than this; an unanswered request could block the server.
fn answer(
    method: &str,
    params: &Value,
    folders: &[WorkspaceFolder],
    settings: &SharedSettings,
) -> Result<Value, ResponseError> {
    match method {
        #[cfg(test)]
        "test/panic" => panic!("prova"),
        // One setting per item asked, null (the default) if we have none.
        "workspace/configuration" => {
            let items = params["items"].as_array().into_iter().flatten();
            let settings = settings.read().map(|s| s.clone()).unwrap_or_default();
            Ok(items
                .map(|item| servers::section(&settings, item["section"].as_str()))
                .collect())
        }
        "window/workDoneProgress/create"
        | INLAY_HINT_REFRESH
        | SEMANTIC_TOKENS_REFRESH
        | "client/registerCapability"
        | "client/unregisterCapability"
        | "window/showMessageRequest" => Ok(Value::Null),
        "workspace/workspaceFolders" => Ok(serde_json::to_value(folders).unwrap_or(Value::Null)),
        _ => Err(ResponseError {
            code: METHOD_NOT_FOUND,
            message: tf!("unsupported method: {method}", method),
            data: None,
        }),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use tokio::io::{DuplexStream, WriteHalf};

    use super::*;

    /// The other end of a [`Client::connect`]: a fake server driven by the test.
    pub(crate) struct FakeServer {
        reader: FrameReader<tokio::io::ReadHalf<DuplexStream>>,
        writer: WriteHalf<DuplexStream>,
    }

    impl FakeServer {
        pub(crate) async fn recv(&mut self) -> Incoming {
            let body = self.reader.read().await.unwrap().expect("message");
            Incoming::parse(&body).unwrap()
        }

        /// The next message, which must be a notification of `method`.
        pub(crate) async fn notification(&mut self, method: &str) -> Value {
            match self.recv().await {
                Incoming::Notification { method: m, params } if m == method => params,
                other => panic!("expected {method}, got {other:?}"),
            }
        }

        /// The next message, which must be a request of `method`.
        pub(crate) async fn request(&mut self, method: &str) -> (Value, Value) {
            match self.recv().await {
                Incoming::Request {
                    id,
                    method: m,
                    params,
                } if m == method => (id, params),
                other => panic!("expected request {method}, got {other:?}"),
            }
        }

        pub(crate) async fn send(&mut self, v: Value) {
            write_frame(&mut self.writer, &serde_json::to_vec(&v).unwrap())
                .await
                .unwrap();
        }

        pub(crate) async fn reply(&mut self, id: Value, result: Value) {
            self.send(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
                .await;
        }
    }

    pub(crate) fn pair() -> (Client, FakeServer, mpsc::UnboundedReceiver<ServerEvent>) {
        let (client_end, server_end) = tokio::io::duplex(4096);
        let (r, w) = tokio::io::split(client_end);
        let (events, rx) = mpsc::unbounded_channel();
        let client = Client::connect(
            r,
            w,
            Options {
                id: 7,
                process: 1,
                name: "finto".into(),
                folders: Vec::new(),
                settings: Arc::new(RwLock::new(Map::from_iter([(
                    "rust-analyzer".to_owned(),
                    json!({ "check": { "command": "clippy" } }),
                )]))),
                events,
                log: None,
                rt: Handle::current(),
            },
        );
        let (sr, sw) = tokio::io::split(server_end);
        let server = FakeServer {
            reader: FrameReader::new(sr),
            writer: sw,
        };
        (client, server, rx)
    }

    #[tokio::test]
    async fn initialize_then_initialized() {
        let (client, mut server, _events) = pair();
        let init = tokio::spawn(client.initialize(InitializeParams::default()));
        let (id, _) = server.request("initialize").await;
        server
            .reply(
                id,
                json!({ "capabilities": { "positionEncoding": "utf-8", "hoverProvider": true } }),
            )
            .await;
        server.notification("initialized").await;
        let result = init.await.unwrap().unwrap();
        assert_eq!(
            result.capabilities.position_encoding,
            Some(lsp_types::PositionEncodingKind::UTF8)
        );
    }

    #[tokio::test]
    async fn responses_out_of_order_reach_their_requests() {
        let (client, mut server, _events) = pair();
        let (_, a) = client.request_raw("a", json!(1));
        let (_, b) = client.request_raw("b", json!(2));
        let (id_a, _) = server.request("a").await;
        let (id_b, _) = server.request("b").await;
        server.reply(id_b, json!("B")).await;
        server
            .send(json!({ "jsonrpc": "2.0", "id": id_a, "error": { "code": -1, "message": "no" } }))
            .await;
        assert_eq!(b.await, Ok(json!("B")));
        assert!(matches!(a.await, Err(Error::Response(e)) if e.message == "no"));
    }

    #[tokio::test]
    async fn requests_from_the_server_are_answered() {
        let (_client, mut server, mut events) = pair();
        let ask = |id: i64, method: &str, params: Value| json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        server
            .send(ask(
                1,
                "workspace/configuration",
                json!({ "items": [{ "section": "rust-analyzer.check" }, { "section": "x" }] }),
            ))
            .await;
        server
            .send(ask(
                2,
                "window/workDoneProgress/create",
                json!({ "token": "t" }),
            ))
            .await;
        server
            .send(ask(
                3,
                "client/registerCapability",
                json!({ "registrations": [] }),
            ))
            .await;
        server.send(ask(4, "x/sconosciuto", Value::Null)).await;
        let mut answers = Vec::new();
        for _ in 0..4 {
            match server.recv().await {
                Incoming::Response { id, result } => answers.push((id, result)),
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(
            answers[0],
            (json!(1), Ok(json!([{ "command": "clippy" }, null])))
        );
        assert_eq!(answers[1], (json!(2), Ok(Value::Null)));
        assert_eq!(answers[2], (json!(3), Ok(Value::Null)));
        assert!(matches!(&answers[3].1, Err(e) if e.code == METHOD_NOT_FOUND));
        // Registrations go to the manager, notifications to the UI.
        let ev = events.recv().await.unwrap();
        assert!(
            matches!(ev.event, Event::Notification { method, .. } if method == "client/registerCapability")
        );
        server
            .send(json!({ "jsonrpc": "2.0", "method": "$/progress", "params": { "token": "t" } }))
            .await;
        let ev = events.recv().await.unwrap();
        assert_eq!(ev.server, 7);
        assert!(matches!(ev.event, Event::Notification { method, .. } if method == "$/progress"));
    }

    #[tokio::test]
    async fn cancel_sends_cancel_request_and_drops_the_answer() {
        let (client, mut server, _events) = pair();
        let (id, result) = client.request_raw("lento", Value::Null);
        let (req_id, _) = server.request("lento").await;
        client.cancel(id);
        let params = server.notification("$/cancelRequest").await;
        assert_eq!(params["id"], req_id);
        // A late answer is ignored; the future fails.
        server.reply(req_id, json!("tardi")).await;
        assert_eq!(result.await, Err(Error::ServerGone));
    }

    #[tokio::test]
    async fn refreshes_are_announced() {
        let (_client, mut server, mut events) = pair();
        for refresh in [INLAY_HINT_REFRESH, SEMANTIC_TOKENS_REFRESH] {
            let ask = json!({ "jsonrpc": "2.0", "id": 1, "method": refresh });
            server.send(ask).await;
            assert!(matches!(
                server.recv().await,
                Incoming::Response {
                    result: Ok(Value::Null),
                    ..
                }
            ));
            let event = events.recv().await.unwrap().event;
            assert!(matches!(event, Event::Notification { method, .. } if method == refresh));
        }
    }

    #[tokio::test]
    async fn a_crash_fails_pending_requests_and_is_reported() {
        let (client, mut server, mut events) = pair();
        let (_, result) = client.request_raw("a", Value::Null);
        server.request("a").await;
        drop(server);
        assert_eq!(result.await, Err(Error::ServerGone));
        let ev = events.recv().await.unwrap();
        assert!(matches!(
            ev.event,
            Event::Closed {
                expected: false,
                status: None
            }
        ));
        // Requests after the end fail at once.
        let (_, late) = client.request_raw("b", Value::Null);
        assert_eq!(late.await, Err(Error::ServerGone));
    }

    #[tokio::test]
    async fn a_panic_of_ours_closes_the_connection() {
        let (client, mut server, mut events) = pair();
        let (_, waiting) = client.request_raw("a", Value::Null);
        server
            .send(json!({ "jsonrpc": "2.0", "id": 1, "method": "test/panic" }))
            .await;
        let ev = events.recv().await.unwrap();
        assert!(matches!(
            ev.event,
            Event::Closed {
                expected: false,
                status: Some(_)
            }
        ));
        assert_eq!(waiting.await, Err(Error::ServerGone));
    }

    #[tokio::test]
    async fn initialize_does_not_wait_forever() {
        let (client, _server, _events) = pair();
        let result = client.initialize(InitializeParams::default()).await;
        assert_eq!(result.unwrap_err(), Error::Timeout);
    }

    #[tokio::test]
    async fn shutdown_then_exit_is_an_expected_close() {
        let (client, mut server, mut events) = pair();
        let done = tokio::spawn(client.shutdown());
        let (id, _) = server.request("shutdown").await;
        server.reply(id, Value::Null).await;
        server.notification("exit").await;
        done.await.unwrap();
        drop(server);
        let ev = events.recv().await.unwrap();
        assert!(matches!(ev.event, Event::Closed { expected: true, .. }));
    }
}
