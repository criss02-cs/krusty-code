//! L'app e i server LSP: documenti aperti e modificati, eventi, uscita.
//!
//! Il [`Manager`] gira sul suo runtime tokio; qui si usa senza mai attendere.
//! Gli eventi dei server arrivano da una `Subscription`, le risposte da
//! attendere (`initialize`, richieste) diventano `Task::perform`.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use editor_core::workspace::find_root;
use editor_core::{AppliedTxn, DocId};
use editor_lsp::lsp_types::{InitializeResult, PublishDiagnosticsParams};
use editor_lsp::manager::Start;
use editor_lsp::{Event, Manager, ServerEvent, ServerId, Status};
use editor_lsp::{shell_env, uri};
use iced::futures::Stream;
use iced::{Subscription, Task};
use serde_json::Value;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::{App, Message, diagnostics};

/// The receiver of the servers' events, handed once to the subscription.
#[derive(Clone)]
pub struct Events(Arc<Mutex<Option<UnboundedReceiver<ServerEvent>>>>);

impl Hash for Events {
    fn hash<H: Hasher>(&self, state: &mut H) {
        // One subscription for the whole life of the app.
        "lsp-events".hash(state);
    }
}

pub struct Lsp {
    /// None if the runtime could not start: the editor works without LSP.
    manager: Option<Manager>,
    events: Events,
    /// The shell was asked for the `PATH`: no server starts until it
    /// answers.
    waiting_path: bool,
    /// What each document was opened as on the servers (to see "save as"
    /// and a language that changes).
    paths: HashMap<DocId, (Option<PathBuf>, Option<&'static str>)>,
    /// The folder whose servers were started when it was opened.
    prepared: Option<PathBuf>,
    /// Work in progress (`$/progress`) of each server, oldest first.
    progress: HashMap<ServerId, Vec<(String, Progress)>>,
}

#[derive(Debug, Clone, Default)]
struct Progress {
    title: String,
    message: Option<String>,
    percentage: Option<u64>,
}

impl Progress {
    fn text(&self) -> String {
        let mut out = self.title.clone();
        if let Some(m) = &self.message {
            out = format!("{out} {m}");
        }
        if let Some(p) = self.percentage {
            out = format!("{out} {p}%");
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Ready,
    /// Starting, indexing...
    Busy,
    Down,
}

/// What the status bar shows about the active document's server.
pub struct ServerStatus {
    pub state: State,
    pub text: String,
    /// The server stopped on its own: the bar offers to restart it.
    pub restart: Option<ServerId>,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Event(ServerEvent),
    /// Boxed: `InitializeResult` is large.
    Started(
        ServerId,
        u64,
        Box<Result<InitializeResult, editor_lsp::Error>>,
    ),
    Restart(ServerId),
    /// The `PATH` of the login shell, if it could be read.
    ShellPath(Option<String>),
}

impl Lsp {
    pub fn new() -> Self {
        let mut manager = Manager::new()
            .inspect_err(|e| tracing::error!("LSP non disponibile: {e}"))
            .ok();
        let receiver = manager.as_mut().and_then(Manager::take_events);
        Self {
            manager,
            events: Events(Arc::new(Mutex::new(receiver))),
            waiting_path: false,
            paths: HashMap::new(),
            prepared: None,
            progress: HashMap::new(),
        }
    }

    /// `sync_lsp` decides again whether the document has a server.
    pub fn forget(&mut self, id: DocId) {
        self.paths.remove(&id);
    }

    pub fn manager(&self) -> Option<&Manager> {
        self.manager.as_ref()
    }

    pub fn manager_mut(&mut self) -> Option<&mut Manager> {
        self.manager.as_mut()
    }

    /// Cancels request `id` sent to `server` (`$/cancelRequest`).
    pub fn cancel(&self, server: ServerId, id: i64) {
        if let Some(client) = self
            .manager()
            .and_then(|m| m.server(server))
            .and_then(|s| s.client())
        {
            client.cancel(id);
        }
    }

    /// The state of `doc`'s server, if it has one.
    pub fn status(&self, doc: DocId) -> Option<ServerStatus> {
        let server = self.manager.as_ref()?.server_of(doc)?;
        let name = &server.config.name;
        let state = match &server.status {
            Status::Starting => State::Busy,
            Status::Running if self.progress.get(&server.id).is_some_and(|p| !p.is_empty()) => {
                State::Busy
            }
            Status::Running => State::Ready,
            _ => State::Down,
        };
        let (text, restart) = match &server.status {
            Status::Starting => (format!("{name}: avvio…"), None),
            Status::Running => match self.progress.get(&server.id).and_then(|p| p.last()) {
                Some((_, p)) => (format!("{name}: {}", p.text()), None),
                None => (name.clone(), None),
            },
            Status::NotFound => (
                format!("{name} non trovato ({} nel PATH)", server.config.command),
                None,
            ),
            Status::Failed(why) => (format!("{name} si è fermato: {why}"), Some(server.id)),
            Status::Stopped => (format!("{name}: fermo"), Some(server.id)),
        };
        Some(ServerStatus {
            text,
            state,
            restart,
        })
    }

    fn progress(&mut self, server: ServerId, params: &Value) {
        let token = match &params["token"] {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        let value = &params["value"];
        let list = self.progress.entry(server).or_default();
        let text = |key: &str| value[key].as_str().map(str::to_owned);
        match value["kind"].as_str() {
            Some("begin") => {
                list.retain(|(t, _)| *t != token);
                list.push((
                    token,
                    Progress {
                        title: text("title").unwrap_or_default(),
                        message: text("message"),
                        percentage: value["percentage"].as_u64(),
                    },
                ));
            }
            Some("report") => {
                if let Some((_, p)) = list.iter_mut().find(|(t, _)| *t == token) {
                    if let Some(m) = text("message") {
                        p.message = Some(m);
                    }
                    if let Some(pct) = value["percentage"].as_u64() {
                        p.percentage = Some(pct);
                    }
                }
            }
            Some("end") => list.retain(|(t, _)| *t != token),
            _ => {}
        }
    }

    pub fn subscription(&self) -> Subscription<Message> {
        Subscription::run_with(self.events.clone(), stream)
    }
}

fn stream(events: &Events) -> impl Stream<Item = Message> + use<> {
    let receiver = events.0.lock().ok().and_then(|mut r| r.take());
    iced::futures::stream::unfold(receiver, |receiver| async move {
        let mut receiver = receiver?;
        let event = receiver.recv().await?;
        Some((Message::Lsp(Msg::Event(event)), Some(receiver)))
    })
}

fn started(start: Start) -> Task<Message> {
    let (server, process) = (start.server, start.process);
    Task::perform(start.init, move |result| {
        Message::Lsp(Msg::Started(server, process, Box::new(result)))
    })
}

impl App {
    pub(crate) fn lsp_changed(&mut self, id: DocId, changes: &[AppliedTxn]) {
        if let Some(manager) = &mut self.lsp.manager {
            manager.changed(id, changes);
        }
    }

    /// At the start: started from the Finder the app has only the system's
    /// `PATH`, so it asks the shell for the user's.
    pub(crate) fn load_shell_path(&mut self) -> Task<Message> {
        let Some(manager) = self.lsp.manager.as_ref().filter(|_| shell_env::needed()) else {
            return Task::none();
        };
        self.lsp.waiting_path = true;
        Task::perform(manager.shell_path(), |path| {
            Message::Lsp(Msg::ShellPath(path))
        })
    }

    /// Attaches documents with a (new) file to their server, detaches the
    /// closed ones.
    pub(crate) fn sync_lsp(&mut self) -> Task<Message> {
        if self.lsp.waiting_path {
            return Task::none();
        }
        let Some(manager) = &mut self.lsp.manager else {
            return Task::none();
        };
        let ws = &self.ws;
        self.lsp.paths.retain(|id, _| {
            let open = ws.get(*id).is_some();
            if !open {
                manager.close(*id);
            }
            open
        });
        let mut tasks = Vec::new();
        for id in ws.ids() {
            let Some(doc) = ws.get(id) else { continue };
            let path = doc.buffer().path();
            let language = path
                .filter(|_| !self.huge.contains(id))
                .and_then(|_| crate::doc_language(doc))
                .map(|c| c.name);
            if self
                .lsp
                .paths
                .get(&id)
                .is_some_and(|(p, l)| p.as_deref() == path && *l == language)
            {
                continue;
            }
            self.lsp
                .paths
                .insert(id, (path.map(Path::to_path_buf), language));
            match (path, language) {
                (Some(path), Some(language)) => {
                    // No folder open: the file's own project.
                    let root = ws.root().map_or_else(|| find_root(path), Path::to_path_buf);
                    if let Some(start) = manager.open(id, path, language, doc.rope(), &root) {
                        tasks.push(started(start));
                    }
                }
                _ => manager.close(id),
            }
        }
        if let Some(root) = ws.root() {
            // A folder just opened: the servers of its kind of project start
            // now, not with the first file.
            if self.lsp.prepared.as_deref() != Some(root) {
                self.lsp.prepared = Some(root.to_path_buf());
                for language in editor_project::kind::languages(root) {
                    if let Some(start) = manager.prepare(language, root) {
                        tracing::info!("progetto {language}: avvio del server");
                        tasks.push(started(start));
                    }
                }
            }
            manager.stop_unused(root);
        }
        self.diagnostics
            .retain_docs(|id| ws.get(id).is_some() && manager.server_of(id).is_some());
        Task::batch(tasks)
    }

    pub(crate) fn lsp_saved(&mut self, id: DocId) {
        if let Some(manager) = &mut self.lsp.manager {
            manager.saved(id);
        }
    }

    pub(crate) fn lsp_message(&mut self, msg: Msg) -> Task<Message> {
        let Some(manager) = &mut self.lsp.manager else {
            return Task::none();
        };
        match msg {
            // The documents are attached by `sync_lsp`, after this message.
            Msg::ShellPath(path) => {
                self.lsp.waiting_path = false;
                match path {
                    Some(path) => manager.set_path(path),
                    None => {
                        self.notice = Some(
                            "PATH della shell non disponibile: qualche server potrebbe mancare"
                                .to_owned(),
                        );
                    }
                }
            }
            Msg::Started(server, process, result) => {
                manager.initialized(server, process, *result);
            }
            Msg::Restart(server) => {
                if let Some(start) = manager.restart(server) {
                    return started(start);
                }
            }
            Msg::Event(e) if manager.is_stale(e.server, e.process) => {}
            Msg::Event(ServerEvent { server, event, .. }) => match event {
                Event::Closed { expected, status } => {
                    manager.closed(server, expected, status);
                    self.lsp.progress.remove(&server);
                    self.diagnostics.server_closed(server);
                }
                Event::Notification { method, params } => match method.as_str() {
                    "window/showMessage" => {
                        // Only errors and warnings (type 1, 2): the rest is chatter.
                        let important = params["type"].as_u64().is_some_and(|t| t <= 2);
                        if let (true, Some(text)) = (important, params["message"].as_str()) {
                            let name = manager
                                .server(server)
                                .map_or("", |s| s.config.name.as_str());
                            self.notice = Some(format!("{name}: {text}"));
                        }
                    }
                    "$/progress" => self.lsp.progress(server, &params),
                    "textDocument/publishDiagnostics" => {
                        let Ok(params) = serde_json::from_value::<PublishDiagnosticsParams>(params)
                        else {
                            return Task::none();
                        };
                        let Some(path) = uri::to_path(&params.uri) else {
                            return Task::none();
                        };
                        let target = manager.doc_at(server, &path).and_then(|doc| {
                            let (versions, encoding) = manager.versions(doc)?;
                            Some(diagnostics::Target {
                                doc,
                                versions,
                                encoding,
                            })
                        });
                        let encoding = manager.server(server).map(|s| s.encoding);
                        self.diagnostics.publish(
                            (server, encoding.unwrap_or_default()),
                            path,
                            target,
                            params.version,
                            params.diagnostics,
                        );
                    }
                    _ => {}
                },
            },
        }
        Task::none()
    }

    /// Shuts the servers down, then quits.
    pub(crate) fn quit(&mut self) -> Task<Message> {
        self.quitting = true;
        match &mut self.lsp.manager {
            Some(manager) => Task::future(manager.shutdown_all()).then(|()| iced::exit()),
            None => iced::exit(),
        }
    }
}
