//! Formattazione del documento (Shift+Alt+F) e al salvataggio.
//!
//! Le modifiche del server diventano una sola transazione, ridotta al minimo
//! con un diff (`editor_core::diff`): così i cursori e le selezioni restano
//! dove erano quando il testo intorno non cambia. Una risposta arrivata
//! dopo un'altra modifica del documento viene scartata.

use std::time::Duration;

use editor_core::indent::Indent;
use editor_core::{Command, Ctx, DocId, diff};
use editor_lsp::lsp_types::request::Formatting;
use editor_lsp::lsp_types::{
    DocumentFormattingParams, FormattingOptions, TextDocumentIdentifier, TextEdit,
};
use editor_syntax::language;
use iced::Task;

use crate::{App, Message};

/// Languages formatted on save (by the server, if it can).
const FORMAT_ON_SAVE: &[&str] = &["Rust"];

/// Format on save waits at most this long, then saves as it is.
const SAVE_TIMEOUT: Duration = Duration::from_millis(1500);

/// A formatting request waiting for its answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pending {
    generation: u64,
    doc: DocId,
    /// The answer applies only to this text.
    revision: u64,
    /// The version the server formats.
    version: i32,
    /// Save once the edits are applied (or the request failed).
    save: bool,
}

/// `None`: no answer within [`SAVE_TIMEOUT`].
pub type FormatResult = Option<Result<Option<Vec<TextEdit>>, editor_lsp::Error>>;

impl App {
    /// Shift+Alt+F on the active document.
    pub(crate) fn format(&mut self) -> Task<Message> {
        let doc = self.ws.active_id();
        if !self.can_format(doc) {
            self.lsp.message = Some("Formattazione non disponibile per questo file".into());
            return Task::none();
        }
        self.request_format(doc, false)
    }

    /// Ctrl+S: formats first if the language wants it and the server can,
    /// then saves. `None`: save at once.
    pub(crate) fn format_before_save(&mut self, doc: DocId) -> Option<Task<Message>> {
        let path = self.ws.get(doc)?.buffer().path()?;
        let name = language::for_path(path)?.name;
        if !FORMAT_ON_SAVE.contains(&name) || !self.can_format(doc) {
            return None;
        }
        Some(self.request_format(doc, true))
    }

    fn can_format(&self, doc: DocId) -> bool {
        self.lsp.manager().is_some_and(|m| {
            m.target(doc).is_some()
                && m.server_of(doc)
                    .and_then(|s| s.capabilities.as_ref())
                    .and_then(|c| c.document_formatting_provider.as_ref())
                    .is_some_and(|p| !matches!(p, editor_lsp::lsp_types::OneOf::Left(false)))
        })
    }

    fn request_format(&mut self, doc: DocId, save: bool) -> Task<Message> {
        // The server must have the latest text.
        let flush = self.sync_docs();
        let Some(revision) = self.ws.get(doc).map(|d| d.revision()) else {
            return flush;
        };
        // The document's indentation (`.editorconfig` or its text).
        let Some(settings) = self.ws.get(doc).map(|d| d.settings()) else {
            return flush;
        };
        let (tab_size, insert_spaces) = match settings.indent {
            Indent::Spaces(n) => (n, true),
            Indent::Tabs => (settings.tab_width, false),
        };
        let Some(manager) = self.lsp.manager() else {
            return flush;
        };
        let Some(target) = manager.target(doc) else {
            return flush;
        };
        let (_, result) = target
            .client
            .request::<Formatting>(DocumentFormattingParams {
                text_document: TextDocumentIdentifier {
                    uri: target.uri.clone(),
                },
                options: FormattingOptions {
                    tab_size,
                    insert_spaces,
                    trim_trailing_whitespace: settings.trim_trailing_whitespace,
                    insert_final_newline: settings.insert_final_newline,
                    ..Default::default()
                },
                work_done_progress_params: Default::default(),
            });
        let version = target.version;
        let result = if save {
            futures_either(manager.timeout(SAVE_TIMEOUT, result))
        } else {
            futures_either(async move { Some(result.await) })
        };
        // A pending save is not lost when another request replaces it.
        let save = save || self.formatting.is_some_and(|p| p.doc == doc && p.save);
        self.generation += 1;
        let pending = Pending {
            generation: self.generation,
            doc,
            revision,
            version,
            save,
        };
        self.formatting = Some(pending);
        let request = Task::perform(result, move |r| Message::Formatted(pending, Box::new(r)));
        Task::batch([flush, request])
    }

    pub(crate) fn formatted(&mut self, pending: Pending, result: FormatResult) -> Task<Message> {
        if self.formatting != Some(pending) {
            return Task::none();
        }
        self.formatting = None;
        match result {
            Some(Ok(edits)) => self.apply_format(pending, edits.unwrap_or_default()),
            Some(Err(e)) => self.lsp.message = Some(format!("Formattazione: {e}")),
            None => self.lsp.message = Some("Formattazione: il server non ha risposto".into()),
        }
        if pending.save {
            return self.save_now(pending.doc, false);
        }
        Task::none()
    }

    fn apply_format(&mut self, pending: Pending, edits: Vec<TextEdit>) {
        let Some(doc) = self.ws.get(pending.doc) else {
            return;
        };
        if doc.revision() != pending.revision {
            return;
        }
        let Some((versions, encoding)) = self.lsp.manager().and_then(|m| m.versions(pending.doc))
        else {
            return;
        };
        let mut ranges = Vec::with_capacity(edits.len());
        for edit in edits {
            let Some((from, to)) = versions.map_range(Some(pending.version), edit.range, encoding)
            else {
                return;
            };
            ranges.push((from, to, edit.new_text.replace("\r\n", "\n")));
        }
        ranges.sort_by_key(|&(from, to, _)| (from, to));
        let ranges = diff::minimize(doc.rope(), ranges);
        if ranges.is_empty() {
            return;
        }
        let ctx = Ctx {
            page_lines: self.page_lines,
            now: std::time::Instant::now(),
        };
        if let Some(doc) = self.ws.get_mut(pending.doc) {
            doc.execute(Command::ReplaceRanges(ranges), &ctx);
        }
    }
}

/// Boxes a future so both branches have one type.
fn futures_either<T>(
    future: impl Future<Output = T> + Send + 'static,
) -> std::pin::Pin<Box<dyn Future<Output = T> + Send>> {
    Box::pin(future)
}
