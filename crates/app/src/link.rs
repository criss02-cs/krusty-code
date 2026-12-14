//! Ctrl (Cmd su macOS) sopra un simbolo: se il server ne conosce la
//! definizione il testo diventa un link (colorato, sottolineato, cursore a
//! mano) e Ctrl+click ci va.
//!
//! Il widget segnala la posizione del mouse con il modificatore premuto
//! (`Pointer::Link`); per ogni parola nuova parte una richiesta
//! `textDocument/definition` (quella superata viene annullata). Il link vale
//! solo per il documento e la `revision` con cui è stato chiesto.

use editor_core::movement::word_at;
use editor_lsp::lsp_types::request::GotoDefinition;
use editor_lsp::lsp_types::{GotoDefinitionParams, GotoDefinitionResponse};
use editor_lsp::position::from_lsp;
use editor_lsp::{Encoding, ServerId};
use iced::Task;

use crate::goto::{DefinitionResult, Ticket};
use crate::{App, Message};

#[derive(Debug, Default)]
pub struct Link {
    /// The word under the mouse that was asked about, and its ticket.
    asked: Option<((usize, usize), Ticket)>,
    /// The request still waiting, to cancel it.
    request: Option<(ServerId, i64)>,
    /// The range shown as a link, valid for the ticket's document and text.
    shown: Option<((usize, usize), Ticket)>,
}

impl App {
    /// The link to draw in the active document, if still valid.
    pub(crate) fn link_range(&self) -> Option<(usize, usize)> {
        let (range, ticket) = self.link.shown?;
        self.is_current(ticket).then_some(range)
    }

    pub(crate) fn clear_link(&mut self) {
        self.link.asked = None;
        self.link.shown = None;
        if let Some((server, id)) = self.link.request.take() {
            self.lsp.cancel(server, id);
        }
    }

    /// The mouse is at `pos` with Ctrl held (`None`: released or gone).
    pub(crate) fn link_at(&mut self, pos: Option<usize>) -> Task<Message> {
        let Some(word) = pos.and_then(|p| word_at(self.doc().rope(), p)) else {
            self.clear_link();
            return Task::none();
        };
        // The same word, still valid: nothing to ask.
        if let Some((asked, ticket)) = self.link.asked
            && asked == word
            && self.is_current(ticket)
        {
            return Task::none();
        }
        self.clear_link();
        let doc = self.ws.active_id();
        let Some(manager) = self.lsp.manager() else {
            return Task::none();
        };
        let Some(server) = manager
            .server_of(doc)
            .filter(|s| {
                s.capabilities
                    .as_ref()
                    .is_some_and(|c| c.definition_provider.is_some())
            })
            .map(|s| s.id)
        else {
            return Task::none();
        };
        let Some((target, params)) = manager.position(doc, word.0) else {
            return Task::none();
        };
        let (id, result) = target
            .client
            .request::<GotoDefinition>(GotoDefinitionParams {
                text_document_position_params: params,
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            });
        let encoding = target.encoding;
        let ticket = self.ticket();
        self.link.asked = Some((word, ticket));
        self.link.request = Some((server, id));
        Task::perform(result, move |r| {
            Message::Link(ticket, encoding, Box::new(r))
        })
    }

    pub(crate) fn link_result(
        &mut self,
        ticket: Ticket,
        encoding: Encoding,
        result: DefinitionResult,
    ) {
        let Some((word, asked)) = self.link.asked else {
            return;
        };
        if asked != ticket || !self.is_current(ticket) {
            return;
        }
        self.link.request = None;
        let response = match result {
            Ok(Some(response)) => response,
            _ => return,
        };
        let range = match response {
            GotoDefinitionResponse::Scalar(_) => Some(word),
            GotoDefinitionResponse::Array(list) => (!list.is_empty()).then_some(word),
            // The server says which text is the link (e.g. `a::b` as a whole).
            GotoDefinitionResponse::Link(links) => links.first().map(|l| {
                let rope = self.doc().rope();
                match l.origin_selection_range {
                    Some(r) => (
                        from_lsp(rope, r.start, encoding),
                        from_lsp(rope, r.end, encoding),
                    ),
                    None => word,
                }
            }),
        };
        self.link.shown = range.filter(|(a, b)| a < b).map(|r| (r, ticket));
    }
}
