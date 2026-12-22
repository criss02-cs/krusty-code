//! Le altre occorrenze del simbolo sotto il cursore, quando il cursore si
//! ferma: quelle che dà il server (`textDocument/documentHighlight`) o, dove
//! non c'è un server che le sappia, le parole uguali tra le righe visibili.

use std::time::Duration;

use editor_core::movement::word_at;
use editor_core::{DocId, PaneId, SearchQuery, Searcher};
use editor_lsp::lsp_types::request::DocumentHighlightRequest;
use editor_lsp::lsp_types::{
    DocumentHighlight, DocumentHighlightParams, OneOf, ServerCapabilities,
};
use editor_lsp::position::from_lsp;
use editor_lsp::{Encoding, First, Requests, ServerId};
use iced::Task;

use crate::{App, Message};

/// The cursor must be still for this long.
const DELAY: Duration = Duration::from_millis(200);

type Answer = Result<Option<Vec<DocumentHighlight>>, editor_lsp::Error>;

#[derive(Debug, Clone)]
pub enum Msg {
    /// The cursor stayed on the word of this generation.
    Still(u64),
    Response(u64, Encoding, Box<Answer>),
}

/// What the answer depends on.
#[derive(Debug, Clone, PartialEq)]
struct Key {
    doc: DocId,
    pane: PaneId,
    revision: u64,
    word: (usize, usize),
    /// The servers that can answer, with their process.
    servers: Vec<(ServerId, u64)>,
}

/// What to draw.
#[derive(Debug)]
pub enum Shown {
    /// In chars, sorted.
    Ranges(Vec<(usize, usize)>),
    /// To look for in the lines on screen.
    Word(Searcher),
}

#[derive(Default)]
pub struct Occurrences {
    key: Option<Key>,
    generation: u64,
    pending: Requests,
    shown: Option<Shown>,
}

fn provides(c: &ServerCapabilities) -> bool {
    !matches!(
        c.document_highlight_provider,
        None | Some(OneOf::Left(false))
    )
}

impl App {
    fn occurrences_key(&self) -> Option<Key> {
        let doc = self.ws.active_id();
        let ranges = self.doc().selection(self.ws.pane()).ranges();
        let [cursor] = ranges else { return None };
        let on = self.settings.config.editor.occurrences && !self.huge.contains(doc);
        if !on || !cursor.is_empty() {
            return None;
        }
        let word = word_at(self.doc().rope(), cursor.head)?;
        let able = |m: &editor_lsp::Manager| -> Vec<_> {
            let servers = m.able(doc, cursor.head, provides);
            servers.iter().map(|(s, ..)| (s.id, s.process)).collect()
        };
        Some(Key {
            doc,
            pane: self.ws.pane(),
            revision: self.doc().revision(),
            word,
            servers: self.lsp.manager().map(able).unwrap_or_default(),
        })
    }

    /// After every message: asks again when the word or the text changed.
    pub(crate) fn sync_occurrences(&mut self) -> Task<Message> {
        let key = self.occurrences_key();
        let state = &mut self.occurrences;
        if key == state.key {
            return Task::none();
        }
        // From one occurrence to another: they are the same.
        let same = |k: &Key| (k.doc, k.pane, k.revision, k.servers.clone());
        let stays = key.as_ref().map(same) == state.key.as_ref().map(same);
        let among = matches!((&state.shown, &key), (Some(Shown::Ranges(all)), Some(key))
            if all.binary_search(&key.word).is_ok());
        if !(stays && among) {
            state.shown = None;
        }
        state.generation += 1;
        let ask = key.is_some();
        state.key = key;
        self.lsp.cancel_all(&mut state.pending);
        let generation = state.generation;
        match self.lsp.manager().filter(|_| ask) {
            Some(manager) => Task::perform(manager.sleep(DELAY), move |()| {
                Message::Occurrences(Msg::Still(generation))
            }),
            None => Task::none(),
        }
    }

    pub(crate) fn occurrences_message(&mut self, msg: Msg) -> Task<Message> {
        let state = &self.occurrences;
        let (Msg::Still(asked) | Msg::Response(asked, ..)) = &msg;
        let Some(key) = state.key.as_ref().filter(|_| *asked == state.generation) else {
            return Task::none();
        };
        match msg {
            Msg::Still(_) if key.servers.is_empty() => {
                let word = self.doc().rope().slice(key.word.0..key.word.1);
                let query = SearchQuery {
                    whole_word: true,
                    ..SearchQuery::literal(word.to_string())
                };
                self.occurrences.shown = Searcher::new(query).ok().map(Shown::Word);
                Task::none()
            }
            Msg::Still(generation) => {
                let (doc, pos) = (key.doc, self.primary().head);
                let asked = self.lsp.manager().and_then(|m| {
                    m.ask::<DocumentHighlightRequest>(
                        doc,
                        pos,
                        First::Language,
                        provides,
                        &|position| DocumentHighlightParams {
                            text_document_position_params: position,
                            work_done_progress_params: Default::default(),
                            partial_result_params: Default::default(),
                        },
                        |r| r.as_ref().is_some_and(|all| !all.is_empty()),
                    )
                });
                let Some(asked) = asked else {
                    return Task::none();
                };
                self.occurrences.pending = asked.requests;
                let encoding = asked.encoding;
                Task::perform(asked.answer, move |r| {
                    Message::Occurrences(Msg::Response(generation, encoding, Box::new(r)))
                })
            }
            Msg::Response(_, encoding, answer) => {
                let rope = self.doc().rope();
                let at = |p| from_lsp(rope, p, encoding);
                let found = answer.ok().flatten().unwrap_or_default();
                let mut ranges: Vec<_> = found
                    .iter()
                    .map(|h| (at(h.range.start), at(h.range.end)))
                    .collect();
                ranges.sort_unstable();
                ranges.dedup();
                self.occurrences.pending.clear();
                self.occurrences.shown = Some(Shown::Ranges(ranges));
                Task::none()
            }
        }
    }

    /// Those to draw in `pane`.
    pub(crate) fn occurrences_in(&self, pane: PaneId) -> Option<&Shown> {
        let shown = self.occurrences.shown.as_ref();
        shown.filter(|_| pane == self.ws.pane())
    }
}
