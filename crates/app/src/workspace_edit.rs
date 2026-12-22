//! Un `WorkspaceEdit` del server applicato ai documenti: rename, code action
//! e `workspace/applyEdit`.
//!
//! Le modifiche (`changes` o `documentChanges` con le versioni) sono prima
//! convertite tutte in offset char: se un documento è cambiato in un modo che
//! non si sa mappare non si applica niente. I file non aperti si aprono in
//! background; ogni file riceve una transazione e resta modificato, non
//! salvato.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use editor_core::{DocId, Workspace};
use editor_lsp::lsp_types::{
    AnnotatedTextEdit, DocumentChangeOperation, DocumentChanges, OneOf, TextEdit, Uri,
    WorkspaceEdit,
};
use editor_lsp::position::from_lsp;
use editor_lsp::{Encoding, uri};

use crate::App;

/// What the positions of an edit refer to, when it does not say.
#[derive(Debug, Clone, Default)]
pub struct Basis {
    pub encoding: Encoding,
    /// The version the server had of every open document when asked; the
    /// latest for the documents that are not here.
    pub versions: HashMap<DocId, i32>,
}

/// A replacement in chars of the current text.
type Edit = (usize, usize, String);

/// One file's edits, as the server sent them.
struct FileEdits {
    path: PathBuf,
    version: Option<i32>,
    edits: Vec<TextEdit>,
}

/// What an edit changed, file by file.
#[derive(Debug, Default)]
pub struct Summary {
    pub files: Vec<Changed>,
}

#[derive(Debug)]
pub struct Changed {
    pub doc: DocId,
    pub label: String,
    pub edits: usize,
    /// It was not open: opened in background.
    pub opened: bool,
}

impl App {
    /// The versions the servers have now, for an edit in `encoding`.
    pub(crate) fn edit_basis(&self, encoding: Encoding) -> Basis {
        let manager = self.lsp.manager();
        let version = |id| Some((id, manager?.versions(id)?.0.current()));
        Basis {
            encoding,
            versions: self.ws.ids().filter_map(version).collect(),
        }
    }

    /// Converts every edit first (nothing changes on error), then applies
    /// one transaction per file.
    pub(crate) fn apply_workspace_edit(
        &mut self,
        basis: &Basis,
        edit: WorkspaceEdit,
    ) -> Result<Summary, String> {
        let files = file_edits(edit)?;
        let encoding = basis.encoding;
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
                        let version = file.version.or_else(|| basis.versions.get(&id).copied());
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
            summary.files.push(Changed {
                doc: id,
                label: path.map(|p| self.label(&p)).unwrap_or_default(),
                edits: n,
                opened: opened.contains(&id),
            });
        }
        summary.files.sort_by(|a, b| a.label.cmp(&b.label));
        Ok(summary)
    }
}

/// Whether `edit` changes the document `doc`, and no other file. Found by
/// path in the workspace: the server may spell it in another way (on Windows
/// the drive letter, or a `\\?\` prefix).
pub(crate) fn only_changes(edit: &WorkspaceEdit, ws: &Workspace, doc: DocId) -> bool {
    file_edits(edit.clone())
        .is_ok_and(|files| files.iter().all(|f| ws.find_path(&f.path) == Some(doc)))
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
