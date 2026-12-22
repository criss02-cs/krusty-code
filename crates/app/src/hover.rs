//! Hover: mouse fermo su un simbolo o Ctrl+K Ctrl+I → `textDocument/hover`
//! nel popup, insieme alle diagnostiche in quel punto.
//!
//! La risposta vale solo per il popup che l'ha chiesta (stesso ticket) e se
//! il testo non è cambiato; una richiesta superata viene annullata con
//! `$/cancelRequest`.

use editor_core::DocId;
use editor_lsp::lsp_types::request::HoverRequest;
use editor_lsp::lsp_types::{Hover, HoverContents, HoverParams, MarkedString, MarkupKind};
use editor_lsp::{First, Requests};
use iced::Task;

use crate::diagnostics::Diagnostic;
use crate::goto::Ticket;
use crate::markdown::{self, Block};
use crate::popup::Popup;
use crate::theme::SyntaxTheme;
use crate::{App, Message};

pub type HoverResult = Result<Option<Hover>, editor_lsp::Error>;

impl App {
    /// Shows the popup at `anchor` with `diagnostics` and asks the server
    /// for the hover there (if it has one).
    pub(crate) fn show_popup(
        &mut self,
        anchor: usize,
        diagnostics: Vec<Diagnostic>,
    ) -> Task<Message> {
        self.hide_popup();
        let doc = self.ws.active_id();
        let request = self.hover_params(doc, anchor);
        let ticket = request.as_ref().map(|_| self.ticket());
        self.popup = Some(Popup {
            doc,
            anchor,
            diagnostics,
            hover: Vec::new(),
            hover_ticket: ticket,
            value: None,
            value_ticket: None,
        });
        let value = self.ask_value(anchor);
        let hover = match (request, ticket) {
            (Some((requests, answer)), Some(ticket)) => {
                self.hover_request = requests;
                Task::perform(answer, move |r| Message::Hover(ticket, Box::new(r)))
            }
            _ => Task::none(),
        };
        Task::batch([hover, value])
    }

    /// Sends the hover request for char `pos` of `doc`.
    fn hover_params(
        &self,
        doc: DocId,
        pos: usize,
    ) -> Option<(Requests, impl Future<Output = HoverResult> + use<>)> {
        let asked = self.lsp.manager()?.ask::<HoverRequest>(
            doc,
            pos,
            First::Language,
            |c| c.hover_provider.is_some(),
            &|position| HoverParams {
                text_document_position_params: position,
                work_done_progress_params: Default::default(),
            },
            Option::is_some,
        )?;
        Some((asked.requests, asked.answer))
    }

    /// Hides the popup; its hover request, if still waiting, is cancelled.
    pub(crate) fn hide_popup(&mut self) {
        self.popup = None;
        self.lsp.cancel_all(&mut self.hover_request);
    }

    pub(crate) fn hover_result(&mut self, ticket: Ticket, result: HoverResult) {
        let current = self.is_current(ticket);
        let Some(popup) = &mut self.popup else {
            return;
        };
        if popup.hover_ticket != Some(ticket) {
            return;
        }
        popup.hover_ticket = None;
        self.hover_request.clear();
        if !current {
            return;
        }
        if let Ok(Some(hover)) = result {
            popup.hover = blocks(hover.contents, &self.theme.syntax);
        }
    }
}

/// The contents of a hover as Markdown blocks.
fn blocks(contents: HoverContents, theme: &SyntaxTheme) -> Vec<Block> {
    let marked = |m: MarkedString| match m {
        MarkedString::String(s) => markdown::parse(&s, theme),
        MarkedString::LanguageString(ls) => {
            markdown::parse(&format!("```{}\n{}\n```", ls.language, ls.value), theme)
        }
    };
    match contents {
        HoverContents::Scalar(m) => marked(m),
        HoverContents::Array(list) => list.into_iter().flat_map(marked).collect(),
        HoverContents::Markup(m) => match m.kind {
            MarkupKind::Markdown => markdown::parse(&m.value, theme),
            MarkupKind::PlainText => markdown::plain(&m.value),
        },
    }
}

#[cfg(test)]
mod tests {
    use editor_lsp::lsp_types::{LanguageString, MarkupContent};

    use super::*;

    #[test]
    fn every_kind_of_contents() {
        let theme = SyntaxTheme::dark();
        let markup = HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value: "```rust\nfn f()\n```\n\n**doc**".into(),
        });
        let b = blocks(markup, &theme);
        assert!(matches!(b[0], Block::Code(_)));
        assert!(matches!(&b[1], Block::Text(p) if p[0].bold));
        let plain = HoverContents::Markup(MarkupContent {
            kind: MarkupKind::PlainText,
            value: "**non** markdown".into(),
        });
        assert!(
            matches!(&blocks(plain, &theme)[0], Block::Text(p) if p[0].text == "**non** markdown")
        );
        let array = HoverContents::Array(vec![
            MarkedString::LanguageString(LanguageString {
                language: "python".into(),
                value: "def f(): ...".into(),
            }),
            MarkedString::String("testo".into()),
        ]);
        let b = blocks(array, &theme);
        assert_eq!(b.len(), 2);
        assert!(matches!(&b[0], Block::Code(lines) if lines[0].iter().any(|(_, c)| c.is_some())));
    }
}
