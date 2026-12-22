//! Go-to-definition (F12, Ctrl+click): richiesta, risposta e salto.
//!
//! Una risposta vale solo se nel frattempo non è cambiato niente: stesso
//! documento attivo, stesso testo, nessuna richiesta più recente (ticket).
//! Saltare altrove mentre si scrive sorprenderebbe.

use std::path::{Path, PathBuf};

use editor_core::{Command, DocId};
use editor_lsp::lsp_types::request::GotoDefinition;
use editor_lsp::lsp_types::{
    GotoDefinitionParams, GotoDefinitionResponse, Location, Position, Range,
};
use editor_lsp::position::from_lsp;
use editor_lsp::{Encoding, First, Requests, uri};
use iced::Task;
use iced::widget::operation;

use crate::modal::Modal;
use crate::nav::Place;
use crate::omnibar::{Item, Target};
use crate::{App, Message, widget};

/// A place to jump to, as the server gave it.
#[derive(Debug, Clone, PartialEq)]
pub struct Jump {
    pub path: PathBuf,
    pub position: Position,
    pub encoding: Encoding,
}

/// What an answer must still match to be applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ticket {
    pub generation: u64,
    pub doc: DocId,
    pub revision: u64,
}

/// The answer says where the definition is.
pub fn found(response: &Option<GotoDefinitionResponse>) -> bool {
    response.as_ref().is_some_and(|r| match r {
        GotoDefinitionResponse::Scalar(_) => true,
        GotoDefinitionResponse::Array(list) => !list.is_empty(),
        GotoDefinitionResponse::Link(links) => !links.is_empty(),
    })
}

pub type DefinitionResult = Result<Option<GotoDefinitionResponse>, editor_lsp::Error>;

impl App {
    /// A ticket for a request about the active document now.
    pub(crate) fn ticket(&mut self) -> Ticket {
        self.generation += 1;
        Ticket {
            generation: self.generation,
            doc: self.ws.active_id(),
            revision: self.doc().revision(),
        }
    }

    /// Whether `ticket` still describes the active document.
    pub(crate) fn is_current(&self, ticket: Ticket) -> bool {
        ticket.doc == self.ws.active_id() && ticket.revision == self.doc().revision()
    }

    pub(crate) fn goto_definition(&mut self, pos: usize) -> Task<Message> {
        let doc = self.ws.active_id();
        let Some((_, encoding, answer)) = self.ask_definition(doc, pos) else {
            self.notice = Some("Go-to-definition non disponibile per questo file".into());
            return Task::none();
        };
        let ticket = self.ticket();
        self.definition = Some(ticket);
        Task::perform(answer, move |r| {
            Message::Definition(ticket, encoding, Box::new(r))
        })
    }

    /// Asks where what is at char `pos` of `doc` is defined.
    pub(crate) fn ask_definition(
        &self,
        doc: DocId,
        pos: usize,
    ) -> Option<(
        Requests,
        Encoding,
        impl Future<Output = DefinitionResult> + use<>,
    )> {
        let asked = self.lsp.manager()?.ask::<GotoDefinition>(
            doc,
            pos,
            First::Language,
            |c| c.definition_provider.is_some(),
            &|position| GotoDefinitionParams {
                text_document_position_params: position,
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            },
            found,
        )?;
        Some((asked.requests, asked.encoding, asked.answer))
    }

    pub(crate) fn definition_result(
        &mut self,
        ticket: Ticket,
        encoding: Encoding,
        result: DefinitionResult,
    ) -> Task<Message> {
        if self.definition != Some(ticket) {
            return Task::none();
        }
        self.definition = None;
        if !self.is_current(ticket) {
            return Task::none();
        }
        let response = match result {
            Ok(Some(response)) => response,
            Ok(None) => {
                self.notice = Some("Nessuna definizione trovata".into());
                return Task::none();
            }
            Err(e) => {
                self.notice = Some(format!("Go-to-definition: {e}"));
                return Task::none();
            }
        };
        let mut jumps: Vec<Jump> = Vec::new();
        for (uri, range) in targets(response) {
            let Some(path) = uri::to_path(&uri) else {
                continue;
            };
            let jump = Jump {
                path,
                position: range.start,
                encoding,
            };
            if !jumps.contains(&jump) {
                jumps.push(jump);
            }
        }
        match jumps.len() {
            0 => {
                self.notice = Some("Nessuna definizione trovata".into());
                Task::none()
            }
            1 => {
                let jump = jumps.remove(0);
                self.jump(jump)
            }
            n => {
                let items = jumps
                    .into_iter()
                    .map(|jump| Item {
                        title: format!("{}:{}", self.label(&jump.path), jump.position.line + 1),
                        detail: self.line_preview(&jump.path, jump.position.line as usize),
                        target: Target::Jump(jump),
                    })
                    .collect();
                self.open_locations(format!("{n} definizioni"), items)
            }
        }
    }

    /// Where the primary cursor is now, for the history.
    pub(crate) fn place(&self) -> Place {
        let doc = self.doc();
        Place {
            doc: self.ws.active_id(),
            path: doc.buffer().path().map(Path::to_path_buf),
            pos: self.primary().head,
        }
    }

    /// Alt+← / Alt+→: back or forward in the history of positions.
    pub(crate) fn navigate(&mut self, back: bool) -> Task<Message> {
        let current = self.place();
        let ws = &self.ws;
        let reachable = |p: &Place| ws.get(p.doc).is_some() || p.path.is_some();
        let Some(place) = self.nav.go(back, current, reachable) else {
            return Task::none();
        };
        let id = match (self.ws.get(place.doc), &place.path) {
            (Some(_), _) => place.doc,
            (None, Some(path)) => match self.ws.open(path) {
                Ok(id) => id,
                Err(_) => return Task::none(),
            },
            (None, None) => return Task::none(),
        };
        self.ws.activate(id);
        let pos = place.pos.min(self.doc().rope().len_chars());
        self.execute(Command::SetCursor { pos, extend: false });
        self.center += 1;
        operation::focus(widget::EDITOR_ID)
    }

    /// Opens (or activates) the file and puts the cursor at the position,
    /// centered in the view.
    pub(crate) fn jump(&mut self, jump: Jump) -> Task<Message> {
        let from = self.place();
        let id = match self.ws.open(&jump.path) {
            Ok(id) => id,
            Err(e) => {
                self.show_modal(Modal::Error {
                    title: "Impossibile aprire il file".to_owned(),
                    details: format!("{}\n{e}", jump.path.display()),
                });
                return Task::none();
            }
        };
        self.ws.activate(id);
        self.nav.push(from);
        let pos = from_lsp(self.doc().rope(), jump.position, jump.encoding);
        self.execute(Command::SetCursor { pos, extend: false });
        self.center += 1;
        operation::focus(widget::EDITOR_ID)
    }

    /// `path` relative to the workspace root (with `/`), or in full.
    pub(crate) fn label(&self, path: &Path) -> String {
        match self.ws.root().and_then(|r| path.strip_prefix(r).ok()) {
            Some(rel) => rel.to_string_lossy().replace('\\', "/"),
            None => path.display().to_string(),
        }
    }

    /// Line `line` of `path`: from its document if open, else from disk.
    pub(crate) fn line_preview(&self, path: &Path, line: usize) -> String {
        let text = match self.ws.find_path(path).and_then(|id| self.ws.get(id)) {
            Some(doc) => {
                let rope = doc.rope();
                (line < rope.len_lines())
                    .then(|| rope.line(line).chars().take(1000).collect::<String>())
            }
            None => editor_core::encoding::read(path)
                .ok()
                .and_then(|(t, _)| Some(t.lines().nth(line)?.chars().take(1000).collect())),
        };
        text.map(|t| t.trim().to_owned()).unwrap_or_default()
    }
}

/// The target ranges of a definition answer, in the server's order. For
/// links the selection range (the name), not the whole definition.
fn targets(response: GotoDefinitionResponse) -> Vec<(editor_lsp::lsp_types::Uri, Range)> {
    match response {
        GotoDefinitionResponse::Scalar(Location { uri, range }) => vec![(uri, range)],
        GotoDefinitionResponse::Array(locations) => {
            locations.into_iter().map(|l| (l.uri, l.range)).collect()
        }
        GotoDefinitionResponse::Link(links) => links
            .into_iter()
            .map(|l| (l.target_uri, l.target_selection_range))
            .collect(),
    }
}
