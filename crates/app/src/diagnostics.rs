//! Diagnostiche pubblicate dai server (`textDocument/publishDiagnostics`).
//!
//! Per i documenti aperti sono salvate in offset char del testo corrente e
//! spostate a ogni modifica, così non restano su posizioni sbagliate in
//! attesa della prossima pubblicazione. Una pubblicazione per una versione
//! precedente è convertita con il testo di quella versione e mappata; per
//! una versione sconosciuta è scartata.

use std::collections::HashMap;
use std::path::PathBuf;

use editor_core::transaction::Assoc;
use editor_core::{AppliedTxn, DocId};
use editor_lsp::lsp_types::{self, DiagnosticSeverity, NumberOrString};
use editor_lsp::sync::Versions;
use editor_lsp::{Encoding, ServerId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    Info,
    Hint,
}

impl Severity {
    fn from_lsp(s: Option<DiagnosticSeverity>) -> Self {
        match s {
            Some(DiagnosticSeverity::WARNING) => Self::Warning,
            Some(DiagnosticSeverity::INFORMATION) => Self::Info,
            Some(DiagnosticSeverity::HINT) => Self::Hint,
            // Unspecified: the client decides; an error is the safe choice.
            _ => Self::Error,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Error => t!("error"),
            Self::Warning => t!("warning"),
            Self::Info => t!("info"),
            Self::Hint => t!("hint"),
        }
    }
}

/// A diagnostic in char offsets of the current text.
#[derive(Debug, Clone, PartialEq)]
pub struct Diagnostic {
    pub start: usize,
    pub end: usize,
    pub severity: Severity,
    pub message: String,
    pub source: Option<String>,
    pub code: Option<String>,
    /// As the server sent it (its range is of then): it wants it back with
    /// the request of the code actions.
    pub raw: lsp_types::Diagnostic,
    pub server: ServerId,
}

/// A diagnostic as published, where the server put it: for the files that
/// are not open (the list of problems) and for the counts.
#[derive(Debug, Clone, PartialEq)]
pub struct Published {
    pub start: lsp_types::Position,
    pub severity: Severity,
    pub message: String,
    pub source: Option<String>,
    pub code: Option<String>,
}

/// The publication of a server for a file.
#[derive(Debug, Clone, PartialEq)]
pub struct File {
    pub encoding: Encoding,
    pub items: Vec<Published>,
}

#[derive(Default)]
pub struct Diagnostics {
    /// As published, per server and file (also files not open): the counts
    /// of the status bar and the list of problems.
    published: HashMap<(ServerId, PathBuf), File>,
    /// Open documents: the diagnostics of all their servers, sorted by start.
    docs: HashMap<DocId, Vec<Diagnostic>>,
}

/// The open document a publication is about.
pub struct Target<'a> {
    pub doc: DocId,
    pub versions: &'a Versions,
    pub encoding: Encoding,
}

impl Diagnostics {
    /// A publication of `server` (whose positions are in `encoding`) for
    /// `path` (and `version` of the text, if the server says it).
    pub fn publish(
        &mut self,
        (server, encoding): (ServerId, Encoding),
        path: PathBuf,
        target: Option<Target<'_>>,
        version: Option<i32>,
        diagnostics: Vec<lsp_types::Diagnostic>,
    ) {
        if let Some(t) = target {
            let mut converted = Vec::with_capacity(diagnostics.len());
            for d in &diagnostics {
                // A version we cannot map onto the text: drop it all.
                let Some((start, end)) = t.versions.map_range(version, d.range, t.encoding) else {
                    return;
                };
                converted.push(Diagnostic {
                    start,
                    end,
                    severity: Severity::from_lsp(d.severity),
                    message: d.message.clone(),
                    source: d.source.clone(),
                    code: code(d),
                    raw: d.clone(),
                    server,
                });
            }
            let all = self.docs.entry(t.doc).or_default();
            all.retain(|d| d.server != server);
            all.append(&mut converted);
            all.sort_by_key(|d| (d.start, d.end, d.severity));
        }
        let items: Vec<Published> = diagnostics
            .into_iter()
            .map(|d| Published {
                start: d.range.start,
                severity: Severity::from_lsp(d.severity),
                code: code(&d),
                message: d.message,
                source: d.source,
            })
            .collect();
        if items.is_empty() {
            self.published.remove(&(server, path));
        } else {
            self.published
                .insert((server, path), File { encoding, items });
        }
    }

    /// Every publication: per server and file.
    pub fn files(&self) -> impl Iterator<Item = (&PathBuf, &File)> {
        self.published.iter().map(|((_, path), file)| (path, file))
    }

    /// `doc` has diagnostics in offsets of its text (it is open, and the
    /// publication could be mapped).
    pub fn has_doc(&self, doc: DocId) -> bool {
        self.docs.contains_key(&doc)
    }

    #[cfg(test)]
    pub fn set_for_tests(&mut self, doc: DocId, path: PathBuf, diagnostics: Vec<Diagnostic>) {
        let items = diagnostics
            .iter()
            .map(|d| Published {
                start: lsp_types::Position::default(),
                severity: d.severity,
                message: d.message.clone(),
                source: d.source.clone(),
                code: d.code.clone(),
            })
            .collect();
        let file = File {
            encoding: Encoding::Utf16,
            items,
        };
        self.published.insert((0, path), file);
        self.docs.insert(doc, diagnostics);
    }

    /// Moves the diagnostics of `doc` through its edits. Text inserted at
    /// their edges does not widen them; deleted ones shrink to a point.
    pub fn map(&mut self, doc: DocId, changes: &[AppliedTxn]) {
        let Some(diags) = self.docs.get_mut(&doc) else {
            return;
        };
        for a in changes {
            for d in diags.iter_mut() {
                d.start = a.txn.map_pos(d.start, Assoc::After);
                d.end = a.txn.map_pos(d.end, Assoc::Before).max(d.start);
            }
        }
        diags.sort_by_key(|d| (d.start, d.end, d.severity));
    }

    /// Server `server` stopped: its diagnostics are gone.
    pub fn server_closed(&mut self, server: ServerId) {
        self.published.retain(|(s, _), _| *s != server);
        self.docs.retain(|_, diags| {
            diags.retain(|d| d.server != server);
            !diags.is_empty()
        });
    }

    /// Forgets documents that are no longer open (or attached to `server`).
    pub fn retain_docs(&mut self, keep: impl Fn(DocId) -> bool) {
        self.docs.retain(|&id, _| keep(id));
    }

    /// The diagnostics of `doc`, sorted by start.
    pub fn of(&self, doc: DocId) -> &[Diagnostic] {
        self.docs.get(&doc).map_or(&[], Vec::as_slice)
    }

    /// The diagnostics of `doc` under char `pos` (a point diagnostic
    /// covers the char after it).
    pub fn at(&self, doc: DocId, pos: usize) -> Vec<Diagnostic> {
        self.of(doc)
            .iter()
            .filter(|d| d.start <= pos && (pos < d.end || pos == d.start))
            .cloned()
            .collect()
    }

    /// The next diagnostic (hints excluded) starting after `pos`, or the
    /// previous one starting before it; wraps around the document.
    pub fn next(&self, doc: DocId, pos: usize, forward: bool) -> Option<&Diagnostic> {
        let mut shown = self.of(doc).iter().filter(|d| d.severity != Severity::Hint);
        if forward {
            let all: Vec<_> = shown.collect();
            all.iter()
                .find(|d| d.start > pos)
                .or_else(|| all.first())
                .copied()
        } else {
            let all: Vec<_> = shown.by_ref().collect();
            all.iter()
                .rev()
                .find(|d| d.start < pos)
                .or_else(|| all.last())
                .copied()
        }
    }

    /// Errors and warnings in the workspace.
    pub fn counts(&self) -> (usize, usize) {
        let all = self.published.values().flat_map(|f| &f.items);
        all.fold((0, 0), |(e, w), d| match d.severity {
            Severity::Error => (e + 1, w),
            Severity::Warning => (e, w + 1),
            _ => (e, w),
        })
    }
}

fn code(d: &lsp_types::Diagnostic) -> Option<String> {
    d.code.as_ref().map(|c| match c {
        NumberOrString::Number(n) => n.to_string(),
        NumberOrString::String(s) => s.clone(),
    })
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use editor_core::{Command, Ctx, Document, Range, Selection, Workspace};
    use editor_lsp::lsp_types::Position;

    use super::*;

    fn lsp_diag(line: u32, a: u32, b: u32, severity: DiagnosticSeverity) -> lsp_types::Diagnostic {
        lsp_types::Diagnostic {
            range: lsp_types::Range::new(Position::new(line, a), Position::new(line, b)),
            severity: Some(severity),
            message: format!("{line}:{a}"),
            ..Default::default()
        }
    }

    fn run(doc: &mut Document, cmd: Command) {
        let ctx = Ctx {
            page_lines: 10,
            now: Instant::now(),
        };
        doc.execute(editor_core::PaneId::default(), cmd, &ctx);
    }

    fn cursor(doc: &mut Document, pos: usize) {
        run(
            doc,
            Command::SetSelection(Selection::single(Range::point(pos))),
        );
    }

    #[test]
    fn diagnostics_follow_edits_and_older_versions_are_mapped() {
        let id = Workspace::new(".").active_id();
        let mut doc = Document::from_text("let 😀 = x;\nfoo();\n");
        doc.track_changes();
        let mut versions = Versions::new(0, doc.rope().clone());
        let mut diags = Diagnostics::default();
        let target = |v| Target {
            doc: id,
            versions: v,
            encoding: Encoding::Utf16,
        };
        // Typing before the server answers for version 0.
        cursor(&mut doc, 0);
        run(&mut doc, Command::InsertText("pub ".into()));
        let changes = doc.take_changes();
        versions.push(&changes);
        // `x` (utf-16 9..10) and `foo` on line 1, for version 0.
        diags.publish(
            (1, Encoding::Utf16),
            "a.rs".into(),
            Some(target(&versions)),
            Some(0),
            vec![
                lsp_diag(1, 0, 3, DiagnosticSeverity::WARNING),
                lsp_diag(0, 9, 10, DiagnosticSeverity::ERROR),
            ],
        );
        let text = doc.rope().to_string();
        let x = doc.rope().byte_to_char(text.find('x').unwrap());
        let foo = doc.rope().byte_to_char(text.find("foo").unwrap());
        let ranges: Vec<_> = diags.of(id).iter().map(|d| (d.start, d.end)).collect();
        assert_eq!(ranges, [(x, x + 1), (foo, foo + 3)]);
        assert_eq!(diags.counts(), (1, 1));

        // Typing at the edges, before the next publication.
        let edit = |diags: &mut Diagnostics, doc: &mut Document, pos: usize, cmd: Command| {
            cursor(doc, pos);
            run(doc, cmd);
            diags.map(id, &doc.take_changes());
        };
        edit(&mut diags, &mut doc, x, Command::InsertText("yy".into()));
        edit(
            &mut diags,
            &mut doc,
            foo + 5,
            Command::InsertText("_bar".into()),
        );
        edit(&mut diags, &mut doc, 0, Command::InsertText("\n".into()));
        let ranges: Vec<_> = diags.of(id).iter().map(|d| (d.start, d.end)).collect();
        // Text inserted at the start of `x` and at the end of `foo` is not
        // part of them.
        assert_eq!(ranges, [(x + 3, x + 4), (foo + 3, foo + 6)]);
        // Deleting a range collapses it.
        edit(&mut diags, &mut doc, x + 3, Command::DeleteForward);
        let first = &diags.of(id)[0];
        assert_eq!((first.start, first.end), (x + 3, x + 3));
    }

    #[test]
    fn next_and_previous_wrap_around() {
        let id = Workspace::new(".").active_id();
        let doc = Document::from_text("aaaa\nbbbb\ncccc\n");
        let versions = Versions::new(0, doc.rope().clone());
        let mut diags = Diagnostics::default();
        let target = Target {
            doc: id,
            versions: &versions,
            encoding: Encoding::Utf8,
        };
        diags.publish(
            (1, Encoding::Utf16),
            "a.rs".into(),
            Some(target),
            None,
            vec![
                lsp_diag(0, 1, 2, DiagnosticSeverity::ERROR),
                lsp_diag(1, 0, 1, DiagnosticSeverity::HINT),
                lsp_diag(2, 2, 3, DiagnosticSeverity::WARNING),
            ],
        );
        let start = |d: Option<&Diagnostic>| d.map(|d| d.start);
        assert_eq!(start(diags.next(id, 0, true)), Some(1));
        assert_eq!(start(diags.next(id, 1, true)), Some(12));
        assert_eq!(start(diags.next(id, 12, true)), Some(1));
        assert_eq!(start(diags.next(id, 12, false)), Some(1));
        assert_eq!(start(diags.next(id, 1, false)), Some(12));
        assert_eq!(diags.at(id, 1).len(), 1);
        assert!(diags.at(id, 2).is_empty());
        assert_eq!(diags.at(id, 5)[0].severity, Severity::Hint);
    }

    #[test]
    fn unknown_versions_are_dropped_and_servers_clear_theirs() {
        let id = Workspace::new(".").active_id();
        let doc = Document::from_text("a\n");
        let versions = Versions::new(0, doc.rope().clone());
        let mut diags = Diagnostics::default();
        let target = Target {
            doc: id,
            versions: &versions,
            encoding: Encoding::Utf8,
        };
        diags.publish(
            (1, Encoding::Utf16),
            "a.rs".into(),
            Some(target),
            Some(7),
            vec![lsp_diag(0, 0, 1, DiagnosticSeverity::ERROR)],
        );
        assert!(diags.of(id).is_empty());
        // Files that are not open still count.
        diags.publish(
            (1, Encoding::Utf16),
            "b.rs".into(),
            None,
            None,
            vec![
                lsp_diag(0, 0, 1, DiagnosticSeverity::ERROR),
                lsp_diag(0, 0, 1, DiagnosticSeverity::HINT),
            ],
        );
        diags.publish(
            (2, Encoding::Utf16),
            "c.py".into(),
            None,
            None,
            vec![lsp_diag(0, 0, 1, DiagnosticSeverity::WARNING)],
        );
        assert_eq!(diags.counts(), (1, 1));
        diags.server_closed(1);
        assert_eq!(diags.counts(), (0, 1));
        // An empty publication clears the file.
        diags.publish((2, Encoding::Utf16), "c.py".into(), None, None, Vec::new());
        assert_eq!(diags.counts(), (0, 0));
    }
}
