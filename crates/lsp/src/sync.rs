//! Sincronizzazione dei documenti: `didChange` dalle transazioni del core e
//! registro delle versioni per le risposte arrivate per testi superati.

use std::collections::VecDeque;

use editor_core::byte_edit::MAX_FINE_EDITS;
use editor_core::ropey::Rope;
use editor_core::transaction::Assoc;
use editor_core::{AppliedTxn, Transaction};
use lsp_types::{
    Position, Range, ServerCapabilities, TextDocumentContentChangeEvent,
    TextDocumentSyncCapability, TextDocumentSyncKind, TextDocumentSyncSaveOptions,
};

use crate::position::{Encoding, advance, from_lsp, to_lsp};

/// How the server wants documents synchronized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncOptions {
    pub open_close: bool,
    pub change: TextDocumentSyncKind,
    /// `Some(include_text)` if the server wants `didSave`.
    pub save: Option<bool>,
}

impl SyncOptions {
    pub fn from_capabilities(caps: &ServerCapabilities) -> Self {
        match &caps.text_document_sync {
            None => Self {
                open_close: false,
                change: TextDocumentSyncKind::NONE,
                save: None,
            },
            Some(TextDocumentSyncCapability::Kind(kind)) => Self {
                open_close: *kind != TextDocumentSyncKind::NONE,
                change: *kind,
                save: None,
            },
            Some(TextDocumentSyncCapability::Options(o)) => Self {
                open_close: o.open_close.unwrap_or(false),
                change: o.change.unwrap_or(TextDocumentSyncKind::NONE),
                save: match &o.save {
                    Some(TextDocumentSyncSaveOptions::Supported(true)) => Some(false),
                    Some(TextDocumentSyncSaveOptions::SaveOptions(s)) => {
                        Some(s.include_text.unwrap_or(false))
                    }
                    _ => None,
                },
            },
        }
    }
}

fn full(text: &Rope) -> TextDocumentContentChangeEvent {
    TextDocumentContentChangeEvent {
        range: None,
        range_length: None,
        text: text.to_string(),
    }
}

/// The `contentChanges` of one `didChange` for `applied`, in order. LSP
/// applies each change to the text left by the previous ones: the changes of
/// a transaction (in coordinates of the text before it, disjoint) are sent
/// from the last to the first, so each start is still where it was in the
/// text before the transaction. A transaction with too many changes (replace
/// all) and servers that only take whole texts get the full text.
pub fn content_changes(
    applied: &[AppliedTxn],
    enc: Encoding,
    kind: TextDocumentSyncKind,
) -> Vec<TextDocumentContentChangeEvent> {
    if kind == TextDocumentSyncKind::NONE {
        return Vec::new();
    }
    let Some(last) = applied.last() else {
        return Vec::new();
    };
    if kind == TextDocumentSyncKind::FULL {
        return vec![full(&last.after)];
    }
    let mut out = Vec::new();
    for a in applied {
        let changes = a.txn.changes();
        if changes.len() > MAX_FINE_EDITS {
            // Everything sent so far is overwritten anyway.
            out.clear();
            out.push(full(&a.after));
            continue;
        }
        for c in changes.iter().rev() {
            let start = to_lsp(&a.before, c.at, enc);
            out.push(TextDocumentContentChangeEvent {
                range: Some(Range::new(start, advance(start, &c.deleted, enc))),
                range_length: None,
                text: c.inserted.clone(),
            });
        }
    }
    out
}

/// How many versions back an answer can still be mapped onto the text.
const MAX_VERSIONS: usize = 64;

struct Entry {
    version: i32,
    /// The text at `version`.
    text: Rope,
    /// The transactions that lead from `version` to the next one.
    txns: Vec<Transaction>,
}

/// The versions of a document sent to the server, with the text of each and
/// the transactions between them: a position the server computed for an
/// older version is converted with that version's text and mapped onto the
/// current one. Too old (or unknown) versions cannot be mapped: their
/// answers are dropped.
pub struct Versions {
    entries: VecDeque<Entry>,
}

impl Versions {
    /// Version `version` (the one of `didOpen`) is `text`.
    pub fn new(version: i32, text: Rope) -> Self {
        Self {
            entries: VecDeque::from([Entry {
                version,
                text,
                txns: Vec::new(),
            }]),
        }
    }

    pub fn current(&self) -> i32 {
        self.entries.back().map_or(0, |e| e.version)
    }

    pub fn text(&self) -> Option<&Rope> {
        self.entries.back().map(|e| &e.text)
    }

    /// The text at `version`, if still known.
    pub fn text_at(&self, version: i32) -> Option<&Rope> {
        self.entries
            .iter()
            .find(|e| e.version == version)
            .map(|e| &e.text)
    }

    /// Records `applied` as one new version (one `didChange`); returns it.
    pub fn push(&mut self, applied: &[AppliedTxn]) -> i32 {
        let Some(last) = applied.last() else {
            return self.current();
        };
        let version = self.current() + 1;
        if let Some(cur) = self.entries.back_mut() {
            cur.txns.extend(applied.iter().map(|a| a.txn.clone()));
        }
        self.entries.push_back(Entry {
            version,
            text: last.after.clone(),
            txns: Vec::new(),
        });
        while self.entries.len() > MAX_VERSIONS {
            self.entries.pop_front();
        }
        version
    }

    /// The char offsets, in the current text, of a range the server gave for
    /// `version` (`None`: the latest sent). `None` if that version is
    /// unknown. Text inserted at the edges after it does not widen the range.
    pub fn map_range(
        &self,
        version: Option<i32>,
        range: Range,
        enc: Encoding,
    ) -> Option<(usize, usize)> {
        let version = version.unwrap_or_else(|| self.current());
        let i = self.entries.iter().position(|e| e.version == version)?;
        let entry = &self.entries[i];
        let mut start = from_lsp(&entry.text, range.start, enc);
        let mut end = from_lsp(&entry.text, range.end, enc).max(start);
        for txn in self.entries.iter().skip(i).flat_map(|e| &e.txns) {
            start = txn.map_pos(start, Assoc::After);
            end = txn.map_pos(end, Assoc::Before).max(start);
        }
        Some((start, end))
    }

    /// Like [`Self::map_range`] for a position.
    pub fn map_position(&self, version: Option<i32>, p: Position, enc: Encoding) -> Option<usize> {
        self.map_range(version, Range::new(p, p), enc)
            .map(|(start, _)| start)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use editor_core::{Command, Ctx, Document, Movement, Range as CoreRange, Selection};

    use super::*;

    /// What a server does with `contentChanges`: splices a `String`,
    /// converting positions with its own encoding.
    fn server_apply(text: &mut String, changes: &[TextDocumentContentChangeEvent], enc: Encoding) {
        for c in changes {
            match c.range {
                None => *text = c.text.clone(),
                Some(r) => {
                    let start = offset(text, r.start, enc);
                    let end = offset(text, r.end, enc);
                    assert!(start <= end, "{r:?}");
                    text.replace_range(start..end, &c.text);
                }
            }
        }
    }

    /// Byte offset of `p`, which must be exact (no snapping on the server).
    fn offset(text: &str, p: Position, enc: Encoding) -> usize {
        let line_start: usize = text
            .split_inclusive('\n')
            .take(p.line as usize)
            .map(str::len)
            .sum();
        let mut units = 0;
        for (i, c) in text[line_start..].char_indices() {
            if units == p.character as usize {
                return line_start + i;
            }
            assert!(c != '\n', "column past the line end: {p:?}");
            units += match enc {
                Encoding::Utf8 => c.len_utf8(),
                Encoding::Utf16 => c.len_utf16(),
            };
        }
        assert_eq!(units, p.character as usize, "{p:?}");
        text.len()
    }

    struct T {
        doc: Document,
        now: Instant,
    }

    impl T {
        fn new(text: &str) -> Self {
            let mut doc = Document::from_text(text);
            doc.track_changes();
            Self {
                doc,
                now: Instant::now(),
            }
        }

        fn run(&mut self, cmd: Command) -> &mut Self {
            // Far apart: every command is its own undo entry.
            self.now += Duration::from_secs(5);
            let ctx = Ctx {
                page_lines: 10,
                now: self.now,
            };
            self.doc.execute(editor_core::PaneId::default(), cmd, &ctx);
            self
        }

        fn cursors(&mut self, positions: &[usize]) -> &mut Self {
            let ranges = positions.iter().map(|&p| CoreRange::point(p)).collect();
            let primary = positions.len() - 1;
            self.run(Command::SetSelection(Selection::new(ranges, primary)))
        }
    }

    /// Runs `script` and checks that a server following the `didChange`
    /// of each step ends with the document's text, in both encodings.
    fn check(text: &str, script: impl Fn(&mut T)) {
        for enc in [Encoding::Utf8, Encoding::Utf16] {
            let mut t = T::new(text);
            let mut server = text.to_owned();
            script(&mut t);
            let applied = t.doc.take_changes();
            assert!(!applied.is_empty());
            let changes = content_changes(&applied, enc, TextDocumentSyncKind::INCREMENTAL);
            assert!(changes.iter().all(|c| c.range.is_some()));
            server_apply(&mut server, &changes, enc);
            assert_eq!(server, t.doc.rope().to_string(), "{enc:?}");
        }
    }

    const TEXT: &str = "fn é() {\n    let 😀 = \"e\u{301}\";\n}\n\nx👨\u{200d}👩\u{200d}👧y\n";

    #[test]
    fn multi_cursor_typing_and_deleting() {
        check(TEXT, |t| {
            // A cursor on every line, after emoji and combining accents.
            t.cursors(&[3, 13, 22, 25, 26, 33]);
            t.run(Command::InsertText("ü😀".into()));
            t.run(Command::InsertNewline);
            t.run(Command::DeleteBackward);
            t.run(Command::DeleteBackward);
            t.run(Command::DeleteBackward);
            t.run(Command::Move {
                movement: Movement::Right,
                extend: true,
            });
            t.run(Command::DeleteForward);
            t.run(Command::Paste("a\nb\nc\nd\ne\nf".into()));
        });
    }

    #[test]
    fn several_lines_per_cursor_and_undo_redo() {
        check(TEXT, |t| {
            t.cursors(&[0, 9, 33]);
            t.run(Command::Paste("// 👋\n// ¿qué?\n".into()));
            t.run(Command::Undo);
            t.run(Command::Redo);
            t.run(Command::SelectAllOccurrences);
            t.run(Command::Undo);
        });
    }

    #[test]
    fn select_all_occurrences_and_replace() {
        check("é😀 é😀 é😀\né😀\n", |t| {
            t.cursors(&[0]);
            t.run(Command::Move {
                movement: Movement::Right,
                extend: true,
            });
            t.run(Command::SelectAllOccurrences);
            t.run(Command::InsertText("👍\n".into()));
        });
    }

    #[test]
    fn many_changes_become_the_full_text() {
        let text = "é a\n".repeat(200);
        let mut t = T::new(&text);
        let mut doc_edits = Vec::new();
        for i in 0..200 {
            doc_edits.push((i * 4 + 2, i * 4 + 3, "😀".to_owned()));
        }
        t.run(Command::ReplaceRanges(doc_edits));
        t.run(Command::InsertText("!".into()));
        let applied = t.doc.take_changes();
        let changes = content_changes(&applied, Encoding::Utf16, TextDocumentSyncKind::INCREMENTAL);
        // The full text, then the typed character as an incremental change.
        assert!(changes[0].range.is_none());
        assert_eq!(changes.len(), 2);
        let mut server = text;
        server_apply(&mut server, &changes, Encoding::Utf16);
        assert_eq!(server, t.doc.rope().to_string());
        // A server that only takes whole texts.
        let full = content_changes(&applied, Encoding::Utf16, TextDocumentSyncKind::FULL);
        assert_eq!(full.len(), 1);
        assert_eq!(full[0].text, t.doc.rope().to_string());
        assert!(content_changes(&applied, Encoding::Utf16, TextDocumentSyncKind::NONE).is_empty());
    }

    fn lsp(line: u32, a: u32, b: u32) -> Range {
        Range::new(Position::new(line, a), Position::new(line, b))
    }

    #[test]
    fn answers_for_older_versions_are_mapped() {
        // "let 😀 = 1;": the server reports `1` (utf-16 columns 9..10) for
        // version 0 while the user already typed in front of it.
        let mut t = T::new("let 😀 = 1;\n");
        let mut versions = Versions::new(0, t.doc.rope().clone());
        t.cursors(&[0]).run(Command::InsertText("pub ".into()));
        assert_eq!(versions.push(&t.doc.take_changes()), 1);
        t.cursors(&[7]).run(Command::InsertText("é".into()));
        assert_eq!(versions.push(&t.doc.take_changes()), 2);
        assert_eq!(t.doc.rope().to_string(), "pub leté 😀 = 1;\n");
        let one = t.doc.rope().to_string().find('1').unwrap();
        let one = t.doc.rope().byte_to_char(one);
        let mapped = versions.map_range(Some(0), lsp(0, 9, 10), Encoding::Utf16);
        assert_eq!(mapped, Some((one, one + 1)));
        assert_eq!(
            versions.text_at(0).map(Rope::to_string),
            Some("let 😀 = 1;\n".to_owned())
        );
        assert!(versions.text_at(7).is_none());
        // The same range for the current version is already in place.
        assert_eq!(
            versions.map_range(Some(2), lsp(0, 14, 15), Encoding::Utf16),
            Some((one, one + 1))
        );
        assert_eq!(
            versions.map_range(None, lsp(0, 14, 15), Encoding::Utf16),
            Some((one, one + 1))
        );
        // Deleting the range collapses it where it was.
        t.cursors(&[one]).run(Command::DeleteForward);
        versions.push(&t.doc.take_changes());
        assert_eq!(
            versions.map_range(Some(0), lsp(0, 9, 10), Encoding::Utf16),
            Some((one, one))
        );
    }

    #[test]
    fn answers_for_unknown_or_forgotten_versions_are_dropped() {
        let mut t = T::new("a\n");
        let mut versions = Versions::new(0, t.doc.rope().clone());
        assert_eq!(
            versions.map_range(Some(5), lsp(0, 0, 1), Encoding::Utf8),
            None
        );
        for _ in 0..MAX_VERSIONS + 1 {
            t.run(Command::InsertText("x".into()));
            versions.push(&t.doc.take_changes());
        }
        assert_eq!(versions.current(), MAX_VERSIONS as i32 + 1);
        assert_eq!(
            versions.map_range(Some(0), lsp(0, 0, 1), Encoding::Utf8),
            None
        );
        assert!(
            versions
                .map_range(Some(2), lsp(0, 0, 1), Encoding::Utf8)
                .is_some()
        );
        // Nothing applied: no new version.
        assert_eq!(versions.push(&[]), MAX_VERSIONS as i32 + 1);
    }

    #[test]
    fn sync_options_from_capabilities() {
        let caps: ServerCapabilities = serde_json::from_value(serde_json::json!({
            "textDocumentSync": { "openClose": true, "change": 2, "save": { "includeText": true } }
        }))
        .unwrap();
        assert_eq!(
            SyncOptions::from_capabilities(&caps),
            SyncOptions {
                open_close: true,
                change: TextDocumentSyncKind::INCREMENTAL,
                save: Some(true)
            }
        );
        let caps: ServerCapabilities =
            serde_json::from_value(serde_json::json!({ "textDocumentSync": 1 })).unwrap();
        let o = SyncOptions::from_capabilities(&caps);
        assert_eq!(
            (o.open_close, o.change, o.save),
            (true, TextDocumentSyncKind::FULL, None)
        );
    }
}
