//! Cosa avviare: le voci `[debug.<nome>]` della configurazione, i programmi
//! di Cargo, i progetti C#, il file Python attivo.

use std::path::{Path, PathBuf};

use editor_dap::adapters::{self, Adapter, Kind, Places};
use editor_dap::dotnet;
use editor_dap::targets::{self, Bin};
use editor_dap::{Build, Launch, Options, Session};
use iced::Task;
use iced::futures::StreamExt;
use iced::futures::channel::mpsc::unbounded;

use super::{Msg, NOTICE, Running, State, code_path};
use crate::modal::Modal;
use crate::omnibar::{Item, Target};
use crate::{App, Message, background, doc_language};

/// What F5 starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    /// By name, in the configuration.
    Config(String),
    Bin(Bin),
    /// A `.csproj`.
    Project(PathBuf),
    /// The active file (Python).
    File,
}

/// What `program` says for the active file.
const FILE: &str = "${file}";

fn name_of(project: &Path) -> String {
    let name = project.file_stem().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

impl App {
    /// F5: goes on, or starts the last thing debugged (asks if there is a
    /// choice to make).
    pub(crate) fn debug_continue(&mut self) -> Task<Message> {
        match &mut self.debug.running {
            Some(running) if running.state == State::Stopped => {
                running.session.resume();
                Task::none()
            }
            Some(_) => Task::none(),
            None => match self.debug.last.clone() {
                Some(last) if self.is_valid(&last) => self.debug_start(last),
                _ => self.choose_debug(false),
            },
        }
    }

    fn is_valid(&self, choice: &Choice) -> bool {
        match choice {
            Choice::Config(name) => self.settings.config.debug.contains_key(name),
            Choice::Bin(_) => true,
            Choice::Project(path) => path.is_file(),
            Choice::File => self.python_file().is_some(),
        }
    }

    fn python_file(&self) -> Option<PathBuf> {
        let doc = self.doc();
        let python = doc_language(doc).is_some_and(|l| l.name == "Python");
        code_path(doc).filter(|_| python)
    }

    /// Collects what can be started; `ask`: also if there is only one.
    pub(crate) fn choose_debug(&mut self, ask: bool) -> Task<Message> {
        self.generation += 1;
        let generation = self.generation;
        self.debug.choosing = generation;
        let Some(root) = self.ws.root().map(Path::to_path_buf) else {
            return self.debug_choices(generation, ask, Vec::new(), None);
        };
        let path = self.debug_path();
        let work = background::run("debug-targets", move || {
            let mut found = Vec::new();
            let mut error = None;
            if root.join("Cargo.toml").is_file() {
                match targets::bins(&root, path.as_deref()) {
                    Ok(bins) => found.extend(bins.into_iter().map(Choice::Bin)),
                    Err(e) => error = Some(e),
                }
            }
            let projects = dotnet::projects(&root);
            found.extend(projects.into_iter().map(Choice::Project));
            (found, error)
        });
        Task::perform(work, move |found| {
            let (found, error) =
                found.unwrap_or_else(|| (Vec::new(), Some(t!("internal error").to_owned())));
            Message::Debug(Msg::Choices(generation, ask, found, error))
        })
    }

    pub(super) fn debug_choices(
        &mut self,
        generation: u64,
        ask: bool,
        found: Vec<Choice>,
        error: Option<String>,
    ) -> Task<Message> {
        // Asked again meanwhile, or something was started.
        if generation != self.debug.choosing {
            return Task::none();
        }
        self.debug.choosing = 0;
        let names = self.settings.config.debug.keys().cloned();
        let mut choices: Vec<Choice> = names.map(Choice::Config).collect();
        choices.extend(self.python_file().map(|_| Choice::File));
        choices.extend(found);
        if let Some(last) = &self.debug.last {
            choices.sort_by_key(|c| c != last);
        }
        match choices.as_slice() {
            [] => {
                self.show_modal(Modal::Error {
                    title: t!("Nothing to start").to_owned(),
                    details: error.unwrap_or_else(|| {
                        t!("Debugging works on its own in a Cargo or C# project with a program, and with an active Python file. For anything else, describe what to start in [debug.<name>] in the project settings.")
                            .to_owned()
                    }),
                });
                Task::none()
            }
            [only] if !ask => self.debug_start(only.clone()),
            _ => {
                let items = choices.into_iter().map(|c| self.choice_item(c)).collect();
                self.open_locations(t!("What to start…").to_owned(), items)
            }
        }
    }

    fn choice_item(&self, choice: Choice) -> Item {
        let (title, detail) = match &choice {
            Choice::Config(name) => (name.clone(), t!("configuration").to_owned()),
            Choice::Bin(bin) => (bin.name.clone(), format!("cargo · {}", bin.package)),
            Choice::Project(path) => (name_of(path), self.label(path)),
            Choice::File => {
                let path = self.python_file().unwrap_or_default();
                (self.label(&path), t!("active file").to_owned())
            }
        };
        Item {
            title,
            detail,
            target: Target::Debug(choice),
        }
    }

    /// Starts `choice`, in place of what is running.
    pub(crate) fn debug_start(&mut self, choice: Choice) -> Task<Message> {
        self.debug.choosing = 0;
        self.debug.last = Some(choice.clone());
        if self.debug.running.is_some() {
            return self.debug_restart();
        }
        // What runs is what is on the disk.
        let ids = self.unsaved_in_folder();
        let saves: Vec<_> = ids.into_iter().map(|id| self.save_now(id, false)).collect();
        let saves = Task::batch(saves);
        // One was not saved: a modal says why.
        if !self.unsaved_in_folder().is_empty() {
            return saves;
        }
        let launch = match self.launch(&choice) {
            Ok(launch) => launch,
            Err(details) => {
                self.show_modal(Modal::Error {
                    title: t!("Cannot start debugging").to_owned(),
                    details,
                });
                return saves;
            }
        };
        let (name, kind) = (launch.name.clone(), launch.adapter.kind);
        let browser = launch.browser.clone();
        let builds = launch.build.is_some();
        let breakpoints = &self.debug.breakpoints;
        let options = Options {
            breakpoints: breakpoints
                .files()
                .map(|(path, _)| (path.clone(), breakpoints.lines(path)))
                .collect(),
            launch,
            path: self.debug_path(),
            log: self.lsp.manager().and_then(|m| m.log().cloned()),
        };
        let (tx, rx) = unbounded();
        let emit = move |event| {
            // The receiver is gone with the app.
            let _ = tx.unbounded_send(event);
        };
        let session = match Session::start(options, emit) {
            Ok(session) => session,
            Err(e) => {
                self.notice = Some(tf!("Debugging not started: {e}", e));
                return saves;
            }
        };
        self.generation += 1;
        let id = self.generation;
        let state = if builds {
            State::Building
        } else {
            State::Starting
        };
        let mut running = Running::new(session, id, name, state, kind);
        running.browser = browser;
        self.debug.running = Some(running);
        self.debug.console.clear();
        // Of the attempt before this one.
        self.notice.take_if(|n| n.starts_with(NOTICE));
        self.debug.variables.clear();
        self.show_debug_panel();
        // Together: a program that prints a lot is one message, not many.
        let events = Task::run(rx.ready_chunks(256), move |events| {
            Message::Debug(Msg::Events(id, events))
        });
        Task::batch([saves, events])
    }

    /// The `PATH` of the user's shell, if known.
    fn debug_path(&self) -> Option<String> {
        let manager = self.lsp.manager()?;
        manager.path().map(str::to_owned)
    }

    fn launch(&self, choice: &Choice) -> Result<Launch, String> {
        let root = match self.ws.root() {
            Some(root) => root.to_path_buf(),
            // Only a file: from its folder.
            None => code_path(self.doc())
                .and_then(|p| p.parent().map(Path::to_path_buf))
                .ok_or(t!("No folder open"))?,
        };
        let places = Places {
            path: self.debug_path(),
            home: std::env::home_dir(),
            root: Some(root.clone()),
        };
        match choice {
            Choice::Bin(bin) => {
                let adapter = self.native_adapter(&places)?;
                let mut launch = Launch::new(&bin.name, adapter, root);
                launch.build = Some(Build::Cargo(bin.cargo()));
                Ok(launch)
            }
            Choice::Project(project) => {
                let adapter = self.adapter("netcoredbg", &places)?;
                // Where `appsettings.json` is.
                let cwd = project.parent().unwrap_or(&root);
                let mut launch = Launch::new(&name_of(project), adapter, cwd);
                let inside = project.strip_prefix(&root).unwrap_or(project);
                let inside = inside.to_string_lossy().into_owned();
                launch.build = Some(Build::Dotnet(vec!["build".to_owned(), inside]));
                launch.root = root;
                let profile = dotnet::profile(project);
                launch.args = profile.args;
                launch.env = profile.env;
                launch.browser = profile.browser;
                Ok(launch)
            }
            Choice::File => {
                let file = self
                    .python_file()
                    .ok_or(t!("The active file is not Python"))?;
                let adapter = self.adapter("debugpy", &places)?;
                let mut launch = Launch::new(&self.label(&file), adapter, root);
                launch.program = Some(file);
                Ok(launch)
            }
            Choice::Config(name) => self.configured(name, root, &places),
        }
    }

    fn configured(&self, name: &str, root: PathBuf, places: &Places) -> Result<Launch, String> {
        let config = self.settings.config.debug.get(name);
        let config = config.ok_or_else(|| tf!("[debug.{name}] is no longer there", name))?;
        let program = match config.program.as_deref() {
            Some(FILE) => Some(code_path(self.doc()).ok_or(t!("No active file to start"))?),
            program => program.map(|p| root.join(p)),
        };
        let cargo = config.cargo.clone().map(Build::Cargo);
        let build = cargo.or_else(|| config.dotnet.clone().map(Build::Dotnet));
        if program.is_none() && build.is_none() && !config.attach {
            return Err(tf!(
                "[debug.{name}] needs `cargo`, `dotnet` or `program`",
                name
            ));
        }
        let python = program
            .as_ref()
            .is_some_and(|p| p.extension().is_some_and(|e| e == "py"));
        let adapter = match &config.adapter {
            Some(adapter) => self.adapter(adapter, places)?,
            None if python => self.adapter("debugpy", places)?,
            None if matches!(build, Some(Build::Dotnet(_))) => {
                self.adapter("netcoredbg", places)?
            }
            None => self.native_adapter(places)?,
        };
        let options = serde_json::to_value(&config.options).map_err(|e| e.to_string())?;
        let mut launch = Launch::new(name, adapter, root.clone());
        if let Some(cwd) = &config.cwd {
            launch.cwd = root.join(cwd);
        }
        launch.build = build;
        launch.program = program;
        launch.args = config.args.clone();
        launch.env = config.env.clone();
        launch.attach = config.attach;
        if let serde_json::Value::Object(options) = options {
            launch.options = options;
        }
        Ok(launch)
    }

    /// For what cargo builds: the one configured, if any, comes first.
    fn native_adapter(&self, places: &Places) -> Result<Adapter, String> {
        let dap = &self.settings.config.dap;
        let known = ["codelldb", "lldb-dap"].into_iter();
        match known.into_iter().find(|name| dap.contains_key(*name)) {
            Some(name) => self.adapter(name, places),
            None => adapters::native(places),
        }
    }

    fn adapter(&self, name: &str, places: &Places) -> Result<Adapter, String> {
        let Some(own) = self.settings.config.dap.get(name) else {
            return adapters::find(name, places);
        };
        let kind = Kind::of(name);
        let program = editor_lsp::servers::find_program(&own.command, places.path.as_deref());
        Ok(Adapter {
            kind,
            name: name.to_owned(),
            program: program.ok_or_else(|| {
                tf!(
                    "[dap.{name}]: \"{command}\" not found",
                    name,
                    command = own.command
                )
            })?,
            args: if own.args.is_empty() {
                kind.args()
            } else {
                own.args.clone()
            },
        })
    }
}
