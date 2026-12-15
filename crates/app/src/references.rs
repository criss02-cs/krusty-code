//! Riferimenti (Shift+F12): elenco filtrabile nell'overlay del picker, con
//! file, riga e anteprima; Invio salta alla posizione.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use editor_lsp::lsp_types::request::References;
use editor_lsp::lsp_types::{Location, ReferenceContext, ReferenceParams};
use editor_lsp::{Encoding, uri};
use iced::Task;
use iced::widget::operation;

use crate::goto::{Jump, Ticket};
use crate::locations::{self, Item};
use crate::{App, Message, Overlay};

pub type ReferencesResult = Result<Option<Vec<Location>>, editor_lsp::Error>;

impl App {
    pub(crate) fn find_references(&mut self) -> Task<Message> {
        let doc = self.ws.active_id();
        let pos = self.ws.selection().primary().head;
        let Some(manager) = self.lsp.manager() else {
            return Task::none();
        };
        let supported = manager
            .server_of(doc)
            .and_then(|s| s.capabilities.as_ref())
            .and_then(|c| c.references_provider.as_ref())
            .is_some_and(|p| !matches!(p, editor_lsp::lsp_types::OneOf::Left(false)));
        let Some((target, params)) = manager.position(doc, pos).filter(|_| supported) else {
            self.notice = Some("Riferimenti non disponibili per questo file".into());
            return Task::none();
        };
        let (_, result) = target.client.request::<References>(ReferenceParams {
            text_document_position: params,
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
            context: ReferenceContext {
                include_declaration: true,
            },
        });
        let encoding = target.encoding;
        let ticket = self.ticket();
        // Like a definition: a newer request (of either kind) wins.
        self.definition = Some(ticket);
        Task::perform(result, move |r| {
            Message::References(ticket, encoding, Box::new(r))
        })
    }

    pub(crate) fn references_result(
        &mut self,
        ticket: Ticket,
        encoding: Encoding,
        result: ReferencesResult,
    ) -> Task<Message> {
        if self.definition != Some(ticket) {
            return Task::none();
        }
        self.definition = None;
        if !self.is_current(ticket) {
            return Task::none();
        }
        let locations = match result {
            Ok(locations) => locations.unwrap_or_default(),
            Err(e) => {
                self.notice = Some(format!("Riferimenti: {e}"));
                return Task::none();
            }
        };
        let mut jumps: Vec<Jump> = locations
            .into_iter()
            .filter_map(|l| {
                Some(Jump {
                    path: uri::to_path(&l.uri)?,
                    position: l.range.start,
                    encoding,
                })
            })
            .collect();
        if jumps.is_empty() {
            self.notice = Some("Nessun riferimento trovato".into());
            return Task::none();
        }
        jumps.sort_by(|a, b| {
            (&a.path, a.position.line, a.position.character).cmp(&(
                &b.path,
                b.position.line,
                b.position.character,
            ))
        });
        jumps.dedup();
        let mut files = Files::default();
        let items: Vec<Item<Jump>> = jumps
            .into_iter()
            .map(|jump| Item {
                label: self.label(&jump.path),
                line: jump.position.line + 1,
                preview: files.line(self, &jump.path, jump.position.line as usize),
                target: jump,
            })
            .collect();
        let title = match items.len() {
            1 => "1 riferimento".to_owned(),
            n => format!("{n} riferimenti"),
        };
        self.picker = Some(Overlay::Locations(locations::List::new(title, items)));
        operation::focus(locations::INPUT_ID)
    }
}

/// Files not open in the editor, read once for all their lines.
#[derive(Default)]
struct Files(HashMap<PathBuf, Option<Vec<String>>>);

impl Files {
    fn line(&mut self, app: &App, path: &Path, line: usize) -> String {
        if app.ws.find_path(path).is_some() {
            return app.line_preview(path, line);
        }
        let lines = self.0.entry(path.to_path_buf()).or_insert_with(|| {
            let text = std::fs::read_to_string(path).ok()?;
            Some(
                text.lines()
                    .map(|l| l.trim().chars().take(1000).collect())
                    .collect(),
            )
        });
        lines
            .as_ref()
            .and_then(|l| l.get(line))
            .cloned()
            .unwrap_or_default()
    }
}
