//! I server in esecuzione e i documenti aperti su di essi.
//!
//! Il [`Manager`] vive nell'app (thread della UI) e non attende mai: avvia i
//! processi sul proprio runtime tokio, restituisce come future le risposte
//! da attendere (`initialize`, richieste) e manda gli eventi dei server su
//! un canale (vedi [`Manager::take_events`]). Un server per (configurazione,
//! radice del workspace), avviato all'apertura del primo file del suo
//! linguaggio. Un documento può averne altri accanto a quello del suo linguaggio
//! (Angular): ricevono lo stesso testo con le stesse versioni.

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use editor_core::ropey::Rope;
use editor_core::{AppliedTxn, DocId};
use lsp_types::notification::{
    DidChangeConfiguration, DidChangeTextDocument, DidCloseTextDocument, DidOpenTextDocument,
    DidSaveTextDocument,
};
use lsp_types::request::Request;
use lsp_types::{
    DidChangeConfigurationParams, DidChangeTextDocumentParams, DidChangeWatchedFilesParams,
    DidCloseTextDocumentParams, DidOpenTextDocumentParams, DidSaveTextDocumentParams,
    FileChangeType, FileEvent, FileOperationRegistrationOptions, InitializeParams,
    InitializeResult, ServerCapabilities, TextDocumentIdentifier, TextDocumentItem,
    TextDocumentPositionParams, Uri, VersionedTextDocumentIdentifier,
    WorkspaceFileOperationsServerCapabilities, WorkspaceFolder,
};
use serde_json::{Value, json};
use tokio::runtime::Runtime;
use tokio::sync::mpsc;

use crate::client::{self, Client, Error, EventSender, ServerEvent, ServerId, SharedSettings};
use crate::install;
use crate::log::Log;
use crate::position::{Encoding, to_lsp};
use crate::servers::{self, ServerConfig, ServerSettings};
use crate::shell_env;
use crate::sync::{SyncOptions, Versions, content_changes};
use crate::uri;
use crate::watch::Watchers;

pub type InitFuture = Pin<Box<dyn Future<Output = Result<InitializeResult, Error>> + Send>>;

/// A server to initialize: await the future, then call
/// [`Manager::initialized`] with its result.
pub struct Start {
    pub server: ServerId,
    pub process: u64,
    pub init: InitFuture,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Waiting for the answer to `initialize`.
    Starting,
    Running,
    /// The program is not installed (not in `PATH`).
    NotFound,
    /// It could not start, failed `initialize` or exited on its own.
    Failed(String),
    /// Shut down by us.
    Stopped,
}

pub struct Server {
    pub id: ServerId,
    pub config: Arc<ServerConfig>,
    pub root: PathBuf,
    pub status: Status,
    /// Which process of this server is the current one (see
    /// [`client::Options::process`]).
    pub process: u64,
    client: Option<Client>,
    settings: SharedSettings,
    /// Of the framework of its project.
    version: Option<String>,
    /// Given at the start: a change waits for the next one.
    init_options: Option<Value>,
    /// It could not start, and now it has other settings.
    try_again: bool,
    pub capabilities: Option<ServerCapabilities>,
    pub encoding: Encoding,
    sync: SyncOptions,
    /// Registered with `client/registerCapability`.
    watchers: Watchers,
}

impl Server {
    pub fn client(&self) -> Option<&Client> {
        self.client
            .as_ref()
            .filter(|_| self.status == Status::Running)
    }

    /// `workspace/didChangeConfiguration`: the server takes the settings
    /// from here, or asks for them again.
    fn send_settings(&self) {
        if let Some(client) = self.client()
            && let Ok(settings) = self.settings.read()
        {
            client.notify::<DidChangeConfiguration>(DidChangeConfigurationParams {
                settings: Value::Object(settings.clone()),
            });
        }
    }
}

struct Doc {
    /// The one of its language first, then the ones beside it.
    servers: Vec<ServerId>,
    /// The servers that were sent `didOpen`.
    opened: Vec<ServerId>,
    path: PathBuf,
    uri: Uri,
    language_id: String,
    /// The current text, for `didOpen` (also after a restart).
    text: Rope,
    /// Set once `didOpen` was sent; the same for every server.
    versions: Option<Versions>,
}

/// Where a request about a document goes.
pub struct DocTarget<'a> {
    pub client: &'a Client,
    pub uri: Uri,
    pub encoding: Encoding,
    /// The version the server has: answers refer to it.
    pub version: i32,
}

/// The requests sent for one question, to cancel them.
pub type Requests = Vec<(ServerId, i64)>;

/// A question to the servers of a document (see [`Manager::ask`]).
pub struct Asked<F> {
    pub requests: Requests,
    pub encoding: Encoding,
    pub answer: F,
}

/// Who answers first, when more than one server can.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum First {
    /// The server of the language, except in a template: there the ones
    /// beside it know more.
    Language,
    /// The ones beside it: they also see the templates that use a name.
    Beside,
}

/// How long a server is waited for when another one can answer: a project
/// may still be loading.
const PATIENCE: Duration = Duration::from_secs(20);

pub struct Manager {
    rt: Option<Runtime>,
    events: EventSender,
    receiver: Option<mpsc::UnboundedReceiver<ServerEvent>>,
    servers: Vec<Server>,
    docs: HashMap<DocId, Doc>,
    next_id: ServerId,
    log: Option<Log>,
    registry: Vec<Arc<ServerConfig>>,
    /// By server name.
    settings: HashMap<String, ServerSettings>,
    /// The `PATH` to find the servers and to give them, if not ours.
    path: Option<String>,
    /// Where the servers installed by the editor are (see [`install`]).
    ///
    /// [`install`]: crate::install
    servers_dir: Option<PathBuf>,
}

impl Manager {
    pub fn new() -> io::Result<Self> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("lsp")
            .enable_all()
            .build()?;
        let (events, receiver) = mpsc::unbounded_channel();
        Ok(Self {
            rt: Some(rt),
            events,
            receiver: Some(receiver),
            servers: Vec::new(),
            docs: HashMap::new(),
            next_id: 1,
            log: Log::from_env(),
            registry: servers::defaults().into_iter().map(Arc::new).collect(),
            settings: HashMap::new(),
            path: None,
            servers_dir: None,
        })
    }

    /// A manager that takes its servers from `registry` (tests).
    pub fn with_registry(registry: Vec<ServerConfig>) -> io::Result<Self> {
        let mut manager = Self::new()?;
        manager.set_registry(registry);
        Ok(manager)
    }

    /// For the servers started from now on. A log asked for with
    /// `EDITOR_LSP_LOG` stays.
    pub fn set_log(&mut self, log: Log) {
        self.log.get_or_insert(log);
    }

    pub fn log(&self) -> Option<&Log> {
        self.log.as_ref()
    }

    /// The `PATH` of the login shell (see [`shell_env`]), for [`set_path`].
    ///
    /// [`set_path`]: Self::set_path
    pub fn shell_path(&self) -> impl Future<Output = Option<String>> + Send + 'static + use<> {
        #[cfg(windows)]
        let path = shell_env::path_of_powershell(self.path.clone());
        #[cfg(not(windows))]
        let path = shell_env::path_of(shell_env::shell());
        let path = self.timeout(shell_env::TIMEOUT, path);
        async move { path.await.flatten() }
    }

    /// Adds the folders that the registry has now (Windows): something may
    /// have been installed after the app started, or just before.
    pub fn refresh_path(&mut self) {
        if let Some(path) = shell_env::with_registry(self.path.as_deref()) {
            self.path = Some(path);
        }
    }

    /// The `PATH` of the servers started from now on.
    pub fn set_path(&mut self, path: String) {
        self.path = Some(path);
    }

    /// The folder of the servers installed by the editor, searched after
    /// the `PATH`.
    pub fn set_servers_dir(&mut self, dir: PathBuf) {
        self.servers_dir = Some(dir);
    }

    pub fn servers_dir(&self) -> Option<&Path> {
        self.servers_dir.as_deref()
    }

    /// The `PATH` of the login shell, once known (see `shell_env`): also
    /// for the other programs the app starts.
    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }

    /// The servers for documents opened from now on (the first serving a
    /// language wins). Running servers with the same configuration stay.
    pub fn set_registry(&mut self, registry: Vec<ServerConfig>) {
        self.registry = registry
            .into_iter()
            .map(|config| {
                self.servers
                    .iter()
                    .find(|s| *s.config == config)
                    .map_or_else(|| Arc::new(config), |s| s.config.clone())
            })
            .collect();
    }

    /// The settings of the servers, by name: the running ones hear of a
    /// change. Returns those that read a part of it only when they start.
    pub fn set_settings(&mut self, settings: HashMap<String, ServerSettings>) -> Vec<String> {
        self.settings = settings;
        let mut at_start = Vec::new();
        for server in &mut self.servers {
            let new = self.settings.get(&server.config.name);
            let new = new.cloned().unwrap_or_default();
            let running = matches!(server.status, Status::Starting | Status::Running);
            let failed = matches!(server.status, Status::Failed(_));
            if server.init_options != new.init_options {
                // Said once.
                server.init_options.clone_from(&new.init_options);
                server.try_again |= failed;
                if running {
                    at_start.push(server.config.name.clone());
                }
            }
            let changed = server.settings.write().is_ok_and(|mut old| {
                let changed = *old != new.settings;
                *old = new.settings;
                changed
            });
            if changed {
                server.try_again |= failed;
                server.send_settings();
            }
        }
        at_start
    }

    /// Starts again the servers that had failed with other settings.
    pub fn try_again(&mut self) -> Vec<Start> {
        let again = self.servers.iter_mut().filter_map(|s| {
            let again = std::mem::take(&mut s.try_again);
            (again && matches!(s.status, Status::Failed(_))).then_some(s.id)
        });
        let ids: Vec<ServerId> = again.collect();
        ids.into_iter().filter_map(|id| self.start(id)).collect()
    }

    /// The events of every server, once (for the UI's subscription).
    pub fn take_events(&mut self) -> Option<mpsc::UnboundedReceiver<ServerEvent>> {
        self.receiver.take()
    }

    pub fn servers(&self) -> &[Server] {
        &self.servers
    }

    pub fn server(&self, id: ServerId) -> Option<&Server> {
        self.servers.iter().find(|s| s.id == id)
    }

    fn server_mut(&mut self, id: ServerId) -> Option<&mut Server> {
        self.servers.iter_mut().find(|s| s.id == id)
    }

    /// The server of the language of document `doc`, if it has one.
    pub fn server_of(&self, doc: DocId) -> Option<&Server> {
        self.server(*self.docs.get(&doc)?.servers.first()?)
    }

    /// All of them: the one of its language, then the ones beside it.
    pub fn servers_of(&self, doc: DocId) -> impl Iterator<Item = &Server> {
        let ids = self.docs.get(&doc).map(|d| d.servers.as_slice());
        ids.unwrap_or_default()
            .iter()
            .filter_map(|id| self.server(*id))
    }

    /// The document open at `path` on `server`.
    pub fn doc_at(&self, server: ServerId, path: &Path) -> Option<DocId> {
        let path = uri::normalize(path);
        self.docs
            .iter()
            .find(|(_, d)| d.servers.contains(&server) && d.path == path)
            .map(|(&id, _)| id)
    }

    /// Attaches document `doc` (the file `path` of `language`) to the server
    /// for its language and `root`, starting it if needed. Nothing happens for
    /// languages without a server or a document already attached to `path`.
    pub fn open(
        &mut self,
        doc: DocId,
        path: &Path,
        language: &str,
        text: &Rope,
        root: &Path,
    ) -> Vec<Start> {
        let path = uri::normalize(path);
        if self.docs.get(&doc).is_some_and(|d| d.path == path) {
            return Vec::new();
        }
        self.close(doc);
        let Some((config, language_id)) = servers::for_language(&self.registry, language, &path)
        else {
            return Vec::new();
        };
        let Some(uri) = uri::from_path(&path) else {
            return Vec::new();
        };
        let mut configs = vec![(config, None)];
        configs.extend(servers::beside(&self.registry, language, &path));
        let (mut servers, mut starts) = (Vec::new(), Vec::new());
        for (config, version) in configs {
            let (server, start) = self.server_for(config, root, version);
            servers.push(server);
            starts.extend(start);
        }
        self.docs.insert(
            doc,
            Doc {
                servers: servers.clone(),
                opened: Vec::new(),
                path,
                uri,
                language_id,
                text: text.clone(),
                versions: None,
            },
        );
        for server in servers {
            self.did_open(doc, server);
        }
        starts
    }

    /// Starts the server of `language` for `root` before any document needs
    /// it (a project just opened), so that it is ready, or already indexing,
    /// when the first one comes. `None` if it exists already or there is no
    /// server for the language.
    pub fn prepare(&mut self, language: &str, root: &Path) -> Option<Start> {
        let config = self
            .registry
            .iter()
            .find(|s| s.beside.is_none() && s.languages.iter().any(|(l, _)| l == language))?
            .clone();
        self.server_for(config, root, None).1
    }

    /// The server of `config` for `root`, created and started if missing.
    fn server_for(
        &mut self,
        config: Arc<ServerConfig>,
        root: &Path,
        version: Option<String>,
    ) -> (ServerId, Option<Start>) {
        let root = uri::normalize(root);
        let existing = self
            .servers
            .iter()
            .find(|s| Arc::ptr_eq(&s.config, &config) && s.root == root);
        if let Some(server) = existing {
            return (server.id, None);
        }
        let id = self.next_id;
        self.next_id += 1;
        self.servers.push(Server {
            id,
            config,
            root,
            status: Status::Stopped,
            process: 0,
            client: None,
            settings: SharedSettings::default(),
            version,
            init_options: None,
            try_again: false,
            capabilities: None,
            encoding: Encoding::default(),
            sync: SyncOptions::from_capabilities(&ServerCapabilities::default()),
            watchers: Watchers::default(),
        });
        (id, self.start(id))
    }

    /// Spawns server `id`'s process and returns its `initialize`.
    fn start(&mut self, id: ServerId) -> Option<Start> {
        let rt = self.rt.as_ref()?.handle().clone();
        let (events, log, path) = (self.events.clone(), self.log.clone(), self.path.clone());
        let servers_dir = self.servers_dir.clone();
        let server = self.servers.iter_mut().find(|s| s.id == id)?;
        let name = &server.config.name;
        let settings = self.settings.get(name).cloned().unwrap_or_default();
        let mut init_options = settings.initialization(name);
        if let Some(base) = &servers_dir {
            init_options = install::with_tsserver(base, &server.config.command, init_options);
        }
        // Not the ones of the process before, which may still be asking.
        server.settings = Arc::new(RwLock::new(settings.settings));
        server.init_options = settings.init_options;
        server.capabilities = None;
        server.process += 1;
        let process = server.process;
        let command = &server.config.command;
        let program = servers::find_program(command, path.as_deref())
            .or_else(|| install::find_installed(servers_dir.as_deref()?, command));
        let Some(program) = program else {
            server.status = Status::NotFound;
            tracing::warn!("{} non trovato nel PATH", server.config.command);
            if let Some(log) = &log {
                log.write(
                    &server.config.name,
                    "!!",
                    t!("program not found in the PATH"),
                );
            }
            return None;
        };
        let (name, root) = (&server.config.name, server.root.display());
        tracing::info!("{name}: avvio di {} in {root}", program.display());
        if let Some(log) = &log {
            let args = &server.config.args;
            let text = format!("avvio: {} {args:?} in {root}", program.display());
            log.write(name, "!!", &text);
        }
        let found =
            install::found_args(&server.config.command, &program, server.version.as_deref());
        let mut command = tokio::process::Command::new(program);
        command
            .args(&server.config.args)
            .args(found)
            .current_dir(&server.root);
        // The servers start programs too (cargo, node).
        if let Some(path) = path {
            command.env("PATH", path);
        }
        let root_uri = uri::from_path(&server.root);
        let folder_name = server
            .root
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let folders: Vec<WorkspaceFolder> = root_uri
            .iter()
            .map(|uri| WorkspaceFolder {
                uri: uri.clone(),
                name: folder_name.clone(),
            })
            .collect();
        let opts = client::Options {
            id,
            process,
            name: server.config.name.clone(),
            folders: folders.clone(),
            settings: server.settings.clone(),
            events,
            log,
            rt,
        };
        let client = match Client::spawn(command, opts) {
            Ok(client) => client,
            Err(e) => {
                tracing::error!("{}: avvio fallito: {e}", server.config.name);
                server.status = if e.kind() == io::ErrorKind::NotFound {
                    Status::NotFound
                } else {
                    Status::Failed(e.to_string())
                };
                return None;
            }
        };
        let init = client.initialize(initialize_params(root_uri, folders, init_options));
        server.client = Some(client);
        server.status = Status::Starting;
        Some(Start {
            server: id,
            process,
            init: Box::pin(init),
        })
    }

    /// The answer to `initialize` of server `id`: the documents attached
    /// meanwhile are opened.
    pub fn initialized(
        &mut self,
        id: ServerId,
        process: u64,
        result: Result<InitializeResult, Error>,
    ) {
        let Some(server) = self.server_mut(id) else {
            return;
        };
        if server.status != Status::Starting || server.process != process {
            return;
        }
        match result {
            Ok(result) => {
                let caps = result.capabilities;
                server.encoding = Encoding::from_kind(caps.position_encoding.as_ref());
                server.sync = SyncOptions::from_capabilities(&caps);
                server.capabilities = Some(caps);
                server.status = Status::Running;
                tracing::info!("{}: pronto", server.config.name);
                // Some servers never ask for them.
                if server.settings.read().is_ok_and(|s| !s.is_empty()) {
                    server.send_settings();
                }
                let docs: Vec<DocId> = self
                    .docs
                    .iter()
                    .filter(|(_, d)| d.servers.contains(&id))
                    .map(|(&doc, _)| doc)
                    .collect();
                for doc in docs {
                    self.did_open(doc, id);
                }
            }
            Err(e) => {
                tracing::error!("{}: initialize fallito: {e}", server.config.name);
                server.status = Status::Failed(e.to_string());
                if let Some(client) = server.client.take() {
                    // Not usable: shut it down (the task is already spawned).
                    drop(client.shutdown());
                }
            }
        }
    }

    /// Nothing happens if `server` is not running yet.
    fn did_open(&mut self, doc: DocId, server: ServerId) {
        let Some(d) = self.docs.get_mut(&doc) else {
            return;
        };
        let Some(server) = self.servers.iter().find(|s| s.id == server) else {
            return;
        };
        let Some(client) = server.client() else {
            return;
        };
        let versions = d
            .versions
            .get_or_insert_with(|| Versions::new(0, d.text.clone()));
        if server.sync.open_close {
            client.notify::<DidOpenTextDocument>(DidOpenTextDocumentParams {
                text_document: TextDocumentItem {
                    uri: d.uri.clone(),
                    language_id: d.language_id.clone(),
                    version: versions.current(),
                    text: d.text.to_string(),
                },
            });
        }
        d.opened.push(server.id);
    }

    /// The servers that have `doc` open.
    fn opened<'a>(&'a self, d: &'a Doc) -> impl Iterator<Item = (&'a Server, &'a Client)> {
        d.opened.iter().filter_map(|id| {
            let server = self.server(*id)?;
            Some((server, server.client()?))
        })
    }

    /// The text of `doc` changed: `didChange` with a new version.
    pub fn changed(&mut self, doc: DocId, applied: &[AppliedTxn]) {
        let Some(d) = self.docs.get_mut(&doc) else {
            return;
        };
        let Some(last) = applied.last() else {
            return;
        };
        d.text = last.after.clone();
        let Some(versions) = &mut d.versions else {
            return;
        };
        let version = versions.push(applied);
        let Some(d) = self.docs.get(&doc) else {
            return;
        };
        for (server, client) in self.opened(d) {
            let changes = content_changes(applied, server.encoding, server.sync.change);
            if server.sync.open_close && !changes.is_empty() {
                client.notify::<DidChangeTextDocument>(DidChangeTextDocumentParams {
                    text_document: VersionedTextDocumentIdentifier {
                        uri: d.uri.clone(),
                        version,
                    },
                    content_changes: changes,
                });
            }
        }
    }

    pub fn saved(&mut self, doc: DocId) {
        let Some(d) = self.docs.get(&doc) else {
            return;
        };
        for (server, client) in self.opened(d) {
            if let Some(include_text) = server.sync.save {
                client.notify::<DidSaveTextDocument>(DidSaveTextDocumentParams {
                    text_document: TextDocumentIdentifier { uri: d.uri.clone() },
                    text: include_text.then(|| d.text.to_string()),
                });
            }
        }
    }

    /// `doc` was closed (or bound to another file): `didClose`.
    pub fn close(&mut self, doc: DocId) {
        let Some(d) = self.docs.remove(&doc) else {
            return;
        };
        for (server, client) in self.opened(&d) {
            if server.sync.open_close {
                client.notify::<DidCloseTextDocument>(DidCloseTextDocumentParams {
                    text_document: TextDocumentIdentifier { uri: d.uri.clone() },
                });
            }
        }
    }

    /// `client/registerCapability` from server `id` (watched files only).
    pub fn register_capability(&mut self, id: ServerId, params: serde_json::Value) {
        if let (Some(server), Ok(params)) = (self.server_mut(id), serde_json::from_value(params)) {
            server.watchers.register(params);
        }
    }

    pub fn unregister_capability(&mut self, id: ServerId, params: serde_json::Value) {
        if let (Some(server), Ok(params)) = (self.server_mut(id), serde_json::from_value(params)) {
            server.watchers.unregister(&params);
        }
    }

    /// Files changed on disk (file watcher): `didChangeWatchedFiles` with
    /// the events each server asked for.
    pub fn did_change_watched_files(&self, changes: &[(PathBuf, FileChangeType)]) {
        for server in &self.servers {
            let Some(client) = server.client().filter(|_| !server.watchers.is_empty()) else {
                continue;
            };
            let changes: Vec<FileEvent> = changes
                .iter()
                .filter(|(path, typ)| server.watchers.wants(path, *typ))
                .filter_map(|(path, typ)| Some(FileEvent::new(uri::from_path(path)?, *typ)))
                .collect();
            if !changes.is_empty() {
                client.notify::<lsp_types::notification::DidChangeWatchedFiles>(
                    DidChangeWatchedFilesParams { changes },
                );
            }
        }
    }

    /// The files among `renames` that `server` wants to know about.
    fn renames_for(
        server: &Server,
        renames: &[(PathBuf, PathBuf)],
        options: fn(
            &WorkspaceFileOperationsServerCapabilities,
        ) -> Option<&FileOperationRegistrationOptions>,
    ) -> Vec<lsp_types::FileRename> {
        let Some(options) = server
            .capabilities
            .as_ref()
            .and_then(|c| c.workspace.as_ref())
            .and_then(|w| w.file_operations.as_ref())
            .and_then(options)
        else {
            return Vec::new();
        };
        renames
            .iter()
            .filter(|(old, _)| uri::normalize(old).starts_with(&server.root))
            // One of the two is on the disk: before the rename, or after it.
            .filter(|(old, new)| crate::watch::wants(options, old, old.is_dir() || new.is_dir()))
            .filter_map(|(old, new)| {
                Some(lsp_types::FileRename {
                    old_uri: uri::from_path(old)?.to_string(),
                    new_uri: uri::from_path(new)?.to_string(),
                })
            })
            .collect()
    }

    /// `workspace/willRenameFiles`, before a rename: what each server wants
    /// to change in the code (the imports), with its encoding. `None`: no
    /// answer within `wait`. Not to the servers beside another, which would
    /// make the same changes again.
    pub fn will_rename_files(
        &self,
        renames: &[(PathBuf, PathBuf)],
        wait: Duration,
    ) -> Vec<(
        Encoding,
        impl Future<Output = Option<Option<lsp_types::WorkspaceEdit>>> + Send + 'static + use<>,
    )> {
        let mut asked = Vec::new();
        for server in self.servers.iter().filter(|s| s.config.beside.is_none()) {
            let files = Self::renames_for(server, renames, |f| f.will_rename.as_ref());
            let Some(client) = server.client().filter(|_| !files.is_empty()) else {
                continue;
            };
            let (_, answer) = client.request::<lsp_types::request::WillRenameFiles>(
                lsp_types::RenameFilesParams { files },
            );
            let answer = self.timeout(wait, answer);
            asked.push((server.encoding, async move { answer.await?.ok() }));
        }
        asked
    }

    /// Files or folders renamed by the user: `workspace/didRenameFiles` to
    /// the running servers that want it and whose root contains them. (The
    /// open documents are reopened under their new paths by `open`.)
    pub fn did_rename_files(&self, renames: &[(PathBuf, PathBuf)]) {
        for server in &self.servers {
            let files = Self::renames_for(server, renames, |f| f.did_rename.as_ref());
            if let Some(client) = server.client().filter(|_| !files.is_empty()) {
                client.notify::<lsp_types::notification::DidRenameFiles>(
                    lsp_types::RenameFilesParams { files },
                );
            }
        }
    }

    /// Documents attached to some server.
    pub fn docs(&self) -> impl Iterator<Item = DocId> + '_ {
        self.docs.keys().copied()
    }

    /// The event comes from a process of server `id` that another one has
    /// already replaced: to be ignored.
    pub fn is_stale(&self, id: ServerId, process: u64) -> bool {
        self.server(id).is_some_and(|s| s.process != process)
    }

    /// Shuts down the servers of other folders than `root` that have no
    /// documents left: nothing will use them again.
    pub fn stop_unused(&mut self, root: &Path) {
        let root = uri::normalize(root);
        let docs = &self.docs;
        self.servers.retain_mut(|s| {
            let used = s.root == root || docs.values().any(|d| d.servers.contains(&s.id));
            if !used && let Some(client) = s.client.take() {
                // The task is already spawned.
                drop(client.shutdown());
            }
            used
        });
    }

    /// The connection of server `id` ended (an [`client::Event::Closed`] of
    /// its current process).
    pub fn closed(&mut self, id: ServerId, expected: bool, status: Option<String>) {
        let Some(server) = self.server_mut(id) else {
            return;
        };
        server.client = None;
        // A new process registers again.
        server.watchers = Watchers::default();
        if !expected {
            let why = status.unwrap_or_else(|| t!("connection closed").to_owned());
            tracing::error!("{}: si è fermato: {why}", server.config.name);
            server.status = Status::Failed(why);
        } else if !matches!(server.status, Status::Failed(_)) {
            // After a failed `initialize` the reason stays.
            server.status = Status::Stopped;
        }
        for d in self.docs.values_mut() {
            d.opened.retain(|s| *s != id);
            if d.opened.is_empty() {
                d.versions = None;
            }
        }
    }

    /// Starts server `id` again, also if it is running (the process of
    /// before shuts down meanwhile, and its events are stale); its documents
    /// are opened once initialized.
    pub fn restart(&mut self, id: ServerId) -> Option<Start> {
        if let Some(client) = self.server_mut(id)?.client.take() {
            // The task is already spawned.
            drop(client.shutdown());
            self.closed(id, true, None);
        }
        self.start(id)
    }

    /// Starts again every server of program `command` that could not start
    /// (just installed); their documents are opened once initialized.
    pub fn retry(&mut self, command: &str) -> Vec<Start> {
        let ids: Vec<ServerId> = self
            .servers
            .iter()
            .filter(|s| s.config.command == command)
            .filter(|s| matches!(s.status, Status::NotFound | Status::Failed(_)))
            .map(|s| s.id)
            .collect();
        ids.into_iter().filter_map(|id| self.start(id)).collect()
    }

    /// Where requests about `doc` go: `None` without a running server or
    /// before `didOpen`.
    pub fn target(&self, doc: DocId) -> Option<DocTarget<'_>> {
        self.target_of(doc, self.server_of(doc)?)
    }

    fn target_of<'a>(&'a self, doc: DocId, server: &'a Server) -> Option<DocTarget<'a>> {
        let d = self.docs.get(&doc)?;
        if !d.opened.contains(&server.id) {
            return None;
        }
        Some(DocTarget {
            client: server.client()?,
            uri: d.uri.clone(),
            encoding: server.encoding,
            version: d.versions.as_ref()?.current(),
        })
    }

    /// The position parameters for char `pos` of `doc`, with the version
    /// the server will answer for.
    pub fn position(
        &self,
        doc: DocId,
        pos: usize,
    ) -> Option<(DocTarget<'_>, TextDocumentPositionParams)> {
        self.position_of(doc, self.server_of(doc)?, pos)
    }

    fn position_of<'a>(
        &'a self,
        doc: DocId,
        server: &'a Server,
        pos: usize,
    ) -> Option<(DocTarget<'a>, TextDocumentPositionParams)> {
        let target = self.target_of(doc, server)?;
        let text = self.docs.get(&doc)?.versions.as_ref()?.text()?;
        let params = TextDocumentPositionParams {
            text_document: TextDocumentIdentifier {
                uri: target.uri.clone(),
            },
            position: to_lsp(text, pos, target.encoding),
        };
        Some((target, params))
    }

    /// The servers of `doc` that can be asked something `supports` tells from
    /// what they declare, with the parameters for char `pos`. The answers are
    /// read with one encoding: a server beside with another is left out.
    pub fn able(
        &self,
        doc: DocId,
        pos: usize,
        supports: impl Fn(&ServerCapabilities) -> bool,
    ) -> Vec<(&Server, DocTarget<'_>, TextDocumentPositionParams)> {
        let encoding = self.server_of(doc).map(|s| s.encoding);
        self.servers_of(doc)
            .filter(|s| Some(s.encoding) == encoding)
            .filter(|s| s.capabilities.as_ref().is_some_and(&supports))
            .filter_map(|s| {
                let (target, params) = self.position_of(doc, s, pos)?;
                Some((s, target, params))
            })
            .collect()
    }

    /// Asks every server of `doc` that `supports` it about char `pos`: the
    /// answer is the first one, in the order of `first`, that `found`
    /// something. `None`: no server can.
    pub fn ask<R>(
        &self,
        doc: DocId,
        pos: usize,
        first: First,
        supports: fn(&ServerCapabilities) -> bool,
        params: &dyn Fn(TextDocumentPositionParams) -> R::Params,
        found: fn(&R::Result) -> bool,
    ) -> Option<Asked<impl Future<Output = Result<R::Result, Error>> + Send + 'static + use<R>>>
    where
        R: Request + 'static,
        R::Result: Send + 'static,
    {
        let mut able = self.able(doc, pos, supports);
        let encoding = able.first()?.1.encoding;
        let template = self.docs.get(&doc)?.language_id == "html";
        if first == First::Beside || template {
            able.reverse();
        }
        let mut requests = Vec::new();
        let mut answers = Vec::new();
        for (server, target, position) in able {
            let (id, answer) = target.client.request::<R>(params(position));
            requests.push((server.id, id));
            answers.push(answer);
        }
        let last = answers.pop()?;
        let others: Vec<_> = answers
            .into_iter()
            .map(|answer| self.timeout(PATIENCE, answer))
            .collect();
        let answer = async move {
            for answer in others {
                if let Some(Ok(result)) = answer.await
                    && found(&result)
                {
                    return Ok(result);
                }
            }
            last.await
        };
        Some(Asked {
            requests,
            encoding,
            answer,
        })
    }

    /// The versions sent for `doc` and the server's encoding, to map answers.
    pub fn versions(&self, doc: DocId) -> Option<(&Versions, Encoding)> {
        let d = self.docs.get(&doc)?;
        Some((d.versions.as_ref()?, self.server_of(doc)?.encoding))
    }

    /// A future that completes after `duration` (a timer of the LSP
    /// runtime: the UI's executor has none). Never fails: without a runtime
    /// it completes at once.
    pub fn sleep(&self, duration: Duration) -> impl Future<Output = ()> + Send + 'static + use<> {
        let task = self
            .rt
            .as_ref()
            // Built inside the runtime: a timer needs its context.
            .map(|rt| rt.spawn(async move { tokio::time::sleep(duration).await }));
        async move {
            if let Some(task) = task {
                let _ = task.await;
            }
        }
    }

    /// `future`, or `None` if it takes longer than `duration`.
    pub fn timeout<F>(
        &self,
        duration: Duration,
        future: F,
    ) -> impl Future<Output = Option<F::Output>> + Send + 'static + use<F>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        let task = self
            .rt
            .as_ref()
            .map(|rt| rt.spawn(async move { tokio::time::timeout(duration, future).await }));
        async move { task?.await.ok()?.ok() }
    }

    /// Shuts every server down (`shutdown`, `exit`); for quitting.
    pub fn shutdown_all(&mut self) -> impl Future<Output = ()> + Send + 'static + use<> {
        let shutdowns: Vec<_> = self
            .servers
            .iter_mut()
            .filter_map(|s| {
                s.status = Status::Stopped;
                s.client.take()
            })
            .map(|c| c.shutdown())
            .collect();
        async move {
            for s in shutdowns {
                s.await;
            }
        }
    }
}

impl Drop for Manager {
    fn drop(&mut self) {
        // Never wait for the runtime's tasks (the UI thread is quitting).
        if let Some(rt) = self.rt.take() {
            rt.shutdown_background();
        }
    }
}

/// What we tell the server about us: only what we implement.
fn initialize_params(
    root: Option<Uri>,
    folders: Vec<WorkspaceFolder>,
    init_options: Option<Value>,
) -> InitializeParams {
    let params = json!({
        "processId": std::process::id(),
        "clientInfo": { "name": "editor", "version": env!("CARGO_PKG_VERSION") },
        "rootUri": root,
        "workspaceFolders": folders,
        "initializationOptions": init_options,
        "capabilities": {
            "general": { "positionEncodings": ["utf-8", "utf-16"] },
            "textDocument": {
                "synchronization": { "didSave": true, "dynamicRegistration": false },
                "publishDiagnostics": {
                    "versionSupport": true,
                    "relatedInformation": false,
                    // Sent back with the code action requests.
                    "dataSupport": true
                },
                "codeAction": {
                    "codeActionLiteralSupport": { "codeActionKind": { "valueSet": [
                        "", "quickfix", "refactor", "refactor.extract", "refactor.inline",
                        "refactor.rewrite", "source", "source.organizeImports", "source.fixAll"
                    ] } },
                    "isPreferredSupport": true,
                    "dataSupport": true,
                    "resolveSupport": { "properties": ["edit"] }
                },
                "hover": { "contentFormat": ["markdown", "plaintext"] },
                "definition": { "linkSupport": true },
                "completion": {
                    "completionItem": {
                        "snippetSupport": true,
                        "insertReplaceSupport": true,
                        "documentationFormat": ["markdown", "plaintext"],
                        "labelDetailsSupport": true,
                        // With `additionalTextEdits` rust-analyzer offers
                        // items to import (flyimport): their imports come
                        // with the resolve, before the item is applied.
                        "resolveSupport": {
                            "properties": ["documentation", "detail", "additionalTextEdits"]
                        }
                    },
                    "contextSupport": true
                },
                "formatting": { "dynamicRegistration": false },
                "rangeFormatting": { "dynamicRegistration": false },
                "inlayHint": { "dynamicRegistration": false },
                "semanticTokens": {
                    "dynamicRegistration": false,
                    "requests": { "full": true },
                    "tokenTypes": [
                        "type", "class", "enum", "interface", "struct", "typeParameter",
                        "parameter", "variable", "property", "enumMember", "event", "function",
                        "method", "macro", "decorator"
                    ],
                    "tokenModifiers": [],
                    "formats": ["relative"],
                    "overlappingTokenSupport": false,
                    "multilineTokenSupport": false,
                    "serverCancelSupport": true,
                    // The rest is colored by tree-sitter.
                    "augmentsSyntaxTokens": true
                },
                "documentHighlight": { "dynamicRegistration": false },
                "documentSymbol": { "hierarchicalDocumentSymbolSupport": true },
                "references": { "dynamicRegistration": false },
                "rename": { "prepareSupport": true },
                "signatureHelp": {
                    "signatureInformation": {
                        "documentationFormat": ["markdown", "plaintext"],
                        "parameterInformation": { "labelOffsetSupport": true },
                        "activeParameterSupport": true
                    },
                    "contextSupport": true
                }
            },
            "window": { "workDoneProgress": true, "showMessage": {} },
            "workspace": {
                "symbol": { "dynamicRegistration": false },
                "configuration": true,
                "didChangeConfiguration": { "dynamicRegistration": false },
                "workspaceFolders": true,
                "applyEdit": true,
                "inlayHint": { "refreshSupport": true },
                "semanticTokens": { "refreshSupport": true },
                "executeCommand": { "dynamicRegistration": false },
                // Text edits only: no file creation, renaming or deletion.
                "workspaceEdit": { "documentChanges": true },
                "fileOperations": { "didRename": true, "willRename": true },
                "didChangeWatchedFiles": {
                    "dynamicRegistration": true,
                    "relativePatternSupport": true
                }
            }
        }
    });
    serde_json::from_value(params).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialize_params_declare_our_capabilities() {
        let root = uri::from_path(&std::env::current_dir().unwrap());
        let params = initialize_params(root.clone(), Vec::new(), None);
        assert_eq!(params.process_id, Some(std::process::id()));
        let caps = params.capabilities;
        let general = caps.general.unwrap();
        assert_eq!(general.position_encodings.unwrap().len(), 2);
        let text = caps.text_document.unwrap();
        assert!(text.hover.is_some() && text.definition.is_some());
        let completion = text.completion.unwrap().completion_item.unwrap();
        assert_eq!(completion.snippet_support, Some(true));
        assert_eq!(completion.insert_replace_support, Some(true));
        assert_eq!(text.rename.unwrap().prepare_support, Some(true));
        let signature = text.signature_help.unwrap().signature_information.unwrap();
        assert_eq!(
            signature
                .parameter_information
                .unwrap()
                .label_offset_support,
            Some(true)
        );
        assert!(text.formatting.is_some() && text.references.is_some());
        assert!(text.inlay_hint.is_some());
        assert!(text.semantic_tokens.is_some());
        let actions = text.code_action.unwrap();
        assert_eq!(actions.resolve_support.unwrap().properties, ["edit"]);
        let workspace = caps.workspace.unwrap();
        assert_eq!(workspace.apply_edit, Some(true));
        assert_eq!(workspace.inlay_hint.unwrap().refresh_support, Some(true));
        assert_eq!(
            workspace.semantic_tokens.unwrap().refresh_support,
            Some(true)
        );
        assert_eq!(
            workspace.workspace_edit.unwrap().document_changes,
            Some(true)
        );
        assert_eq!(caps.window.unwrap().work_done_progress, Some(true));
    }

    /// Awaited from an executor without timers, like the UI's.
    #[test]
    fn sleep_and_timeout_run_on_the_lsp_runtime() {
        let executor = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        executor.block_on(sleep_and_timeout());
    }

    async fn sleep_and_timeout() {
        let manager = Manager::with_registry(Vec::new()).unwrap();
        manager.sleep(Duration::from_millis(5)).await;
        let slow = manager.sleep(Duration::from_secs(10));
        assert_eq!(manager.timeout(Duration::from_millis(5), slow).await, None);
        let fast = async { 7 };
        assert_eq!(
            manager.timeout(Duration::from_secs(10), fast).await,
            Some(7)
        );
    }
}
