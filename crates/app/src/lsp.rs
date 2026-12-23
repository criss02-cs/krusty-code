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
use editor_lsp::{Event, Manager, Requests, Server, ServerEvent, ServerId, Status};
use editor_lsp::{install, shell_env, uri};
use iced::futures::Stream;
use iced::{Subscription, Task};
use serde_json::Value;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::modal::Modal;
use crate::{App, Message, background, diagnostics};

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
    /// The `PATH` follows the system's (not in the tests, which set one).
    system_path: bool,
    /// What each document was opened as on the servers (to see "save as"
    /// and a language that changes).
    paths: HashMap<DocId, (Option<PathBuf>, Option<&'static str>)>,
    /// The folder whose servers were started when it was opened.
    prepared: Option<PathBuf>,
    /// Work in progress (`$/progress`) of each server, oldest first.
    progress: HashMap<ServerId, Vec<(String, Progress)>>,
    /// The program of the server being installed (one at a time).
    installing: Option<String>,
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
    /// The server is not installed, and we know how: the bar offers to
    /// install it (see `install_server`).
    pub install: Option<ServerId>,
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
    /// The installation of the server whose program is the first field ended.
    Installed(String, Result<(), String>),
    /// The `PATH` of the login shell, if it could be read.
    ShellPath(Option<String>),
}

impl Lsp {
    pub fn new() -> Self {
        let mut manager = Manager::new()
            .inspect_err(|e| tracing::error!("LSP non disponibile: {e}"))
            .ok();
        let receiver = manager.as_mut().and_then(Manager::take_events);
        if let (Some(manager), Some(dir)) = (&mut manager, editor_config::servers_dir()) {
            manager.set_servers_dir(dir);
        }
        Self {
            manager,
            events: Events(Arc::new(Mutex::new(receiver))),
            waiting_path: false,
            system_path: false,
            paths: HashMap::new(),
            prepared: None,
            progress: HashMap::new(),
            installing: None,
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

    /// The events of the servers, for a test that brings them by hand.
    #[cfg(test)]
    pub fn take_events(&self) -> Option<UnboundedReceiver<ServerEvent>> {
        self.events.0.lock().ok()?.take()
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

    /// Cancels `requests`, if still waiting.
    pub fn cancel_all(&self, requests: &mut Requests) {
        for (server, id) in requests.drain(..) {
            self.cancel(server, id);
        }
    }

    /// The state of each server of `doc`.
    pub fn statuses(&self, doc: DocId) -> Vec<ServerStatus> {
        let servers = self.manager.iter().flat_map(|m| m.servers_of(doc));
        servers.map(|s| self.status(s)).collect()
    }

    fn status(&self, server: &Server) -> ServerStatus {
        let name = &server.config.name;
        let command = &server.config.command;
        if self.installing.as_ref() == Some(command) {
            return ServerStatus {
                state: State::Busy,
                text: tf!("{name}: installing…", name),
                restart: None,
                install: None,
            };
        }
        let install = missing(server).then_some(server.id);
        let state = match &server.status {
            Status::Starting => State::Busy,
            Status::Running if self.progress.get(&server.id).is_some_and(|p| !p.is_empty()) => {
                State::Busy
            }
            Status::Running => State::Ready,
            _ => State::Down,
        };
        let (text, restart) = match &server.status {
            Status::Starting => (tf!("{name}: starting…", name), None),
            Status::Running => match self.progress.get(&server.id).and_then(|p| p.last()) {
                Some((_, p)) => (format!("{name}: {}", p.text()), None),
                None => (name.clone(), None),
            },
            Status::NotFound if install.is_some() => {
                (tf!("{name} not installed: click to install it", name), None)
            }
            Status::NotFound => (
                tf!("{name} not found ({command} in the PATH)", name, command),
                None,
            ),
            Status::Failed(why) => match install::missing_part(command, why) {
                Some(part) => (tf!("{part}: click to install it", part), None),
                None => (tf!("{name} stopped: {why}", name, why), Some(server.id)),
            },
            Status::Stopped => (tf!("{name}: stopped", name), Some(server.id)),
        };
        ServerStatus {
            text,
            state,
            restart,
            install,
        }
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

/// `server` could not start because its program is not installed, and we
/// know how to install it.
fn missing(server: &Server) -> bool {
    let command = &server.config.command;
    install::recipe(command).is_some()
        && match &server.status {
            Status::NotFound => true,
            Status::Failed(why) => install::missing_part(command, why).is_some(),
            _ => false,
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
    /// `PATH`, so it asks the shell for the user's; on Windows see `shell_env`.
    pub(crate) fn load_shell_path(&mut self) -> Task<Message> {
        let Some(manager) = &mut self.lsp.manager else {
            return Task::none();
        };
        self.lsp.system_path = true;
        manager.refresh_path();
        if !shell_env::needed(manager.path()) {
            return Task::none();
        }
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
        let mut tasks: Vec<_> = manager.try_again().into_iter().map(started).collect();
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
                    let starts = manager.open(id, path, language, doc.rope(), &root);
                    tasks.extend(starts.into_iter().map(started));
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
                            t!("The shell's PATH is not available: some servers may be missing")
                                .to_owned(),
                        );
                    }
                }
            }
            Msg::Started(server, process, result) => {
                manager.initialized(server, process, *result);
            }
            Msg::Restart(server) => {
                // Another version of its tools may be in the `PATH` now.
                if self.lsp.system_path {
                    manager.refresh_path();
                }
                self.lsp.progress.remove(&server);
                self.diagnostics.server_closed(server);
                if let Some(start) = manager.restart(server) {
                    return started(start);
                }
            }
            Msg::Installed(command, result) => {
                self.lsp.installing = None;
                let name = manager
                    .servers()
                    .iter()
                    .find(|s| s.config.command == command)
                    .map_or_else(|| command.clone(), |s| s.config.name.clone());
                return match result {
                    Ok(()) => {
                        self.notice = Some(tf!("{name} installed", name));
                        Task::batch(manager.retry(&command).into_iter().map(started))
                    }
                    Err(details) => {
                        self.show_modal(Modal::Error {
                            title: tf!("Installing {name} failed", name),
                            details,
                        });
                        Task::none()
                    }
                };
            }
            Msg::Event(e) if manager.is_stale(e.server, e.process) => {}
            Msg::Event(ServerEvent { server, event, .. }) => match event {
                Event::Closed { expected, status } => {
                    manager.closed(server, expected, status);
                    self.lsp.progress.remove(&server);
                    self.diagnostics.server_closed(server);
                }
                // `workspace/applyEdit`: the only one the client passes on.
                Event::Request { id, params, .. } => {
                    return self.server_edit(server, &id, params);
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
                    editor_lsp::client::INLAY_HINT_REFRESH => self.inlay_hints.pull.refresh(),
                    editor_lsp::client::SEMANTIC_TOKENS_REFRESH => self.semantic.refresh(),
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

    /// "LSP: install the language server": the one of the active document.
    pub(crate) fn install_active_server(&mut self) -> Task<Message> {
        let id = self.ws.active_id();
        let manager = self.lsp.manager();
        let absent = manager.and_then(|m| m.servers_of(id).find(|s| missing(s)));
        match absent.or_else(|| manager?.server_of(id)) {
            Some(server) if missing(server) => self.install_server(server.id),
            Some(server) => {
                self.notice = Some(match install::recipe(&server.config.command) {
                    Some(_) => tf!("{name} is already installed", name = server.config.name),
                    None => tf!(
                        "{name}: cannot be installed from here",
                        name = server.config.name
                    ),
                });
                Task::none()
            }
            None => {
                self.notice = Some(t!("No server for this document").to_owned());
                Task::none()
            }
        }
    }

    /// The servers of the active document, running or not.
    pub(crate) fn restart_active_servers(&mut self) -> Task<Message> {
        let id = self.ws.active_id();
        let manager = self.lsp.manager();
        let servers = manager.map(|m| m.servers_of(id).map(|s| (s.id, s.config.name.clone())));
        let servers: Vec<_> = servers.into_iter().flatten().collect();
        if servers.is_empty() {
            self.notice = Some(t!("No server for this document").to_owned());
            return Task::none();
        }
        let names: Vec<_> = servers.iter().map(|(_, name)| name.as_str()).collect();
        self.notice = Some(tf!("Restarting: {names}", names = names.join(", ")));
        let restarts = servers.into_iter();
        Task::batch(restarts.map(|(id, _)| self.lsp_message(Msg::Restart(id))))
    }

    /// Asks before installing server `id`; or says what is missing to
    /// install it.
    pub(crate) fn install_server(&mut self, id: ServerId) -> Task<Message> {
        if let Some(command) = &self.lsp.installing {
            self.notice = Some(tf!("Installing {command}", command));
            return Task::none();
        }
        let Some(manager) = &mut self.lsp.manager else {
            return Task::none();
        };
        if self.lsp.system_path {
            manager.refresh_path();
        }
        let Some(server) = manager.server(id) else {
            return Task::none();
        };
        let command = server.config.command.clone();
        let Some(recipe) = install::recipe(&command) else {
            return Task::none();
        };
        let name = server.config.name.clone();
        let modal = match (
            editor_lsp::servers::find_program(recipe.tool(), manager.path()),
            manager.servers_dir(),
        ) {
            (None, _) => {
                let (provider, url) = recipe.provider();
                Modal::Info {
                    title: tf!("{provider} is needed", provider),
                    details: tf!(
                        "{name} is installed with {tool}, which is not in the PATH. Install {provider} from {url}, then {retry}.",
                        name,
                        tool = recipe.tool(),
                        provider,
                        url,
                        retry = if cfg!(windows) {
                            t!("try again")
                        } else {
                            t!("restart Krusty Code and try again")
                        }
                    ),
                }
            }
            (Some(_), None) => Modal::Error {
                title: tf!("Installing {name}", name),
                details: t!("The user's data folder is not available").to_owned(),
            },
            (Some(_), Some(base)) => Modal::ConfirmInstall {
                line: recipe.command_line(&install::dir(base, &command)),
                name,
                command,
            },
        };
        self.show_modal(modal);
        Task::none()
    }

    /// Runs the installation confirmed in the modal, in a thread.
    pub(crate) fn install_confirmed(&mut self, command: String) -> Task<Message> {
        let Some(manager) = self.lsp.manager() else {
            return Task::none();
        };
        let (Some(recipe), Some(base)) = (install::recipe(&command), manager.servers_dir()) else {
            return Task::none();
        };
        let (base, path) = (base.to_path_buf(), manager.path().map(str::to_owned));
        self.lsp.installing = Some(command.clone());
        let work = {
            let command = command.clone();
            background::run("install", move || {
                install::install(recipe, &base, &command, path.as_deref())
            })
        };
        Task::perform(work, move |result| {
            let result =
                result.unwrap_or_else(|| Err(t!("The installation was interrupted").to_owned()));
            Message::Lsp(Msg::Installed(command, result))
        })
    }

    /// Shuts the servers down, then quits.
    pub(crate) fn quit(&mut self) -> Task<Message> {
        self.quitting = true;
        let debug = self.debug.stop();
        let servers = self.lsp.manager.as_mut().map(Manager::shutdown_all);
        let end = async move {
            if let Some(debug) = debug {
                debug.await;
            }
            if let Some(servers) = servers {
                servers.await;
            }
        };
        Task::future(end).then(|()| iced::exit())
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use editor_core::Workspace;
    use editor_lsp::servers::ServerConfig;

    use super::*;
    use crate::modal::Choice;
    use crate::ui_test::{TempDir, Ui};

    /// A fake `npm` that puts `program` where the real one would (with
    /// `--prefix`): a script that exits at once, not a server.
    fn fake_npm(dir: &Path, program: &str) {
        #[cfg(windows)]
        std::fs::write(
            dir.join("npm.cmd"),
            format!(
                "@echo off\r\nmkdir \"%~3\\node_modules\\.bin\"\r\n\
                 echo @echo off> \"%~3\\node_modules\\.bin\\{program}.cmd\"\r\n"
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file = dir.join("npm");
            std::fs::write(
                &file,
                format!(
                    "#!/bin/sh\n/bin/mkdir -p \"$3/node_modules/.bin\"\n\
                     printf '#!/bin/sh\\n' > \"$3/node_modules/.bin/{program}\"\n\
                     /bin/chmod +x \"$3/node_modules/.bin/{program}\"\n"
                ),
            )
            .unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[test]
    fn a_missing_server_is_installed_from_the_status_bar() {
        let dir = TempDir::new("install");
        let file = dir.write("a.toml", "x = 1\n");
        let tools = dir.0.join("tools");
        std::fs::create_dir_all(&tools).unwrap();
        let mut ws = Workspace::new(&dir.0);
        ws.open(&file).unwrap();
        let mut ui = Ui::new(ws);
        let doc = ui.app.ws.active_id();
        // pyright's program for TOML files: nothing installed, nothing in
        // the PATH, our folder in the test's.
        let command = "pyright-langserver";
        let manager = ui.app.lsp.manager_mut().unwrap();
        manager.set_registry(vec![ServerConfig::new(
            "pyright",
            command,
            &[],
            &[("TOML", "toml")],
        )]);
        manager.set_path(tools.to_str().unwrap().to_owned());
        manager.set_servers_dir(dir.0.join("servers"));
        ui.app.lsp.forget(doc);
        ui.send(Message::Status(crate::status_bar::Msg::DismissMessage));
        ui.settle();
        let status = ui.app.lsp.statuses(doc).remove(0);
        assert!(status.text.contains("non installato"), "{}", status.text);
        let id = status.install.unwrap();

        // Without npm: what to install first.
        ui.send(Message::Status(crate::status_bar::Msg::Install(id)));
        ui.settle();
        assert!(
            matches!(&ui.app.modal, Some(Modal::Info { title, .. }) if title.contains("Node.js"))
        );
        ui.send(Message::Modal(Choice::Dismiss));

        fake_npm(&tools, command);
        ui.send(Message::Status(crate::status_bar::Msg::Install(id)));
        ui.settle();
        let Some(Modal::ConfirmInstall { line, .. }) = &ui.app.modal else {
            panic!("{:?}", ui.app.modal);
        };
        assert!(line.starts_with("npm install --prefix"), "{line}");
        ui.send(Message::Modal(Choice::Save));
        ui.wait("l'installazione", |app| app.lsp.installing.is_none());
        assert_eq!(ui.app.notice.as_deref(), Some("pyright installato"));
        assert!(ui.app.modal.is_none());
        // Found in our folder and started (the fake is not a server: it
        // stops at once, but it was found).
        let status = ui
            .app
            .lsp
            .manager()
            .unwrap()
            .server(id)
            .unwrap()
            .status
            .clone();
        assert_ne!(status, Status::NotFound);
    }
}
