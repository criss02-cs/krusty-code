//! Il debug: breakpoint nel gutter (F9), avvio (F5), passi, e la tab "Debug"
//! del pannello in basso con stack, variabili e console.
//!
//! La sessione è di `editor-dap` e gira nel suo runtime; gli eventi arrivano
//! come [`Msg::Events`]. Ciò che si chiede per un frame (variabili, valore
//! sotto il mouse) vale solo finché il programma è fermo lì: lo dice `turn`.

mod breakpoints;
mod console;
mod launch;
mod variables;
mod view;

use std::path::{Path, PathBuf};

use editor_core::grapheme::line_text;
use editor_core::movement::word_at;
use editor_core::{AppliedTxn, Command, DocId, Document, Rope};
use editor_dap::adapters::Kind;
use editor_dap::dotnet;
use editor_dap::types::{Evaluated, Frame, Scope, Variable};
use editor_dap::{Event, Session, Step, Stop};
use iced::Task;
use iced::widget::operation;

use crate::commands::Cmd;
use crate::goto::Ticket;
use crate::terminal::Cover;
use crate::{App, Message, doc_language, widget};
use breakpoints::Breakpoints;
use console::{Console, Line, Source};
pub use launch::Choice;

/// Languages where no program stops.
const DATA: &[&str] = &["Markdown", "TOML", "JSON", "YAML", "HTML", "CSS", "SCSS"];

/// How the message in the status bar starts, when a session fails.
const NOTICE: &str = "Debug: ";

#[derive(Default)]
pub struct Debug {
    pub breakpoints: Breakpoints,
    running: Option<Running>,
    /// What F5 starts again.
    last: Option<Choice>,
    /// The search of what can be started (0: none).
    choosing: u64,
    /// What to start as soon as the session ends.
    restart: bool,
    variables: variables::Tree,
    /// Changes when the program stops, goes on, or another frame is chosen.
    turn: u64,
    console: Console,
    input: String,
    /// In the tests no browser opens.
    #[cfg(test)]
    opened: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Building,
    Starting,
    Running,
    Stopped,
}

struct Running {
    session: Session,
    id: u64,
    name: String,
    state: State,
    stop: Option<Stop>,
    /// Index of the chosen one in `stop.frames`.
    frame: usize,
    /// The line of that frame, if it is in a file.
    at: Option<(DocId, usize)>,
    kind: Kind,
    /// The page to open when the site says its address.
    browser: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Msg {
    /// Of a session (its id).
    Events(u64, Vec<Event>),
    Choices(u64, bool, Vec<Choice>, Option<String>),
    Scopes(u64, Result<Vec<Scope>, String>),
    /// What is inside a node of the variables.
    Children(u64, String, Result<Vec<Variable>, String>),
    Frames(u64, i64, Vec<Frame>),
    Evaluated(u64, Result<Evaluated, String>),
    /// The value of what is under the mouse, for the popup.
    Hovered(Ticket, String, Result<Evaluated, String>),
    Show,
    Run(Cmd),
    Thread(i64),
    Frame(usize),
    Toggle(String),
    OpenBreakpoint(PathBuf, usize),
    RemoveBreakpoint(PathBuf, usize),
    Input(String),
    Evaluate,
    CopyConsole,
}

impl Msg {
    pub fn is_input(&self) -> bool {
        !matches!(
            self,
            Self::Events(..)
                | Self::Choices(..)
                | Self::Scopes(..)
                | Self::Children(..)
                | Self::Frames(..)
                | Self::Evaluated(..)
                | Self::Hovered(..)
        )
    }
}

impl Running {
    fn new(session: Session, id: u64, name: String, state: State, kind: Kind) -> Self {
        Self {
            session,
            id,
            name,
            state,
            stop: None,
            frame: 0,
            at: None,
            kind,
            browser: None,
        }
    }

    fn frame_id(&self) -> Option<i64> {
        self.stop.as_ref()?.frames.get(self.frame).map(|f| f.id)
    }

    fn state_text(&self) -> String {
        let reason = match self.state {
            State::Building => return t!("building…").to_owned(),
            State::Starting => return t!("starting…").to_owned(),
            State::Running => return t!("running").to_owned(),
            State::Stopped => self.stop.as_ref().map(|s| s.reason.as_str()),
        };
        match reason.unwrap_or_default() {
            "breakpoint" => t!("stopped at a breakpoint").to_owned(),
            "exception" => t!("stopped on an error").to_owned(),
            "pause" => t!("paused").to_owned(),
            "entry" => t!("stopped at the start").to_owned(),
            _ => "fermo".to_owned(),
        }
    }
}

impl Debug {
    fn stopped(&self) -> Option<&Running> {
        let running = self.running.as_ref()?;
        (running.state == State::Stopped).then_some(running)
    }

    /// The breakpoints and the line in execution follow the text.
    pub fn map(&mut self, id: DocId, path: Option<&Path>, changes: &[AppliedTxn]) {
        if let Some(path) = path {
            self.breakpoints.map(path, changes);
        }
        let at = self.running.as_mut().and_then(|r| r.at.as_mut());
        if let Some((_, line)) = at.filter(|(doc, _)| *doc == id) {
            for a in changes {
                *line = breakpoints::map_line(*line, a);
            }
        }
    }

    /// Ends the session; the future, if any, waits for its end.
    pub fn stop(&mut self) -> Option<impl Future<Output = ()> + Send + 'static + use<>> {
        self.restart = false;
        self.running.as_mut().map(|r| r.session.stop())
    }

    /// Another folder.
    pub fn folder_changed(&mut self) {
        // Its processes are killed with it.
        self.running = None;
        self.last = None;
        self.choosing = 0;
        self.restart = false;
        self.variables.clear();
        self.console.clear();
    }
}

/// The file of `doc`, if it can have breakpoints.
fn code_path(doc: &Document) -> Option<PathBuf> {
    let data = doc_language(doc).is_some_and(|l| DATA.contains(&l.name));
    let path = doc.buffer().path().filter(|_| !data)?;
    Some(path.to_path_buf())
}

impl App {
    /// The breakpoints to draw for a document (line, whether it is good);
    /// `None`: it cannot have any.
    pub(crate) fn breakpoint_marks(&self, id: DocId) -> Option<Vec<(usize, bool)>> {
        let path = code_path(self.ws.get(id)?)?;
        let marks = self.debug.breakpoints.of(&path).iter();
        Some(marks.map(|b| (b.line, b.refused.is_none())).collect())
    }

    /// The line the program is stopped at in a document, and whether it is
    /// the one in execution (not of a caller).
    pub(crate) fn execution_line(&self, id: DocId) -> Option<(usize, bool)> {
        let running = self.debug.stopped()?;
        let (doc, line) = running.at?;
        (doc == id).then_some((line, running.frame == 0))
    }

    /// F9: on the line of the cursor. A click in the gutter: on `line`.
    pub(crate) fn toggle_breakpoint(&mut self, line: Option<usize>) {
        let doc = self.doc();
        let head = self.ws.selection().primary().head;
        let line = line.unwrap_or_else(|| doc.rope().char_to_line(head));
        match code_path(doc) {
            Some(path) => self.toggle_breakpoint_of(&path, line),
            None => {
                self.notice = Some(t!("This file has no lines to stop at").to_owned());
            }
        }
    }

    fn toggle_breakpoint_of(&mut self, path: &Path, line: usize) {
        self.debug.breakpoints.toggle(path, line);
        self.send_breakpoints(path);
    }

    fn send_breakpoints(&self, path: &Path) {
        if let Some(running) = &self.debug.running {
            let lines = self.debug.breakpoints.lines(path);
            running.session.set_breakpoints(path, lines);
        }
    }

    pub(crate) fn clear_breakpoints(&mut self) {
        for path in self.debug.breakpoints.clear() {
            self.send_breakpoints(&path);
        }
    }

    /// For the session: by file, the lines.
    pub(crate) fn saved_breakpoints(&self) -> Vec<(PathBuf, Vec<usize>)> {
        let files = self.debug.breakpoints.files();
        files
            // JSON has no other paths.
            .filter(|(path, _)| path.to_str().is_some())
            .map(|(path, list)| (path.clone(), list.iter().map(|b| b.line).collect()))
            .collect()
    }

    pub(crate) fn restore_breakpoints(&mut self, saved: Vec<(PathBuf, Vec<usize>)>) {
        self.debug.breakpoints.clear();
        for (path, lines) in saved {
            self.debug.breakpoints.set(path, lines);
        }
    }

    fn show_debug_panel(&mut self) {
        self.terminals.visible = true;
        self.terminals.cover = Some(Cover::Debug);
    }

    /// Shows the tab, or hides the panel if it is already shown.
    pub(crate) fn toggle_debug_panel(&mut self) -> Task<Message> {
        let t = &mut self.terminals;
        if t.visible && t.cover == Some(Cover::Debug) {
            t.visible = false;
        } else {
            self.show_debug_panel();
        }
        operation::focus(widget::EDITOR_ID)
    }

    pub(crate) fn debug_pause(&mut self) {
        if let Some(running) = &self.debug.running {
            running.session.pause();
        }
    }

    pub(crate) fn debug_step(&mut self, step: Step) {
        if let Some(running) = self.debug.stopped() {
            running.session.step(step);
        }
    }

    pub(crate) fn debug_stop(&mut self) {
        // It ends by itself: the future is for who has to wait.
        drop(self.debug.stop());
    }

    /// The same again; with nothing running, it starts.
    pub(crate) fn debug_restart(&mut self) -> Task<Message> {
        if self.debug.running.is_none() {
            return self.debug_continue();
        }
        self.debug_stop();
        self.debug.restart = true;
        Task::none()
    }

    pub(crate) fn debug_message(&mut self, msg: Msg) -> Task<Message> {
        let turn = self.debug.turn;
        match msg {
            Msg::Events(id, events) => {
                let tasks: Vec<_> = events
                    .into_iter()
                    .map(|event| self.debug_event(id, event))
                    .collect();
                return Task::batch(tasks);
            }
            Msg::Choices(generation, ask, found, error) => {
                return self.debug_choices(generation, ask, found, error);
            }
            Msg::Scopes(t, Ok(scopes)) if t == turn => {
                let wanted = self.debug.variables.set_scopes(scopes);
                return self.ask_variables(wanted);
            }
            Msg::Children(t, path, answer) if t == turn => {
                let wanted = self.debug.variables.set_children(&path, answer);
                return self.ask_variables(wanted);
            }
            Msg::Frames(t, thread, frames) if t == turn => {
                let stop = self.debug.running.as_mut().and_then(|r| r.stop.as_mut());
                if let Some(stop) = stop {
                    stop.thread = thread;
                    stop.frames = frames;
                }
                return self.show_first_frame();
            }
            Msg::Scopes(_, Err(e)) => tracing::debug!("variabili: {e}"),
            // The program went on, or another frame was chosen.
            Msg::Scopes(..) | Msg::Children(..) | Msg::Frames(..) => {}
            Msg::Evaluated(id, answer) => {
                if self.debug.running.as_ref().is_some_and(|r| r.id == id) {
                    match answer {
                        Ok(value) => {
                            let text = format!("{}\n", value.result.trim_end());
                            self.debug.console.push(Source::Stdout, &text);
                        }
                        Err(e) => self.debug.console.push(Source::Error, &format!("{e}\n")),
                    }
                }
            }
            Msg::Hovered(ticket, expression, answer) => {
                if let (Some(popup), Ok(value)) = (&mut self.popup, answer)
                    && popup.value_ticket == Some(ticket)
                {
                    popup.value = Some((expression, value.result));
                }
            }
            Msg::Show => {
                self.show_debug_panel();
                return operation::focus(widget::EDITOR_ID);
            }
            Msg::Run(cmd) => return self.run(cmd),
            Msg::Thread(thread) => {
                if let Some(running) = self.debug.stopped() {
                    let frames = running.session.frames(thread);
                    return Task::perform(frames, move |frames| {
                        Message::Debug(Msg::Frames(turn, thread, frames))
                    });
                }
            }
            Msg::Frame(i) => {
                let focus = operation::focus(widget::EDITOR_ID);
                return Task::batch([focus, self.show_frame(i)]);
            }
            Msg::Toggle(path) => {
                let wanted = self.debug.variables.toggle(&path);
                return self.ask_variables(wanted.into_iter().collect());
            }
            Msg::OpenBreakpoint(path, line) => {
                let from = self.place();
                if self.show_line(&path, line).is_some() {
                    self.nav.push(from);
                    self.center += 1;
                }
                return operation::focus(widget::EDITOR_ID);
            }
            Msg::RemoveBreakpoint(path, line) => self.toggle_breakpoint_of(&path, line),
            Msg::Input(text) => self.debug.input = text,
            Msg::Evaluate => return self.evaluate_input(),
            Msg::CopyConsole => {
                let text = self.debug.console.text();
                if let Some(clipboard) = &mut self.clipboard
                    && let Err(e) = clipboard.set_text(text)
                {
                    self.notice = Some(tf!("Clipboard not available: {e}", e));
                }
            }
        }
        Task::none()
    }

    fn debug_event(&mut self, id: u64, event: Event) -> Task<Message> {
        let debug = &mut self.debug;
        let Some(running) = debug.running.as_mut().filter(|r| r.id == id) else {
            return Task::none();
        };
        match event {
            Event::Output(output, text) => {
                debug.console.push(output.into(), &text);
                let page = running.browser.as_deref().and_then(|url| {
                    let mut lines = debug.console.completed(&text);
                    lines.find_map(|line| dotnet::page(line, url))
                });
                if let Some(page) = page {
                    // Once: a site may listen at more than one address.
                    running.browser = None;
                    self.open_page(&page);
                }
            }
            Event::Starting => running.state = State::Starting,
            Event::Running => {
                running.state = State::Running;
                running.stop = None;
                running.at = None;
                debug.turn += 1;
                debug.variables.clear();
            }
            Event::Stopped(stop) => {
                if let (true, Some(text)) = (stop.reason == "exception", &stop.text) {
                    debug.console.push(Source::Error, &format!("{text}\n"));
                }
                running.state = State::Stopped;
                running.stop = Some(stop);
                return self.show_first_frame();
            }
            Event::Breakpoints(path, states) => debug.breakpoints.answered(&path, &states),
            Event::Breakpoint(state) => debug.breakpoints.changed(&state),
            Event::Ended(end) => return self.debug_ended(end),
        }
        Task::none()
    }

    #[cfg(not(test))]
    fn open_page(&mut self, page: &str) {
        if let Err(e) = crate::preview::open_external(page) {
            self.notice = Some(format!("{NOTICE}{}", tf!("browser not opened: {e}", e)));
        }
    }

    #[cfg(test)]
    fn open_page(&mut self, page: &str) {
        self.debug.opened.push(page.to_owned());
    }

    fn debug_ended(&mut self, end: Result<Option<i64>, String>) -> Task<Message> {
        let debug = &mut self.debug;
        debug.running = None;
        debug.turn += 1;
        debug.variables.clear();
        debug.breakpoints.forget();
        if std::mem::take(&mut debug.restart)
            && let Some(last) = debug.last.clone()
        {
            return self.debug_start(last);
        }
        match end {
            Ok(code) => {
                let text = match code {
                    Some(code) => tf!("The program ended with code {code}\n", code),
                    None => t!("Debugging ended\n").to_owned(),
                };
                debug.console.push(Source::Console, &text);
            }
            Err(e) => {
                debug.console.push(Source::Error, &format!("{e}\n"));
                let first = e.lines().next().unwrap_or_default();
                self.notice = Some(format!("{NOTICE}{first}"));
            }
        }
        Task::none()
    }

    /// Of the thread that stopped, the innermost frame whose file is here:
    /// a panic stops inside the standard library, which may not be.
    fn show_first_frame(&mut self) -> Task<Message> {
        let stop = self.debug.running.as_ref().and_then(|r| r.stop.as_ref());
        let first = stop.and_then(|stop| {
            let mut frames = stop.frames.iter();
            frames.position(|f| f.path().is_some_and(Path::is_file))
        });
        self.show_frame(first.unwrap_or(0))
    }

    /// Goes to the line of a frame and asks for its variables.
    fn show_frame(&mut self, i: usize) -> Task<Message> {
        self.debug.turn += 1;
        self.debug.variables.clear();
        let turn = self.debug.turn;
        let Some(running) = &mut self.debug.running else {
            return Task::none();
        };
        running.frame = i;
        running.at = None;
        let frames = running.stop.as_ref().map(|s| s.frames.as_slice());
        let Some(frame) = frames.and_then(|f| f.get(i)) else {
            return Task::none();
        };
        let scopes = running.session.scopes(frame.id);
        let place = frame.path().map(|p| (p.to_path_buf(), frame.line));
        if let Some((path, line)) = place.filter(|(p, _)| p.is_file()) {
            let at = self.show_line(&path, line.saturating_sub(1));
            if let Some(running) = &mut self.debug.running {
                running.at = at;
            }
        }
        Task::perform(scopes, move |scopes| {
            Message::Debug(Msg::Scopes(turn, scopes))
        })
    }

    /// The cursor on a line of a file, without the keyboard. A file already
    /// in front scrolls only if the line is out of sight.
    fn show_line(&mut self, path: &Path, line: usize) -> Option<(DocId, usize)> {
        let before = self.ws.active_id();
        let opened = self.ws.open(self.own_path(path)).inspect_err(|e| {
            self.notice = Some(format!("{}: {e}", path.display()));
        });
        let id = opened.ok()?;
        self.ws.activate(id);
        // What covers the text would cover the line.
        self.git.compare = None;
        let rope = self.doc().rope();
        let line = line.min(rope.len_lines() - 1);
        let pos = rope.line_to_char(line);
        self.execute(Command::SetCursor { pos, extend: false });
        if id != before {
            self.center += 1;
        }
        Some((id, line))
    }

    /// The debugger resolves links and short names: the path as the rest of
    /// the editor writes it, or the breakpoints would be of another file.
    fn own_path(&self, path: &Path) -> PathBuf {
        let own = || {
            let root = self.ws.root().filter(|root| !path.starts_with(root))?;
            let real = path.canonicalize().ok()?;
            let inside = real.strip_prefix(root.canonicalize().ok()?).ok()?;
            Some(root.join(inside))
        };
        own().unwrap_or_else(|| path.to_path_buf())
    }

    fn ask_variables(&mut self, wanted: Vec<variables::Wanted>) -> Task<Message> {
        let turn = self.debug.turn;
        let Some(running) = self.debug.stopped() else {
            return Task::none();
        };
        let asks = wanted.into_iter().map(|(path, reference)| {
            Task::perform(running.session.variables(reference), move |answer| {
                Message::Debug(Msg::Children(turn, path.clone(), answer))
            })
        });
        Task::batch(asks)
    }

    fn evaluate_input(&mut self) -> Task<Message> {
        let expression = std::mem::take(&mut self.debug.input);
        let expression = expression.trim();
        if expression.is_empty() {
            return Task::none();
        }
        let echo = format!("› {expression}\n");
        let Some(running) = self.debug.stopped() else {
            return Task::none();
        };
        let id = running.id;
        // The console of CodeLLDB takes commands of LLDB, not expressions.
        let context = match running.kind {
            Kind::CodeLldb => "watch",
            _ => "repl",
        };
        let answer = running
            .session
            .evaluate(expression, running.frame_id(), context);
        self.debug.console.push(Source::Console, &echo);
        Task::perform(answer, move |answer| {
            Message::Debug(Msg::Evaluated(id, answer))
        })
    }

    /// While the program is stopped, the value of what is at `pos`, for the
    /// popup just opened there.
    pub(crate) fn ask_value(&mut self, pos: usize) -> Task<Message> {
        let doc = self.doc();
        let Some(expression) = expression_at(doc.rope(), pos) else {
            return Task::none();
        };
        let Some(running) = self.debug.stopped().filter(|_| code_path(doc).is_some()) else {
            return Task::none();
        };
        let answer = running
            .session
            .evaluate(&expression, running.frame_id(), "hover");
        let ticket = self.ticket();
        if let Some(popup) = &mut self.popup {
            popup.value_ticket = Some(ticket);
        }
        Task::perform(answer, move |answer| {
            Message::Debug(Msg::Hovered(ticket, expression.clone(), answer))
        })
    }
}

/// The name at `pos` with what it is a field of (`a.b` on `b`). Never a
/// call: looking at a value must not run anything.
fn expression_at(rope: &Rope, pos: usize) -> Option<String> {
    let (start, end) = word_at(rope, pos)?;
    let line = rope.char_to_line(start);
    let first = rope.line_to_char(line);
    let text: Vec<char> = line_text(rope, line).chars().collect();
    let (mut start, end) = (start - first, end - first);
    let is_name = |c: char| c.is_alphanumeric() || c == '_';
    if text[start].is_numeric() || !is_name(text[start]) || text.get(end) == Some(&'(') {
        return None;
    }
    while start > 0 && text[start - 1] == '.' {
        let before = text[..start - 1].iter().rev().take_while(|c| is_name(**c));
        match before.count() {
            // Of something that is not a name: `f().x`.
            0 => return None,
            n => start -= n + 1,
        }
    }
    Some(text[start..end].iter().collect())
}

#[cfg(test)]
mod tests {
    use editor_core::{Command, Workspace};
    use iced::keyboard::{Modifiers, key::Named};

    use super::*;
    use crate::commands::Cmd;
    use crate::ui_test::{MOD, TempDir, Ui};
    use crate::widget;

    fn lines(app: &App) -> Vec<usize> {
        let marks = app.breakpoint_marks(app.ws.active_id());
        marks.unwrap().iter().map(|m| m.0).collect()
    }

    #[test]
    fn breakpoints_are_set_with_the_mouse_and_follow_the_text() {
        let dir = TempDir::new("breakpoints");
        let path = dir.write("a.txt", "uno\n  due\ntre\nquattro\n");
        let mut ws = Workspace::new(&dir.0);
        ws.open(&path).unwrap();
        let mut ui = Ui::new(ws);
        let _ = ui.app.run(Cmd::ToggleBreakpoint);
        let pane = ui.app.ws.pane();
        for line in [1, 3] {
            ui.send(Message::Pointer(pane, widget::Pointer::Breakpoint { line }));
        }
        assert_eq!(lines(&ui.app), [0, 1, 3]);
        ui.shot("breakpoints");
        // Enter in the blanks before the code takes the breakpoint with it.
        ui.app.execute(Command::SetCursor {
            pos: 5,
            extend: false,
        });
        ui.key(Named::Enter, Modifiers::empty());
        assert_eq!(lines(&ui.app), [0, 2, 4]);
        ui.chord("z", MOD);
        assert_eq!(lines(&ui.app), [0, 1, 3]);
        // They are the folder's, not the tab's.
        let saved = ui.app.saved_breakpoints();
        assert_eq!(saved, [(path, vec![0, 1, 3])]);
        let _ = ui.app.run(Cmd::ClearBreakpoints);
        assert!(lines(&ui.app).is_empty());
        ui.app.restore_breakpoints(saved);
        assert_eq!(lines(&ui.app), [0, 1, 3]);
    }

    #[test]
    fn data_has_no_breakpoints() {
        let dir = TempDir::new("breakpoints-data");
        let mut ws = Workspace::new(&dir.0);
        ws.open(dir.write("a.json", "{}\n")).unwrap();
        let mut ui = Ui::new(ws);
        let _ = ui.app.run(Cmd::ToggleBreakpoint);
        assert!(ui.app.debug.breakpoints.is_empty());
        assert!(ui.app.notice.is_some());
    }

    /// The fake adapter of `editor-dap`, built if it is not.
    fn fake_adapter() -> String {
        let mut build = std::process::Command::new(env!("CARGO"));
        build.args(["build", "-q", "-p", "editor-dap", "--bin", "fake-dap"]);
        build.args(["--message-format", "json"]);
        if !cfg!(debug_assertions) {
            build.arg("--release");
        }
        let out = build.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let out = String::from_utf8(out.stdout).unwrap();
        let mut messages = out
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok());
        messages
            .find_map(|m| m["executable"].as_str().map(str::to_owned))
            .unwrap()
    }

    const NONE: Modifiers = Modifiers::empty();

    /// The app on a file of ten lines, with `args` for the fake adapter.
    fn debugging(name: &str, args: &[&str]) -> (TempDir, Ui) {
        let dir = TempDir::new(name);
        let text: String = (1..=10).map(|i| format!("n.punto riga {i}\n")).collect();
        let mut ws = Workspace::new(&dir.0);
        ws.open(dir.write("altro.txt", "altro\n")).unwrap();
        ws.open(dir.write("a.txt", &text)).unwrap();
        let mut ui = Ui::new(ws);
        let config = &mut ui.app.settings.config;
        config.dap.insert(
            "finto".into(),
            editor_config::Lsp {
                command: fake_adapter(),
                args: args.iter().map(ToString::to_string).collect(),
            },
        );
        let debug = editor_config::Debug {
            adapter: Some("finto".into()),
            program: Some("a.txt".into()),
            ..Default::default()
        };
        config.debug.insert("prova".into(), debug);
        (dir, ui)
    }

    fn stopped_at(app: &App) -> Option<(usize, bool)> {
        app.execution_line(app.ws.active_id())
    }

    fn values(app: &App) -> Vec<String> {
        let rows = app.debug.variables.rows().into_iter();
        rows.map(|(_, n, _)| format!("{}={}", n.name, n.value))
            .collect()
    }

    #[test]
    fn a_program_is_debugged_from_the_keyboard() {
        let (_dir, mut ui) = debugging("debug", &[]);
        let pane = ui.app.ws.pane();
        ui.send(Message::Pointer(
            pane,
            widget::Pointer::Breakpoint { line: 2 },
        ));
        // Stopping goes to the file, from wherever one is.
        let other = ui.app.ws.tabs(pane)[0];
        ui.app.ws.activate(other);
        ui.key(Named::F5, NONE);
        ui.wait("fermo", |app| stopped_at(app) == Some((2, true)));
        assert_ne!(ui.app.ws.active_id(), other);
        ui.wait("variabili", |app| values(app).len() == 4);
        assert_eq!(
            values(&ui.app),
            ["Locali=", "n=3", "punto={…}", "Registri="]
        );
        ui.click_on("punto");
        ui.wait("figli", |app| values(app).contains(&"x=7".to_owned()));
        ui.shot("debug");
        // What is open stays open.
        ui.key(Named::F10, NONE);
        ui.wait("passo", |app| {
            stopped_at(app) == Some((3, true)) && values(app).len() == 5
        });
        assert!(values(&ui.app).contains(&"n=4".to_owned()));
        // Writing moves the line in execution too.
        ui.send(Message::Debug(Msg::Show));
        ui.frame();
        ui.app.execute(Command::SetCursor {
            pos: 0,
            extend: false,
        });
        ui.key(Named::Enter, NONE);
        assert_eq!(stopped_at(&ui.app), Some((4, true)));
        ui.chord("z", MOD);
        // The caller.
        ui.click_on("main");
        ui.wait("chiamante", |app| stopped_at(app) == Some((0, false)));
        ui.shot("debug-chiamante");

        ui.send(Message::Debug(Msg::Input("n".into())));
        ui.send(Message::Debug(Msg::Evaluate));
        ui.send(Message::Debug(Msg::Input("boh".into())));
        ui.send(Message::Debug(Msg::Evaluate));
        ui.wait("espressioni", |app| app.debug.console.lines().len() == 4);
        let console = ui.app.debug.console.text();
        assert!(console.contains("› n\n") && console.contains("\n4\n"));
        assert!(console.contains("nome sconosciuto"), "{console}");

        ui.key(Named::F5, NONE);
        ui.wait("fine", |app| app.debug.running.is_none());
        assert_eq!(stopped_at(&ui.app), None);
        assert!(ui.app.debug.console.text().ends_with("codice 3\n"));
    }

    #[test]
    fn the_mouse_shows_values_while_stopped() {
        let (_dir, mut ui) = debugging("debug-hover", &[]);
        let pane = ui.app.ws.pane();
        let rest = Message::Pointer(pane, widget::Pointer::Rest { pos: 0 });
        ui.send(rest.clone());
        assert!(ui.app.popup.as_ref().unwrap().value_ticket.is_none());
        let _ = ui.app.run(Cmd::ToggleBreakpoint);
        ui.key(Named::F5, NONE);
        ui.wait("fermo", |app| stopped_at(app) == Some((0, true)));
        ui.send(rest);
        ui.wait("valore", |app| {
            app.popup.as_ref().is_some_and(|p| p.value.is_some())
        });
        let value = ui.app.popup.as_ref().unwrap().value.clone();
        assert_eq!(value, Some(("n".to_owned(), "1".to_owned())));
        ui.shot("debug-hover");
    }

    #[test]
    fn it_restarts_and_stops() {
        let (_dir, mut ui) = debugging("debug-restart", &["--late"]);
        let _ = ui.app.run(Cmd::ToggleBreakpoint);
        ui.key(Named::F5, NONE);
        ui.wait("fermo", |app| stopped_at(app).is_some());
        let first = ui.app.debug.running.as_ref().unwrap().id;
        ui.send(Message::Debug(Msg::Run(Cmd::DebugRestart)));
        ui.wait("riavviato", |app| {
            app.debug.running.as_ref().is_some_and(|r| r.id != first) && stopped_at(app).is_some()
        });
        ui.key(Named::F5, Modifiers::SHIFT);
        ui.wait("finito", |app| app.debug.running.is_none());
        assert!(ui.app.debug.console.text().contains("Debug terminato"));
        // The panel is a tab like the others.
        assert_eq!(ui.app.terminals.cover, Some(Cover::Debug));
        let _ = ui.app.run(Cmd::DebugPanel);
        assert!(!ui.app.terminals.visible);
    }

    #[test]
    fn problems_are_told() {
        let (_dir, mut ui) = debugging("debug-refused", &["--refuse"]);
        ui.key(Named::F5, NONE);
        ui.wait("rifiutato", |app| {
            app.debug.running.is_none() && app.notice.is_some()
        });
        assert!(
            ui.app
                .debug
                .console
                .text()
                .contains("programma inesistente")
        );
        // Two things to choose from: a list.
        let config = &mut ui.app.settings.config.debug;
        config.insert("vuota".into(), editor_config::Debug::default());
        ui.app.debug.last = None;
        ui.key(Named::F5, NONE);
        assert!(ui.app.omnibar.is_some() && ui.app.debug.running.is_none());
        let _ = ui.app.debug_start(Choice::Config("vuota".into()));
        assert!(
            matches!(&ui.app.modal, Some(crate::modal::Modal::Error { details, .. })
            if details.contains("[debug.vuota]"))
        );
    }

    #[test]
    fn only_names_are_looked_at() {
        let rope = Rope::from("  let x = a.b_1.c + f(y).z + 12;");
        let at = |what: &str| {
            let text = rope.to_string();
            expression_at(&rope, text.find(what).unwrap())
        };
        assert_eq!(at("x ").as_deref(), Some("x"));
        assert_eq!(at("c +").as_deref(), Some("a.b_1.c"));
        assert_eq!(at("b_1").as_deref(), Some("a.b_1"));
        assert_eq!(at("f("), None);
        assert_eq!(at("z +"), None);
        assert_eq!(at("12"), None);
    }

    /// `cargo test -p editor codelldb -- --ignored`, with CodeLLDB installed.
    #[test]
    #[ignore = "vuole CodeLLDB"]
    fn codelldb_starts_from_a_cargo_project() {
        let dir = TempDir::new("debug-codelldb");
        dir.write(
            "Cargo.toml",
            "[package]\nname = \"prova\"\nedition = \"2024\"\n[workspace]\n",
        );
        std::fs::create_dir(dir.0.join("src")).unwrap();
        // Not on a `println!`: LLDB stops more than once on such a line.
        let main = "\
fn main() {
    let voci = [1, 2];
    let somma = voci[0] + voci[1];
    println!(\"somma {somma}\");
}
";
        let main = dir.write("src/main.rs", main);
        // Not opened before: its server would start.
        let mut ui = Ui::new(Workspace::new(&dir.0));
        ui.app.restore_breakpoints(vec![(main, vec![2])]);
        ui.key(Named::F5, NONE);
        let start = std::time::Instant::now();
        while values(&ui.app).len() < 5 {
            assert!(
                start.elapsed().as_secs() < 60,
                "{}",
                ui.app.debug.console.text()
            );
            ui.frame();
        }
        let id = ui.app.ws.active_id();
        assert_eq!(ui.app.breakpoint_marks(id), Some(vec![(2, true)]));
        assert_eq!(stopped_at(&ui.app), Some((2, true)));
        ui.shot("debug-codelldb");
        ui.click_on("voci");
        ui.wait("elementi", |app| values(app).contains(&"[1]=2".to_owned()));
        for expression in ["voci[0] + 41", "voci.len"] {
            ui.send(Message::Debug(Msg::Input(expression.into())));
            ui.send(Message::Debug(Msg::Evaluate));
        }
        ui.wait("espressione", |app| {
            app.debug.console.text().contains("\n42\n")
        });
        let pane = ui.app.ws.pane();
        let pos = ui.app.doc().rope().to_string().find("voci").unwrap();
        ui.send(Message::Pointer(pane, widget::Pointer::Rest { pos }));
        ui.wait("valore", |app| {
            app.popup.as_ref().is_some_and(|p| p.value.is_some())
        });
        let value = ui.app.popup.as_ref().unwrap().value.clone();
        assert_eq!(value, Some(("voci".to_owned(), "{1, 2}".to_owned())));
        ui.shot("debug-codelldb");
        ui.key(Named::F5, NONE);
        ui.wait("fine", |app| app.debug.running.is_none());
        let console = ui.app.debug.console.text();
        assert!(
            console.contains("somma 3\n") && console.ends_with("codice 0\n"),
            "{console}"
        );
    }

    /// `cargo test -p editor debugpy -- --ignored`, with `KRUSTY_PYTHON` = a
    /// Python that has debugpy.
    #[test]
    #[ignore = "vuole KRUSTY_PYTHON"]
    fn debugpy_runs_the_active_file() {
        let python = std::env::var("KRUSTY_PYTHON").unwrap();
        let run = |python: &Path, args: &[&str]| {
            let out = std::process::Command::new(python)
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        };
        let dir = TempDir::new("debug-python");
        let env = dir.0.join(".venv");
        run(
            Path::new(&python),
            &["-m", "venv", "--without-pip", env.to_str().unwrap()],
        );
        let text = "def somma(voci):\n    totale = sum(voci)\n    return totale\n\n\nprint('somma', somma([1, 2]))\nraise ValueError('apposta')\n";
        let file = dir.write("prova.py", text);
        let mut ws = Workspace::new(&dir.0);
        ws.open(file).unwrap();
        let mut ui = Ui::new(ws);
        ui.send(Message::Pointer(
            ui.app.ws.pane(),
            widget::Pointer::Breakpoint { line: 1 },
        ));
        // Without debugpy it says what to do.
        ui.key(Named::F5, NONE);
        ui.wait("manca", |app| {
            app.debug.running.is_none() && app.notice.is_some()
        });
        let console = ui.app.debug.console.text();
        assert!(console.contains("pip install debugpy"), "{console}");

        let place = "import site; print(site.getsitepackages()[-1])";
        let packages = run(Path::new(&python), &["-c", place]);
        let inside = if cfg!(windows) {
            "Scripts/python.exe"
        } else {
            "bin/python"
        };
        let own = run(&env.join(inside), &["-c", place]);
        std::fs::write(Path::new(&own).join("debugpy.pth"), packages).unwrap();
        ui.key(Named::F5, NONE);
        ui.wait("fermo", |app| stopped_at(app) == Some((1, true)));
        ui.wait("variabili", |app| {
            values(app).contains(&"voci=[1, 2]".to_owned())
        });
        ui.key(Named::F10, NONE);
        ui.wait("passo", |app| {
            stopped_at(app) == Some((2, true)) && values(app).contains(&"totale=3".to_owned())
        });
        ui.send(Message::Debug(Msg::Input("totale + 39".into())));
        ui.send(Message::Debug(Msg::Evaluate));
        ui.wait("espressione", |app| {
            app.debug.console.text().contains("\n42\n")
        });
        let pos = text.find("totale\n\n").unwrap();
        let pane = ui.app.ws.pane();
        ui.send(Message::Pointer(pane, widget::Pointer::Rest { pos }));
        ui.wait("valore", |app| {
            app.popup.as_ref().is_some_and(|p| p.value.is_some())
        });
        let value = ui.app.popup.as_ref().unwrap().value.clone();
        assert_eq!(value, Some(("totale".to_owned(), "3".to_owned())));
        ui.shot("debug-python");
        // The error nobody catches.
        ui.key(Named::F5, NONE);
        ui.wait("errore", |app| stopped_at(app) == Some((6, true)));
        let console = ui.app.debug.console.text();
        assert!(console.ends_with("ValueError: apposta\n"), "{console}");
        assert_eq!(ui.app.notice, None);
        ui.shot("debug-python-errore");
        ui.key(Named::F5, NONE);
        ui.wait("fine", |app| app.debug.running.is_none());
        let console = ui.app.debug.console.text();
        assert!(
            console.contains("somma 3\n") && console.contains("apposta"),
            "{console}"
        );
        assert!(console.ends_with("codice 1\n"), "{console}");
    }

    /// A console project and a library it uses, in a folder with an accent.
    fn csharp(name: &str) -> (TempDir, PathBuf) {
        let dir = TempDir::new(name);
        let sdk = std::process::Command::new("dotnet")
            .arg("--version")
            .output()
            .unwrap();
        let sdk = String::from_utf8(sdk.stdout).unwrap();
        let newest = format!("net{}.0", sdk.split('.').next().unwrap());
        let framework = std::env::var("KRUSTY_DOTNET").unwrap_or(newest);
        let project = |more: &str| {
            format!(
                "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup>\
                 <TargetFramework>{framework}</TargetFramework>{more}</Project>"
            )
        };
        for folder in ["Lib", "Citt\u{e0}/Properties"] {
            std::fs::create_dir_all(dir.0.join(folder)).unwrap();
        }
        dir.write("Lib/Lib.csproj", &project("</PropertyGroup>"));
        dir.write(
            "Lib/Punto.cs",
            "public record Punto(int X) {\n    public int Doppio() => X * 2;\n}\n",
        );
        dir.write(
            "Citt\u{e0}/App.csproj",
            &project(
                "<OutputType>Exe</OutputType></PropertyGroup><ItemGroup>\
                 <ProjectReference Include=\"../Lib/Lib.csproj\"/></ItemGroup>",
            ),
        );
        dir.write(
            "Citt\u{e0}/Properties/launchSettings.json",
            r#"{ "profiles": { "App": { "commandName": "Project",
                "commandLineArgs": "\"due parole\"",
                "environmentVariables": { "PROVA": "si" } } } }"#,
        );
        let main = "using System;\n\nvar punto = new Punto(21);\nvar voci = new[] { 1, 2 };\nvar doppio = punto.Doppio();\nConsole.WriteLine($\"doppio {doppio} {args[0]} {Environment.GetEnvironmentVariable(\"PROVA\")}\");\nthrow new InvalidOperationException(\"apposta\");\n";
        let main = dir.write("Citt\u{e0}/Program.cs", main);
        (dir, main)
    }

    fn wait_long(ui: &mut Ui, done: impl Fn(&App) -> bool) {
        let start = std::time::Instant::now();
        while !done(&ui.app) {
            let console = ui.app.debug.console.text();
            assert!(start.elapsed().as_secs() < 60, "{console}");
            ui.frame();
        }
    }

    #[test]
    #[ignore = "vuole l'SDK di .NET"]
    fn dotnet_builds_the_project_to_debug() {
        let (dir, _) = csharp("debug-dotnet");
        let mut ui = Ui::new(Workspace::new(&dir.0));
        let own = editor_config::Lsp {
            command: fake_adapter(),
            args: vec!["--late".into()],
        };
        ui.app.settings.config.dap.insert("netcoredbg".into(), own);
        ui.key(Named::F5, NONE);
        wait_long(&mut ui, |app| {
            app.debug.console.text().contains("codice 3") || app.notice.is_some()
        });
        let console = ui.app.debug.console.text();
        assert!(
            console.contains("Citt\u{e0}\\bin") || console.contains("Citt\u{e0}/bin"),
            "{console}"
        );
        assert!(console.ends_with("codice 3\n"), "{console}");
        // An error of the compiler.
        dir.write("Lib/Punto.cs", "public record Punto(int X) { errore }\n");
        ui.key(Named::F5, NONE);
        wait_long(&mut ui, |app| app.notice.is_some());
        let console = ui.app.debug.console.text();
        assert!(console.contains("error CS"), "{console}");
        assert!(
            console.contains("compilazione non \u{e8} riuscita"),
            "{console}"
        );
    }

    /// `cargo test -p editor netcoredbg -- --ignored`, with netcoredbg;
    /// `KRUSTY_DOTNET` = the version (`net8.0`), if not the newest.
    #[test]
    #[ignore = "vuole netcoredbg e l'SDK di .NET"]
    fn netcoredbg_debugs_a_csharp_project() {
        let (dir, main) = csharp("debug-csharp");
        let mut ui = Ui::new(Workspace::new(&dir.0));
        ui.app.restore_breakpoints(vec![(main, vec![4])]);
        ui.key(Named::F5, NONE);
        wait_long(&mut ui, |app| {
            stopped_at(app) == Some((4, true)) && values(app).len() > 3
        });
        let id = ui.app.ws.active_id();
        assert_eq!(ui.app.breakpoint_marks(id), Some(vec![(4, true)]));
        ui.click_on("voci");
        ui.wait("elementi", |app| values(app).contains(&"[1]=2".to_owned()));
        ui.send(Message::Debug(Msg::Input("punto.X + 21".into())));
        ui.send(Message::Debug(Msg::Evaluate));
        ui.wait("espressione", |app| {
            app.debug.console.text().contains("\n42\n")
        });
        let pos = ui.app.doc().rope().to_string().find("punto =").unwrap();
        let pane = ui.app.ws.pane();
        ui.send(Message::Pointer(pane, widget::Pointer::Rest { pos }));
        ui.wait("valore", |app| {
            app.popup.as_ref().is_some_and(|p| p.value.is_some())
        });
        ui.shot("debug-csharp");
        // Into the library.
        ui.key(Named::F11, NONE);
        ui.wait("dentro", |app| {
            app.doc()
                .buffer()
                .path()
                .is_some_and(|p| p.ends_with("Lib/Punto.cs"))
        });
        ui.key(Named::F11, Modifiers::SHIFT);
        ui.wait("fuori", |app| {
            app.doc()
                .buffer()
                .path()
                .is_some_and(|p| p.ends_with("Program.cs"))
        });
        // The error nobody catches.
        ui.key(Named::F5, NONE);
        ui.wait("errore", |app| stopped_at(app) == Some((6, true)));
        ui.shot("debug-csharp-errore");
        let console = ui.app.debug.console.text();
        assert!(console.contains("doppio 42 due parole si"), "{console}");
        assert!(console.contains("apposta"), "{console}");
        ui.key(Named::F5, NONE);
        ui.wait("fine", |app| app.debug.running.is_none());
    }

    #[test]
    #[ignore = "vuole netcoredbg e l'SDK di .NET"]
    fn netcoredbg_stops_in_a_web_request() {
        use std::io::{Read as _, Write as _};
        let (dir, _) = csharp("debug-web");
        let project = std::fs::read_to_string(dir.0.join("Lib/Lib.csproj")).unwrap();
        std::fs::create_dir_all(dir.0.join("Web/Properties")).unwrap();
        dir.write(
            "Web/Web.csproj",
            &project.replace("Microsoft.NET.Sdk", "Microsoft.NET.Sdk.Web"),
        );
        // A free port.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = port.local_addr().unwrap();
        drop(port);
        let settings = format!(
            r#"{{ "profiles": {{ "http": {{ "commandName": "Project",
                "launchBrowser": true, "launchUrl": "swagger",
                "applicationUrl": "http://{address}",
                "environmentVariables": {{ "ASPNETCORE_ENVIRONMENT": "Development" }} }} }} }}"#
        );
        dir.write("Web/Properties/launchSettings.json", &settings);
        let main = "var app = Microsoft.AspNetCore.Builder.WebApplication.Create(args);\nMicrosoft.AspNetCore.Builder.EndpointRouteBuilderExtensions.MapGet(app, \"/\", new System.Func<string>(() => {\n    var ambiente = app.Environment.EnvironmentName;\n    return ambiente;\n}));\napp.Run();\n";
        let main = dir.write("Web/Program.cs", main);
        let mut ui = Ui::new(Workspace::new(&dir.0));
        ui.app.restore_breakpoints(vec![(main, vec![3])]);
        let project = dir.0.join("Web/Web.csproj");
        ui.send(Message::Debug(Msg::Run(Cmd::DebugSelect)));
        ui.wait("elenco", |app| app.omnibar.is_some());
        ui.key(Named::Escape, NONE);
        let task = ui.app.debug_start(Choice::Project(project));
        ui.spawn(task);
        wait_long(&mut ui, |app| {
            app.debug.console.text().contains("Now listening") || app.debug.running.is_none()
        });
        // Not also in the copy for the debugger.
        let text = ui.app.debug.console.text();
        assert_eq!(text.matches("Now listening").count(), 1, "{text}");
        assert_eq!(ui.app.debug.opened, [format!("http://{address}/swagger")]);
        let request = std::thread::spawn(move || {
            let mut stream = std::net::TcpStream::connect(address).unwrap();
            let get = format!("GET / HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n");
            stream.write_all(get.as_bytes()).unwrap();
            let mut answer = String::new();
            stream.read_to_string(&mut answer).unwrap();
            answer
        });
        wait_long(&mut ui, |app| {
            let shown = values(app);
            stopped_at(app) == Some((3, true)) && shown.iter().any(|v| v.contains("Development"))
        });
        ui.key(Named::F5, NONE);
        assert!(request.join().unwrap().contains("Development"));
        ui.key(Named::F5, Modifiers::SHIFT);
        ui.wait("fine", |app| app.debug.running.is_none());
        // Stopped, it does not keep the port.
        assert!(std::net::TcpListener::bind(address).is_ok());
    }
}
