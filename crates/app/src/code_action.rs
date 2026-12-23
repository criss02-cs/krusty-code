//! Code action (Ctrl+.): correzioni, import e refactoring proposti dal server
//! per la selezione, in un elenco sotto il cursore.
//!
//! La richiesta porta con sé le diagnostiche toccate dalla selezione. Una
//! voce scelta può avere già le modifiche, darle con `codeAction/resolve` o
//! essere un comando del server (`workspace/executeCommand`), che di solito
//! risponde chiedendo a noi di modificare i file (`workspace/applyEdit`). Le
//! modifiche si applicano come quelle del rename (`workspace_edit.rs`).
//! L'elenco si chiude appena cambia qualcosa: testo, cursore, documento.

use editor_core::{Command, Movement, PaneId};
use editor_lsp::lsp_types::request::{CodeActionRequest, CodeActionResolveRequest, ExecuteCommand};
use editor_lsp::lsp_types::{
    self as lsp, ApplyWorkspaceEditParams, ApplyWorkspaceEditResponse, CodeAction,
    CodeActionContext, CodeActionOrCommand, CodeActionParams, CodeActionProviderCapability,
    CodeActionTriggerKind, ExecuteCommandParams, ServerCapabilities, TextDocumentIdentifier,
    WorkspaceEdit,
};
use editor_lsp::position::to_lsp;
use editor_lsp::{Requests, ServerId};
use iced::widget::{Column, container, operation, row, space, text::Wrapping};
use iced::{Alignment, Element, Task};
use serde_json::Value;

use crate::goto::Ticket;
use crate::modal::Modal;
use crate::theme::{AppTheme, color};
use crate::ui::{self, GRID, RowState};
use crate::workspace_edit::{Basis, Summary};
use crate::{App, Message, widget};

/// Rows of the list shown at once.
const ROWS: usize = 10;
const LIST_WIDTH: f32 = 110.0 * GRID;

pub type Actions = Result<Option<Vec<CodeActionOrCommand>>, editor_lsp::Error>;

#[derive(Debug, Clone)]
pub enum Msg {
    /// Of one of the servers asked.
    Response(Ticket, ServerId, Box<Actions>),
    /// The chosen action, with its edit (see [`Applying`]).
    Resolved(u64, Box<Result<CodeAction, editor_lsp::Error>>),
    /// A command of the server ended: its title.
    Executed(String, Result<(), editor_lsp::Error>),
    /// A click on a row of the list (from the first shown).
    Click(usize),
}

#[derive(Default)]
pub struct CodeActions {
    /// The list, from the request until a choice.
    list: Option<List>,
    /// The chosen action waiting for its edit.
    applying: Option<Applying>,
}

struct List {
    ticket: Ticket,
    pane: PaneId,
    /// The selection asked about (anchor, head): moving it closes the list.
    selection: (usize, usize),
    /// The requests still waiting.
    pending: Requests,
    /// With the server that gave them.
    actions: Vec<(ServerId, CodeActionOrCommand)>,
    selected: usize,
    offset: usize,
}

struct Applying {
    generation: u64,
    server: ServerId,
    /// Of the `codeAction/resolve`.
    request: i64,
    title: String,
    basis: Basis,
}

impl CodeActions {
    /// Shown, or about to be.
    pub fn is_open(&self) -> bool {
        self.list.is_some()
    }
}

impl List {
    /// The actions of one more server; the selection stays on its row's
    /// action, if it was moved.
    fn add(&mut self, server: ServerId, actions: Vec<CodeActionOrCommand>) {
        let chosen = self.actions.get(self.selected).cloned();
        let chosen = chosen.filter(|_| self.selected > 0);
        self.actions
            .extend(actions.into_iter().map(|a| (server, a)));
        arrange(&mut self.actions);
        let row = chosen.and_then(|c| self.actions.iter().position(|a| *a == c));
        self.selected = row.unwrap_or(0);
        self.offset = (self.selected + 1).saturating_sub(ROWS);
    }

    fn step(&mut self, down: bool) {
        let n = self.actions.len().max(1);
        self.selected = (self.selected + if down { 1 } else { n - 1 }) % n;
        if self.selected < self.offset {
            self.offset = self.selected;
        } else if self.selected >= self.offset + ROWS {
            self.offset = self.selected + 1 - ROWS;
        }
    }

    fn view(&self, theme: &AppTheme) -> Element<'_, Msg> {
        let rows = self.actions.iter().enumerate().skip(self.offset);
        let rows = rows.take(ROWS).map(|(i, (_, action))| {
            let (state, tint) = if i == self.selected {
                (RowState::Selected, theme.ui.foreground)
            } else {
                (RowState::Normal, theme.ui.secondary)
            };
            let title = ui::label(title(action)).wrapping(Wrapping::None);
            let content = row![
                container(title.color(color(tint))).clip(true),
                space::horizontal(),
                ui::small(group(action).label()).color(color(theme.ui.muted)),
            ]
            .spacing(1.5 * GRID)
            .align_y(Alignment::Center);
            ui::list_row(content, state, theme)
                .on_press(Msg::Click(i - self.offset))
                .into()
        });
        let list = container(Column::with_children(rows))
            .width(LIST_WIDTH)
            .padding(1.5 * GRID)
            .clip(true);
        ui::popover(list, theme).clip(true).into()
    }
}

/// The kinds of actions, in the order of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Fix,
    Refactor,
    Source,
    Other,
}

impl Group {
    fn label(self) -> &'static str {
        match self {
            Self::Fix => t!("fix"),
            Self::Refactor => t!("refactoring"),
            Self::Source => t!("file"),
            Self::Other => "",
        }
    }
}

pub fn group(action: &CodeActionOrCommand) -> Group {
    let CodeActionOrCommand::CodeAction(CodeAction { kind: Some(k), .. }) = action else {
        return Group::Other;
    };
    match k.as_str().split('.').next() {
        Some("quickfix") => Group::Fix,
        Some("refactor") => Group::Refactor,
        Some("source") => Group::Source,
        _ => Group::Other,
    }
}

fn title(action: &CodeActionOrCommand) -> &str {
    match action {
        CodeActionOrCommand::Command(c) => &c.title,
        CodeActionOrCommand::CodeAction(a) => &a.title,
    }
}

pub fn is_enabled(action: &CodeActionOrCommand) -> bool {
    !matches!(action, CodeActionOrCommand::CodeAction(a) if a.disabled.is_some())
}

/// The server gives code actions.
pub fn provides(c: &ServerCapabilities) -> bool {
    !matches!(
        c.code_action_provider,
        None | Some(CodeActionProviderCapability::Simple(false))
    )
}

/// The actions that can be chosen, the fixes first (and among them the ones
/// the server prefers); otherwise in the server's order.
fn arrange(actions: &mut Vec<(ServerId, CodeActionOrCommand)>) {
    actions.retain(|(_, a)| is_enabled(a));
    actions.sort_by_key(|(_, a)| {
        let preferred =
            matches!(a, CodeActionOrCommand::CodeAction(a) if a.is_preferred == Some(true));
        (group(a), !preferred)
    });
}

impl App {
    /// Ctrl+.: asks what can be done with the selection.
    pub(crate) fn request_code_actions(&mut self) -> Task<Message> {
        self.close_code_actions();
        self.rename = None;
        self.sidebar.focused = false;
        // The server must have the text the positions are about.
        let flush = self.sync_docs();
        let focus = operation::focus(widget::EDITOR_ID);
        let primary = self.primary();
        let asked = self.ask_code_actions(CodeActionTriggerKind::INVOKED);
        let pending: Requests = asked.iter().map(|(s, id, _)| (*s, *id)).collect();
        if pending.is_empty() {
            self.notice = Some(t!("Fixes and refactorings are not available for this file").into());
            return Task::batch([flush, focus]);
        }
        let ticket = self.ticket();
        self.code_actions.list = Some(List {
            ticket,
            pane: self.ws.pane(),
            selection: (primary.anchor, primary.head),
            pending,
            actions: Vec::new(),
            selected: 0,
            offset: 0,
        });
        let answers = asked.into_iter().map(|(server, _, answer)| {
            Task::perform(answer, move |r| {
                Message::CodeAction(Msg::Response(ticket, server, Box::new(r)))
            })
        });
        Task::batch([flush, focus].into_iter().chain(answers))
    }

    /// Asks every server of the active document what can be done with the
    /// selection: server, request, answer. They must have the current text.
    pub(crate) fn ask_code_actions(
        &self,
        trigger: CodeActionTriggerKind,
    ) -> Vec<(
        ServerId,
        i64,
        impl Future<Output = Actions> + Send + 'static + use<>,
    )> {
        let doc = self.ws.active_id();
        let primary = self.primary();
        let (from, to) = (primary.from(), primary.to());
        let manager = self.lsp.manager();
        let text = manager.and_then(|m| m.versions(doc)?.0.text());
        let Some((manager, text)) = manager.zip(text) else {
            return Vec::new();
        };
        let able = manager.able(doc, primary.head, provides).into_iter();
        able.map(|(server, target, _)| {
            let range = |from, to| {
                lsp::Range::new(
                    to_lsp(text, from, target.encoding),
                    to_lsp(text, to, target.encoding),
                )
            };
            // To each server its own.
            let touched = self.diagnostics.of(doc).iter();
            let diagnostics = touched
                .filter(|d| d.server == server.id && d.start <= to && from <= d.end)
                .map(|d| lsp::Diagnostic {
                    range: range(d.start, d.end),
                    ..d.raw.clone()
                })
                .collect();
            let params = CodeActionParams {
                range: range(from, to),
                text_document: TextDocumentIdentifier { uri: target.uri },
                context: CodeActionContext {
                    diagnostics,
                    only: None,
                    trigger_kind: Some(trigger),
                },
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            };
            let (id, answer) = target.client.request::<CodeActionRequest>(params);
            (server.id, id, answer)
        })
        .collect()
    }

    /// Closes the list; its request, if still waiting, is cancelled.
    pub(crate) fn close_code_actions(&mut self) {
        if let Some(mut list) = self.code_actions.list.take() {
            self.lsp.cancel_all(&mut list.pending);
        }
    }

    /// After every message: the list is about a text and a selection.
    pub(crate) fn sync_code_actions(&mut self) {
        let Some(list) = &self.code_actions.list else {
            return;
        };
        let primary = self.primary();
        if !self.is_current(list.ticket)
            || list.pane != self.ws.pane()
            || list.selection != (primary.anchor, primary.head)
        {
            self.close_code_actions();
        }
    }

    pub(crate) fn code_action_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Response(ticket, server, result) => {
                let Some(list) = &mut self.code_actions.list else {
                    return Task::none();
                };
                if list.ticket != ticket {
                    return Task::none();
                }
                list.pending.retain(|(s, _)| *s != server);
                let problem = match *result {
                    Ok(actions) => {
                        list.add(server, actions.unwrap_or_default());
                        t!("No fixes or refactorings here").to_owned()
                    }
                    Err(e) => tf!("Fixes and refactorings: {e}", e),
                };
                if !list.actions.is_empty() || !list.pending.is_empty() {
                    return Task::none();
                }
                self.code_actions.list = None;
                self.notice = Some(problem);
                Task::none()
            }
            Msg::Click(row) => {
                let index = self.code_actions.list.as_ref().map(|l| l.offset + row);
                index.map_or_else(Task::none, |i| self.choose_code_action(i))
            }
            Msg::Resolved(generation, result) => {
                let applying = &mut self.code_actions.applying;
                let Some(applying) = applying.take_if(|a| a.generation == generation) else {
                    return Task::none();
                };
                match *result {
                    Ok(action) => self.apply_code_action(applying.server, &applying.basis, action),
                    Err(e) => {
                        self.notice = Some(format!("{}: {e}", applying.title));
                        Task::none()
                    }
                }
            }
            Msg::Executed(title, result) => {
                if let Err(e) = result {
                    self.notice = Some(format!("{title}: {e}"));
                }
                Task::none()
            }
        }
    }

    /// The keys of the list, while it is shown; any other closes it.
    pub(crate) fn code_action_key(&mut self, command: &Command) -> Option<Task<Message>> {
        let list = self.code_actions.list.as_mut()?;
        if !list.actions.is_empty() {
            match command {
                Command::Move {
                    movement: m @ (Movement::Up | Movement::Down),
                    extend: false,
                } => {
                    list.step(*m == Movement::Down);
                    return Some(Task::none());
                }
                Command::InsertNewline | Command::InsertTab => {
                    let selected = list.selected;
                    return Some(self.choose_code_action(selected));
                }
                _ => {}
            }
        }
        self.close_code_actions();
        None
    }

    fn choose_code_action(&mut self, index: usize) -> Task<Message> {
        let Some(mut list) = self.code_actions.list.take() else {
            return Task::none();
        };
        if index >= list.actions.len() || !self.is_current(list.ticket) {
            return Task::none();
        }
        self.lsp.cancel_all(&mut list.pending);
        let (server, action) = list.actions.swap_remove(index);
        let action = match action {
            CodeActionOrCommand::Command(command) => {
                return self.run_server_command(server, command);
            }
            CodeActionOrCommand::CodeAction(action) => action,
        };
        let Some(s) = self.lsp.manager().and_then(|m| m.server(server)) else {
            return Task::none();
        };
        let basis = self.edit_basis(s.encoding);
        let resolves = matches!(
            s.capabilities.as_ref().and_then(|c| c.code_action_provider.as_ref()),
            Some(CodeActionProviderCapability::Options(o)) if o.resolve_provider == Some(true)
        );
        let Some(client) = s.client().filter(|_| resolves && action.edit.is_none()) else {
            return self.apply_code_action(server, &basis, action);
        };
        let title = action.title.clone();
        let (request, result) = client.request::<CodeActionResolveRequest>(action);
        let generation = self.ticket().generation;
        let applying = Applying {
            generation,
            server,
            request,
            title,
            basis,
        };
        if let Some(old) = self.code_actions.applying.replace(applying) {
            self.lsp.cancel(old.server, old.request);
        }
        Task::perform(result, move |r| {
            Message::CodeAction(Msg::Resolved(generation, Box::new(r)))
        })
    }

    /// Its edit first, then its command.
    fn apply_code_action(
        &mut self,
        server: ServerId,
        basis: &Basis,
        action: CodeAction,
    ) -> Task<Message> {
        if action.edit.is_none() && action.command.is_none() {
            self.notice = Some(tf!("{title}: no changes", title = action.title));
            return Task::none();
        }
        if let Some(edit) = action.edit
            && let Err(details) = self.apply_server_edit(basis, edit)
        {
            self.show_modal(Modal::Error {
                title: tf!("“{title}” not applied", title = action.title),
                details,
            });
            return Task::none();
        }
        match action.command {
            Some(command) => self.run_server_command(server, command),
            None => Task::none(),
        }
    }

    fn run_server_command(&mut self, server: ServerId, command: lsp::Command) -> Task<Message> {
        // The command works on the text as it is now.
        let flush = self.sync_docs();
        let title = command.title;
        let server = self.lsp.manager().and_then(|m| m.server(server));
        // A command the server does not know is one its own extension of
        // another editor would run.
        let known = server
            .and_then(|s| s.capabilities.as_ref()?.execute_command_provider.as_ref())
            .is_some_and(|p| p.commands.contains(&command.command));
        let Some(client) = server.and_then(|s| s.client()).filter(|_| known) else {
            self.notice = Some(tf!(
                "{title}: unsupported command ({command})",
                title,
                command = command.command
            ));
            return flush;
        };
        let (_, result) = client.request::<ExecuteCommand>(ExecuteCommandParams {
            command: command.command,
            arguments: command.arguments.unwrap_or_default(),
            work_done_progress_params: Default::default(),
        });
        let done = Task::perform(result, move |r| {
            Message::CodeAction(Msg::Executed(title.clone(), r.map(|_| ())))
        });
        Task::batch([flush, done])
    }

    /// `workspace/applyEdit`: the server asks us to change the files, for a
    /// command it is running.
    pub(crate) fn server_edit(
        &mut self,
        server: ServerId,
        id: &Value,
        params: Value,
    ) -> Task<Message> {
        let encoding = self.lsp.manager().and_then(|m| m.server(server));
        let basis = Basis {
            encoding: encoding.map(|s| s.encoding).unwrap_or_default(),
            ..Basis::default()
        };
        let failure = if self.quitting {
            // The session is already saved.
            Some(t!("the editor is closing").to_owned())
        } else {
            serde_json::from_value::<ApplyWorkspaceEditParams>(params)
                .map_err(|e| e.to_string())
                .and_then(|p| self.apply_server_edit(&basis, p.edit))
                .err()
        };
        if let Some(reason) = &failure {
            self.notice = Some(tf!("Changes from the server not applied: {reason}", reason));
        }
        // The new text goes before the answer.
        let flush = self.sync_docs();
        let response = ApplyWorkspaceEditResponse {
            applied: failure.is_none(),
            failure_reason: failure,
            failed_change: None,
        };
        let client = self.lsp.manager().and_then(|m| m.server(server)?.client());
        if let Some(client) = client {
            client.respond(id, serde_json::to_value(response).unwrap_or_default());
        }
        flush
    }

    /// Applies `edit`, and says which files changed besides the one in
    /// front.
    fn apply_server_edit(&mut self, basis: &Basis, edit: WorkspaceEdit) -> Result<(), String> {
        let Summary { files } = self.apply_workspace_edit(basis, edit)?;
        let active = self.ws.active_id();
        let others: Vec<&str> = files
            .iter()
            .filter(|f| f.doc != active)
            .map(|f| f.label.as_str())
            .collect();
        if files.is_empty() {
            self.notice = Some(t!("No changes").into());
        } else if !others.is_empty() {
            self.notice = Some(tf!(
                "Changed, not saved: {names}",
                names = others.join(", ")
            ));
        }
        Ok(())
    }

    /// The list, below the cursor.
    pub(crate) fn code_action_popup(&self) -> Option<widget::Popup<'_, Message>> {
        let list = self.code_actions.list.as_ref();
        let list = list.filter(|l| !l.actions.is_empty() && l.ticket.doc == self.ws.active_id())?;
        Some(widget::Popup {
            anchor: list.selection.1,
            reachable: false,
            below: true,
            content: list.view(&self.theme).map(Message::CodeAction),
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::PathBuf;
    use std::process::Command as Process;

    use editor_core::Workspace;
    use editor_lsp::lsp_types::{CodeActionDisabled, CodeActionKind};
    use editor_lsp::servers::ServerConfig;
    use iced::keyboard::{Modifiers, key::Named};

    use super::*;
    use crate::commands::Cmd;
    use crate::keymap::Global;
    use crate::ui_test::{TempDir, Ui};

    fn action(title: &str, kind: &'static str, preferred: bool) -> CodeActionOrCommand {
        CodeActionOrCommand::CodeAction(CodeAction {
            title: title.into(),
            kind: Some(CodeActionKind::new(kind)),
            is_preferred: Some(preferred),
            ..CodeAction::default()
        })
    }

    #[test]
    fn fixes_come_first_and_disabled_actions_are_left_out() {
        let disabled = CodeActionOrCommand::CodeAction(CodeAction {
            title: "no".into(),
            disabled: Some(CodeActionDisabled {
                reason: "mai".into(),
            }),
            ..CodeAction::default()
        });
        let mut list: Vec<_> = [
            action("importa tutto", "source.organizeImports", false),
            action("estrai", "refactor.extract", false),
            disabled,
            action("fix 1", "quickfix", false),
            action("sposta", "refactor", false),
            action("fix 2", "quickfix", true),
        ]
        .map(|a| (1, a))
        .into();
        arrange(&mut list);
        let titles: Vec<_> = list.iter().map(|(_, a)| title(a)).collect();
        assert_eq!(
            titles,
            ["fix 2", "fix 1", "estrai", "sposta", "importa tutto"]
        );
    }

    /// The fake server of `editor-lsp`, built if it is not.
    fn fake_server() -> PathBuf {
        let mut build = Process::new(env!("CARGO"));
        build.args(["build", "-q", "-p", "editor-lsp", "--bin", "fake-lsp"]);
        build.args(["--message-format", "json"]);
        if !cfg!(debug_assertions) {
            build.arg("--release");
        }
        let out = build.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .find_map(|m| m["executable"].as_str().map(PathBuf::from))
            .unwrap()
    }

    pub(crate) type Events = tokio::sync::mpsc::UnboundedReceiver<editor_lsp::ServerEvent>;

    /// The fake server for the TOML file in front.
    pub(crate) fn use_fake_server(ui: &mut Ui) -> Events {
        let server = fake_server();
        let doc = ui.app.ws.active_id();
        let manager = ui.app.lsp.manager_mut().unwrap();
        manager.set_registry(vec![ServerConfig::new(
            "finto",
            server.to_str().unwrap(),
            &[],
            &[("TOML", "toml")],
        )]);
        ui.app.lsp.forget(doc);
        let events = ui.app.lsp.take_events().unwrap();
        ui.send(Message::Fs(Vec::new()));
        events
    }

    /// The events of the servers, which only the subscription (not run
    /// here) would bring.
    pub(crate) fn wait(ui: &mut Ui, events: &mut Events, what: &str, done: impl Fn(&App) -> bool) {
        let start = std::time::Instant::now();
        while !done(&ui.app) {
            assert!(start.elapsed().as_secs() < 10, "mai: {what}");
            while let Ok(event) = events.try_recv() {
                ui.send(Message::Lsp(crate::lsp::Msg::Event(event)));
            }
            ui.frame();
        }
    }

    fn titles(app: &App) -> Vec<&str> {
        let list = app.code_actions.list.as_ref();
        list.map_or_else(Vec::new, |l| {
            l.actions.iter().map(|(_, a)| title(a)).collect()
        })
    }

    #[test]
    fn actions_are_chosen_resolved_and_run() {
        let dir = TempDir::new("code-actions");
        let file = dir.write("a.toml", "uno due\n");
        let mut ws = Workspace::new(&dir.0);
        ws.open(&file).unwrap();
        let mut ui = Ui::new(ws);
        let doc = ui.app.ws.active_id();
        let events = &mut use_fake_server(&mut ui);
        wait(&mut ui, events, "diagnostica", |app| {
            !app.diagnostics.of(doc).is_empty()
        });
        let ask = |ui: &mut Ui| ui.chord(".", Modifiers::COMMAND);
        let none = Modifiers::empty();
        let text = |ui: &Ui| ui.app.doc().rope().to_string();

        // The lightbulb says that there is a fix; a click opens the list.
        let bulb = |app: &App| app.bulb(app.ws.pane()).map(|b| (b.line, b.fix));
        wait(&mut ui, events, "lampadina", |app| {
            bulb(app) == Some((0, true))
        });
        ui.shot("lightbulb");
        // The server knows the occurrences of the word at the cursor.
        wait(&mut ui, events, "occorrenze", |app| {
            let shown = app.occurrences_in(app.ws.pane());
            matches!(shown, Some(crate::occurrences::Shown::Ranges(all)) if *all == [(0, 3)])
        });
        let pane = ui.app.ws.pane();
        ui.send(Message::Pointer(pane, widget::Pointer::Bulb));
        wait(&mut ui, events, "elenco", |app| !titles(app).is_empty());
        ui.key(Named::Escape, none);

        // On the diagnostic (0..1): its fix first; Esc closes.
        ask(&mut ui);
        wait(&mut ui, events, "elenco", |app| !titles(app).is_empty());
        let all = ["Correggi: prova", "Tutto maiuscolo", "Aggiungi in cima"];
        assert_eq!(titles(&ui.app), all);
        ui.shot("code-actions");
        ui.key(Named::Escape, none);
        assert!(!ui.app.code_actions.is_open());

        // Enter applies the fix; one undo takes it back.
        ask(&mut ui);
        wait(&mut ui, events, "elenco", |app| !titles(app).is_empty());
        ui.key(Named::Enter, none);
        assert_eq!(text(&ui), "ok uno due\n");
        ui.app.execute(Command::Undo);
        assert_eq!(text(&ui), "uno due\n");

        // Away from the diagnostic; ↓ chooses, a click too. The first one
        // needs the resolve, the second a command that asks for the edit.
        let pos = 5;
        ui.app.execute(Command::SetCursor { pos, extend: false });
        ask(&mut ui);
        wait(&mut ui, events, "elenco", |app| !titles(app).is_empty());
        assert_eq!(titles(&ui.app), all[1..]);
        ui.click_on("Tutto maiuscolo");
        wait(&mut ui, events, "maiuscolo", |app| {
            app.doc().rope() == "uno DUE\n"
        });
        ask(&mut ui);
        wait(&mut ui, events, "elenco", |app| !titles(app).is_empty());
        ui.key(Named::ArrowDown, none);
        ui.key(Named::Enter, none);
        wait(&mut ui, events, "comando", |app| {
            app.doc().rope() == "# in cima\nuno DUE\n"
        });
        // The server heard that it was applied.
        wait(&mut ui, events, "risposta", |app| {
            let mut diagnostics = app.diagnostics.of(doc).iter();
            diagnostics.any(|d| d.message == "applied true")
        });
        assert!(ui.app.notice.is_none(), "{:?}", ui.app.notice);

        // The lightbulb is off: only refactorings here.
        wait(&mut ui, events, "lampadina spenta", |app| {
            bulb(app) == Some((1, false))
        });

        // Typing goes to the text and closes the list; nothing to do on a
        // blank line.
        ask(&mut ui);
        wait(&mut ui, events, "elenco", |app| !titles(app).is_empty());
        ui.type_text("x");
        assert!(!ui.app.code_actions.is_open());
        assert!(text(&ui).contains('x'));
        ui.app.execute(Command::SetCursor {
            pos: text(&ui).chars().count(),
            extend: false,
        });
        ask(&mut ui);
        wait(&mut ui, events, "messaggio", |app| app.notice.is_some());
        assert!(!ui.app.code_actions.is_open());
        assert_eq!(bulb(&ui.app), None);

        // Started again, the server gets the text of now.
        let process = |app: &App| {
            let server = app.lsp.manager().unwrap().server_of(doc).unwrap();
            (
                server.process,
                app.lsp.manager().unwrap().target(doc).is_some(),
            )
        };
        assert_eq!(process(&ui.app), (1, true));
        ui.send(Message::Global(
            Global::Run(Cmd::RestartServer),
            iced::event::Status::Ignored,
        ));
        assert!(ui.app.diagnostics.of(doc).is_empty());
        wait(&mut ui, events, "riavvio", |app| {
            process(app) == (2, true) && !app.diagnostics.of(doc).is_empty()
        });
    }

    /// With the real rust-analyzer: an import, on a project of its own.
    #[test]
    #[ignore = "vuole rust-analyzer e i sorgenti di std"]
    fn rust_analyzer_imports_a_type() {
        let dir = TempDir::new("code-actions-rust");
        dir.write(
            "Cargo.toml",
            "[package]\nname = \"prova\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        let code = "fn main() {\n    let m: HashMap<u8, u8> = todo!();\n}\n";
        let file = dir.write("src/main.rs", code);
        let mut ws = Workspace::new(&dir.0);
        ws.open(&file).unwrap();
        let mut ui = Ui::new(ws);
        let events = &mut ui.app.lsp.take_events().unwrap();
        let pos = code.find("HashMap").unwrap();
        ui.app.execute(Command::SetCursor { pos, extend: false });
        let import = "Import `std::collections::HashMap`";
        // Before, the answer is a notice at once: the loop would never read
        // the events.
        let doc = ui.app.ws.active_id();
        wait(&mut ui, events, "server", |app| {
            let server = app.lsp.manager().and_then(|m| m.server_of(doc));
            server.is_some_and(|s| s.capabilities.is_some())
        });
        let start = std::time::Instant::now();
        // Until it has read std the list is empty, or without the import.
        while !titles(&ui.app).contains(&import) {
            assert!(start.elapsed().as_secs() < 60, "{:?}", titles(&ui.app));
            ui.app.notice = None;
            ui.send(Message::Global(
                Global::Run(Cmd::CodeAction),
                iced::event::Status::Ignored,
            ));
            wait(&mut ui, events, "risposta", |app| {
                !titles(app).is_empty() || app.notice.is_some()
            });
        }
        ui.shot("code-actions-rust");
        ui.click_on(import);
        wait(&mut ui, events, "import", |app| {
            app.doc()
                .rope()
                .to_string()
                .starts_with("use std::collections::HashMap;\n")
        });
        assert!(ui.app.modal.is_none(), "{:?}", ui.app.modal);
    }
}
