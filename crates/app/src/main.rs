// In release, no console window on Windows. Debug builds keep it for stderr.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![cfg_attr(test, allow(clippy::unwrap_used))]

#[macro_use]
extern crate editor_i18n;

mod background;
mod code_action;
mod commands;
mod completion;
mod crash;
mod debug;
mod diagnostics;
mod dialog;
#[cfg(target_os = "macos")]
mod dock_menu;
#[cfg(test)]
mod editing_test;
mod feedback;
mod file_tree;
#[cfg(test)]
mod files_test;
mod format;
mod frame_times;
mod git;
mod goto;
mod hover;
mod huge;
mod inlay_hints;
#[cfg(windows)]
mod jump_list;
mod keymap;
mod lightbulb;
mod link;
mod logs;
mod lsp;
#[cfg(target_os = "macos")]
mod mac_menu;
#[cfg(target_os = "macos")]
mod mac_window;
mod markdown;
mod menu;
mod modal;
mod nav;
mod occurrences;
mod omnibar;
mod outline;
mod panes;
mod picker;
mod popup;
mod preview;
mod problems;
mod project_search;
mod pull;
mod references;
mod rename;
mod search_bar;
mod semantic;
mod session;
mod settings;
mod settings_ui;
mod shell_command;
mod signature;
mod single;
mod status_bar;
#[cfg(target_os = "macos")]
mod swipe;
mod tabs;
mod terminal;
mod theme;
mod titlebar;
mod ui;
#[cfg(test)]
mod ui_test;
mod update;
mod watch;
mod welcome;
mod widget;
mod workspace_edit;

use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use commands::Cmd;
use editor_config::keys::Chord;
use editor_core::grapheme::next_grapheme_boundary;
use editor_core::workspace::find_root;
use editor_core::{
    Close, Command, DocId, Document, Encoding, Movement, PaneId, Range, Tags, Workspace,
};
use editor_project::tree::Tree;
use editor_syntax::{Parsed, Syntax, language};
use iced::widget::pane_grid::Axis;
use iced::widget::{column, container, operation, space, stack};
use iced::{Element, Event, Subscription, Task, event, keyboard, window};
use keymap::{Action, Global, KeyPress, Keymap, Resolved};
use modal::{Choice, Modal};
use omnibar::Omnibar;
use search_bar::SearchBar;
use theme::AppTheme;

/// Parse time allowed on the UI thread after an edit; beyond it the parse
/// moves to another thread and the previous highlighting (mapped onto the
/// new text) stays meanwhile. Typing in a 10,000-line Rust file takes
/// 0.4 ms on average.
const PARSE_BUDGET: Duration = Duration::from_millis(3);

struct App {
    ws: Workspace,
    panes: panes::Panes,
    /// None if the system clipboard is unavailable (copy/paste become no-ops).
    clipboard: Option<arboard::Clipboard>,
    /// The last text copied without a selection: whole lines, pasted above
    /// the cursor's while the clipboard still holds them.
    copied_lines: Option<String>,
    /// The find/replace bar, when open. It works on the active document.
    search: Option<SearchBar>,
    /// The omnibar (Ctrl+Shift+K), or another list in its panel.
    omnibar: Option<Box<Omnibar>>,
    /// Lines per page as last reported by the editor (for commands from the bar).
    page_lines: usize,
    /// Tabs being closed one after the other, each asking about unsaved
    /// changes. While it is set other close requests are ignored.
    closing: Option<Closing>,
    /// Syntax of each document, for the path it was detected from.
    syntaxes: HashMap<DocId, DocSyntax>,
    theme: AppTheme,
    /// System dialogs open. They are owned by the window but, being async
    /// (another thread), do not disable it: meanwhile input is ignored here.
    dialogs: usize,
    /// The last message for the user, in the status bar until dismissed: the
    /// outcome of a command, what a server says, a problem in the background.
    /// What needs an answer, or must not be missed, is a [`Modal`].
    notice: Option<String>,
    /// The in-app modal (close confirmation, error), when shown. Meanwhile
    /// the rest of the window ignores input.
    modal: Option<Modal>,
    /// Modals that came while another was shown, in order (see
    /// [`Self::show_modal`]).
    modals: VecDeque<Modal>,
    /// The first key of a two-key shortcut: the next key completes it.
    chord: Option<Chord>,
    keymap: Keymap,
    menu: Option<menu::Menu>,
    window: titlebar::State,
    lsp: lsp::Lsp,
    diagnostics: diagnostics::Diagnostics,
    /// Diagnostics (and hover) at the mouse or the cursor.
    popup: Option<popup::Popup>,
    /// Counter of tickets of LSP requests (see `goto::Ticket`).
    generation: u64,
    /// The go-to-definition waiting for its answer.
    definition: Option<goto::Ticket>,
    /// The hover request waiting for its answer (to cancel it).
    hover_request: editor_lsp::Requests,
    /// Bumped to center the view on the cursor (after a jump).
    center: u64,
    /// Where the jumps came from (Alt+←/→).
    nav: nav::History,
    /// The completion list, from the request to its answer and while
    /// typing the word.
    completion: Option<completion::Session>,
    /// A word char was typed: the completion opens after a pause
    /// (generation, document).
    completion_delay: Option<(u64, DocId)>,
    /// The formatting requests waiting for their answer.
    formatting: format::Waiting,
    /// The rename field (F2), while open.
    rename: Option<rename::Field>,
    /// The `prepareRename` waiting for its answer.
    rename_prepare: Option<goto::Ticket>,
    /// The rename waiting for its edits.
    rename_request: Option<rename::Pending>,
    /// The quick fixes and refactorings at the cursor (Ctrl+.).
    code_actions: code_action::CodeActions,
    /// The signature help popup, while the cursor is in a call.
    signature: Option<signature::Session>,
    settings: settings::Settings,
    sidebar: file_tree::Sidebar,
    link: link::Link,
    outline: outline::Outline,
    inlay_hints: inlay_hints::InlayHints,
    lightbulb: lightbulb::Lightbulb,
    occurrences: occurrences::Occurrences,
    semantic: pull::Pull<semantic::Token>,
    watch: watch::Watch,
    project_search: project_search::ProjectSearch,
    terminals: terminal::Terminals,
    previews: preview::Previews,
    /// The settings with controls, over the editor of a pane.
    settings_ui: Option<settings_ui::SettingsUi>,
    welcome: welcome::Welcome,
    updates: update::Updates,
    git: git::Git,
    debug: debug::Debug,
    session: session::Session,
    frame_times: frame_times::FrameTimes,
    huge: huge::Huge,
    logs: logs::Logs,
    /// Everything is saved and the servers are stopping: no more input.
    quitting: bool,
}

struct DocSyntax {
    /// The language detected: "save as" or a shebang may change it.
    language: Option<&'static str>,
    /// None: no known language, or a huge file.
    syntax: Option<Syntax>,
}

/// The language of a document: from its file name, otherwise from its
/// first or last lines (see `language::detect`).
pub(crate) fn doc_language(doc: &Document) -> Option<&'static language::LanguageConfig> {
    let path = doc.buffer().path();
    // An old text of a file: the file's language.
    let path = path.or_else(|| doc.buffer().version_of().map(|(p, _)| p));
    language::detect(path, doc.rope())
}

/// A finished background parse (taken once; `Message` must be `Clone`).
#[derive(Clone)]
struct ParseResult(Arc<Mutex<Option<Parsed>>>);

impl std::fmt::Debug for ParseResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ParseResult")
    }
}

#[derive(Debug)]
struct Closing {
    /// Still to close, in order: a tab of a pane or, quitting, the
    /// document whatever the pane.
    queue: Vec<(PaneId, DocId)>,
    /// Quit once every tab in the queue is closed.
    exit: bool,
}

#[derive(Debug, Clone)]
enum Message {
    Edit(PaneId, widget::Edit),
    /// The mouse over the editor's text (rest, movement).
    Pointer(PaneId, widget::Pointer),
    Search(search_bar::Msg),
    Omnibar(omnibar::Msg),
    /// The answer to a hover request.
    Hover(goto::Ticket, Box<hover::HoverResult>),
    /// The answer to a go-to-definition.
    Definition(
        goto::Ticket,
        editor_lsp::Encoding,
        Box<goto::DefinitionResult>,
    ),
    /// The answer to the definition request of a link (Ctrl over a symbol).
    Link(
        goto::Ticket,
        editor_lsp::Encoding,
        Box<goto::DefinitionResult>,
    ),
    /// The answer to a references request.
    References(
        goto::Ticket,
        editor_lsp::Encoding,
        Box<references::ReferencesResult>,
    ),
    Menu(menu::Msg),
    /// Opens a menu under the mouse.
    OpenMenu(menu::Which),
    Window(titlebar::Msg),
    Outline(outline::Msg),
    Tab(PaneId, tabs::Msg),
    /// The splits and the tabs dragged between panes.
    Pane(panes::Msg),
    /// A key press from the subscription (see `App::key`).
    Key(KeyPress, event::Status),
    /// A key handled by the app wherever the focus is; the status says
    /// whether a widget (the search field, for Esc) already used it.
    Global(Global, event::Status),
    Tree(file_tree::Msg),
    ProjectSearch(project_search::Msg),
    Term(terminal::Msg),
    Problems(problems::Msg),
    Debug(debug::Msg),
    Preview(preview::Msg),
    SettingsUi(settings_ui::Msg),
    Welcome(welcome::Msg),
    Git(git::Msg),
    /// Changes on disk (file watcher).
    Fs(Vec<editor_project::watcher::FsEvent>),
    /// A path from a process that just started (see [`single`]).
    HandedOver(single::Request),
    /// Something happened in a thread (see [`background::report`]).
    Report(String),
    /// The event loop runs.
    Started,
    /// The window's close button.
    CloseWindow,
    /// Ctrl+O dialog result.
    OpenPicked(Option<PathBuf>),
    /// Ctrl+Shift+O dialog result: the new workspace root.
    FolderPicked(Option<PathBuf>),
    /// "Save as" dialog result for `id`; `closing` if a close is waiting on it.
    SavePicked {
        id: DocId,
        path: Option<PathBuf>,
        closing: bool,
    },
    /// A button of the in-app modal.
    Modal(Choice),
    /// A background parse of a document finished.
    Parsed(DocId, ParseResult),
    Lsp(lsp::Msg),
    Status(status_bar::Msg),
    Update(update::Msg),
    Completion(completion::Msg),
    Rename(rename::Msg),
    CodeAction(code_action::Msg),
    InlayHints(inlay_hints::Msg),
    Lightbulb(lightbulb::Msg),
    Occurrences(occurrences::Msg),
    Semantic(semantic::Msg),
    Signature(signature::Msg),
    /// The edits of a formatting request (`None`: timed out).
    Formatted(format::Pending, Box<format::FormatResult>),
}

impl App {
    fn new(ws: Workspace) -> Self {
        let sidebar = file_tree::Sidebar::new(ws.root());
        Self {
            panes: panes::Panes::new(ws.pane()),
            ws,
            copied_lines: None,
            clipboard: arboard::Clipboard::new()
                .inspect_err(|e| tracing::warn!("appunti non disponibili: {e}"))
                .ok(),
            search: None,
            omnibar: None,
            page_lines: 1,
            closing: None,
            syntaxes: HashMap::new(),
            theme: AppTheme::dark(),
            dialogs: 0,
            notice: None,
            modal: None,
            modals: VecDeque::new(),
            chord: None,
            keymap: Keymap::default(),
            menu: None,
            window: titlebar::State::default(),
            lsp: lsp::Lsp::new(),
            diagnostics: diagnostics::Diagnostics::default(),
            popup: None,
            generation: 0,
            definition: None,
            hover_request: Vec::new(),
            center: 0,
            nav: nav::History::default(),
            completion: None,
            completion_delay: None,
            formatting: format::Waiting::default(),
            rename: None,
            rename_prepare: None,
            rename_request: None,
            code_actions: code_action::CodeActions::default(),
            signature: None,
            settings: settings::Settings::default(),
            sidebar,
            link: link::Link::default(),
            outline: outline::Outline::default(),
            inlay_hints: inlay_hints::InlayHints::default(),
            lightbulb: lightbulb::Lightbulb::default(),
            occurrences: occurrences::Occurrences::default(),
            semantic: pull::Pull::default(),
            watch: watch::Watch::default(),
            project_search: project_search::ProjectSearch::default(),
            terminals: terminal::Terminals::default(),
            previews: preview::Previews::default(),
            settings_ui: None,
            welcome: welcome::Welcome::default(),
            updates: update::Updates::default(),
            git: git::Git::default(),
            debug: debug::Debug::default(),
            session: session::Session::default(),
            frame_times: frame_times::FrameTimes::default(),
            huge: huge::Huge::default(),
            logs: logs::Logs::default(),
            quitting: false,
        }
    }

    /// Shows a dialog: user input is ignored until its result arrives.
    fn dialog<T: Send + 'static>(
        &mut self,
        task: Task<T>,
        on_result: impl Fn(T) -> Message + Send + 'static,
    ) -> Task<Message> {
        self.dialogs += 1;
        task.map(on_result)
    }

    /// Messages from the user (keys, clicks), as opposed to results of
    /// background work and dialogs.
    fn is_user_input(message: &Message) -> bool {
        match message {
            Message::Search(msg) => !matches!(msg, search_bar::Msg::Counted { .. }),
            Message::Omnibar(msg) => msg.is_input(),
            Message::Debug(msg) => msg.is_input(),
            Message::Preview(msg) => matches!(msg, preview::Msg::Link(_)),
            Message::Edit(..)
            | Message::Pointer(..)
            | Message::Menu(_)
            | Message::OpenMenu(_)
            | Message::Tab(..)
            | Message::Global(..)
            | Message::Key(..)
            | Message::Problems(_)
            | Message::SettingsUi(_)
            | Message::Welcome(_)
            | Message::CloseWindow => true,
            Message::Tree(msg) => !matches!(
                msg,
                file_tree::Msg::Scrolled { .. } | file_tree::Msg::Moving(_)
            ),
            Message::ProjectSearch(msg) => !matches!(
                msg,
                project_search::Msg::Results(..)
                    | project_search::Msg::Refresh(_)
                    | project_search::Msg::Scrolled { .. }
            ),
            Message::Term(msg) => match msg {
                terminal::Msg::Event(event) => !matches!(
                    event,
                    widget::terminal::TermEvent::Resize(_) | widget::terminal::TermEvent::Focus(_)
                ),
                terminal::Msg::Notice(..) | terminal::Msg::EndResize => false,
                _ => true,
            },
            Message::Window(_) => false,
            Message::Outline(msg) => {
                matches!(msg, outline::Msg::Jump(_) | outline::Msg::Reveal(..))
            }
            // A drag must end even under a dialog.
            Message::Pane(_)
            | Message::OpenPicked(_)
            | Message::FolderPicked(_)
            | Message::Fs(_)
            | Message::HandedOver(_)
            | Message::Started
            | Message::Report(_)
            | Message::Update(_)
            | Message::SavePicked { .. }
            | Message::Modal(_)
            | Message::Definition(..)
            | Message::Link(..)
            | Message::Hover(..)
            | Message::Parsed(..)
            | Message::Formatted(..)
            | Message::References(..) => false,
            Message::Lsp(_) | Message::InlayHints(_) | Message::Semantic(_) => false,
            Message::Git(msg) => {
                matches!(
                    msg,
                    git::Msg::Revert
                        | git::Msg::Close
                        | git::Msg::Open(_)
                        | git::Msg::Compare(..)
                        | git::Msg::Step { .. }
                        | git::Msg::Leave
                        | git::Msg::MoreCommits
                        | git::Msg::ToggleCommits
                        | git::Msg::ToggleCommit(_)
                        | git::Msg::OpenPast(..)
                        | git::Msg::OpenFile(_)
                )
            }
            Message::Status(_) => true,
            Message::Completion(msg) => matches!(msg, completion::Msg::Click(_)),
            Message::Rename(msg) => matches!(msg, rename::Msg::Input(_) | rename::Msg::Submit),
            Message::CodeAction(msg) => matches!(msg, code_action::Msg::Click(_)),
            Message::Signature(_) | Message::Lightbulb(_) | Message::Occurrences(_) => false,
        }
    }

    fn doc(&self) -> &Document {
        self.ws.active_doc()
    }

    /// The primary range of the active view.
    fn primary(&self) -> Range {
        self.ws.selection().primary()
    }

    fn timed_update(&mut self, message: Message) -> Task<Message> {
        let start = Instant::now();
        let task = self.update(message);
        self.log_notice();
        self.frame_times.updated(start);
        task
    }

    fn timed_view(&self) -> Element<'_, Message> {
        let start = Instant::now();
        let view = self.view();
        self.frame_times.viewed(start);
        view
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        if (self.dialogs > 0 || self.quitting) && Self::is_user_input(&message) {
            return Task::none();
        }
        let message = match message {
            // For the shell: not a shortcut, not a key of the app.
            Message::Key(_, event::Status::Captured)
                if self.terminals.focused() && self.modal.is_none() =>
            {
                return Task::none();
            }
            Message::Key(press, status) => match self.key(&press) {
                Some(key) => Message::Global(key, status),
                None => return Task::none(),
            },
            message => message,
        };
        // With a modal shown only its keys (Enter, Esc) get through.
        if let (Some(modal), true) = (&self.modal, Self::is_user_input(&message)) {
            return match message {
                Message::Global(Global::Enter { .. }, _) => {
                    let choice = modal.default_choice();
                    self.update(Message::Modal(choice))
                }
                Message::Global(Global::Escape, _) => self.update(Message::Modal(Choice::Dismiss)),
                _ => Task::none(),
            };
        }
        // Documents do not change here, and the output of a program may come
        // sixty times a second.
        if let Message::Term(msg) = message {
            return self.terminal_message(msg);
        }
        if matches!(
            message,
            Message::OpenPicked(_) | Message::FolderPicked(_) | Message::SavePicked { .. }
        ) {
            self.dialogs = self.dialogs.saturating_sub(1);
        }
        // Any key or click hides the popup.
        if matches!(message, Message::Edit(..) | Message::Global(..)) {
            self.hide_popup();
            let was_open = self.git.popup.take().is_some();
            if was_open && matches!(message, Message::Global(Global::Escape, _)) {
                return Task::none();
            }
        }
        // The editors behind the settings, the one under the welcome page or
        // of an empty pane take no input.
        if let Message::Edit(pane, _) | Message::Pointer(pane, _) = &message
            && (self.settings_ui.is_some() || self.editor_hidden(*pane))
        {
            return Task::none();
        }
        let before = (self.ws.active_id(), self.doc().revision());
        let compared = self.comparing(self.ws.pane());
        let searching = self.search.is_some();
        let task = match message {
            Message::Pointer(pane, pointer) => self.pointer(pane, pointer),
            Message::Edit(pane, edit) => {
                self.focus_pane(pane);
                self.page_lines = edit.page_lines;
                // The editor has the focus again (a click): the field goes.
                self.rename = None;
                self.sidebar.focused = false;
                self.terminals.leave_find();
                self.edit(edit.action)
            }
            Message::Search(msg) => self.search_message(msg),
            Message::Omnibar(msg) => self.omnibar_message(msg),
            Message::Hover(ticket, result) => {
                self.hover_result(ticket, *result);
                Task::none()
            }
            Message::Formatted(pending, result) => self.formatted(pending, *result),
            Message::Rename(msg) => self.rename_message(msg),
            Message::CodeAction(msg) => self.code_action_message(msg),
            Message::InlayHints(msg) => self.inlay_hints_message(msg),
            Message::Lightbulb(msg) => self.lightbulb_message(msg),
            Message::Occurrences(msg) => self.occurrences_message(msg),
            Message::Semantic(msg) => self.semantic_message(msg),
            Message::References(ticket, encoding, result) => {
                self.references_result(ticket, encoding, *result)
            }
            Message::Definition(ticket, encoding, result) => {
                self.definition_result(ticket, encoding, *result)
            }
            Message::Link(ticket, encoding, result) => {
                self.link_result(ticket, encoding, *result);
                Task::none()
            }
            Message::Tab(pane, tabs::Msg::Activate(id)) => {
                self.focus_pane(pane);
                self.ws.activate(id);
                self.panes.start_drag(pane, id);
                operation::focus(widget::EDITOR_ID)
            }
            Message::Tab(pane, tabs::Msg::Over(id)) => {
                self.panes.over_tab(pane, id);
                Task::none()
            }
            Message::Tab(_, tabs::Msg::Left(id)) => {
                self.panes.left_tab(id);
                Task::none()
            }
            Message::Tab(pane, tabs::Msg::Close(id)) => self.request_close(vec![(pane, id)], false),
            Message::Tab(pane, tabs::Msg::Show(show)) => {
                self.focus_pane(pane);
                self.show_preview(pane, show)
            }
            Message::Tab(pane, tabs::Msg::Menu) => {
                self.focus_pane(pane);
                return self.update(Message::OpenMenu(menu::Which::Pane));
            }
            Message::Pane(msg) => self.pane_message(msg),
            Message::OpenMenu(which) => {
                self.close_popups();
                let mut folders = Vec::new();
                if which == menu::Which::Project {
                    folders = editor_config::recent_folders();
                    folders.retain(|f| self.ws.root() != Some(f));
                }
                let mut at = file_tree::cursor();
                if which != menu::Which::Pane {
                    // Right below the title bar.
                    at.y = titlebar::HEIGHT - ui::GRID;
                }
                self.menu = Some(menu::Menu::new(which, at, folders));
                Task::none()
            }
            Message::Menu(menu::Msg::Close) => {
                self.menu = None;
                Task::none()
            }
            Message::Menu(menu::Msg::Pick(cmd)) => {
                self.menu = None;
                self.run(cmd)
            }
            Message::Menu(menu::Msg::Folder(path)) => {
                self.menu = None;
                return self.update(Message::FolderPicked(Some(path)));
            }
            Message::Window(msg) => self.window_message(msg),
            Message::Outline(msg) => self.outline_message(msg),
            Message::Global(key, status) => self.global(key, status),
            Message::Tree(msg) => self.tree_message(msg),
            Message::Git(msg) => self.git_message(msg),
            Message::ProjectSearch(msg) => self.project_search_message(msg),
            Message::Debug(msg) => self.debug_message(msg),
            Message::Problems(msg) => self.problem_message(msg),
            Message::Preview(msg) => self.preview_message(msg),
            Message::SettingsUi(msg) => self.settings_ui_message(msg),
            Message::Welcome(msg) => self.welcome_message(msg),
            Message::Fs(events) => {
                self.fs_events(events);
                Task::none()
            }
            Message::HandedOver(request) => self.handed_over(&request),
            Message::Key(..) | Message::Term(_) => Task::none(),
            Message::Report(text) => {
                self.notice = Some(text);
                Task::none()
            }
            Message::Started => {
                #[cfg(target_os = "macos")]
                {
                    mac_menu::remove_quit();
                    mac_window::hide_buttons();
                }
                Task::none()
            }
            Message::CloseWindow => self.request_quit(),
            Message::OpenPicked(path) => match path {
                Some(path) => self.open(path),
                None => Task::none(),
            },
            Message::FolderPicked(None) => operation::focus(widget::EDITOR_ID),
            Message::FolderPicked(Some(path)) => {
                let closing = terminal::Closing::Folder(path.clone());
                if !self.is_root(&path) && self.asks_about_terminals(&closing) {
                    return operation::focus(file_tree::KEYBOARD_ID);
                }
                self.change_folder(path)
            }
            Message::SavePicked { id, path, closing } => self.save_picked(id, path, closing),
            Message::Modal(choice) => self.modal_choice(choice),
            Message::Parsed(id, result) => {
                let parsed = result.0.lock().ok().and_then(|mut p| p.take());
                if let Some(Some(syntax)) = self.syntaxes.get_mut(&id).map(|s| s.syntax.as_mut()) {
                    match parsed {
                        Some(parsed) => syntax.finish_job(parsed),
                        None => syntax.abandon_job(),
                    }
                }
                Task::none()
            }
            Message::Lsp(msg) => self.lsp_message(msg),
            Message::Status(status_bar::Msg::Install(id)) => self.install_server(id),
            Message::Status(status_bar::Msg::Restart(id)) => {
                self.lsp_message(lsp::Msg::Restart(id))
            }
            Message::Status(status_bar::Msg::Run(cmd)) => self.run(cmd),
            Message::Status(status_bar::Msg::Update) => self.update_message(update::Msg::Open),
            Message::Update(msg) => self.update_message(msg),
            Message::Status(status_bar::Msg::DismissMessage) => {
                self.notice = None;
                Task::none()
            }
            Message::Completion(msg) => self.completion_message(msg),
            Message::Signature(msg) => self.signature_message(msg),
        };
        self.sync_panes();
        let tabs = self.reveal_tabs();
        if self.omnibar.is_none() && self.settings_ui.is_none() {
            // Closed by a choice that moved the keyboard by itself.
            self.terminals.keep_focus();
        }
        // Another tab: the tree shows its file.
        if self.ws.active_id() != before.0
            && self.sidebar.visible
            && let Some(path) = self.ws.active_doc().buffer().path()
        {
            self.sidebar.tree.reveal(path);
        }
        if self.modal.is_none() {
            self.modal = self.modals.pop_front();
        }
        self.show_conflict();
        self.sync_watched_files();
        let parse = self.sync_docs();
        self.sync_session();
        let completion = self.sync_completion();
        let signature = self.sync_signature();
        self.sync_code_actions();
        // Another document or a changed text: the match count must be redone.
        let recount = match &mut self.search {
            Some(bar) if (self.ws.active_id(), self.ws.active_doc().revision()) != before => {
                bar.recount(self.ws.active_doc()).map(Message::Search)
            }
            _ => Task::none(),
        };
        // The comparison and the editor take each other's place: the keyboard
        // follows, unless a field has just opened.
        let opened =
            self.omnibar.is_some() || self.rename_open() || (self.search.is_some() && !searching);
        let focus = if self.comparing(self.ws.pane()) != compared && !opened {
            operation::focus(widget::EDITOR_ID)
        } else {
            Task::none()
        };
        Task::batch([task, recount, parse, completion, signature, focus, tabs])
    }

    /// After every message: hands the changes of every document to its
    /// syntax and its language server, then brings the syntax of those on
    /// screen up to date.
    fn sync_docs(&mut self) -> Task<Message> {
        self.sync_prefs();
        self.sync_huge();
        self.syntaxes.retain(|id, _| self.ws.get(*id).is_some());
        let ids: Vec<DocId> = self.ws.ids().collect();
        for id in ids {
            let Some(doc) = self.ws.get_mut(id) else {
                continue;
            };
            doc.track_changes();
            let changes = doc.take_changes();
            if changes.is_empty() {
                continue;
            }
            self.project_search.files_changed();
            // A syntax of another language is replaced by `sync_syntax`.
            if let Some(entry) = self.syntaxes.get_mut(&id)
                && let Some(syntax) = &mut entry.syntax
            {
                syntax.edit(&editor_core::byte_edit::byte_edits(&changes));
            }
            self.diagnostics.map(id, &changes);
            self.nav.map(id, &changes);
            let path = self.ws.get(id).and_then(|d| d.buffer().path());
            self.debug.map(id, path, &changes);
            self.outline.map(id, &changes);
            self.inlay_hints.map(id, &changes);
            semantic::map(&mut self.semantic, id, &changes);
            self.completion_map(id, &changes);
            self.signature_map(id, &changes);
            self.lsp_changed(id, &changes);
            self.huge_changed(id, &changes);
        }
        let lsp = self.sync_lsp();
        let (syntax, git) = (self.sync_syntax(), self.sync_git());
        let hints = Task::batch([self.sync_inlay_hints(), self.sync_semantic()]);
        let (outline, search) = (self.sync_outline(), self.sync_project_search());
        let bulb = Task::batch([self.sync_lightbulb(), self.sync_occurrences()]);
        Task::batch([lsp, syntax, git, hints, outline, search, bulb])
    }

    fn sync_syntax(&mut self) -> Task<Message> {
        Task::batch(
            self.ws
                .visible()
                .into_iter()
                .map(|id| self.sync_syntax_of(id)),
        )
    }

    /// The syntax of a document on screen: language detection (also after "save
    /// as"), then a parse within `PARSE_BUDGET` or, past it, on another
    /// thread.
    fn sync_syntax_of(&mut self, id: DocId) -> Task<Message> {
        let Some(doc) = self.ws.get(id) else {
            return Task::none();
        };
        let config = doc_language(doc).filter(|_| !self.huge.contains(id));
        let language = config.map(|c| c.name);
        let entry = match self.syntaxes.get_mut(&id) {
            Some(entry) if entry.language == language => entry,
            _ => {
                // Edits made before this syntax existed are in its first parse.
                let syntax = config.and_then(Syntax::new);
                self.syntaxes
                    .entry(id)
                    .insert_entry(DocSyntax { language, syntax })
                    .into_mut()
            }
        };
        let Some(syntax) = &mut entry.syntax else {
            return Task::none();
        };
        if !syntax.needs_parse() || syntax.parse(doc.rope(), Some(PARSE_BUDGET)) {
            return Task::none();
        }
        let job = syntax.start_job(doc.rope());
        Task::perform(background::run("parse", move || job.run()), move |parsed| {
            Message::Parsed(id, ParseResult(Arc::new(Mutex::new(parsed))))
        })
    }

    /// The next start without a folder reopens this one.
    fn remember_folder(&self) {
        match self.ws.root() {
            Some(root) => tracing::info!("cartella: {}", root.display()),
            None => tracing::info!("nessuna cartella"),
        }
        // Tests must not touch the user's data.
        if !cfg!(test)
            && let Some(root) = self.ws.root()
            && let Err(e) = editor_config::save_last_folder(root)
        {
            tracing::warn!("ultima cartella non salvata: {e}");
        }
        single::folder_changed(self.ws.root());
        #[cfg(windows)]
        if !cfg!(test) {
            jump_list::update(editor_config::recent_folders());
        }
    }

    /// The answer to a command that needs a folder when none is open.
    fn no_folder(&mut self) -> Task<Message> {
        self.notice = Some(t!("No folder open: use File → Open Folder").to_owned());
        Task::none()
    }

    fn open_folder(&mut self) -> Task<Message> {
        let task = dialog::pick_folder(self.ws.root());
        self.dialog(task, Message::FolderPicked)
    }

    /// A key from the subscription: the app's shortcuts (two-key ones too),
    /// then the fixed keys. None: nothing to do (a modifier, the first key
    /// of a chord).
    fn key(&mut self, press: &KeyPress) -> Option<Global> {
        let Some(chord) = keymap::chord(&press.key, press.physical, press.modifiers) else {
            return keymap::fixed(&press.key, press.modifiers);
        };
        let first = self.chord.take();
        let mut resolved = self.keymap.resolve(first, chord);
        if first.is_some() && self.omnibar.is_some() {
            match resolved {
                // A shortcut that opened it was the start of something else.
                Resolved::Run(_) if self.omnibar.as_ref().is_some_and(|o| o.is_empty()) => {
                    self.omnibar = None;
                }
                _ => resolved = self.keymap.resolve(None, chord),
            }
        }
        match resolved {
            Resolved::Run(cmd) => Some(Global::Run(cmd)),
            Resolved::RunPending(cmd, first) => {
                self.chord = Some(first);
                Some(Global::Run(cmd))
            }
            Resolved::Pending(first) => {
                self.chord = Some(first);
                self.menu = None;
                None
            }
            // Ctrl+Z is the editor's, but with the tree it undoes a deletion.
            Resolved::None
                if self.sidebar.focused
                    && self.sidebar.mode == file_tree::Mode::Files
                    && self.keymap.editor_command(&chord) == Some(Cmd::Undo) =>
            {
                Some(Global::Run(Cmd::Undo))
            }
            Resolved::None => keymap::fixed(&press.key, press.modifiers),
        }
    }

    fn global(&mut self, key: Global, status: event::Status) -> Task<Message> {
        // Any key closes the menu; Esc does nothing else.
        if self.menu.take().is_some() && key == Global::Escape {
            return Task::none();
        }
        if key == Global::Escape {
            self.panes.cancel_drag();
            self.sidebar.cancel_drag();
        }
        // Keys that do something else close the completion.
        if !matches!(
            key,
            Global::Other
                | Global::Arrow { .. }
                | Global::Extend { .. }
                | Global::Side { .. }
                | Global::Delete
                | Global::Enter { .. }
                | Global::EnterAside
                | Global::Tab { .. }
                | Global::Escape
                | Global::Run(Cmd::Complete | Cmd::SignatureHelp)
        ) {
            self.close_completion();
        }
        if matches!(key, Global::Run(_)) {
            self.close_code_actions();
        }
        // While it is open its field has the keyboard.
        if let Some(task) = self.omnibar_key(key) {
            return task;
        }
        // So has the one that searches in the terminal.
        if self.terminals.finding() {
            let msg = match key {
                Global::Escape => Some(terminal::Msg::FindClose),
                Global::Enter { shift } => Some(terminal::Msg::Find { up: !shift }),
                Global::Arrow { down } => Some(terminal::Msg::Find { up: !down }),
                _ => None,
            };
            if let Some(msg) = msg {
                return self.terminal_message(msg);
            }
        }
        // The settings have it; a command closes them (see `run`).
        if self.settings_ui.is_some() {
            match key {
                Global::Escape => return self.close_settings_ui(),
                Global::Run(_) => {}
                _ => return Task::none(),
            }
        }
        // The file tree has the keyboard (Ignored: no field used the key).
        if self.omnibar.is_none() && status == event::Status::Ignored {
            let tree_key = match key {
                Global::Arrow { down } => Some(file_tree::TreeKey::Step { down }),
                Global::Extend { down } => Some(file_tree::TreeKey::Extend { down }),
                Global::Side { right } => Some(file_tree::TreeKey::Side { right }),
                Global::Enter { shift: false } => Some(file_tree::TreeKey::Enter),
                Global::Escape => Some(file_tree::TreeKey::Escape),
                Global::Run(Cmd::Rename) => Some(file_tree::TreeKey::Rename),
                Global::Delete => Some(file_tree::TreeKey::Delete),
                Global::Run(Cmd::Undo) => Some(file_tree::TreeKey::Undo),
                _ => None,
            };
            if let Some(task) =
                tree_key.and_then(|k| self.tree_key(k).or_else(|| self.results_key(k)))
            {
                return task;
            }
        }
        match key {
            Global::Run(cmd) => self.run(cmd),
            // The tree's name field (it captures Esc).
            Global::Escape if self.sidebar.editing.is_some() => {
                self.sidebar.editing = None;
                Task::none()
            }
            Global::Escape if self.rename_open() => self.close_rename(),
            Global::Escape if self.welcome_shown(self.ws.pane()) => {
                self.welcome_message(welcome::Msg::Close)
            }
            // Captured: the search field had the focus (it handles Esc).
            Global::Escape if status == event::Status::Captured => self.close_search(),
            Global::Escape if self.comparing(self.ws.pane()).is_some() => {
                self.git.compare = None;
                Task::none()
            }
            Global::Escape if self.code_actions.is_open() => {
                self.close_code_actions();
                Task::none()
            }
            Global::Escape if self.completion_visible() => {
                self.close_completion();
                Task::none()
            }
            Global::Escape if self.signature_visible() => {
                self.close_signature();
                Task::none()
            }
            Global::Escape if self.doc().in_snippet(self.ws.pane()) => {
                self.execute(Command::LeaveSnippet);
                Task::none()
            }
            Global::Escape if self.ws.selection().ranges().len() > 1 => {
                self.execute(Command::CollapseToPrimary);
                Task::none()
            }
            Global::Escape => self.close_search(),
            // Ignored: neither the editor (newline) nor the replace field used it.
            Global::Enter { shift } if status == event::Status::Ignored => {
                if self.search.is_some() {
                    let msg = if shift {
                        search_bar::Msg::Prev
                    } else {
                        search_bar::Msg::Next
                    };
                    self.search_message(msg)
                } else {
                    Task::none()
                }
            }
            Global::Enter { .. }
            | Global::EnterAside
            | Global::Tab { .. }
            | Global::Arrow { .. }
            | Global::Extend { .. }
            | Global::Side { .. }
            | Global::Delete
            | Global::Other => Task::none(),
        }
    }

    /// Runs a command of the registry (shortcut, palette, menu).
    fn run(&mut self, cmd: Cmd) -> Task<Message> {
        // What it does would be hidden behind the dialog.
        if self.settings_ui.is_some() && cmd != Cmd::Settings {
            let focus = self.close_settings_ui();
            return Task::batch([focus, self.run(cmd)]);
        }
        // These move the keyboard elsewhere.
        let omnibar = matches!(
            cmd,
            Cmd::Omnibar
                | Cmd::Palette
                | Cmd::QuickOpen
                | Cmd::GotoSymbol
                | Cmd::GotoLine
                | Cmd::ThemeSelect
        );
        if omnibar || matches!(cmd, Cmd::Find | Cmd::FindReplace) {
            self.sidebar.focused = false;
        }
        // They work on the text of the editor, not on the comparison.
        if matches!(
            cmd,
            Cmd::Find
                | Cmd::FindReplace
                | Cmd::Rename
                | Cmd::CodeAction
                | Cmd::Hover
                | Cmd::Complete
                | Cmd::SignatureHelp
                | Cmd::NextDiagnostic
                | Cmd::PrevDiagnostic
                | Cmd::GotoSymbol
                | Cmd::GotoLine
        ) {
            self.git.compare = None;
        }
        match cmd {
            Cmd::ToggleTerminal => self.toggle_terminal(),
            Cmd::TerminalFind => self.open_terminal_find(),
            Cmd::Problems => self.toggle_problems(),
            Cmd::ToggleBreakpoint => {
                self.toggle_breakpoint(None);
                Task::none()
            }
            Cmd::DebugStart => self.debug_continue(),
            Cmd::DebugSelect => self.choose_debug(true),
            Cmd::DebugRestart => self.debug_restart(),
            Cmd::DebugPanel => self.toggle_debug_panel(),
            Cmd::DebugStop => {
                self.debug_stop();
                Task::none()
            }
            Cmd::DebugPause => {
                self.debug_pause();
                Task::none()
            }
            Cmd::StepOver => {
                self.debug_step(editor_dap::Step::Over);
                Task::none()
            }
            Cmd::StepInto => {
                self.debug_step(editor_dap::Step::Into);
                Task::none()
            }
            Cmd::StepOut => {
                self.debug_step(editor_dap::Step::Out);
                Task::none()
            }
            Cmd::ClearBreakpoints => {
                self.clear_breakpoints();
                Task::none()
            }
            Cmd::SwitchBranch => self.open_branches(git::Purpose::Switch),
            Cmd::DeleteBranch => self.open_branches(git::Purpose::Delete),
            Cmd::RenameBranch => self.start_branch_rename(),
            Cmd::GitCommit => self.git_command(git::Op::Commit),
            Cmd::GitPush => self.git_command(git::Op::Push),
            Cmd::GitPull => self.git_command(git::Op::Pull),
            Cmd::GitFetch => self.git_command(git::Op::Fetch),
            Cmd::GitStash => self.git_command(git::Op::Stash),
            Cmd::GitAmend => self.amend_command(),
            Cmd::GitUnstash => self.open_stashes(),
            Cmd::GitContinue => self.continue_operation(),
            Cmd::GitAbort => self.ask_abort(),
            Cmd::ConflictNext => self.step_conflict(true),
            Cmd::ConflictKeepFirst => self.keep_side(editor_core::conflict::Keep::First),
            Cmd::ConflictKeepSecond => self.keep_side(editor_core::conflict::Keep::Second),
            Cmd::ConflictKeepBoth => self.keep_side(editor_core::conflict::Keep::Both),
            Cmd::GitStageLines => self.stage_lines(),
            Cmd::GitLineCommit => self.open_line_commit(),
            Cmd::MarkdownPreview => self.toggle_preview(),
            Cmd::MarkdownOpenPreview => self.show_preview(self.ws.pane(), preview::Show::Only),
            Cmd::NewTerminal => self.new_terminal(),
            Cmd::TerminalCopy => {
                self.terminal_copy();
                Task::none()
            }
            Cmd::TerminalPaste => {
                self.terminal_paste();
                Task::none()
            }
            Cmd::ToggleInlayHints => {
                self.inlay_hints.hidden = !self.inlay_hints.hidden;
                Task::none()
            }
            Cmd::ToggleFrameTimes => {
                self.frame_times.shown = !self.frame_times.shown;
                Task::none()
            }
            Cmd::ToggleSidebar => self.toggle_sidebar(),
            Cmd::ProjectSearch => self.open_project_search(),
            Cmd::NextResult | Cmd::PrevResult => self.step_result(cmd == Cmd::NextResult),
            Cmd::ShowChanges => {
                self.sidebar.visible = true;
                self.tree_message(file_tree::Msg::Mode(file_tree::Mode::Git))
            }
            Cmd::ShowExplorer => {
                self.sidebar.visible = true;
                self.sidebar.mode = file_tree::Mode::Files;
                self.sidebar.focused = true;
                if let Some(path) = self.ws.active_doc().buffer().path() {
                    self.sidebar.tree.reveal(path);
                }
                Task::none()
            }
            Cmd::Find | Cmd::FindReplace => {
                let replace = cmd == Cmd::FindReplace;
                let task = match &mut self.search {
                    Some(bar) => {
                        bar.show_replace = replace;
                        Task::none()
                    }
                    None => {
                        let mut bar = SearchBar::new(self.ws.active_doc(), self.primary(), replace);
                        let task = bar.recount(self.ws.active_doc()).map(Message::Search);
                        self.search = Some(bar);
                        task
                    }
                };
                Task::batch([
                    task,
                    operation::focus(search_bar::QUERY_ID),
                    operation::select_all(search_bar::QUERY_ID),
                ])
            }
            Cmd::Complete => self.invoke_completion(),
            Cmd::Format => self.format(),
            Cmd::FormatSelection => self.format_selection(),
            Cmd::TabLeft | Cmd::TabRight => {
                self.ws.shift_tab(cmd == Cmd::TabRight);
                Task::none()
            }
            Cmd::TabNext | Cmd::TabPrev => {
                self.ws.cycle(cmd == Cmd::TabNext);
                Task::none()
            }
            Cmd::TabClose => self.request_close(vec![(self.ws.pane(), self.ws.active_id())], false),
            Cmd::TabCloseAll => {
                // Those without changes close first, then a question for each
                // of the others.
                let mut all: Vec<_> = self
                    .ws
                    .panes()
                    .flat_map(|pane| self.ws.tabs(pane).iter().map(move |&id| (pane, id)))
                    .collect();
                let ws = &self.ws;
                all.sort_by_key(|&(_, id)| ws.get(id).is_some_and(|d| d.needs_saving()));
                self.request_close(all, false)
            }
            Cmd::SplitRight => self.split(Axis::Vertical),
            Cmd::SplitDown => self.split(Axis::Horizontal),
            Cmd::ToggleSplit => self.toggle_split(),
            Cmd::FocusPane1 => self.focus_nth(0),
            Cmd::FocusPane2 => self.focus_nth(1),
            Cmd::FocusPane3 => self.focus_nth(2),
            Cmd::FileNew => {
                self.new_file();
                operation::focus(widget::EDITOR_ID)
            }
            Cmd::Welcome => self.toggle_welcome(),
            Cmd::ReportIssue => {
                self.report_issue();
                Task::none()
            }
            Cmd::CheckUpdates => self.check_updates(),
            Cmd::FileOpen => {
                let task = dialog::pick_file(self.ws.root());
                self.dialog(task, Message::OpenPicked)
            }
            Cmd::FolderOpen => self.open_folder(),
            Cmd::FileSave => self.save(self.ws.active_id(), false),
            Cmd::FileSaveAs => self.ask_path(self.ws.active_id(), false),
            Cmd::FileToUtf8 => self.convert_to_utf8(),
            Cmd::Quit => self.request_quit(),
            Cmd::OpenLog => self.open_log(false),
            Cmd::OpenLspLog => self.open_log(true),
            Cmd::InstallServer => self.install_active_server(),
            Cmd::RestartServer => self.restart_active_servers(),
            Cmd::InstallShellCommand => self.install_shell_command(),
            Cmd::Settings => self.toggle_settings_ui(),
            Cmd::SettingsFile => self.open_settings(false),
            Cmd::ProjectSettings => self.open_settings(true),
            Cmd::Omnibar => self.open_omnibar(omnibar::Scope::All),
            Cmd::Palette => self.open_omnibar(omnibar::Scope::Commands),
            Cmd::GotoSymbol => self.open_omnibar(omnibar::Scope::Symbols),
            Cmd::GotoLine => self.open_omnibar(omnibar::Scope::Line),
            Cmd::QuickOpen if self.ws.root().is_none() => self.no_folder(),
            Cmd::QuickOpen => self.open_omnibar(omnibar::Scope::Files),
            Cmd::ThemeSelect => self.open_themes(),
            Cmd::NextDiagnostic | Cmd::PrevDiagnostic => {
                self.goto_diagnostic(cmd == Cmd::NextDiagnostic);
                Task::none()
            }
            Cmd::NavBack | Cmd::NavForward => self.navigate(cmd == Cmd::NavBack),
            Cmd::Hover => {
                let head = self.ws.selection().primary().head;
                self.show_popup(head, Vec::new())
            }
            Cmd::Definition => {
                let head = self.ws.selection().primary().head;
                self.goto_definition(head)
            }
            Cmd::References => self.find_references(),
            Cmd::Rename => self.start_rename(),
            Cmd::CodeAction => self.request_code_actions(),
            Cmd::SignatureHelp => self.invoke_signature(),
            Cmd::Undo => self.edit(Action::Edit(Command::Undo)),
            Cmd::Redo => self.edit(Action::Edit(Command::Redo)),
            Cmd::SelectNextOccurrence => self.edit(Action::Edit(Command::SelectNextOccurrence)),
            Cmd::SelectAllOccurrences => self.edit(Action::Edit(Command::SelectAllOccurrences)),
            Cmd::SelectAll => self.edit(Action::Edit(Command::SelectAll)),
            Cmd::IndentLines => self.edit(Action::Edit(Command::IndentLines)),
            Cmd::OutdentLines => self.edit(Action::Edit(Command::OutdentLines)),
            Cmd::ToggleComment | Cmd::AddComment | Cmd::RemoveComment => {
                if self.doc().editing().comment.is_none() {
                    self.notice = Some(t!("No known comment for this language").to_owned());
                }
                self.edit(Action::Edit(match cmd {
                    Cmd::AddComment => Command::AddComment,
                    Cmd::RemoveComment => Command::RemoveComment,
                    _ => Command::ToggleComment,
                }))
            }
            Cmd::MoveLinesUp | Cmd::MoveLinesDown => self.edit(Action::Edit(Command::MoveLines {
                down: cmd == Cmd::MoveLinesDown,
            })),
            Cmd::DuplicateLinesUp | Cmd::DuplicateLinesDown => {
                self.edit(Action::Edit(Command::DuplicateLines {
                    down: cmd == Cmd::DuplicateLinesDown,
                }))
            }
            Cmd::Fold => self.edit(Action::Edit(Command::Fold)),
            Cmd::Unfold => self.edit(Action::Edit(Command::Unfold)),
            Cmd::ToggleFold => self.edit(Action::Edit(Command::ToggleFoldHere)),
            Cmd::FoldAll => self.edit(Action::Edit(Command::FoldAll)),
            Cmd::UnfoldAll => self.edit(Action::Edit(Command::UnfoldAll)),
            Cmd::DeleteLines => self.edit(Action::Edit(Command::DeleteLines)),
            Cmd::CursorAbove | Cmd::CursorBelow => {
                self.edit(Action::Edit(Command::AddCursorVertical {
                    down: cmd == Cmd::CursorBelow,
                }))
            }
            Cmd::Copy => {
                self.copy();
                Task::none()
            }
            Cmd::Cut => {
                if self.copy() {
                    self.execute(if self.copied_lines.is_some() {
                        Command::DeleteLines
                    } else {
                        Command::DeleteSelection
                    });
                }
                Task::none()
            }
            Cmd::Paste => {
                self.close_completion();
                let text = self.clipboard.as_mut().and_then(|c| c.get_text().ok());
                if let Some(text) = text.filter(|t| !t.is_empty()) {
                    // Windows may give back CRLF.
                    let lines = self.copied_lines.as_deref() == Some(&*text.replace("\r\n", "\n"));
                    self.execute(if lines {
                        Command::PasteLines(text)
                    } else {
                        Command::Paste(text)
                    });
                }
                Task::none()
            }
        }
    }

    fn pointer(&mut self, pane: PaneId, pointer: widget::Pointer) -> Task<Message> {
        if pane != self.ws.pane() {
            // Hovers and links are asked for the active view only.
            match pointer {
                widget::Pointer::Focus
                | widget::Pointer::Definition { .. }
                | widget::Pointer::Change { .. }
                | widget::Pointer::Breakpoint { .. }
                | widget::Pointer::Fold { .. }
                | widget::Pointer::Bulb => {
                    self.focus_pane(pane);
                }
                _ => return Task::none(),
            }
        }
        match pointer {
            widget::Pointer::Focus => {}
            widget::Pointer::Fold { line } => {
                return self.edit(Action::Edit(Command::ToggleFold { line }));
            }
            widget::Pointer::Moved => self.hide_popup(),
            widget::Pointer::Bulb => {
                self.hide_popup();
                return self.request_code_actions();
            }
            widget::Pointer::Link { pos } => return self.link_at(pos),
            widget::Pointer::Definition { pos } => {
                self.hide_popup();
                self.clear_link();
                self.execute(Command::SetCursor { pos, extend: false });
                return self.goto_definition(pos);
            }
            widget::Pointer::Breakpoint { line } => {
                self.hide_popup();
                self.toggle_breakpoint(Some(line));
            }
            widget::Pointer::Change { index, line } => {
                self.hide_popup();
                self.show_change(index, line);
            }
            // One popup at a time.
            widget::Pointer::Rest { .. }
                if self.git.popup.is_some() || self.code_actions.is_open() => {}
            widget::Pointer::Rest { pos } => {
                let diagnostics = self.diagnostics.at(self.ws.active_id(), pos);
                return self.show_popup(pos, diagnostics);
            }
        }
        Task::none()
    }

    /// F8 / Shift+F8: the cursor on the next (previous) diagnostic, with
    /// its message.
    fn goto_diagnostic(&mut self, forward: bool) {
        let doc = self.ws.active_id();
        let head = self.ws.selection().primary().head;
        let Some(start) = self.diagnostics.next(doc, head, forward).map(|d| d.start) else {
            return;
        };
        self.execute(Command::SetCursor {
            pos: start,
            extend: false,
        });
        let diagnostics: Vec<_> = self
            .diagnostics
            .of(doc)
            .iter()
            .filter(|d| d.start == start && d.severity != diagnostics::Severity::Hint)
            .cloned()
            .collect();
        self.popup = Some(popup::Popup {
            doc,
            anchor: start,
            diagnostics,
            hover: Vec::new(),
            hover_ticket: None,
            value: None,
            value_ticket: None,
        });
    }

    fn open(&mut self, path: PathBuf) -> Task<Message> {
        self.git.compare = None;
        match self.ws.open(&path) {
            Ok(_) => {
                tracing::debug!("aperto {}", path.display());
                operation::focus(widget::EDITOR_ID)
            }
            Err(e) => {
                self.show_modal(Modal::Error {
                    title: t!("Cannot open the file").to_owned(),
                    details: format!("{}\n{e}", path.display()),
                });
                Task::none()
            }
        }
    }

    /// Also Esc in the other fields (project search): back to the editor.
    fn close_search(&mut self) -> Task<Message> {
        self.search = None;
        operation::focus(widget::EDITOR_ID)
    }

    fn search_message(&mut self, msg: search_bar::Msg) -> Task<Message> {
        let Some(bar) = &mut self.search else {
            return Task::none();
        };
        let primary = self.ws.selection().primary();
        let is_replace_one = matches!(msg, search_bar::Msg::ReplaceOne);
        let outcome = bar.update(msg, self.ws.active_doc(), primary);
        let replaced = matches!(outcome.command, Some(Command::ReplaceRanges(_)));
        if let Some(command) = outcome.command {
            self.execute(command);
        }
        // "Sostituisci": go on to the next match.
        if is_replace_one
            && replaced
            && let Some(bar) = &mut self.search
            && let Some(command) =
                bar.after_replace(self.ws.active_doc(), self.ws.selection().primary())
        {
            self.execute(command);
        }
        if outcome.close {
            return self.close_search();
        }
        outcome.task.map(Message::Search)
    }

    fn edit(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Edit(command) => {
                if let Some(task) = self.code_action_key(&command) {
                    return task;
                }
                if let Some(task) = self.completion_key(&command) {
                    return task;
                }
                // Typing and deleting in the word filter the list; anything
                // else closes it.
                let keeps = matches!(
                    command,
                    Command::InsertText(_)
                        | Command::DeleteBackward
                        | Command::DeleteForward
                        | Command::Move {
                            movement: Movement::Left | Movement::Right,
                            extend: false,
                        }
                );
                if !keeps {
                    self.close_completion();
                }
                let typed = match &command {
                    Command::InsertText(text) => Some(text.clone()),
                    _ => None,
                };
                self.execute(command);
                if let Some(text) = typed {
                    let completion = self.completion_typed(&text);
                    return Task::batch([completion, self.signature_typed(&text)]);
                }
            }
            Action::Run(cmd) => return self.run(cmd),
        }
        Task::none()
    }

    fn execute(&mut self, command: Command) {
        self.edit_in_language(&command);
        self.ws.execute(command, self.page_lines, Instant::now());
    }

    /// In a page with scripts and styles, the comments, quotes and tags of
    /// `command` are those of the language where the primary cursor is.
    fn edit_in_language(&mut self, command: &Command) {
        let comment = matches!(
            command,
            Command::ToggleComment | Command::AddComment | Command::RemoveComment
        );
        if !comment && !matches!(command, Command::InsertText(_) | Command::InsertNewline) {
            return;
        }
        let (id, pane) = (self.ws.active_id(), self.ws.pane());
        let Some(syntax) = self.syntaxes.get(&id).and_then(|s| s.syntax.as_ref()) else {
            return;
        };
        let first = syntax.language_name();
        let jsx = editor_syntax::language::editing(Some(first)).tags == Tags::Jsx;
        if !syntax.has_layers() && (comment || !jsx) {
            return;
        }
        let doc = self.doc();
        let rope = doc.rope();
        let range = doc.selection(pane).primary();
        let at = if comment {
            // Where the text of the line starts.
            let start = rope.line_to_char(rope.char_to_line(range.from()));
            let blank = |c: &char| *c == ' ' || *c == '\t';
            start + rope.chars_at(start).take_while(blank).count()
        } else {
            range.head
        };
        let at = rope.char_to_byte(at);
        let language = syntax.language_at(at);
        let mut editing = self.settings.editing(Some(language));
        // The scripts of a page have no JSX, nor do strings.
        if language != first || (jsx && syntax.in_literal(at)) {
            editing.tags = Tags::None;
        }
        if let Some(doc) = self.ws.get_mut(id) {
            doc.set_editing(editing);
        }
    }

    /// Copies the selection, or the lines of the cursors if nothing is
    /// selected (`copied_lines`); returns false if it could not.
    fn copy(&mut self) -> bool {
        let pane = self.ws.pane();
        let selected = self.doc().copy_text(pane);
        self.copied_lines = match selected {
            Some(_) => None,
            None => Some(self.doc().copy_lines(pane)),
        };
        let Some(text) = selected.or_else(|| self.copied_lines.clone()) else {
            return false;
        };
        let Some(clipboard) = self.clipboard.as_mut() else {
            return false;
        };
        match clipboard.set_text(text) {
            Ok(()) => true,
            Err(e) => {
                self.notice = Some(tf!("Clipboard not available: {e}", e));
                false
            }
        }
    }

    /// Saves `id`, asking for a path if it has none. With `closing`, the
    /// close queue goes on once the document is saved.
    fn save(&mut self, id: DocId, closing: bool) -> Task<Message> {
        let Some(doc) = self.ws.get_mut(id) else {
            return Task::none();
        };
        if doc.buffer().path().is_none() {
            return self.ask_path(id, closing);
        }
        // Closing does not wait for the server.
        if !closing && let Some(task) = self.before_save(id) {
            return task;
        }
        self.save_now(id, closing)
    }

    /// "Save as": where to save `id`, starting from its file.
    fn ask_path(&mut self, id: DocId, closing: bool) -> Task<Message> {
        let path = self.ws.get(id).and_then(|d| d.buffer().path());
        let name = path.and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()));
        let dir = path.and_then(Path::parent).or(self.ws.root());
        let task = dialog::save_file(dir, name);
        self.dialog(task, move |path| Message::SavePicked { id, path, closing })
    }

    /// Saves `id` to its file as it is.
    fn save_now(&mut self, id: DocId, closing: bool) -> Task<Message> {
        let Some(doc) = self.ws.get_mut(id) else {
            return Task::none();
        };
        if doc.buffer().path().is_none() {
            return Task::none();
        }
        if let Some(hash) = doc.disk_conflict() {
            let name = doc.buffer().display_name();
            self.show_modal(Modal::SaveConflict {
                id,
                name,
                hash,
                closing,
            });
            return Task::none();
        }
        let saved = doc.save();
        if saved.is_ok() {
            tracing::debug!("salvato {}", doc.buffer().display_name());
            self.lsp_saved(id);
        }
        match saved {
            Ok(()) if closing => self.close_next(),
            Ok(()) => Task::none(),
            Err(e) => self.save_failed(id, &e),
        }
    }

    fn save_picked(&mut self, id: DocId, path: Option<PathBuf>, closing: bool) -> Task<Message> {
        // Two documents on one file would overwrite each other.
        if let Some(path) = &path
            && self.ws.find_path(path).is_some_and(|other| other != id)
        {
            self.closing = None;
            self.show_modal(Modal::Error {
                title: t!("The file is already open in another tab").to_owned(),
                details: tf!(
                    "{path}\nClose that tab or choose another name.",
                    path = path.display()
                ),
            });
            return Task::none();
        }
        let (Some(path), Some(doc)) = (path, self.ws.get_mut(id)) else {
            // "Save as" cancelled: so is the close.
            self.closing = None;
            return Task::none();
        };
        match doc.save_as(path.clone()) {
            Ok(()) => {
                self.ws.touch_recent(path);
                if closing {
                    self.close_next()
                } else {
                    Task::none()
                }
            }
            Err(e) => self.save_failed(id, &e),
        }
    }

    /// Reports a failed save; a pending close is cancelled.
    fn save_failed(&mut self, id: DocId, e: &std::io::Error) -> Task<Message> {
        self.closing = None;
        let name = self
            .ws
            .get(id)
            .map_or_else(String::new, |d| d.buffer().display_name());
        self.show_modal(Modal::Error {
            title: tf!("Cannot save {name}", name),
            details: e.to_string(),
        });
        Task::none()
    }

    fn is_root(&self, path: &Path) -> bool {
        let same = |root: &Path| root.canonicalize().ok() == path.canonicalize().ok();
        self.ws.root().is_some_and(same)
    }

    fn change_folder(&mut self, path: PathBuf) -> Task<Message> {
        let same = self.is_root(&path);
        self.ws.set_root(path);
        self.sidebar.tree = self.ws.root().map_or_else(Tree::empty, Tree::new);
        self.remember_folder();
        self.start_watcher();
        self.git.folder_changed();
        // Another project, maybe another `.krustycode/config.toml`.
        self.load_settings();
        // It lists the old root's files.
        self.omnibar = None;
        let focus = operation::focus(widget::EDITOR_ID);
        if same {
            return focus;
        }
        self.debug.folder_changed();
        self.session_folder_changed();
        Task::batch([self.terminals_folder_changed(), focus])
    }

    fn convert_to_utf8(&mut self) -> Task<Message> {
        let id = self.ws.active_id();
        if let Some(doc) = self.ws.get_mut(id) {
            let old = doc.buffer().encoding();
            self.notice = Some(if old == Encoding::Utf8 {
                t!("The file is already UTF-8").to_owned()
            } else {
                doc.set_encoding(Encoding::Utf8);
                tf!(
                    "From {encoding} to UTF-8 at the next save",
                    encoding = old.label()
                )
            });
        }
        Task::none()
    }

    /// With the session safe on disk nothing is asked: the next start brings
    /// the unsaved changes back.
    fn request_quit(&mut self) -> Task<Message> {
        if self.closing.is_none() && self.asks_about_terminals(&terminal::Closing::Quit) {
            return operation::focus(file_tree::KEYBOARD_ID);
        }
        self.quit_now()
    }

    fn quit_now(&mut self) -> Task<Message> {
        if self.closing.is_none() && self.flush_session() {
            return self.quit();
        }
        let pane = self.ws.pane();
        let queue = self.ws.ids().map(|id| (pane, id)).collect();
        self.request_close(queue, true)
    }

    /// Closes `ids` in order, asking about unsaved changes; with `exit`,
    /// quits at the end.
    fn request_close(&mut self, ids: Vec<(PaneId, DocId)>, exit: bool) -> Task<Message> {
        if self.closing.is_some() {
            return Task::none();
        }
        self.closing = Some(Closing { queue: ids, exit });
        self.close_next()
    }

    /// Closes the queued tabs up to the first with unsaved changes, and asks
    /// about that one.
    fn close_next(&mut self) -> Task<Message> {
        while let Some(closing) = &self.closing
            && let Some(&(pane, id)) = closing.queue.first()
        {
            // Quitting closes nothing until every question has been answered:
            // "Annulla" must leave all tabs open.
            let outcome = if closing.exit {
                match self.ws.get(id) {
                    Some(doc) if doc.needs_saving() => Close::NeedsConfirmation,
                    _ => Close::Closed,
                }
            } else {
                self.close_tab(pane, id)
            };
            match outcome {
                Close::Closed | Close::NotFound => {
                    if let Some(closing) = &mut self.closing {
                        closing.queue.remove(0);
                    }
                }
                Close::NeedsConfirmation => {
                    self.ws.activate(id);
                    let doc = self.ws.active_doc();
                    let (name, deleted) = (doc.buffer().display_name(), doc.is_deleted());
                    self.show_modal(Modal::ConfirmClose { id, name, deleted });
                    return Task::none();
                }
            }
        }
        let exit = self.closing.take().is_some_and(|c| c.exit);
        if exit {
            self.quit()
        } else {
            operation::focus(widget::EDITOR_ID)
        }
    }

    /// Shows `modal`, after those already waiting for an answer: replacing
    /// one would lose its question (and the close that depends on it).
    pub(crate) fn show_modal(&mut self, modal: Modal) {
        if let Modal::Error { title, details } = &modal {
            tracing::error!("{title}: {details}");
        }
        if self.modal.is_none() {
            self.modal = Some(modal);
        } else if self.modal.as_ref() != Some(&modal) && !self.modals.contains(&modal) {
            self.modals.push_back(modal);
        }
    }

    fn modal_choice(&mut self, choice: Choice) -> Task<Message> {
        if choice == Choice::Report {
            self.report_crash();
            return Task::none();
        }
        let Some(modal) = self.modal.take() else {
            return Task::none();
        };
        if let Modal::Restore { .. } = modal {
            self.restore_choice(choice);
            return operation::focus(widget::EDITOR_ID);
        }
        if let Modal::DiskConflict { id, hash, .. } = modal {
            self.resolve_conflict(id, hash, choice == Choice::Save);
            return operation::focus(widget::EDITOR_ID);
        }
        if let Modal::SaveConflict {
            id, hash, closing, ..
        } = modal
        {
            if choice == Choice::Save {
                self.resolve_conflict(id, hash, false);
                return self.save_now(id, closing);
            }
            // Nothing was saved: nothing closes.
            if closing {
                self.closing = None;
            }
            self.watch.conflicts.retain(|c| *c != id);
            if choice == Choice::Discard {
                self.resolve_conflict(id, hash, true);
            }
            return operation::focus(widget::EDITOR_ID);
        }
        if let Modal::ConfirmInstall { command, .. } = modal {
            return match choice {
                Choice::Save => self.install_confirmed(command),
                _ => Task::none(),
            };
        }
        if let Modal::TerminalsRunning { closing, .. } = modal {
            if choice == Choice::Save {
                return self.terminals_confirmed(closing);
            }
            return operation::focus(match closing {
                terminal::Closing::Tab(_) => widget::terminal::TERMINAL_ID,
                _ => widget::EDITOR_ID,
            });
        }
        if let Modal::Update { found } = &modal {
            return match choice {
                Choice::Save => self.update_confirmed(found),
                _ => operation::focus(widget::EDITOR_ID),
            };
        }
        if let Modal::ConfirmReplace { .. } = modal {
            return match choice {
                Choice::Save => self.replace_in_files(),
                _ => Task::none(),
            };
        }
        if let Modal::ConfirmDiscard {
            path, untracked, ..
        } = modal
        {
            return match choice {
                Choice::Save => self.discard_confirmed(path, untracked),
                _ => Task::none(),
            };
        }
        if let Modal::SwitchUnsaved { to, .. } = modal {
            return match choice {
                Choice::Save => self.save_and_switch(to),
                Choice::Discard => self.switch_now(to, false),
                Choice::Dismiss | Choice::Report => Task::none(),
            };
        }
        if let Modal::SwitchBlocked { to, .. } = modal {
            return match choice {
                Choice::Save => self.switch_now(to, true),
                _ => Task::none(),
            };
        }
        if let Modal::ForceDeleteBranch { name, .. } = modal {
            return match choice {
                Choice::Save => self.delete_branch(name, true),
                _ => Task::none(),
            };
        }
        if let Modal::ConfirmAbort { operation } = modal {
            return match choice {
                Choice::Save => self.abort_operation(operation),
                _ => Task::none(),
            };
        }
        if let Modal::ConfirmDropStash { stash } = modal {
            return match choice {
                Choice::Save => self.drop_stash(stash),
                _ => Task::none(),
            };
        }
        if let Modal::ConfirmDelete { paths, .. } = &modal {
            return match choice {
                Choice::Save => self.delete_files(paths),
                _ => Task::none(),
            };
        }
        let Modal::ConfirmClose { id, .. } = modal else {
            return operation::focus(widget::EDITOR_ID);
        };
        match choice {
            Choice::Save => self.save(id, true),
            Choice::Discard => {
                match &mut self.closing {
                    Some(closing) if closing.exit => {
                        closing.queue.retain(|&(_, queued)| queued != id);
                    }
                    _ => {
                        self.ws.force_close(id);
                    }
                }
                self.close_next()
            }
            Choice::Dismiss | Choice::Report => {
                self.closing = None;
                operation::focus(widget::EDITOR_ID)
            }
        }
    }

    /// Something opens over the editor: its popups would stay above it (a
    /// key closes them by itself, a click elsewhere does not).
    fn close_popups(&mut self) {
        self.close_completion();
        self.close_signature();
        self.close_code_actions();
        self.hide_popup();
        self.git.popup = None;
        self.rename = None;
    }

    /// The popups of the active view. The order is fixed: the rename field
    /// has state and must stay first.
    fn popups(&self) -> Vec<widget::Popup<'_, Message>> {
        let hover = self
            .popup
            .as_ref()
            .filter(|p| p.doc == self.ws.active_id() && !p.is_empty())
            .map(|p| widget::Popup {
                anchor: p.anchor,
                below: false,
                reachable: true,
                content: p.view(&self.theme),
            });
        [
            self.rename_popup(),
            self.completion_popup(),
            self.code_action_popup(),
            self.signature_popup(),
            hover,
            self.change_popup(),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    fn view(&self) -> Element<'_, Message> {
        let status = status_bar::view(self.status_info(), &self.theme).map(Message::Status);
        let [term_splitter, terminal] = self.terminal_panel();
        let main = column![self.panes_view(), term_splitter, terminal];
        // Always the same children: the editor keeps its state when the
        // panel is shown or hidden.
        let (side, splitter): (Element<'_, Message>, Element<'_, Message>) = if self.sidebar.visible
        {
            let active = self.doc().buffer().path();
            let content = match (self.ws.root(), self.sidebar.mode) {
                (None, _) => file_tree::Sidebar::no_folder(&self.theme),
                (Some(_), file_tree::Mode::Files) => {
                    let tree = self.sidebar.view(active, &self.git, &self.theme);
                    self.with_outline(tree.map(Message::Tree))
                }
                (Some(root), file_tree::Mode::Search) => self
                    .project_search
                    .view(root, &self.theme)
                    .map(Message::ProjectSearch),
                (Some(root), file_tree::Mode::Git) => {
                    self.git.view(root, active, &self.theme).map(Message::Git)
                }
            };
            (
                self.sidebar
                    .frame(content, self.git.change_count(), &self.theme),
                file_tree::Sidebar::splitter().map(Message::Tree),
            )
        } else {
            (space().width(0).into(), space().width(0).into())
        };
        let panes = container(iced::widget::row![side, splitter, main])
            .padding([0.0, ui::GAP])
            .height(iced::Length::Fill);
        let main = column![self.title_bar(), panes, status];
        let side_layer: Element<'_, Message> = if self.sidebar.resizing {
            file_tree::Sidebar::resize_layer().map(Message::Tree)
        } else if let Some(layer) = self.terminal_resize_layer() {
            layer
        } else if let Some(menu) = self.sidebar.menu_layer(&self.theme) {
            menu.map(Message::Tree)
        } else if let Some(menu) = self.git.menu_layer(&self.theme) {
            menu.map(Message::Git)
        } else {
            space().into()
        };
        let modal: Element<'_, Message> = match &self.modal {
            Some(modal) => modal.view(&self.theme).map(Message::Modal),
            None => space().into(),
        };
        let menu: Element<'_, Message> = match &self.menu {
            Some(menu) => menu
                .view(&self.keymap, self.window.size(), &self.theme)
                .map(Message::Menu),
            None => space().into(),
        };
        let times = if self.frame_times.shown {
            self.frame_times.overlay(&self.theme)
        } else {
            space().into()
        };
        let edges = self.resize_edges();
        stack![
            main,
            side_layer,
            self.settings_ui_view(),
            self.omnibar_view(),
            menu,
            modal,
            times,
            edges
        ]
        .into()
    }

    fn status_info(&self) -> status_bar::Info<'_> {
        let doc = self.doc();
        let rope = doc.rope();
        let head = self.primary().head;
        let line = rope.char_to_line(head);
        // Graphemes from the start of the line; chars if they are too many.
        let mut column = 1;
        let mut pos = rope.line_to_char(line);
        if head - pos > widget::LONG_LINE {
            column += head - pos;
            pos = head;
        }
        while pos < head {
            pos = next_grapheme_boundary(rope.slice(..), pos);
            column += 1;
        }
        status_bar::Info {
            blank: self.is_blank(self.ws.pane()),
            language: doc_language(doc).map(|c| c.name),
            huge: self.huge.contains(self.ws.active_id()),
            line: line + 1,
            column,
            indent: doc.settings().indent,
            line_ending: doc.buffer().line_ending(),
            encoding: doc.buffer().encoding(),
            servers: self.lsp.statuses(self.ws.active_id()),
            counts: self.diagnostics.counts(),
            blame: self.blame_words(line),
            update: self.updates.pill(),
            message: self.notice.as_deref(),
        }
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            event::listen_with(global_event),
            self.lsp.subscription(),
            self.watch.subscription(),
            background::subscription(),
            single::subscription(),
        ])
    }

    fn title(&self) -> String {
        let doc = self.doc();
        if self.is_blank(self.ws.pane()) {
            return match self.ws.root().and_then(Path::file_name) {
                Some(root) => format!("{} — {APP_TITLE}", root.to_string_lossy()),
                None => APP_TITLE.to_owned(),
            };
        }
        let dirty = if doc.is_modified() { " ●" } else { "" };
        // The workspace folder, like other editors ("main.rs — progetto — Krusty Code").
        match self.ws.root().and_then(Path::file_name) {
            Some(root) => format!(
                "{}{dirty} — {} — {APP_TITLE}",
                doc.buffer().display_name(),
                root.to_string_lossy()
            ),
            None => format!("{}{dirty} — {APP_TITLE}", doc.buffer().display_name()),
        }
    }
}

fn global_event(event: Event, status: event::Status, window: window::Id) -> Option<Message> {
    match event {
        Event::Window(window::Event::CloseRequested) => Some(Message::CloseWindow),
        Event::Window(window::Event::Focused) => {
            single::focused();
            None
        }
        Event::Window(window::Event::Opened { size, .. } | window::Event::Resized(size)) => {
            Some(Message::Window(titlebar::Msg::Resized(window, size)))
        }
        // Also when a widget used it: it may end a drag started elsewhere.
        Event::Mouse(iced::mouse::Event::ButtonReleased(iced::mouse::Button::Left)) => {
            Some(Message::Pane(panes::Msg::Released))
        }
        Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
            file_tree::set_cursor(position);
            None
        }
        Event::Keyboard(keyboard::Event::ModifiersChanged(m)) => {
            file_tree::set_modifiers(m);
            None
        }
        // The side buttons of the mouse: back and forward in the history.
        Event::Mouse(iced::mouse::Event::ButtonPressed(
            iced::mouse::Button::Back | iced::mouse::Button::Other(3),
        )) => Some(Message::Global(Global::Run(Cmd::NavBack), status)),
        Event::Mouse(iced::mouse::Event::ButtonPressed(
            iced::mouse::Button::Forward | iced::mouse::Button::Other(4),
        )) => Some(Message::Global(Global::Run(Cmd::NavForward), status)),
        Event::Keyboard(keyboard::Event::KeyPressed {
            key,
            physical_key,
            modifiers,
            ..
        }) => Some(Message::Key(
            KeyPress {
                key,
                physical: physical_key,
                modifiers,
            },
            status,
        )),
        _ => None,
    }
}

/// On macOS the side buttons of the mouse may come as swipes (see [`swipe`]).
#[cfg(target_os = "macos")]
fn side_buttons() -> Task<Message> {
    Task::run(swipe::listen(), |swipe| {
        let cmd = match swipe {
            swipe::Swipe::Back => Cmd::NavBack,
            swipe::Swipe::Forward => Cmd::NavForward,
        };
        Message::Global(Global::Run(cmd), event::Status::Ignored)
    })
}

#[cfg(not(target_os = "macos"))]
fn side_buttons() -> Task<Message> {
    Task::none()
}

/// On macOS the recent folders in the menu of the Dock and what the Finder
/// opens with the app (see [`dock_menu`]): a folder becomes the folder of the
/// window, a file a tab.
#[cfg(target_os = "macos")]
fn dock_folders() -> Task<Message> {
    Task::run(dock_menu::listen(), |path| {
        if path.is_dir() {
            Message::FolderPicked(Some(path))
        } else {
            Message::OpenPicked(Some(path))
        }
    })
}

#[cfg(not(target_os = "macos"))]
fn dock_folders() -> Task<Message> {
    Task::none()
}

/// The application's name, in the window title.
const APP_TITLE: &str = "Krusty Code";

/// The window icon: 64×64 RGBA, made from `assets/icon.png`.
fn window_icon() -> Option<window::Icon> {
    const RGBA: &[u8] = include_bytes!("../assets/window.rgba");
    window::icon::from_rgba(RGBA.to_vec(), 64, 64)
        .inspect_err(|e| tracing::warn!("icona non valida: {e}"))
        .ok()
}

/// The root without arguments: the current folder, if someone chose it (a
/// terminal is there), or the last one opened, or none.
fn start_root(
    current: Option<PathBuf>,
    chosen: impl Fn(&Path) -> bool,
    opened: impl FnOnce() -> Vec<PathBuf>,
) -> Option<PathBuf> {
    // The root of the disk: watching it would read the whole disk.
    let usable = |p: &PathBuf| p.parent().is_some() && chosen(p);
    current
        .filter(usable)
        .or_else(|| opened().into_iter().find(usable))
}

/// Whether `folder` may be the user's choice, and not where the system starts
/// the programs: on macOS the root of the disk, on Windows the folder of the
/// program (taskbar, Start menu) or one of its own.
fn is_chosen(folder: &Path) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p).ok();
    let Some(folder) = real(folder) else {
        return false;
    };
    let exe = std::env::current_exe().ok().and_then(|exe| real(&exe));
    if exe.as_deref().and_then(Path::parent) == Some(&folder) {
        return false;
    }
    let system = std::env::var_os("SystemRoot").filter(|_| cfg!(windows));
    let system = system.and_then(|dir| real(Path::new(&dir)));
    !system.is_some_and(|dir| folder.starts_with(dir))
}

/// The folders opened, the last first.
fn opened_folders() -> Vec<PathBuf> {
    let last = editor_config::last_folder();
    last.into_iter()
        .chain(editor_config::recent_folders())
        .collect()
}

/// `[-n | --new-window] [path]`: the path, and whether an open window may
/// take it.
/// The argument for a window without a folder (see `update.rs`): without
/// arguments the last one is opened.
const NO_FOLDER: &str = "--no-folder";

fn parse_args(mut args: impl Iterator<Item = OsString>) -> (Option<PathBuf>, bool) {
    let first = args.next();
    if first
        .as_ref()
        .is_some_and(|a| a == "-n" || a == "--new-window")
    {
        return (args.next().map(PathBuf::from), false);
    }
    (first.map(PathBuf::from), true)
}

/// The workspace for the command line: `editor <folder>`, `editor <file>`
/// (rooted at its git repository or folder) or `editor` (see [`start_root`]).
fn workspace_from_args(path: Option<PathBuf>) -> Result<Workspace, String> {
    let Some(path) = path else {
        let root = start_root(std::env::current_dir().ok(), is_chosen, opened_folders);
        return Ok(root.map_or_else(Workspace::without_root, Workspace::new));
    };
    if path.is_dir() {
        return Ok(Workspace::new(&path));
    }
    let mut ws = Workspace::new(find_root(&path));
    ws.open(&path)
        .map_err(|e| tf!("cannot open {path}: {e}", path = path.display(), e))?;
    Ok(ws)
}

fn main() -> ExitCode {
    logs::init();
    // `load_settings` reports a wrong one.
    let _ = settings::choose_language();
    crash::install();
    let mut args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let instances = editor_config::instances_dir();
    let starting = instances.as_deref().and_then(single::starting);
    update::after_install(&mut args);
    let empty = args.first().is_some_and(|a| a == NO_FOLDER);
    let (path, shared) = parse_args(args.iter().filter(|_| !empty).cloned());
    if let (Some(dir), Some(path), true) = (&instances, &path, shared)
        && single::hand_over(dir, path)
    {
        tracing::info!("aperto in un'altra finestra: {}", path.display());
        return ExitCode::SUCCESS;
    }
    if let Some(dir) = &instances
        && update::at_start(&args, dir)
    {
        return ExitCode::SUCCESS;
    }
    let ws = if empty {
        Ok(Workspace::without_root())
    } else {
        workspace_from_args(path)
    };
    let ws = match ws {
        Ok(ws) => ws,
        Err(e) => {
            eprintln!("krustycode: {e}");
            return ExitCode::FAILURE;
        }
    };

    let registered = instances.map(|dir| single::register(&dir, ws.root()));
    if let Some(Err(e)) = &registered {
        tracing::warn!("finestra non registrata: {e}");
    }
    drop(starting);

    // `boot` must be `Fn`: hand the already-loaded workspace over once.
    let ws = Cell::new(Some(ws));
    let result = iced::application(
        move || {
            let mut app = App::new(ws.take().unwrap_or_else(Workspace::without_root));
            app.open_logs(editor_config::log_dir());
            app.load_settings();
            // After the migration of the old configuration folder, which
            // must not find the new one already there (same folder on macOS).
            app.remember_folder();
            if let Some(dir) = editor_config::backup_dir() {
                app.start_session(dir);
            }
            app.start_watcher();
            app.welcome_at_start();
            // The file given on the command line starts parsing right away.
            let task = Task::batch([
                Task::done(Message::Started),
                app.load_shell_path(),
                side_buttons(),
                dock_folders(),
                app.start_updates(),
                app.sync_docs(),
            ]);
            (app, task)
        },
        App::timed_update,
        App::timed_view,
    )
    .title(App::title)
    .subscription(App::subscription)
    .theme(|app: &App| app.theme.iced.clone())
    .settings(iced::Settings {
        fonts: ui::FONTS.iter().map(|f| (*f).into()).collect(),
        default_font: ui::SANS,
        default_text_size: iced::Pixels(ui::TEXT),
        ..iced::Settings::default()
    })
    .window(window::Settings {
        icon: window_icon(),
        // The close button asks about unsaved changes first.
        exit_on_close_request: false,
        ..titlebar::settings()
    })
    .style(|app: &App, _| iced::theme::Style {
        background_color: theme::color(app.theme.ui.window),
        text_color: theme::color(app.theme.ui.foreground),
    })
    .run();

    match result {
        Ok(()) => {
            tracing::info!("fine");
            ExitCode::SUCCESS
        }
        Err(e) => {
            tracing::error!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_follows_the_content() {
        use crate::ui_test::{TempDir, Ui};
        let dir = TempDir::new("language");
        // TOML: no language server starts.
        let path = dir.write("config", "# -*- mode: toml -*-\nchiave = 1\n");
        let mut ws = Workspace::new(&dir.0);
        ws.open(&path).unwrap();
        let mut ui = Ui::new(ws);
        let id = ui.app.ws.active_id();
        assert_eq!(ui.app.status_info().language, Some("TOML"));
        assert_eq!(ui.app.syntaxes[&id].language, Some("TOML"));
        // An untitled buffer takes it from a modeline as it is typed.
        ui.chord("n", crate::ui_test::MOD);
        let id = ui.app.ws.active_id();
        assert_eq!(ui.app.status_info().language, None);
        ui.type_text("# vim: ft=toml");
        assert_eq!(ui.app.status_info().language, Some("TOML"));
        assert_eq!(ui.app.syntaxes[&id].language, Some("TOML"));
        assert!(ui.app.syntaxes[&id].syntax.is_some());
    }

    #[test]
    fn the_command_line_may_ask_for_a_new_window() {
        let parse = |args: &[&str]| parse_args(args.iter().map(OsString::from));
        let path = Some(PathBuf::from("a"));
        assert_eq!(parse(&[]), (None, true));
        assert_eq!(parse(&["a"]), (path.clone(), true));
        assert_eq!(parse(&["-n", "a"]), (path, false));
        assert_eq!(parse(&["--new-window"]), (None, false));
    }

    #[test]
    fn without_arguments_the_folder_is_one_the_user_chose() {
        let tmp = std::env::temp_dir();
        let disk = tmp.ancestors().last().unwrap().to_path_buf();
        let program = tmp.join("programma");
        let last = tmp.join("ultima");
        let start = |current: Option<&PathBuf>, opened: &[&PathBuf]| {
            let opened = || opened.iter().map(|p| (*p).clone()).collect();
            start_root(current.cloned(), |p| p != program, opened)
        };
        // From a terminal.
        assert_eq!(start(Some(&tmp), &[&last]), Some(tmp.clone()));
        // From the taskbar or the Finder.
        for nowhere in [Some(&program), Some(&disk), None] {
            assert_eq!(start(nowhere, &[&last, &tmp]), Some(last.clone()));
            // Saved as the last one before it was left out.
            assert_eq!(start(nowhere, &[&program, &last]), Some(last.clone()));
            assert_eq!(start(nowhere, &[&disk, &program]), None);
            assert_eq!(start(nowhere, &[]), None);
        }
        let exe = std::env::current_exe().unwrap();
        assert!(!is_chosen(exe.parent().unwrap()));
        assert!(is_chosen(&tmp));
        #[cfg(windows)]
        assert!(!is_chosen(Path::new("C:\\Windows\\System32")));
    }
}
