//! La lampadina nel gutter: quando il cursore si ferma si chiede ai server se
//! lì c'è qualcosa da fare (le code action di Ctrl+.). Del colore degli avvisi
//! se c'è una correzione, spenta se ci sono solo refactoring; un click apre
//! l'elenco. Le azioni sul file intero ci sono sempre, e non contano.

use std::time::Duration;

use editor_core::{DocId, PaneId};
use editor_lsp::lsp_types::CodeActionTriggerKind;
use editor_lsp::{Requests, ServerId};
use iced::Task;

use crate::code_action::{Actions, Group, group, is_enabled};
use crate::{App, Message};

/// The cursor must be still for this long.
const DELAY: Duration = Duration::from_millis(400);

#[derive(Debug, Clone)]
pub enum Msg {
    /// Nothing moved since the question of this generation was put off.
    Still(u64),
    Response(u64, ServerId, Box<Actions>),
}

/// What the answer depends on.
#[derive(Debug, Clone, PartialEq)]
struct Key {
    doc: DocId,
    pane: PaneId,
    revision: u64,
    selection: (usize, usize),
    /// The servers that can answer, with their process.
    servers: Vec<(ServerId, u64)>,
    /// The diagnostics sent along: they bring the fixes, and come later.
    diagnostics: Vec<(usize, usize)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bulb {
    pub line: usize,
    /// Not only refactorings.
    pub fix: bool,
}

#[derive(Default)]
pub struct Lightbulb {
    key: Option<Key>,
    generation: u64,
    pending: Requests,
    /// What the answers so far say.
    found: Option<Bulb>,
    /// What is drawn: the one before stays, on its line, until the answers.
    shown: Option<Bulb>,
}

impl App {
    fn bulb_key(&self) -> Option<Key> {
        if !self.settings.config.editor.lightbulb {
            return None;
        }
        let doc = self.ws.active_id();
        let primary = self.primary();
        let servers = self.lsp.manager()?;
        let servers = servers.able(doc, primary.head, crate::code_action::provides);
        let servers: Vec<_> = servers.iter().map(|(s, ..)| (s.id, s.process)).collect();
        if servers.is_empty() {
            return None;
        }
        let (from, to) = (primary.from(), primary.to());
        let touched = self.diagnostics.of(doc).iter();
        let touched = touched.filter(|d| d.start <= to && from <= d.end);
        Some(Key {
            doc,
            pane: self.ws.pane(),
            revision: self.doc().revision(),
            selection: (primary.anchor, primary.head),
            servers,
            diagnostics: touched.map(|d| (d.start, d.end)).collect(),
        })
    }

    /// After every message: asks again when the cursor or the text changed.
    pub(crate) fn sync_lightbulb(&mut self) -> Task<Message> {
        let key = self.bulb_key();
        if key == self.lightbulb.key {
            return Task::none();
        }
        let line = self.doc().rope().char_to_line(self.primary().head);
        let bulb = &mut self.lightbulb;
        let same = |k: &Key| (k.doc, k.pane, k.revision);
        let stays = bulb.key.as_ref().map(same) == key.as_ref().map(same);
        bulb.shown = bulb.shown.filter(|b| stays && b.line == line);
        bulb.found = None;
        bulb.generation += 1;
        let ask = key.is_some();
        bulb.key = key;
        self.lsp.cancel_all(&mut bulb.pending);
        let generation = bulb.generation;
        match self.lsp.manager().filter(|_| ask) {
            Some(manager) => Task::perform(manager.sleep(DELAY), move |()| {
                Message::Lightbulb(Msg::Still(generation))
            }),
            None => Task::none(),
        }
    }

    pub(crate) fn lightbulb_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Still(generation) if generation == self.lightbulb.generation => {
                let asked = self.ask_code_actions(CodeActionTriggerKind::AUTOMATIC);
                self.lightbulb.pending = asked.iter().map(|(s, id, _)| (*s, *id)).collect();
                Task::batch(asked.into_iter().map(|(server, _, answer)| {
                    Task::perform(answer, move |r| {
                        Message::Lightbulb(Msg::Response(generation, server, Box::new(r)))
                    })
                }))
            }
            Msg::Response(generation, server, result)
                if generation == self.lightbulb.generation =>
            {
                let line = self.doc().rope().char_to_line(self.primary().head);
                let bulb = &mut self.lightbulb;
                bulb.pending.retain(|(s, _)| *s != server);
                let actions = result.ok().flatten().unwrap_or_default();
                for action in actions.iter().filter(|a| is_enabled(a)) {
                    let fix = match group(action) {
                        Group::Fix => true,
                        Group::Source => continue,
                        Group::Refactor | Group::Other => false,
                    };
                    let fix = fix || bulb.found.is_some_and(|b| b.fix);
                    bulb.found = Some(Bulb { line, fix });
                }
                if bulb.pending.is_empty() || bulb.found.is_some() {
                    bulb.shown = bulb.found;
                }
                Task::none()
            }
            _ => Task::none(),
        }
    }

    /// The one to draw in `pane`.
    pub(crate) fn bulb(&self, pane: PaneId) -> Option<Bulb> {
        self.lightbulb.shown.filter(|_| pane == self.ws.pane())
    }
}
