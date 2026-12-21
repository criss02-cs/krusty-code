//! Completamento (`textDocument/completion`).
//!
//! Una sessione nasce con un trigger character del server, dopo una breve
//! attesa mentre si scrive un identificatore, o con Ctrl+Space. Le voci
//! arrivate si filtrano e ordinano in locale con nucleo sul testo scritto da
//! `start` al cursore; si richiedono di nuovo solo se il server ha detto
//! `isIncomplete`. Le posizioni delle voci valgono per la versione della
//! richiesta e sono mappate sul testo attuale (`Versions`) solo quando una
//! voce viene accettata. La documentazione della voce selezionata arriva
//! con `completionItem/resolve`, chiesto solo per quella.

use std::collections::HashSet;
use std::time::Duration;

use editor_core::transaction::Assoc;
use editor_core::{AppliedTxn, Command, Completion, DocId, Snippet};
use editor_lsp::lsp_types::request::{Completion as CompletionRequest, ResolveCompletionItem};
use editor_lsp::lsp_types::{
    self as lsp, CompletionContext, CompletionItem, CompletionItemKind, CompletionParams,
    CompletionResponse, CompletionTextEdit, CompletionTriggerKind, InsertTextFormat,
    ServerCapabilities,
};
use editor_lsp::position::from_lsp;
use editor_lsp::{Requests, ServerId};
use iced::widget::{Column, container, row, space};
use iced::{Alignment, Element, Task};
use nucleo::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo::{Config, Matcher, Utf32String};

use crate::markdown::{self, Block};
use crate::popup::markdown_block;
use crate::theme::{AppTheme, SyntaxTheme, color};
use crate::ui::{self, GRID, RowState};
use crate::{App, Message, widget};

/// Typing a word opens the completion after this pause (counted from the
/// first char: typing on does not push it back).
const DELAY: Duration = Duration::from_millis(80);
/// Rows of the list shown at once.
const ROWS: usize = 10;
const LIST_WIDTH: f32 = 340.0;
const DOCS_WIDTH: f32 = 290.0;
/// With an `InsertReplaceEdit`: replace the whole word under the cursor
/// (VS Code's "replace" mode) or only what is before it ("insert", VS
/// Code's default).
const REPLACE_WORD: bool = false;

#[derive(Debug, Clone)]
pub enum Msg {
    /// The pause after typing a word char is over.
    Delay(u64),
    /// Of one of the servers asked.
    Response(
        u64,
        ServerId,
        Box<Result<Option<CompletionResponse>, editor_lsp::Error>>,
    ),
    /// The resolved item `index` of the session.
    Resolved(u64, usize, Box<Result<CompletionItem, editor_lsp::Error>>),
    /// A click on a row of the list (from the first shown).
    Click(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trigger {
    Invoked,
    /// After typing a word.
    Typing,
    Char(char),
    /// The list was incomplete and the word changed.
    Incomplete,
}

struct Item {
    raw: CompletionItem,
    /// Who gave it, and can resolve it.
    server: ServerId,
    /// `filterText` or the label, for nucleo.
    filter: Utf32String,
    /// Nothing more to ask about it.
    resolved: bool,
    /// Detail and documentation as Markdown, once needed.
    docs: Option<Vec<Block>>,
}

/// A request to one or more servers, until they all answered: the first
/// answer replaces the items, the others add to them.
#[derive(Debug, Clone)]
struct Pending {
    requests: Requests,
    generation: u64,
    /// No answer yet.
    fresh: bool,
    /// Where the answer's positions refer to.
    at: RequestAt,
    /// The word typed when it was sent.
    word: String,
}

/// The text a request was made for: its version, and where the word and
/// the cursor were in it. An item's range is applied relative to them,
/// as VS Code does: mapping it through what was typed since would move its
/// start past text typed right there.
#[derive(Debug, Clone, Copy, Default)]
struct RequestAt {
    version: i32,
    word: usize,
    head: usize,
}

pub struct Session {
    pub doc: DocId,
    /// Where the word being completed starts (char, kept in step with edits).
    pub start: usize,
    /// Opened by typing a word: it closes if the word is deleted.
    auto: bool,
    items: Vec<Item>,
    /// Where the items' positions refer to.
    at: RequestAt,
    /// The word the items were asked for.
    asked: String,
    incomplete: bool,
    received: bool,
    /// The word the list is filtered with.
    query: Option<String>,
    /// Matching items, best first, with the matched chars of their label.
    shown: Vec<(usize, Vec<u32>)>,
    selected: usize,
    /// The selection was moved by hand.
    moved: bool,
    /// The first row shown.
    offset: usize,
    pending: Option<Pending>,
    /// The resolve in flight: request, generation, item.
    resolving: Option<((ServerId, i64), u64, usize)>,
    /// The item accepted before it was resolved: applied (in one
    /// transaction with its imports) when the resolve answers.
    accepting: Option<usize>,
}

/// The server completes; with `typed`, right after that char.
fn completes(c: &ServerCapabilities, typed: Option<char>) -> bool {
    c.completion_provider.as_ref().is_some_and(|p| {
        let mut triggers = p.trigger_characters.iter().flatten();
        typed.is_none_or(|c| triggers.any(|t| t.starts_with(c)))
    })
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Item {
    fn new(raw: CompletionItem, server: ServerId, resolves: bool) -> Self {
        let filter = Utf32String::from(raw.filter_text.as_deref().unwrap_or(&raw.label));
        Self {
            raw,
            server,
            filter,
            resolved: !resolves,
            docs: None,
        }
    }

    fn sort_key(&self) -> &str {
        self.raw.sort_text.as_deref().unwrap_or(&self.raw.label)
    }
}

impl Session {
    /// Shown: the answer arrived and something matches.
    pub fn visible(&self) -> bool {
        self.received && !self.shown.is_empty()
    }

    /// Filters and sorts the items for `query` (the typed word).
    fn filter(&mut self, query: &str) {
        self.query = Some(query.to_owned());
        let mut matcher = Matcher::new(Config::DEFAULT);
        let pattern = Pattern::new(
            query,
            CaseMatching::Smart,
            Normalization::Smart,
            AtomKind::Fuzzy,
        );
        let mut scored: Vec<(u32, usize)> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| {
                if query.is_empty() {
                    return Some((0, i));
                }
                pattern
                    .score(item.filter.slice(..), &mut matcher)
                    .map(|score| (score, i))
            })
            .collect();
        let items = &self.items;
        scored.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| items[a.1].sort_key().cmp(items[b.1].sort_key()))
                .then_with(|| items[a.1].raw.label.cmp(&items[b.1].raw.label))
        });
        let mut indices = Vec::new();
        self.shown = scored
            .into_iter()
            .map(|(_, i)| {
                indices.clear();
                let label = Utf32String::from(self.items[i].raw.label.as_str());
                pattern.indices(label.slice(..), &mut matcher, &mut indices);
                indices.sort_unstable();
                indices.dedup();
                (i, indices.clone())
            })
            .collect();
        // With nothing typed yet the server's preselected item.
        self.selected = if query.is_empty() {
            self.shown
                .iter()
                .position(|&(i, _)| self.items[i].raw.preselect == Some(true))
                .unwrap_or(0)
        } else {
            0
        };
        self.offset = 0;
        self.moved = false;
        self.scroll();
    }

    /// The items of one more server; one that is already there stays as it
    /// is (an attribute of HTML, for the server of the framework too).
    fn add(&mut self, items: Vec<CompletionItem>, server: ServerId, resolves: bool) {
        let known: HashSet<String> = self.items.iter().map(|i| i.raw.label.clone()).collect();
        let new = items.into_iter().filter(|i| !known.contains(&i.label));
        self.items
            .extend(new.map(|raw| Item::new(raw, server, resolves)));
    }

    /// Selects item `index`, if shown.
    fn select(&mut self, index: usize) {
        if let Some(row) = self.shown.iter().position(|(i, _)| *i == index) {
            self.selected = row;
            self.moved = true;
            self.scroll();
        }
    }

    #[cfg(test)]
    pub fn has(&self, label: &str) -> bool {
        self.items.iter().any(|i| i.raw.label == label)
    }

    fn step(&mut self, down: bool) {
        let n = self.shown.len();
        if n == 0 {
            return;
        }
        self.moved = true;
        self.selected = if down {
            (self.selected + 1) % n
        } else {
            (self.selected + n - 1) % n
        };
        self.scroll();
    }

    /// Keeps the selected row among the shown ones.
    fn scroll(&mut self) {
        if self.selected < self.offset {
            self.offset = self.selected;
        } else if self.selected >= self.offset + ROWS {
            self.offset = self.selected + 1 - ROWS;
        }
    }

    fn selected_item(&self) -> Option<usize> {
        self.shown.get(self.selected).map(|&(i, _)| i)
    }

    /// Renders the selected item's detail and documentation, once.
    fn prepare_docs(&mut self, theme: &SyntaxTheme) {
        let Some(i) = self.selected_item() else {
            return;
        };
        let item = &mut self.items[i];
        if item.docs.is_none() {
            item.docs = Some(docs(&item.raw, theme));
        }
    }

    pub fn view(&self, theme: &AppTheme) -> Element<'_, Msg> {
        let rows = self
            .shown
            .iter()
            .enumerate()
            .skip(self.offset)
            .take(ROWS)
            .map(|(row, (i, indices))| {
                let item = &self.items[*i].raw;
                let (icon, icon_color) = kind_icon(item.kind, theme);
                let muted = color(theme.ui.muted);
                let details = item.label_details.as_ref();
                let detail = details.and_then(|d| d.detail.clone());
                let right = details
                    .and_then(|d| d.description.as_deref())
                    .or(item.detail.as_deref())
                    .unwrap_or_default();
                let (state, tint) = if row == self.selected {
                    (RowState::Selected, theme.ui.foreground)
                } else {
                    (RowState::Normal, theme.ui.secondary)
                };
                let content = row![
                    container(ui::letter(icon, icon_color)).width(4.0 * GRID),
                    ui::matched(&item.label, indices, ui::TEXT, color(tint), theme),
                    detail.map(|d| ui::label(d).color(muted)),
                    space::horizontal(),
                    ui::small(first_line(right)).color(muted),
                ]
                .spacing(1.5 * GRID)
                .align_y(Alignment::Center);
                ui::list_row(content, state, theme)
                    .on_press(Msg::Click(row - self.offset))
                    .into()
            });
        let list = container(Column::with_children(rows))
            .width(LIST_WIDTH)
            .padding(1.5 * GRID)
            .clip(true);
        let docs = self
            .selected_item()
            .and_then(|i| self.items[i].docs.as_ref())
            .filter(|d| !d.is_empty());
        let docs = docs.map(|blocks| {
            let blocks = Column::with_children(blocks.iter().map(|b| markdown_block(b, theme)))
                .spacing(2.0 * GRID);
            container(blocks)
                .width(DOCS_WIDTH)
                .padding([2.5 * GRID, 3.0 * GRID])
                .clip(true)
        });
        ui::popover(row![list, docs], theme).clip(true).into()
    }
}

fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or_default()
}

/// A glyph and a color for each kind of item.
fn kind_icon(kind: Option<CompletionItemKind>, theme: &AppTheme) -> (&'static str, iced::Color) {
    let keyword = theme.syntax_color("keyword");
    let function = theme.syntax_color("function");
    let constant = theme.syntax_color("constant");
    let kind_of_type = theme.syntax_color("type");
    let gray = color(theme.ui.muted);
    let Some(kind) = kind else {
        return ("·", gray);
    };
    match kind {
        CompletionItemKind::FUNCTION | CompletionItemKind::METHOD => ("ƒ", function),
        CompletionItemKind::CONSTRUCTOR => ("ƒ", function),
        CompletionItemKind::VARIABLE | CompletionItemKind::VALUE => ("x", gray),
        CompletionItemKind::FIELD | CompletionItemKind::PROPERTY => ("◆", gray),
        CompletionItemKind::CLASS | CompletionItemKind::STRUCT => ("S", kind_of_type),
        CompletionItemKind::INTERFACE => ("I", kind_of_type),
        CompletionItemKind::ENUM => ("E", kind_of_type),
        CompletionItemKind::ENUM_MEMBER => ("e", constant),
        CompletionItemKind::MODULE => ("M", gray),
        CompletionItemKind::CONSTANT => ("C", constant),
        CompletionItemKind::TYPE_PARAMETER => ("T", kind_of_type),
        CompletionItemKind::KEYWORD => ("k", keyword),
        CompletionItemKind::SNIPPET => ("⋯", gray),
        _ => ("·", gray),
    }
}

/// The detail (as code) and the documentation of an item.
fn docs(item: &CompletionItem, theme: &SyntaxTheme) -> Vec<Block> {
    let mut blocks = Vec::new();
    if let Some(detail) = item.detail.as_deref().filter(|d| !d.is_empty()) {
        blocks.extend(markdown::parse(&format!("```\n{detail}\n```"), theme));
    }
    if let Some(doc) = &item.documentation {
        blocks.extend(markdown::documentation(doc, theme));
    }
    blocks
}

/// Where the word ending at `pos` starts.
fn word_start(rope: &editor_core::ropey::Rope, pos: usize) -> usize {
    let mut start = pos;
    while start > 0 && is_word(rope.char(start - 1)) {
        start -= 1;
    }
    start
}

impl App {
    pub(crate) fn completion_visible(&self) -> bool {
        self.completion.as_ref().is_some_and(Session::visible)
    }

    /// The completion popup, below the word being completed.
    pub(crate) fn completion_popup(&self) -> Option<widget::Popup<'_, Message>> {
        let session = self
            .completion
            .as_ref()
            .filter(|s| s.visible() && s.doc == self.ws.active_id())?;
        Some(widget::Popup {
            anchor: session.start,
            reachable: false,
            below: true,
            content: session.view(&self.theme).map(Message::Completion),
        })
    }

    /// A server of `doc` completes; with `typed`, right after that char.
    fn completes(&self, doc: DocId, typed: Option<char>) -> bool {
        let mut servers = self
            .lsp
            .manager()
            .into_iter()
            .flat_map(|m| m.servers_of(doc));
        servers.any(|s| s.capabilities.as_ref().is_some_and(|c| completes(c, typed)))
    }

    /// After typing `typed` in the active document: a trigger character
    /// asks at once, a word char after a pause.
    pub(crate) fn completion_typed(&mut self, typed: &str) -> Task<Message> {
        let mut chars = typed.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return Task::none();
        };
        let doc = self.ws.active_id();
        if !self.completes(doc, None) {
            return Task::none();
        }
        if self.completes(doc, Some(c)) {
            return self.request_completion(Trigger::Char(c));
        }
        if !is_word(c) || self.completion.is_some() || self.completion_delay.is_some() {
            return Task::none();
        }
        let Some(manager) = self.lsp.manager() else {
            return Task::none();
        };
        let sleep = manager.sleep(DELAY);
        self.generation += 1;
        let generation = self.generation;
        self.completion_delay = Some((generation, doc));
        Task::perform(sleep, move |()| Message::Completion(Msg::Delay(generation)))
    }

    /// Ctrl+Space.
    pub(crate) fn invoke_completion(&mut self) -> Task<Message> {
        self.request_completion(Trigger::Invoked)
    }

    fn request_completion(&mut self, trigger: Trigger) -> Task<Message> {
        // The server must have the text just typed before the request.
        let flush = self.sync_docs();
        Task::batch([flush, self.send_completion(trigger)])
    }

    fn send_completion(&mut self, trigger: Trigger) -> Task<Message> {
        let doc = self.ws.active_id();
        let primary = self.ws.selection().primary();
        if !primary.is_empty() || !self.completes(doc, None) {
            return Task::none();
        }
        let head = primary.head;
        if trigger != Trigger::Incomplete {
            self.close_completion();
        }
        let Some(manager) = self.lsp.manager() else {
            return Task::none();
        };
        let typed = match trigger {
            Trigger::Char(c) => Some(c),
            _ => None,
        };
        let able = manager.able(doc, head, |c| completes(c, typed));
        let Some(version) = able.first().map(|(_, target, _)| target.version) else {
            return Task::none();
        };
        let context = CompletionContext {
            trigger_kind: match trigger {
                Trigger::Invoked | Trigger::Typing => CompletionTriggerKind::INVOKED,
                Trigger::Char(_) => CompletionTriggerKind::TRIGGER_CHARACTER,
                Trigger::Incomplete => CompletionTriggerKind::TRIGGER_FOR_INCOMPLETE_COMPLETIONS,
            },
            trigger_character: typed.map(String::from),
        };
        let (mut requests, mut answers) = (Vec::new(), Vec::new());
        for (server, target, position) in able {
            let params = CompletionParams {
                text_document_position: position,
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
                context: Some(context.clone()),
            };
            let (id, answer) = target.client.request::<CompletionRequest>(params);
            requests.push((server.id, id));
            answers.push((server.id, answer));
        }
        let word = match &self.completion {
            Some(session) if trigger == Trigger::Incomplete => session.start,
            _ => word_start(self.ws.active_doc().rope(), head),
        };
        let at = RequestAt {
            version,
            word,
            head,
        };
        self.generation += 1;
        let pending = Pending {
            requests,
            generation: self.generation,
            fresh: true,
            at,
            word: self.ws.active_doc().rope().slice(word..head).to_string(),
        };
        let generation = pending.generation;
        match &mut self.completion {
            Some(session) if trigger == Trigger::Incomplete => {
                if let Some(mut old) = session.pending.replace(pending) {
                    self.lsp.cancel_all(&mut old.requests);
                }
            }
            _ => {
                self.completion = Some(Session {
                    doc,
                    start: word,
                    auto: trigger == Trigger::Typing,
                    items: Vec::new(),
                    at,
                    asked: String::new(),
                    incomplete: false,
                    received: false,
                    query: None,
                    shown: Vec::new(),
                    selected: 0,
                    moved: false,
                    offset: 0,
                    pending: Some(pending),
                    resolving: None,
                    accepting: None,
                });
            }
        }
        Task::batch(answers.into_iter().map(|(server, answer)| {
            Task::perform(answer, move |r| {
                Message::Completion(Msg::Response(generation, server, Box::new(r)))
            })
        }))
    }

    /// Closes the completion, cancelling its requests.
    pub(crate) fn close_completion(&mut self) {
        self.completion_delay = None;
        if let Some(mut session) = self.completion.take() {
            self.cancel_completion(&mut session);
        }
    }

    fn cancel_completion(&self, session: &mut Session) {
        if let Some(mut p) = session.pending.take() {
            self.lsp.cancel_all(&mut p.requests);
        }
        if let Some(((server, id), _, _)) = session.resolving.take() {
            self.lsp.cancel(server, id);
        }
    }

    pub(crate) fn completion_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Delay(generation) => {
                let Some((g, doc)) = self.completion_delay.take() else {
                    return Task::none();
                };
                let head = self.ws.selection().primary().head;
                let after_word = head > 0 && is_word(self.doc().rope().char(head - 1));
                if g != generation || doc != self.ws.active_id() || !after_word {
                    return Task::none();
                }
                self.request_completion(Trigger::Typing)
            }
            Msg::Response(generation, server, result) => {
                let resolves = self
                    .lsp
                    .manager()
                    .and_then(|m| m.server(server)?.capabilities.as_ref())
                    .and_then(|c| c.completion_provider.as_ref())
                    .is_some_and(|p| p.resolve_provider == Some(true));
                let Some(session) = &mut self.completion else {
                    return Task::none();
                };
                let Some(pending) = &mut session.pending else {
                    return Task::none();
                };
                if pending.generation != generation {
                    return Task::none();
                }
                pending.requests.retain(|(s, _)| *s != server);
                let fresh = std::mem::take(&mut pending.fresh);
                let (items, incomplete) = match *result {
                    Ok(Some(CompletionResponse::Array(items))) => (items, false),
                    Ok(Some(CompletionResponse::List(list))) => (list.items, list.is_incomplete),
                    Ok(None) | Err(_) => (Vec::new(), false),
                };
                if fresh {
                    if let Some(((server, id), _, _)) = session.resolving.take() {
                        self.lsp.cancel(server, id);
                    }
                    // New items: an accept still waiting refers to the old ones.
                    session.accepting = None;
                    session.items.clear();
                    session.incomplete = false;
                    session.at = pending.at;
                    session.asked.clone_from(&pending.word);
                    session.received = true;
                }
                if pending.requests.is_empty() {
                    session.pending = None;
                }
                session.add(items, server, resolves);
                session.incomplete |= incomplete;
                // The row chosen with the arrows while waiting for the others.
                let chosen = session.selected_item().filter(|_| !fresh && session.moved);
                session.query = None;
                let task = self.sync_completion();
                if let (Some(item), Some(session)) = (chosen, &mut self.completion) {
                    session.select(item);
                }
                task
            }
            Msg::Resolved(generation, index, result) => {
                let Some(session) = &mut self.completion else {
                    return Task::none();
                };
                if session.resolving.map(|(_, g, _)| g) != Some(generation) {
                    return Task::none();
                }
                session.resolving = None;
                if let Some(item) = session.items.get_mut(index) {
                    item.resolved = true;
                    if let Ok(new) = *result {
                        if new.documentation.is_some() {
                            item.raw.documentation = new.documentation;
                        }
                        if new.detail.is_some() {
                            item.raw.detail = new.detail;
                        }
                        if new.additional_text_edits.is_some() {
                            item.raw.additional_text_edits = new.additional_text_edits;
                        }
                        item.docs = None;
                    }
                }
                if session.accepting == Some(index) {
                    return self.apply_completion(index);
                }
                self.resolve_selected()
            }
            Msg::Click(row) => {
                let row = self.completion.as_ref().map_or(row, |s| s.offset + row);
                self.accept_completion(Some(row))
            }
        }
    }

    /// The edits of `doc` moved the start of the word.
    pub(crate) fn completion_map(&mut self, doc: DocId, changes: &[AppliedTxn]) {
        if let Some(session) = self.completion.as_mut().filter(|s| s.doc == doc) {
            for a in changes {
                session.start = a.txn.map_pos(session.start, Assoc::Before);
            }
        }
    }

    /// After every message: the word under the cursor filters the list; the
    /// completion closes when the cursor leaves the word or the document.
    pub(crate) fn sync_completion(&mut self) -> Task<Message> {
        let Some(session) = &self.completion else {
            return Task::none();
        };
        let doc = self.ws.active_doc();
        let primary = self.primary();
        let rope = doc.rope();
        let inside = session.doc == self.ws.active_id()
            && primary.is_empty()
            && session.start <= primary.head
            && primary.head - session.start <= 256
            && !(session.auto && primary.head == session.start)
            && rope.slice(session.start..primary.head).chars().all(is_word);
        if !inside {
            self.close_completion();
            return Task::none();
        }
        let query = rope.slice(session.start..primary.head).to_string();
        let Some(session) = &mut self.completion else {
            return Task::none();
        };
        if !session.received || session.query.as_deref() == Some(query.as_str()) {
            return self.resolve_selected();
        }
        // The server's list depends on the word: ask again (the old items
        // stay filtered meanwhile).
        // An incomplete list stays open (hidden) even when nothing matches:
        // a longer word can bring new items.
        let incomplete = session.incomplete;
        let waiting = session.pending.is_some();
        let again = incomplete && session.pending.is_none() && query != session.asked;
        session.filter(&query);
        let empty = session.shown.is_empty();
        let task = if again {
            self.request_completion(Trigger::Incomplete)
        } else {
            Task::none()
        };
        if empty && !incomplete && !waiting {
            self.close_completion();
            return task;
        }
        Task::batch([task, self.resolve_selected()])
    }

    /// Asks the server for the selected item's details, if it resolves
    /// items and has not yet; the previous resolve is cancelled.
    fn resolve_selected(&mut self) -> Task<Message> {
        let theme = &self.theme;
        let Some(session) = &mut self.completion else {
            return Task::none();
        };
        session.prepare_docs(&theme.syntax);
        match session.selected_item() {
            Some(index) if session.accepting.is_none() => self.resolve_item(index),
            _ => Task::none(),
        }
    }

    /// Asks the server for item `index`'s details (documentation, imports),
    /// cancelling the resolve of another item.
    fn resolve_item(&mut self, index: usize) -> Task<Message> {
        let Some(session) = &mut self.completion else {
            return Task::none();
        };
        let server = session.items[index].server;
        if session.items[index].resolved {
            return Task::none();
        }
        if let Some((old, _, i)) = session.resolving {
            if i == index {
                return Task::none();
            }
            session.resolving = None;
            self.lsp.cancel(old.0, old.1);
        }
        let Some(client) = self
            .lsp
            .manager()
            .and_then(|m| m.server(server))
            .and_then(|s| s.client())
        else {
            return Task::none();
        };
        let (id, result) =
            client.request::<ResolveCompletionItem>(session.items[index].raw.clone());
        self.generation += 1;
        let generation = self.generation;
        session.resolving = Some(((server, id), generation, index));
        Task::perform(result, move |r| {
            Message::Completion(Msg::Resolved(generation, index, Box::new(r)))
        })
    }

    /// A key while the list is shown: ↑/↓ move in it, Enter and Tab accept.
    /// `None`: not for the completion.
    pub(crate) fn completion_key(&mut self, command: &Command) -> Option<Task<Message>> {
        if !self.completion_visible() {
            return None;
        }
        match command {
            Command::Move {
                movement: m @ (editor_core::Movement::Up | editor_core::Movement::Down),
                extend: false,
            } => {
                let down = *m == editor_core::Movement::Down;
                if let Some(session) = &mut self.completion {
                    session.step(down);
                }
                Some(self.resolve_selected())
            }
            Command::InsertNewline | Command::InsertTab => Some(self.accept_completion(None)),
            _ => None,
        }
    }

    /// Applies shown item `row` (the selected one if `None`) at every cursor.
    fn accept_completion(&mut self, row: Option<usize>) -> Task<Message> {
        let Some(session) = &mut self.completion else {
            return Task::none();
        };
        let Some(&(index, _)) = session.shown.get(row.unwrap_or(session.selected)) else {
            return Task::none();
        };
        // Its imports (additionalTextEdits) may come only with the resolve.
        if !session.items[index].resolved {
            session.accepting = Some(index);
            return self.resolve_item(index);
        }
        self.apply_completion(index)
    }

    fn apply_completion(&mut self, index: usize) -> Task<Message> {
        let Some(mut session) = self.completion.take() else {
            return Task::none();
        };
        self.cancel_completion(&mut session);
        let Some(item) = session.items.get(index) else {
            return Task::none();
        };
        if session.doc != self.ws.active_id() {
            return Task::none();
        }
        let item = &item.raw;
        let head = self.ws.selection().primary().head;
        let versions = self.lsp.manager().and_then(|m| m.versions(session.doc));
        let at = session.at;
        // Additional edits (imports) are elsewhere: mapped like diagnostics.
        let map = |range: lsp::Range| {
            let (versions, encoding) = versions?;
            versions.map_range(Some(at.version), range, encoding)
        };
        // The item's range as chars of the request's text.
        let in_request = |range: lsp::Range| {
            let (versions, encoding) = versions?;
            let text = versions.text_at(at.version)?;
            Some((
                from_lsp(text, range.start, encoding),
                from_lsp(text, range.end, encoding),
            ))
        };
        let (range, new_text) = match &item.text_edit {
            Some(CompletionTextEdit::Edit(e)) => (in_request(e.range), e.new_text.clone()),
            Some(CompletionTextEdit::InsertAndReplace(e)) => {
                let range = if REPLACE_WORD { e.replace } else { e.insert };
                (in_request(range), e.new_text.clone())
            }
            None => (
                None,
                item.insert_text
                    .clone()
                    .unwrap_or_else(|| item.label.clone()),
            ),
        };
        // Relative to the word and the cursor: from the word's start (or a
        // little before it) to the cursor (or past it, for a replace range).
        let (from, to) = match range {
            Some((s, e)) => {
                let from = (session.start + s).saturating_sub(at.word).min(head);
                (from, head + e.saturating_sub(at.head))
            }
            None => (session.start, head),
        };
        let to = to.min(self.doc().rope().len_chars());
        let snippet = if item.insert_text_format == Some(InsertTextFormat::SNIPPET) {
            Snippet::parse(&new_text)
        } else {
            Snippet::plain(new_text)
        };
        let mut extra: Vec<(usize, usize, String)> = item
            .additional_text_edits
            .iter()
            .flatten()
            .filter_map(|e| map(e.range).map(|(a, b)| (a, b, e.new_text.clone())))
            .collect();
        extra.sort_by_key(|e| (e.0, e.1));
        let signature = item
            .command
            .as_ref()
            .is_some_and(|c| c.command.ends_with("triggerParameterHints"));
        self.execute(Command::Complete(Completion {
            before: head - from,
            after: to - head,
            snippet,
            extra,
        }));
        if signature {
            return self.completion_wants_signature();
        }
        Task::none()
    }

    /// The accepted item asks for the parameter hints (a function call).
    fn completion_wants_signature(&mut self) -> Task<Message> {
        self.request_signature(crate::signature::Trigger::Invoked)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use editor_lsp::lsp_types::CompletionItemKind;

    use super::*;

    /// The list as a server would fill it, for the screenshots.
    pub(crate) fn open(app: &mut App, start: usize) {
        let items = [
            (
                "slice",
                CompletionItemKind::METHOD,
                "fn(&self, R) -> RopeSlice",
            ),
            ("sleep", CompletionItemKind::FUNCTION, "fn(Duration)"),
            ("Selection", CompletionItemKind::STRUCT, ""),
            ("self", CompletionItemKind::KEYWORD, ""),
        ];
        let items = items.map(|(label, kind, detail)| CompletionItem {
            kind: Some(kind),
            detail: Some(detail.into()),
            documentation: Some(editor_lsp::lsp_types::Documentation::String(
                "Restituisce una parte del rope, con indici in char.".into(),
            )),
            ..item(label, label)
        });
        let mut s = session(items.into());
        (s.doc, s.start) = (app.ws.active_id(), start);
        s.filter("s");
        s.prepare_docs(&app.theme.syntax);
        app.completion = Some(s);
    }

    fn item(label: &str, sort: &str) -> CompletionItem {
        CompletionItem {
            label: label.into(),
            sort_text: Some(sort.into()),
            ..Default::default()
        }
    }

    fn session(items: Vec<CompletionItem>) -> Session {
        Session {
            doc: editor_core::Workspace::new(".").active_id(),
            start: 0,
            auto: false,
            items: items.into_iter().map(|i| Item::new(i, 1, false)).collect(),
            at: RequestAt::default(),
            asked: String::new(),
            incomplete: false,
            received: true,
            query: None,
            shown: Vec::new(),
            selected: 0,
            moved: false,
            offset: 0,
            pending: None,
            resolving: None,
            accepting: None,
        }
    }

    fn labels(s: &Session) -> Vec<&str> {
        s.shown
            .iter()
            .map(|&(i, _)| s.items[i].raw.label.as_str())
            .collect()
    }

    #[test]
    fn filter_sorts_by_score_then_sort_text() {
        let mut s = session(vec![
            item("voce", "2"),
            item("esempio", "1"),
            item("elemento", "0"),
            item("Esempio_lungo", "3"),
        ]);
        s.filter("");
        assert_eq!(labels(&s), ["elemento", "esempio", "voce", "Esempio_lungo"]);
        s.filter("es");
        assert_eq!(labels(&s)[..2], ["esempio", "Esempio_lungo"]);
        assert_eq!(s.shown[0].1, [0, 1]);
        s.filter("zz");
        assert!(!s.visible());
    }

    #[test]
    fn step_wraps_and_scrolls() {
        let items = (0..25)
            .map(|i| item(&format!("v{i:02}"), &format!("{i:02}")))
            .collect();
        let mut s = session(items);
        s.filter("");
        s.step(false);
        assert_eq!((s.selected, s.offset), (24, 15));
        s.step(true);
        assert_eq!((s.selected, s.offset), (0, 0));
        for _ in 0..12 {
            s.step(true);
        }
        assert_eq!((s.selected, s.offset), (12, 3));
    }

    #[test]
    fn preselected_item_without_a_word() {
        let mut items = vec![item("a", "0"), item("b", "1")];
        items[1].preselect = Some(true);
        let mut s = session(items);
        s.filter("");
        assert_eq!(s.selected, 1);
        s.filter("a");
        assert_eq!(s.selected, 0);
    }
}
