//! Una sessione di debug: compila, avvia l'adattatore, gli dà i breakpoint e
//! segue il programma fino alla fine.
//!
//! La UI non aspetta mai: i comandi partono subito, quello che succede arriva
//! come [`Event`], e ciò che si chiede (variabili, espressioni) è un future
//! che va bene con qualsiasi executor. Il lavoro gira su un runtime tokio
//! della sessione, che finisce con lei.

use std::collections::BTreeMap;
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use editor_lsp::log::Log;
use serde::Deserialize as _;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::net::TcpListener;
use tokio::process::{Child, Command};
use tokio::runtime::{Handle, Runtime};
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinHandle;

use crate::adapters::{self, Adapter, plain};
use crate::build::Build;
use crate::client::{self, Client};
use crate::types::{
    Breakpoint, Capabilities, Evaluated, ExceptionFilter, Frame, Scope, Thread, Variable,
};

/// No console window for the programs we start.
#[cfg(windows)]
pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Time given to the adapter to connect and to answer `initialize`.
const START_TIMEOUT: Duration = Duration::from_secs(20);
/// Time given to the adapter to end the program, then it is killed.
const STOP_TIMEOUT: Duration = Duration::from_secs(3);
/// Frames asked for: a runaway recursion has many more.
const MAX_FRAMES: usize = 200;

/// What to debug.
#[derive(Debug, Clone, PartialEq)]
pub struct Launch {
    pub name: String,
    pub adapter: Adapter,
    /// It builds the program and says which one it is.
    pub build: Option<Build>,
    pub program: Option<PathBuf>,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// Where it is built.
    pub root: PathBuf,
    pub env: BTreeMap<String, String>,
    /// To a program already running, instead of starting one.
    pub attach: bool,
    /// For who shows the session: the page to open once the site answers
    /// (see [`crate::dotnet::page`]).
    pub browser: Option<String>,
    /// Other arguments, as in the `launch.json` of VS Code.
    pub options: Map<String, Value>,
}

impl Launch {
    pub fn new(name: &str, adapter: Adapter, cwd: impl Into<PathBuf>) -> Self {
        let cwd = cwd.into();
        Self {
            name: name.to_owned(),
            adapter,
            root: cwd.clone(),
            build: None,
            program: None,
            args: Vec::new(),
            cwd,
            env: BTreeMap::new(),
            attach: false,
            browser: None,
            options: Map::new(),
        }
    }

    pub(crate) fn request(&self) -> &'static str {
        if self.attach { "attach" } else { "launch" }
    }
}

pub struct Options {
    pub launch: Launch,
    /// By file, the lines (from 1).
    pub breakpoints: BTreeMap<PathBuf, Vec<usize>>,
    /// The `PATH` for the build, the adapter and the program (`None`: ours).
    pub path: Option<String>,
    pub log: Option<Log>,
}

/// Where a piece of output comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    /// The debugger, the build, the editor.
    Console,
    Stdout,
    Stderr,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stop {
    /// `breakpoint`, `step`, `exception`...
    pub reason: String,
    /// More about it (the message of an exception).
    pub text: Option<String>,
    /// The thread that stopped.
    pub thread: i64,
    pub threads: Vec<Thread>,
    /// Of `thread`, the innermost first.
    pub frames: Vec<Frame>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Output(Output, String),
    /// The build is over and the adapter starts.
    Starting,
    Running,
    Stopped(Stop),
    /// The state of the breakpoints of a file, in the order of its lines.
    Breakpoints(PathBuf, Vec<Breakpoint>),
    /// One of them, known by its id, changed.
    Breakpoint(Breakpoint),
    /// Always the last one; the error, if that is why.
    Ended(Result<Option<i64>, String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Over,
    Into,
    Out,
}

struct State {
    client: Option<Client>,
    breakpoints: BTreeMap<PathBuf, Vec<usize>>,
    /// The adapter takes breakpoints; before, they are only kept.
    ready: bool,
    /// Changes when the program stops or goes on: what was asked before is
    /// not true any more.
    turn: u64,
    /// The thread that stopped last: steps are its.
    thread: i64,
    /// The adapter can say more about an exception.
    exception_info: bool,
}

struct Shared {
    state: Mutex<State>,
    emit: Box<dyn Fn(Event) + Send + Sync>,
    stop: Notify,
    rt: Handle,
}

pub struct Session {
    shared: Arc<Shared>,
    /// Ends once `Ended` was sent.
    task: Option<JoinHandle<()>>,
    runtime: Option<Runtime>,
}

impl Session {
    /// Builds and starts; everything, errors too, comes through `emit`
    /// (called from other threads).
    pub fn start(
        options: Options,
        emit: impl Fn(Event) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("dap")
            .enable_all()
            .build()?;
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                client: None,
                breakpoints: options.breakpoints.clone(),
                ready: false,
                turn: 0,
                thread: 0,
                exception_info: false,
            }),
            emit: Box::new(emit),
            stop: Notify::new(),
            rt: runtime.handle().clone(),
        });
        let running = shared.clone();
        let work = runtime.spawn(async move { running.run(options).await });
        let ending = shared.clone();
        let task = runtime.spawn(async move {
            // A panic of ours must not leave a session that never ends.
            let end = work
                .await
                .unwrap_or_else(|_| Err(t!("internal error of the editor").to_owned()));
            ending.emit(Event::Ended(end));
        });
        Ok(Self {
            shared,
            task: Some(task),
            runtime: Some(runtime),
        })
    }

    /// Ends the program, or detaches from one that was already running. The
    /// future completes when it is over (at most a few seconds).
    pub fn stop(&mut self) -> impl Future<Output = ()> + Send + 'static + use<> {
        self.shared.stop.notify_one();
        let task = self.task.take();
        async move {
            if let Some(task) = task {
                let _ = task.await;
            }
        }
    }

    pub fn resume(&self) {
        self.go("continue");
    }

    pub fn step(&self, step: Step) {
        self.go(match step {
            Step::Over => "next",
            Step::Into => "stepIn",
            Step::Out => "stepOut",
        });
    }

    fn go(&self, command: &'static str) {
        let shared = &self.shared;
        let (client, thread) = {
            let mut state = shared.state();
            let Some(client) = state.client.clone() else {
                return;
            };
            state.turn += 1;
            (client, state.thread)
        };
        shared.emit(Event::Running);
        let answer = client.request(command, json!({ "threadId": thread }));
        self.report(answer, true);
    }

    pub fn pause(&self) {
        let shared = &self.shared;
        let (client, thread) = {
            let state = shared.state();
            (state.client.clone(), state.thread)
        };
        let Some(client) = client else { return };
        let asked = client.clone();
        // Before the first stop no thread is known.
        self.report(
            async move {
                let thread = match thread {
                    0 => threads(&asked).await.first().map_or(0, |t| t.id),
                    thread => thread,
                };
                let paused = asked.request("pause", json!({ "threadId": thread }));
                paused.await
            },
            false,
        );
    }

    /// Shows the error of `answer`, if it is one. `moved`: the program was
    /// thought to be running, and is still where it was.
    fn report(
        &self,
        answer: impl Future<Output = Result<Value, String>> + Send + 'static,
        moved: bool,
    ) {
        let shared = self.shared.clone();
        self.shared.rt.spawn(async move {
            if let Err(e) = answer.await {
                shared.emit(Event::Output(Output::Console, format!("{e}\n")));
                let thread = shared.state().thread;
                if moved && thread != 0 {
                    shared.stopped(&json!({ "threadId": thread })).await;
                }
            }
        });
    }

    /// The lines (from 1) of the breakpoints of `path`, all of them.
    pub fn set_breakpoints(&self, path: &Path, lines: Vec<usize>) {
        let ready = {
            let mut state = self.shared.state();
            state.breakpoints.insert(path.to_path_buf(), lines);
            state.ready
        };
        if ready {
            self.shared.rt.spawn(self.shared.send_breakpoints(path));
        }
    }

    /// The frames of a thread.
    pub fn frames(&self, thread: i64) -> impl Future<Output = Vec<Frame>> + Send + 'static + use<> {
        let client = {
            let mut state = self.shared.state();
            state.thread = thread;
            state.client.clone()
        };
        async move {
            match client {
                Some(client) => frames(&client, thread).await.unwrap_or_default(),
                None => Vec::new(),
            }
        }
    }

    pub fn scopes(
        &self,
        frame: i64,
    ) -> impl Future<Output = Result<Vec<Scope>, String>> + Send + 'static + use<> {
        self.ask("scopes", json!({ "frameId": frame }), "scopes")
    }

    /// What is inside a scope or a variable.
    pub fn variables(
        &self,
        reference: i64,
    ) -> impl Future<Output = Result<Vec<Variable>, String>> + Send + 'static + use<> {
        let args = json!({ "variablesReference": reference });
        self.ask("variables", args, "variables")
    }

    /// `context`: `repl` for the console, `hover` for the mouse, which must
    /// change nothing.
    pub fn evaluate(
        &self,
        expression: &str,
        frame: Option<i64>,
        context: &str,
    ) -> impl Future<Output = Result<Evaluated, String>> + Send + 'static + use<> {
        let mut args = json!({ "expression": expression, "context": context });
        if let Some(frame) = frame {
            args["frameId"] = frame.into();
        }
        self.ask("evaluate", args, "")
    }

    /// The field `key` of the answer to `command` (the whole if empty).
    fn ask<T: DeserializeOwned>(
        &self,
        command: &str,
        args: Value,
        key: &'static str,
    ) -> impl Future<Output = Result<T, String>> + Send + 'static + use<T> {
        let client = self.shared.state().client.clone();
        let answer = client.map(|client| client.request(command, args));
        async move {
            let answer = answer.ok_or(t!("the program has not started yet"))?;
            decode(answer.await?, key)
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // The processes are killed with their tasks; nothing blocks.
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

fn decode<T: DeserializeOwned>(mut body: Value, key: &str) -> Result<T, String> {
    let value = if key.is_empty() {
        body
    } else {
        body[key].take()
    };
    serde_json::from_value(value).map_err(|e| tf!("invalid response: {e}", e))
}

async fn threads(client: &Client) -> Vec<Thread> {
    let answer = client.request("threads", json!({})).await;
    answer
        .and_then(|body| decode(body, "threads"))
        .unwrap_or_default()
}

/// `text` (debugpy: only the type) with the message of the exception.
async fn exception(client: &Client, thread: i64, text: Option<String>) -> Option<String> {
    let answer = client.request("exceptionInfo", json!({ "threadId": thread }));
    let answer = answer.await.unwrap_or_default();
    let message = answer["description"].as_str().map(str::trim);
    let Some(message) = message.filter(|m| !m.is_empty()) else {
        return text;
    };
    match text {
        Some(text) if message.contains(&text) => Some(message.to_owned()),
        Some(text) if !text.contains(message) => Some(format!("{text}: {message}")),
        Some(text) => Some(text),
        None => Some(message.to_owned()),
    }
}

async fn frames(client: &Client, thread: i64) -> Result<Vec<Frame>, String> {
    let args = json!({ "threadId": thread, "startFrame": 0, "levels": MAX_FRAMES });
    decode(client.request("stackTrace", args).await?, "stackFrames")
}

impl Shared {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn emit(&self, event: Event) {
        (self.emit)(event);
    }

    /// The whole life of the session; the exit code of the program.
    async fn run(self: &Arc<Self>, options: Options) -> Result<Option<i64>, String> {
        let launch = &options.launch;
        let program = match &launch.build {
            Some(tool) => {
                let output = |kind, text| self.emit(Event::Output(kind, text));
                let build = crate::build::run(launch, tool, options.path.as_deref(), output);
                tokio::select! {
                    program = build => Some(program?),
                    () = self.stop.notified() => return Ok(None),
                }
            }
            None => launch.program.clone(),
        };
        self.emit(Event::Starting);
        let mut process = tokio::select! {
            process = Process::start(self, &options) => process?,
            () = self.stop.notified() => return Ok(None),
        };
        let result = self.follow(&mut process, launch, program.as_deref()).await;
        self.state().client = None;
        process.end(launch.attach).await;
        match result {
            // Its last words say more than "the connection is closed".
            Err(e) => Err(process.explain(e)),
            ok => ok,
        }
    }

    async fn follow(
        self: &Arc<Self>,
        process: &mut Process,
        launch: &Launch,
        program: Option<&Path>,
    ) -> Result<Option<i64>, String> {
        let client = process.client.clone();
        let init = client.request(
            "initialize",
            json!({
                "adapterID": launch.adapter.name,
                "clientID": "krustycode",
                "clientName": "Krusty Code",
                "linesStartAt1": true,
                "columnsStartAt1": true,
                "pathFormat": "path",
                "supportsVariableType": true,
            }),
        );
        let init = tokio::select! {
            init = tokio::time::timeout(START_TIMEOUT, init) => {
                init.map_err(|_| t!("the debug adapter does not respond"))??
            }
            () = self.stop.notified() => return Ok(None),
        };
        let mut capabilities: Capabilities = serde_json::from_value(init).unwrap_or_default();
        {
            let mut state = self.state();
            state.client = Some(client.clone());
            state.exception_info = capabilities.supports_exception_info_request;
        }
        // Some answer only after `configurationDone`: the events go on.
        let arguments = adapters::arguments(&launch.adapter, launch, program);
        let started = client.request(launch.request(), arguments);
        tokio::pin!(started);
        let mut waiting = true;
        let mut code = None;
        loop {
            let (name, body) = tokio::select! {
                // In order: what is already here comes before the stop.
                biased;
                event = process.events.recv() => match event {
                    Some(event) => event,
                    None => return Err(t!("the debug adapter stopped").to_owned()),
                },
                answer = &mut started, if waiting => {
                    waiting = false;
                    answer?;
                    if self.state().turn == 0 {
                        self.emit(Event::Running);
                    }
                    continue;
                }
                () = self.stop.notified() => return Ok(code),
            };
            match name.as_str() {
                "initialized" => {
                    self.rt
                        .spawn(self.configure(client.clone(), capabilities.clone()));
                }
                "capabilities" => {
                    let filters = &body["capabilities"]["exceptionBreakpointFilters"];
                    if let Ok(filters) = Vec::<ExceptionFilter>::deserialize(filters) {
                        capabilities.exception_breakpoint_filters = filters;
                    }
                }
                "output" => self.output(&body),
                "stopped" => {
                    let this = self.clone();
                    self.rt.spawn(async move { this.stopped(&body).await });
                }
                "continued" => {
                    self.state().turn += 1;
                    self.emit(Event::Running);
                }
                "breakpoint" => {
                    if let Ok(breakpoint) = decode::<Breakpoint>(body, "breakpoint") {
                        self.emit(Event::Breakpoint(breakpoint));
                    }
                }
                "exited" => code = body["exitCode"].as_i64(),
                "terminated" => return Ok(code),
                _ => {}
            }
        }
    }

    /// Breakpoints and exceptions, then the program can start.
    fn configure(
        self: &Arc<Self>,
        client: Client,
        capabilities: Capabilities,
    ) -> impl Future<Output = ()> + Send + 'static + use<> {
        let this = self.clone();
        async move {
            let paths: Vec<PathBuf> = {
                let mut state = this.state();
                state.ready = true;
                state.breakpoints.keys().cloned().collect()
            };
            for path in paths {
                this.send_breakpoints(&path).await;
            }
            let filters = capabilities.exception_breakpoint_filters;
            if !filters.is_empty() {
                let on = filters.into_iter().filter(|f| f.default);
                let on: Vec<String> = on.map(|f| f.filter).collect();
                let args = json!({ "filters": on });
                let _ = client.request("setExceptionBreakpoints", args).await;
            }
            if capabilities.supports_configuration_done_request {
                let _ = client.request("configurationDone", json!({})).await;
            }
        }
    }

    fn send_breakpoints(
        self: &Arc<Self>,
        path: &Path,
    ) -> impl Future<Output = ()> + Send + 'static + use<> {
        let (this, path) = (self.clone(), path.to_path_buf());
        // Sent now, not when awaited: the order is the one of the clicks.
        let (lines, answer) = {
            let state = self.state();
            let lines = state.breakpoints.get(&path).cloned().unwrap_or_default();
            let list: Vec<Value> = lines.iter().map(|line| json!({ "line": line })).collect();
            let args = json!({
                "source": { "path": plain(&path) },
                "breakpoints": list,
                "lines": lines,
            });
            let client = state.client.as_ref();
            (lines, client.map(|c| c.request("setBreakpoints", args)))
        };
        async move {
            let Some(answer) = answer else { return };
            match answer.await.and_then(|body| decode(body, "breakpoints")) {
                Ok(states) => {
                    // Others were set meanwhile: their answer is coming.
                    if this.state().breakpoints.get(&path) == Some(&lines) {
                        this.emit(Event::Breakpoints(path, states));
                    }
                }
                Err(e) => {
                    let text = tf!("Breakpoints of {name}: {e}\n", name = path.display(), e);
                    this.emit(Event::Output(Output::Console, text));
                }
            }
        }
    }

    fn output(&self, body: &Value) {
        let kind = match body["category"].as_str() {
            Some("stdout") => Output::Stdout,
            Some("stderr") => Output::Stderr,
            Some("telemetry") => return,
            _ => Output::Console,
        };
        if let Some(text) = body["output"].as_str() {
            self.emit(Event::Output(kind, text.to_owned()));
        }
    }

    /// The program stopped: where, before telling it.
    async fn stopped(&self, body: &Value) {
        let (client, turn, ask) = {
            let mut state = self.state();
            let Some(client) = state.client.clone() else {
                return;
            };
            state.turn += 1;
            (client, state.turn, state.exception_info)
        };
        let threads = threads(&client).await;
        let thread = body["threadId"].as_i64();
        let thread = thread.or_else(|| threads.first().map(|t| t.id));
        let thread = thread.unwrap_or_default();
        let frames = frames(&client, thread).await;
        let word = |key: &str| body[key].as_str().map(str::to_owned);
        let mut text = word("text").or_else(|| word("description"));
        if ask && body["reason"] == "exception" {
            text = exception(&client, thread, text).await;
        }
        {
            let mut state = self.state();
            // It went on in the meantime.
            if state.turn != turn {
                return;
            }
            state.thread = thread;
        }
        if let Err(e) = &frames {
            self.emit(Event::Output(Output::Console, format!("{e}\n")));
        }
        self.emit(Event::Stopped(Stop {
            reason: word("reason").unwrap_or_default(),
            text,
            thread,
            threads,
            frames: frames.unwrap_or_default(),
        }));
    }
}

type LastLine = Arc<Mutex<Option<String>>>;

/// The adapter, with what comes out of it.
struct Process {
    child: Child,
    client: Client,
    events: mpsc::UnboundedReceiver<client::Event>,
    readers: Vec<JoinHandle<()>>,
    last_line: LastLine,
}

impl Process {
    async fn start(shared: &Arc<Shared>, options: &Options) -> Result<Self, String> {
        let adapter = &options.launch.adapter;
        let failed = |e: io::Error| format!("{}: {e}", adapter.program.display());
        let connects = adapter.kind.connects();
        // It has a port of this computer only, open for one connection.
        let listener = match connects {
            true => Some(TcpListener::bind(("127.0.0.1", 0)).await.map_err(failed)?),
            false => None,
        };
        let mut command = Command::new(&adapter.program);
        command.args(&adapter.args);
        if let Some(listener) = &listener {
            let port = listener.local_addr().map_err(failed)?.port();
            command.args(["--connect", &port.to_string()]);
        }
        if options.launch.cwd.is_dir() {
            command.current_dir(plain(&options.launch.cwd));
        }
        if let Some(path) = &options.path {
            command.env("PATH", path);
        }
        let stdin = if connects {
            Stdio::null()
        } else {
            Stdio::piped()
        };
        command
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(CREATE_NO_WINDOW);
        let mut child = command.spawn().map_err(failed)?;
        let last_line = LastLine::default();
        let kind = adapter.kind;
        let forward = |output, to_user: bool| {
            let (shared, last, log) = (shared.clone(), last_line.clone(), options.log.clone());
            let name = adapter.name.clone();
            move |line: String| {
                let own = !to_user || kind.is_noise(&line);
                if own {
                    if let Some(log) = &log {
                        log.write(&name, "err", line.trim_end());
                    }
                    if !line.trim().is_empty()
                        && let Ok(mut last) = last.lock()
                    {
                        *last = Some(line.trim().to_owned());
                    }
                } else {
                    shared.emit(Event::Output(output, line));
                }
            }
        };
        let mut readers = Vec::new();
        if let Some(stderr) = child.stderr.take() {
            let forward = forward(Output::Stderr, connects);
            readers.push(tokio::spawn(read_lines(stderr, forward)));
        }
        let name = adapter.name.clone();
        let stdout = child.stdout.take().ok_or(t!("stdout not available"))?;
        let (client, events) = match listener {
            None => {
                let stdin = child.stdin.take().ok_or(t!("stdin not available"))?;
                Client::connect(stdout, stdin, name, options.log.clone(), &shared.rt)
            }
            Some(listener) => {
                let forward = forward(Output::Stdout, true);
                readers.push(tokio::spawn(read_lines(stdout, forward)));
                let accepted = tokio::select! {
                    accepted = tokio::time::timeout(START_TIMEOUT, listener.accept()) => {
                        accepted.map_err(|_| t!("the debug adapter does not respond"))?
                    }
                    status = child.wait() => {
                        let status = status.map_err(failed)?;
                        return Err(tf!("the debug adapter exited: {status}", status));
                    }
                };
                let (stream, _) = accepted.map_err(failed)?;
                // Small messages, each waited for.
                let _ = stream.set_nodelay(true);
                let (reader, writer) = stream.into_split();
                Client::connect(reader, writer, name, options.log.clone(), &shared.rt)
            }
        };
        Ok(Self {
            child,
            client,
            events,
            readers,
            last_line,
        })
    }

    /// Asks the adapter to end the program, waits for the last output, then
    /// makes sure that nothing stays.
    async fn end(&mut self, attached: bool) {
        let args = json!({ "restart": false, "terminateDebuggee": !attached });
        let bye = self.client.request("disconnect", args);
        let answered = tokio::time::timeout(STOP_TIMEOUT, bye).await;
        if answered.is_err() {
            tracing::warn!("l'adattatore di debug non risponde: chiuso");
        }
        // Some exit by themselves, some wait for another connection.
        let exit = tokio::time::timeout(Duration::from_millis(300), self.child.wait());
        if exit.await.is_err() {
            let _ = self.child.kill().await;
        }
        for reader in self.readers.drain(..) {
            // A child of the program may keep the pipe open.
            let _ = tokio::time::timeout(Duration::from_millis(500), reader).await;
        }
    }

    fn explain(&self, error: String) -> String {
        let last = self.last_line.lock().ok().and_then(|l| l.clone());
        match last {
            Some(line) if line.contains("No module named") && line.contains("debugpy") => {
                t!("debugpy is missing: install it with `python -m pip install debugpy` (in the project's virtual environment, if there is one)")
                    .to_owned()
            }
            Some(line) => format!("{error}\n{line}"),
            None => error,
        }
    }
}

/// Line by line, whatever the encoding.
async fn read_lines(reader: impl AsyncRead + Unpin, forward: impl Fn(String)) {
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    while let Ok(1..) = reader.read_until(b'\n', &mut line).await {
        forward(String::from_utf8_lossy(&line).into_owned());
        line.clear();
    }
}
