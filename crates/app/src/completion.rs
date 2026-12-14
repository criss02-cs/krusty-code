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

use std::time::Duration;

use editor_core::transaction::Assoc;
use editor_core::{AppliedTxn, Command, Completion, DocId, Snippet};
use editor_lsp::ServerId;
use editor_lsp::lsp_types::request::{Completion as CompletionRequest, ResolveCompletionItem};
use editor_lsp::lsp_types::{
    self as lsp, CompletionContext, CompletionItem, CompletionItemKind, CompletionParams,
    CompletionResponse, CompletionTextEdit, CompletionTriggerKind, InsertTextFormat,
};
use editor_lsp::position::from_lsp;
use iced::font::Font;
use iced::widget::text::Wrapping;
use iced::widget::{Column, button, container, rich_text, row, space, text};
use iced::{Alignment, Element, Length, Task, Theme};
use nucleo::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo::{Config, Matcher, Utf32String};

use crate::markdown::{self, Block};
use crate::picker::{highlighted, row_style};
use crate::popup::markdown_block;
use crate::theme::{AppTheme, SyntaxTheme, color};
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
    Response(
        u64,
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
    /// `filterText` or the label, for nucleo.
    filter: Utf32String,
    resolved: bool,
    /// Detail and documentation as Markdown, once needed.
    docs: Option<Vec<Block>>,
}

/// A request waiting for its answer.
#[derive(Debug, Clone)]
struct Pending {
    id: i64,
    generation: u64,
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
    server: ServerId,
    /// Where the word being completed starts (char, kept in step with edits).
    pub start: usize,
    resolve: bool,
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
    /// The first row shown.
    offset: usize,
    pending: Option<Pending>,
    /// The resolve in flight: request id, generation, item.
    resolving: Option<(i64, u64, usize)>,
    /// The item accepted before it was resolved: applied (in one
    /// transaction with its imports) when the resolve answers.
    accepting: Option<usize>,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Item {
    fn new(raw: CompletionItem) -> Self {
        let filter = Utf32String::from(raw.filter_text.as_deref().unwrap_or(&raw.label));
        Self {
            raw,
            filter,
            resolved: false,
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
        self.scroll();
    }

    fn step(&mut self, down: bool) {
        let n = self.shown.len();
        if n == 0 {
            return;
        }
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
                let mut label = highlighted(&item.label, indices, color(theme.ui.accent));
                let details = item.label_details.as_ref();
                if let Some(d) = details.and_then(|d| d.detail.as_deref()) {
                    label.push(text::Span::new(d.to_owned()).color(muted));
                }
                let right = details
                    .and_then(|d| d.description.as_deref())
                    .or(item.detail.as_deref())
                    .unwrap_or_default();
                let selected = row == self.selected;
                let content = row![
                    text(icon)
                        .size(13)
                        .font(Font::MONOSPACE)
                        .color(icon_color)
                        .width(14),
                    rich_text(label).size(13).wrapping(Wrapping::None),
                    space::horizontal(),
                    text(first_line(right))
                        .size(12)
                        .color(muted)
                        .wrapping(Wrapping::None),
                ]
                .spacing(6)
                .align_y(Alignment::Center);
                let row_index = row - self.offset;
                button(container(content).clip(true))
                    .width(Length::Fill)
                    .padding([1, 6])
                    .style(move |theme: &Theme, status| row_style(theme, status, selected))
                    .on_press(Msg::Click(row_index))
                    .into()
            });
        let list = container(Column::with_children(rows))
            .width(LIST_WIDTH)
            .padding(2)
            .clip(true);
        let docs = self
            .selected_item()
            .and_then(|i| self.items[i].docs.as_ref())
            .filter(|d| !d.is_empty());
        let content: Element<'_, Msg> = match docs {
            Some(blocks) => {
                let blocks = Column::with_children(blocks.iter().map(|b| markdown_block(b, theme)))
                    .spacing(6);
                let panel = container(blocks)
                    .width(DOCS_WIDTH)
                    .padding(8)
                    .clip(true)
                    .style(|theme: &Theme| {
                        let palette = theme.extended_palette();
                        container::Style {
                            border: iced::Border {
                                color: palette.background.strong.color,
                                width: 1.0,
                                radius: 0.0.into(),
                            },
                            ..container::Style::default()
                        }
                    });
                row![list, panel].into()
            }
            None => list.into(),
        };
        container(content)
            .clip(true)
            .style(|theme: &Theme| {
                let palette = theme.extended_palette();
                container::Style {
                    background: Some(palette.background.weak.color.into()),
                    text_color: Some(palette.background.weak.text),
                    border: iced::Border {
                        color: palette.background.strong.color,
                        width: 1.0,
                        radius: 4.0.into(),
                    },
                    ..container::Style::default()
                }
            })
            .into()
    }
}

fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or_default()
}

/// A glyph and a color for each kind of item.
fn kind_icon(kind: Option<CompletionItemKind>, theme: &AppTheme) -> (&'static str, iced::Color) {
    let purple = theme.syntax_color("keyword");
    let blue = theme.syntax_color("function");
    let orange = theme.syntax_color("constant");
    let green = theme.syntax_color("string");
    let gray = color(theme.ui.muted);
    let Some(kind) = kind else {
        return ("·", gray);
    };
    match kind {
        CompletionItemKind::FUNCTION | CompletionItemKind::METHOD => ("ƒ", purple),
        CompletionItemKind::CONSTRUCTOR => ("ƒ", orange),
        CompletionItemKind::VARIABLE | CompletionItemKind::VALUE => ("x", blue),
        CompletionItemKind::FIELD | CompletionItemKind::PROPERTY => ("◆", blue),
        CompletionItemKind::CLASS | CompletionItemKind::STRUCT => ("S", orange),
        CompletionItemKind::INTERFACE => ("I", green),
        CompletionItemKind::ENUM => ("E", orange),
        CompletionItemKind::ENUM_MEMBER => ("e", orange),
        CompletionItemKind::MODULE => ("M", blue),
        CompletionItemKind::CONSTANT => ("C", blue),
        CompletionItemKind::TYPE_PARAMETER => ("T", green),
        CompletionItemKind::KEYWORD => ("k", purple),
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
            below: true,
            content: session.view(&self.theme).map(Message::Completion),
        })
    }

    /// The server's completion trigger characters and whether it resolves
    /// items, if `doc`'s server completes at all.
    fn completion_provider(&self, doc: DocId) -> Option<(Vec<String>, bool)> {
        let server = self.lsp.manager()?.server_of(doc)?;
        let provider = server.capabilities.as_ref()?.completion_provider.as_ref()?;
        Some((
            provider.trigger_characters.clone().unwrap_or_default(),
            provider.resolve_provider == Some(true),
        ))
    }

    /// After typing `typed` in the active document: a trigger character
    /// asks at once, a word char after a pause.
    pub(crate) fn completion_typed(&mut self, typed: &str) -> Task<Message> {
        let mut chars = typed.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return Task::none();
        };
        let doc = self.ws.active_id();
        let Some((triggers, _)) = self.completion_provider(doc) else {
            return Task::none();
        };
        if triggers.iter().any(|t| t.starts_with(c)) {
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
        let primary = self.doc().selection().primary();
        let Some((_, resolve)) = self.completion_provider(doc) else {
            return Task::none();
        };
        if !primary.is_empty() {
            return Task::none();
        }
        let head = primary.head;
        if trigger != Trigger::Incomplete {
            self.close_completion();
        }
        let Some(manager) = self.lsp.manager() else {
            return Task::none();
        };
        let Some((target, params)) = manager.position(doc, head) else {
            return Task::none();
        };
        let context = CompletionContext {
            trigger_kind: match trigger {
                Trigger::Invoked | Trigger::Typing => CompletionTriggerKind::INVOKED,
                Trigger::Char(_) => CompletionTriggerKind::TRIGGER_CHARACTER,
                Trigger::Incomplete => CompletionTriggerKind::TRIGGER_FOR_INCOMPLETE_COMPLETIONS,
            },
            trigger_character: match trigger {
                Trigger::Char(c) => Some(c.to_string()),
                _ => None,
            },
        };
        let (id, result) = target
            .client
            .request::<CompletionRequest>(CompletionParams {
                text_document_position: params,
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
                context: Some(context),
            });
        let server = manager.server_of(doc).map_or(0, |s| s.id);
        let word = match &self.completion {
            Some(session) if trigger == Trigger::Incomplete => session.start,
            _ => word_start(self.ws.active_doc().rope(), head),
        };
        let at = RequestAt {
            version: target.version,
            word,
            head,
        };
        self.generation += 1;
        let pending = Pending {
            id,
            generation: self.generation,
            at,
            word: self.ws.active_doc().rope().slice(word..head).to_string(),
        };
        let generation = pending.generation;
        match &mut self.completion {
            Some(session) if trigger == Trigger::Incomplete => {
                if let Some(old) = session.pending.replace(pending) {
                    self.lsp.cancel(server, old.id);
                }
            }
            _ => {
                self.completion = Some(Session {
                    doc,
                    server,
                    start: word,
                    resolve,
                    auto: trigger == Trigger::Typing,
                    items: Vec::new(),
                    at,
                    asked: String::new(),
                    incomplete: false,
                    received: false,
                    query: None,
                    shown: Vec::new(),
                    selected: 0,
                    offset: 0,
                    pending: Some(pending),
                    resolving: None,
                    accepting: None,
                });
            }
        }
        Task::perform(result, move |r| {
            Message::Completion(Msg::Response(generation, Box::new(r)))
        })
    }

    /// Closes the completion, cancelling its requests.
    pub(crate) fn close_completion(&mut self) {
        self.completion_delay = None;
        let Some(session) = self.completion.take() else {
            return;
        };
        if let Some(p) = session.pending {
            self.lsp.cancel(session.server, p.id);
        }
        if let Some((id, _, _)) = session.resolving {
            self.lsp.cancel(session.server, id);
        }
    }

    pub(crate) fn completion_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Delay(generation) => {
                let Some((g, doc)) = self.completion_delay.take() else {
                    return Task::none();
                };
                let head = self.doc().selection().primary().head;
                let after_word = head > 0 && is_word(self.doc().rope().char(head - 1));
                if g != generation || doc != self.ws.active_id() || !after_word {
                    return Task::none();
                }
                self.request_completion(Trigger::Typing)
            }
            Msg::Response(generation, result) => {
                let Some(session) = &mut self.completion else {
                    return Task::none();
                };
                let Some(pending) = session.pending.take_if(|p| p.generation == generation) else {
                    return Task::none();
                };
                let (items, incomplete) = match *result {
                    Ok(Some(CompletionResponse::Array(items))) => (items, false),
                    Ok(Some(CompletionResponse::List(list))) => (list.items, list.is_incomplete),
                    Ok(None) | Err(_) => (Vec::new(), false),
                };
                if let Some((id, _, _)) = session.resolving.take() {
                    self.lsp.cancel(session.server, id);
                }
                // New items: an accept still waiting refers to the old ones.
                session.accepting = None;
                session.items = items.into_iter().map(Item::new).collect();
                session.incomplete = incomplete;
                session.at = pending.at;
                session.asked = pending.word;
                session.received = true;
                session.query = None;
                self.sync_completion()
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
        let primary = doc.selection().primary();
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
        let again = incomplete && session.pending.is_none() && query != session.asked;
        session.filter(&query);
        let empty = session.shown.is_empty();
        let task = if again {
            self.request_completion(Trigger::Incomplete)
        } else {
            Task::none()
        };
        if empty && !incomplete {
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
        if !session.resolve || session.items[index].resolved {
            return Task::none();
        }
        if let Some((id, _, i)) = session.resolving {
            if i == index {
                return Task::none();
            }
            session.resolving = None;
            self.lsp.cancel(session.server, id);
        }
        let Some(client) = self
            .lsp
            .manager()
            .and_then(|m| m.server(session.server))
            .and_then(|s| s.client())
        else {
            return Task::none();
        };
        let (id, result) =
            client.request::<ResolveCompletionItem>(session.items[index].raw.clone());
        self.generation += 1;
        let generation = self.generation;
        session.resolving = Some((id, generation, index));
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
        if session.resolve && !session.items[index].resolved {
            session.accepting = Some(index);
            return self.resolve_item(index);
        }
        self.apply_completion(index)
    }

    fn apply_completion(&mut self, index: usize) -> Task<Message> {
        let Some(session) = self.completion.take() else {
            return Task::none();
        };
        if let Some(p) = session.pending {
            self.lsp.cancel(session.server, p.id);
        }
        if let Some((id, _, _)) = session.resolving {
            self.lsp.cancel(session.server, id);
        }
        let Some(item) = session.items.get(index) else {
            return Task::none();
        };
        if session.doc != self.ws.active_id() {
            return Task::none();
        }
        let item = &item.raw;
        let head = self.doc().selection().primary().head;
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
mod tests {
    use super::*;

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
            server: 1,
            start: 0,
            resolve: false,
            auto: false,
            items: items.into_iter().map(Item::new).collect(),
            at: RequestAt::default(),
            asked: String::new(),
            incomplete: false,
            received: true,
            query: None,
            shown: Vec::new(),
            selected: 0,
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
