//! Rename (F2): campo in linea sopra il simbolo, precompilato (con
//! `prepareRename` se il server lo supporta), poi `textDocument/rename`.
//!
//! Il `WorkspaceEdit` della risposta (`changes` o `documentChanges` con le
//! versioni) è prima convertito tutto in offset char: se un documento è
//! cambiato in un modo che non si sa mappare non si applica niente. I file
//! non aperti si aprono in background; ogni file riceve una transazione e
//! resta modificato, non salvato.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use editor_core::DocId;
use editor_core::movement::word_at;
use editor_lsp::lsp_types::request::{PrepareRenameRequest, Rename as RenameRequest};
use editor_lsp::lsp_types::{
    AnnotatedTextEdit, DocumentChangeOperation, DocumentChanges, OneOf, PrepareRenameResponse,
    RenameParams, TextEdit, Uri, WorkspaceEdit,
};
use editor_lsp::position::from_lsp;
use editor_lsp::{Encoding, uri};
use iced::widget::Id;
use iced::{Element, Task};

use crate::goto::Ticket;
use crate::modal::Modal;
use crate::ui::{self, GRID};
use crate::{App, Message, widget};

pub const INPUT_ID: Id = Id::new("rename");

#[derive(Debug, Clone)]
pub enum Msg {
    Prepared(
        Ticket,
        Box<Result<Option<PrepareRenameResponse>, editor_lsp::Error>>,
    ),
    Input(String),
    Submit,
    Renamed(
        Ticket,
        Box<Result<Option<WorkspaceEdit>, editor_lsp::Error>>,
    ),
}

/// The inline field.
pub struct Field {
    ticket: Ticket,
    /// Where the field is drawn: the start of the symbol.
    anchor: usize,
    /// The position sent with the request.
    pos: usize,
    old: String,
    text: String,
}

/// A rename request waiting for its answer.
pub struct Pending {
    ticket: Ticket,
    encoding: Encoding,
    /// The version the server had of every open document when asked: an
    /// edit without a version refers to it.
    versions: HashMap<DocId, i32>,
}

/// A replacement in chars of the current text.
type Edit = (usize, usize, String);

/// One file's edits, as the server sent them.
struct FileEdits {
    path: PathBuf,
    version: Option<i32>,
    edits: Vec<TextEdit>,
}

impl App {
    /// F2 on the symbol at the cursor.
    pub(crate) fn start_rename(&mut self) -> Task<Message> {
        let doc = self.ws.active_id();
        let head = self.ws.selection().primary().head;
        self.rename = None;
        let Some(manager) = self.lsp.manager() else {
            return Task::none();
        };
        let provider = manager
            .server_of(doc)
            .and_then(|s| s.capabilities.as_ref())
            .and_then(|c| c.rename_provider.as_ref());
        let prepare = match provider {
            None | Some(OneOf::Left(false)) => {
                self.notice = Some("Rinomina non disponibile per questo file".into());
                return Task::none();
            }
            Some(OneOf::Left(true)) => false,
            Some(OneOf::Right(options)) => options.prepare_provider == Some(true),
        };
        if !prepare {
            let ticket = self.ticket();
            return self.open_rename_field(ticket, head, None);
        }
        let Some((target, params)) = manager.position(doc, head) else {
            return Task::none();
        };
        let (_, result) = target.client.request::<PrepareRenameRequest>(params);
        let ticket = self.ticket();
        self.rename_prepare = Some(ticket);
        Task::perform(result, move |r| {
            Message::Rename(Msg::Prepared(ticket, Box::new(r)))
        })
    }

    /// Opens the field on the symbol `range` (chars of the current text),
    /// or on the word at `pos`.
    fn open_rename_field(
        &mut self,
        ticket: Ticket,
        pos: usize,
        symbol: Option<((usize, usize), Option<String>)>,
    ) -> Task<Message> {
        let rope = self.doc().rope();
        let Some(((start, end), placeholder)) =
            symbol.or_else(|| word_at(rope, pos).map(|r| (r, None)))
        else {
            self.notice = Some("Niente da rinominare qui".into());
            return Task::none();
        };
        let old = placeholder.unwrap_or_else(|| rope.slice(start..end).to_string());
        self.rename = Some(Field {
            ticket,
            anchor: start,
            pos,
            text: old.clone(),
            old,
        });
        Task::batch([
            iced::widget::operation::focus(INPUT_ID),
            iced::widget::operation::select_all(INPUT_ID),
        ])
    }

    /// Closes the field (Esc, click in the editor, another document).
    pub(crate) fn close_rename(&mut self) -> Task<Message> {
        self.rename_prepare = None;
        if self.rename.take().is_some() {
            return iced::widget::operation::focus(widget::EDITOR_ID);
        }
        Task::none()
    }

    pub(crate) fn rename_open(&self) -> bool {
        self.rename.is_some()
    }

    pub(crate) fn rename_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Prepared(ticket, result) => {
                if self.rename_prepare != Some(ticket) {
                    return Task::none();
                }
                self.rename_prepare = None;
                if !self.is_current(ticket) {
                    return Task::none();
                }
                let pos = self.ws.selection().primary().head;
                let response = match *result {
                    Ok(Some(response)) => response,
                    Ok(None) => {
                        self.notice = Some("Questo elemento non si può rinominare".into());
                        return Task::none();
                    }
                    Err(e) => {
                        self.notice = Some(format!("Rinomina: {e}"));
                        return Task::none();
                    }
                };
                let doc = ticket.doc;
                let to_chars = |range| {
                    let manager = self.lsp.manager()?;
                    let (versions, encoding) = manager.versions(doc)?;
                    versions.map_range(None, range, encoding)
                };
                let symbol = match response {
                    PrepareRenameResponse::Range(range) => to_chars(range).map(|r| (r, None)),
                    PrepareRenameResponse::RangeWithPlaceholder { range, placeholder } => {
                        to_chars(range).map(|r| (r, Some(placeholder)))
                    }
                    PrepareRenameResponse::DefaultBehavior { .. } => None,
                };
                self.open_rename_field(ticket, pos, symbol)
            }
            Msg::Input(text) => {
                if let Some(field) = &mut self.rename {
                    field.text = text;
                }
                Task::none()
            }
            Msg::Submit => self.submit_rename(),
            Msg::Renamed(ticket, result) => {
                let Some(pending) = self.rename_request.take_if(|p| p.ticket == ticket) else {
                    return Task::none();
                };
                match *result {
                    Ok(Some(edit)) => self.apply_rename(&pending, edit),
                    Ok(None) => self.notice = Some("Rinomina: nessuna modifica".into()),
                    Err(e) => self.notice = Some(format!("Rinomina: {e}")),
                }
                Task::none()
            }
        }
    }

    fn submit_rename(&mut self) -> Task<Message> {
        let Some(field) = self.rename.take() else {
            return Task::none();
        };
        let focus = iced::widget::operation::focus(widget::EDITOR_ID);
        let new_name = field.text.trim().to_owned();
        if new_name.is_empty() || new_name == field.old || !self.is_current(field.ticket) {
            return focus;
        }
        let Some(manager) = self.lsp.manager() else {
            return focus;
        };
        let Some((target, params)) = manager.position(field.ticket.doc, field.pos) else {
            return focus;
        };
        let (_, result) = target.client.request::<RenameRequest>(RenameParams {
            text_document_position: params,
            new_name,
            work_done_progress_params: Default::default(),
        });
        let encoding = target.encoding;
        let versions = self
            .ws
            .ids()
            .filter_map(|id| Some((id, manager.versions(id)?.0.current())))
            .collect();
        let ticket = self.ticket();
        self.rename_request = Some(Pending {
            ticket,
            encoding,
            versions,
        });
        let request = Task::perform(result, move |r| {
            Message::Rename(Msg::Renamed(ticket, Box::new(r)))
        });
        Task::batch([focus, request])
    }

    fn apply_rename(&mut self, pending: &Pending, edit: WorkspaceEdit) {
        match self.apply_workspace_edit(pending, edit) {
            Ok(summary) => summary.report(self),
            Err(e) => {
                self.show_modal(Modal::Error {
                    title: "Rinomina non applicata".into(),
                    details: e,
                });
            }
        }
    }

    /// Converts every edit first (nothing changes on error), then applies
    /// one transaction per file.
    fn apply_workspace_edit(
        &mut self,
        pending: &Pending,
        edit: WorkspaceEdit,
    ) -> Result<Summary, String> {
        let files = file_edits(edit)?;
        let encoding = pending.encoding;
        // Open documents: mapped through the edits made since.
        let mut ready: Vec<(DocId, Vec<Edit>)> = Vec::new();
        let mut closed: Vec<FileEdits> = Vec::new();
        for file in files {
            let Some(id) = self.ws.find_path(&file.path) else {
                closed.push(file);
                continue;
            };
            let versions = self.lsp.manager().and_then(|m| m.versions(id));
            let mut ranges = Vec::with_capacity(file.edits.len());
            for e in file.edits {
                let range = match versions {
                    Some((versions, enc)) => {
                        let version = file.version.or_else(|| pending.versions.get(&id).copied());
                        versions
                            .map_range(version, e.range, enc)
                            .ok_or_else(|| format!("{} è cambiato", self.label(&file.path)))?
                    }
                    // Not on the server: its text is what the server read.
                    None => {
                        let rope = self
                            .ws
                            .get(id)
                            .map(|d| d.rope().clone())
                            .unwrap_or_default();
                        let start = from_lsp(&rope, e.range.start, encoding);
                        (start, from_lsp(&rope, e.range.end, encoding).max(start))
                    }
                };
                ranges.push((range.0, range.1, e.new_text.replace("\r\n", "\n")));
            }
            ready.push((id, ranges));
        }
        // Files not open: opened in background, as the server read them.
        let mut opened: Vec<DocId> = Vec::new();
        for file in closed {
            let id = match self.ws.open_background(&file.path) {
                Ok(id) => id,
                Err(e) => {
                    for id in opened {
                        self.ws.force_close(id);
                    }
                    return Err(format!("{}: {e}", file.path.display()));
                }
            };
            opened.push(id);
            let rope = self
                .ws
                .get(id)
                .map(|d| d.rope().clone())
                .unwrap_or_default();
            let ranges = file
                .edits
                .into_iter()
                .map(|e| {
                    let start = from_lsp(&rope, e.range.start, encoding);
                    let end = from_lsp(&rope, e.range.end, encoding).max(start);
                    (start, end, e.new_text.replace("\r\n", "\n"))
                })
                .collect();
            ready.push((id, ranges));
        }
        let mut summary = Summary::default();
        for (id, mut ranges) in ready {
            // Stable: inserts at one point keep the server's order.
            ranges.sort_by_key(|&(from, to, _)| (from, to));
            let n = ranges.len();
            let Some(doc) = self.ws.get_mut(id) else {
                continue;
            };
            doc.replace(ranges, std::time::Instant::now());
            let path = doc.buffer().path().map(Path::to_path_buf);
            let label = path.map(|p| self.label(&p)).unwrap_or_default();
            summary.files.push((label, n, opened.contains(&id)));
        }
        Ok(summary)
    }

    /// The field, anchored at the symbol.
    pub(crate) fn rename_popup(&self) -> Option<widget::Popup<'_, Message>> {
        let field = self
            .rename
            .as_ref()
            .filter(|f| f.ticket.doc == self.ws.active_id())?;
        let input = ui::field("Nuovo nome", &field.text, &self.theme)
            .id(INPUT_ID)
            .on_input(|t| Message::Rename(Msg::Input(t)))
            .on_submit(Message::Rename(Msg::Submit))
            .font(ui::MONO);
        let content: Element<'_, Message> = ui::popover(input, &self.theme)
            .width(65.0 * GRID)
            .padding(1.5 * GRID)
            .into();
        Some(widget::Popup {
            anchor: field.anchor,
            below: true,
            content,
        })
    }
}

/// The edits per file, in the server's order; resource operations (create,
/// rename, delete files) are not supported.
fn file_edits(edit: WorkspaceEdit) -> Result<Vec<FileEdits>, String> {
    let mut out: Vec<FileEdits> = Vec::new();
    let mut push = |uri: &Uri, version: Option<i32>, edits: Vec<TextEdit>| {
        let path =
            uri::to_path(uri).ok_or_else(|| format!("URI non supportato: {}", uri.as_str()))?;
        match out.iter_mut().find(|f| f.path == path) {
            Some(file) => file.edits.extend(edits),
            None => out.push(FileEdits {
                path,
                version,
                edits,
            }),
        }
        Ok::<_, String>(())
    };
    match (edit.document_changes, edit.changes) {
        (Some(DocumentChanges::Edits(edits)), _) => {
            for e in edits {
                push(
                    &e.text_document.uri,
                    e.text_document.version,
                    plain(e.edits),
                )?;
            }
        }
        (Some(DocumentChanges::Operations(ops)), _) => {
            for op in ops {
                match op {
                    DocumentChangeOperation::Edit(e) => {
                        push(
                            &e.text_document.uri,
                            e.text_document.version,
                            plain(e.edits),
                        )?;
                    }
                    DocumentChangeOperation::Op(_) => {
                        return Err("Il server vuole creare, rinominare o eliminare file: \
                                    non è supportato."
                            .into());
                    }
                }
            }
        }
        (None, Some(changes)) => {
            for (uri, edits) in changes {
                push(&uri, None, edits)?;
            }
        }
        (None, None) => {}
    }
    Ok(out)
}

fn plain(edits: Vec<OneOf<TextEdit, AnnotatedTextEdit>>) -> Vec<TextEdit> {
    edits
        .into_iter()
        .map(|e| match e {
            OneOf::Left(e) => e,
            OneOf::Right(annotated) => annotated.text_edit,
        })
        .collect()
}

/// What a rename changed.
#[derive(Default)]
struct Summary {
    /// Label, number of edits, opened in background.
    files: Vec<(String, usize, bool)>,
}

impl Summary {
    /// A status message for one open file, otherwise a modal with the list.
    fn report(mut self, app: &mut App) {
        let edits: usize = self.files.iter().map(|f| f.1).sum();
        match self.files.as_slice() {
            [] => app.notice = Some("Rinomina: nessuna modifica".into()),
            [(label, n, false)] => {
                app.notice = Some(format!("Rinominati {n} punti in {label}"));
            }
            _ => {
                self.files.sort();
                let list: Vec<String> = self
                    .files
                    .iter()
                    .map(|(label, n, opened)| {
                        let note = if *opened { " (aperto ora)" } else { "" };
                        format!("{label}: {n}{note}")
                    })
                    .collect();
                app.show_modal(Modal::Info {
                    title: format!("Rinominati {edits} punti in {} file", self.files.len()),
                    details: format!("{}\n\nI file modificati non sono salvati.", list.join("\n")),
                });
            }
        }
    }
}

#[cfg(test)]
impl App {
    /// The field, for the screenshots.
    pub(crate) fn rename_for_tests(&mut self, anchor: usize) {
        self.rename = Some(Field {
            ticket: self.ticket(),
            anchor,
            pos: anchor,
            old: "changes".into(),
            text: "changes".into(),
        });
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use editor_lsp::lsp_types::{
        CreateFile, OptionalVersionedTextDocumentIdentifier, Position, Range, ResourceOp,
        TextDocumentEdit,
    };

    use super::*;

    fn uri(name: &str) -> Uri {
        let path = std::env::temp_dir().join(name);
        uri::from_path(&path).unwrap()
    }

    fn edit(line: u32, text: &str) -> TextEdit {
        let p = Position::new(line, 0);
        TextEdit::new(Range::new(p, p), text.to_owned())
    }

    fn doc_edit(name: &str, version: Option<i32>, line: u32) -> TextDocumentEdit {
        TextDocumentEdit {
            text_document: OptionalVersionedTextDocumentIdentifier {
                uri: uri(name),
                version,
            },
            edits: vec![OneOf::Left(edit(line, "x"))],
        }
    }

    #[test]
    // `Uri` (lsp-types) caches its parts inside: the WorkspaceEdit's own map.
    #[allow(clippy::mutable_key_type)]
    fn changes_without_versions() {
        let changes = HashMap::from([(uri("a.rs"), vec![edit(0, "x"), edit(1, "y")])]);
        let files = file_edits(WorkspaceEdit::new(changes)).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].version, None);
        assert_eq!(files[0].edits.len(), 2);
        assert!(files[0].path.ends_with("a.rs"));
    }

    #[test]
    fn document_changes_keep_versions_and_merge_files() {
        let edit = WorkspaceEdit {
            document_changes: Some(DocumentChanges::Edits(vec![
                doc_edit("a.rs", Some(3), 0),
                doc_edit("b.rs", None, 0),
                doc_edit("a.rs", Some(3), 5),
            ])),
            ..Default::default()
        };
        let files = file_edits(edit).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].version, Some(3));
        assert_eq!(files[0].edits.len(), 2);
        assert_eq!(files[1].version, None);
    }

    #[test]
    fn file_operations_are_refused() {
        let edit = WorkspaceEdit {
            document_changes: Some(DocumentChanges::Operations(vec![
                DocumentChangeOperation::Edit(doc_edit("a.rs", Some(1), 0)),
                DocumentChangeOperation::Op(ResourceOp::Create(CreateFile {
                    uri: uri("c.rs"),
                    options: None,
                    annotation_id: None,
                })),
            ])),
            ..Default::default()
        };
        assert!(file_edits(edit).is_err());
    }
}
