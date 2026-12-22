//! Blocchi di codice compressi. Un blocco è deciso dal rientro, quindi vale
//! per ogni linguaggio: sotto una riga stanno quelle più rientrate, fino
//! all'ultima non vuota (la riga che chiude resta visibile). [`Rows`] traduce
//! tra le righe del testo e quelle che si vedono.

use std::ops::Range;

use ropey::Rope;

use crate::grapheme::{TAB_WIDTH, line_end};
use crate::transaction::{Assoc, Transaction};

/// The indentation of a line in columns; `None` if it is blank.
fn indent(rope: &Rope, line: usize) -> Option<usize> {
    let mut col = 0;
    for c in rope.line(line).chars() {
        match c {
            ' ' => col += 1,
            '\t' => col += TAB_WIDTH - col % TAB_WIDTH,
            c if c.is_whitespace() => return None,
            _ => return Some(col),
        }
    }
    None
}

/// The next line that is not blank, with its indentation.
fn next(rope: &Rope, line: usize) -> Option<(usize, usize)> {
    (line + 1..rope.len_lines()).find_map(|l| Some((l, indent(rope, l)?)))
}

/// Only a `{` on the line.
fn is_brace(rope: &Rope, line: usize) -> bool {
    if line >= rope.len_lines() {
        return false;
    }
    let mut chars = rope.line(line).chars().filter(|c| !c.is_whitespace());
    chars.next() == Some('{') && chars.next().is_none()
}

/// The line whose block opens with the lone `{` of `line` (C#): the one
/// before, unless it ends something else.
fn brace_header(rope: &Rope, line: usize) -> Option<usize> {
    if !is_brace(rope, line) {
        return None;
    }
    let own = indent(rope, line)?;
    let (before, i) = (0..line).rev().find_map(|l| Some((l, indent(rope, l)?)))?;
    let text = rope.line(before);
    let mut back = text.chars_at(text.len_chars()).reversed();
    let last = back.find(|c| !c.is_whitespace());
    (i == own && !matches!(last, Some(';' | '{' | '}'))).then_some(before)
}

/// Where the block of `line` starts to be more indented: its first line, or
/// the one after a lone `{`.
fn body(rope: &Rope, line: usize) -> Option<usize> {
    let own = indent(rope, line)?;
    let (first, i) = next(rope, line)?;
    if i > own {
        return brace_header(rope, line).is_none().then_some(first);
    }
    let opens = i == own && brace_header(rope, first) == Some(line);
    (opens && next(rope, first)?.1 > own).then_some(first + 1)
}

/// Whether `line` has a block under it. Looks only at the lines around.
pub fn is_foldable(rope: &Rope, line: usize) -> bool {
    line < rope.len_lines() && body(rope, line).is_some()
}

/// The lines hidden by folding the block of `line`.
pub fn region(rope: &Rope, line: usize) -> Option<Range<usize>> {
    let own = indent(rope, line)?;
    let first = body(rope, line)?;
    let mut last = first;
    for l in first..rope.len_lines() {
        match indent(rope, l) {
            Some(i) if i <= own => break,
            Some(_) => last = l,
            None => {}
        }
    }
    Some(line + 1..last + 1)
}

/// The innermost block with `line` in it, or that starts there, for which
/// `accept` holds: the line it starts at.
fn enclosing(rope: &Rope, line: usize, accept: impl Fn(usize) -> bool) -> Option<usize> {
    let mut limit = usize::MAX;
    for l in (0..=line).rev() {
        let Some(i) = indent(rope, l) else { continue };
        // The lone `{` of a block is as indented as the line it belongs to.
        if (i < limit || is_brace(rope, l + 1))
            && accept(l)
            && region(rope, l).is_some_and(|r| l == line || r.contains(&line))
        {
            return Some(l);
        }
        limit = limit.min(i);
        if limit == 0 && !(l > 0 && is_brace(rope, l)) {
            return None;
        }
    }
    None
}

/// The folded blocks of a view: `(end of the line that stays, end of the
/// last hidden one)` in chars, sorted; one can be inside another.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folds(Vec<(usize, usize)>);

impl Folds {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn at(&self, rope: &Rope, line: usize) -> Option<usize> {
        let end = line_end(rope, line);
        self.0.iter().position(|f| f.0 == end)
    }

    pub(crate) fn fold(&mut self, rope: &Rope, line: usize) {
        if self.at(rope, line).is_none()
            && let Some(r) = region(rope, line)
        {
            self.0
                .push((line_end(rope, line), line_end(rope, r.end - 1)));
            self.0.sort_unstable();
        }
    }

    pub(crate) fn unfold(&mut self, rope: &Rope, line: usize) -> bool {
        let found = self.at(rope, line);
        found.map(|i| self.0.remove(i)).is_some()
    }

    /// Folds the innermost open block around `line`.
    pub(crate) fn fold_around(&mut self, rope: &Rope, line: usize) {
        if let Some(l) = enclosing(rope, line, |l| self.at(rope, l).is_none()) {
            self.fold(rope, l);
        }
    }

    pub(crate) fn fold_all(&mut self, rope: &Rope) {
        self.0 = (0..rope.len_lines())
            .filter_map(|l| Some((l, region(rope, l)?)))
            .map(|(l, r)| (line_end(rope, l), line_end(rope, r.end - 1)))
            .collect();
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }

    /// Opens what hides `pos`.
    pub(crate) fn reveal(&mut self, pos: usize) {
        self.0.retain(|&(from, to)| pos <= from || pos > to);
    }

    /// Where a cursor at `pos` goes if it is hidden: the end of the line
    /// that stays, and the start of the first one after.
    pub(crate) fn around(&self, pos: usize) -> Option<(usize, usize)> {
        let hides = |f: &&(usize, usize)| f.0 < pos && pos <= f.1;
        let from = self.0.iter().filter(hides).map(|f| f.0).min()?;
        let mut to = from;
        // Sorted: whatever starts before the end so far joins it.
        for f in self.0.iter().filter(|f| f.0 >= from) {
            if f.0 > to {
                break;
            }
            to = to.max(f.1);
        }
        Some((from, to + 1))
    }

    /// Follows an edit; one that touches what is hidden opens it.
    pub(crate) fn map(&mut self, txn: &Transaction) {
        if self.0.is_empty() {
            return;
        }
        let changes: Vec<(usize, usize, bool)> = txn
            .changes()
            .iter()
            .map(|c| (c.at, c.deleted.chars().count(), c.inserted.contains('\n')))
            .collect();
        self.0.retain_mut(|(from, to)| {
            // The first change that ends at the fold's line end or after.
            let k = changes.partition_point(|c| c.0 + c.1 < *from);
            let touched = changes[k..]
                .iter()
                .take_while(|c| c.0 <= *to)
                .any(|&(at, len, newline)| at > *from || at + len > *from || newline);
            if touched {
                return false;
            }
            *from = txn.map_pos(*from, Assoc::After);
            *to = txn.map_pos(*to, Assoc::Before);
            from < to
        });
    }

    pub(crate) fn rows(&self, rope: &Rope) -> Rows {
        let mut hidden: Vec<Hidden> = Vec::new();
        for &(from, to) in &self.0 {
            let (first, end) = (rope.char_to_line(from) + 1, rope.char_to_line(to) + 1);
            match hidden.last_mut() {
                Some(h) if first <= h.end => h.end = h.end.max(end),
                last => {
                    let before = last.map_or(0, |h| h.before + h.end - h.first);
                    hidden.push(Hidden { first, end, before });
                }
            }
        }
        Rows(hidden)
    }
}

/// Lines `first..end`, with `before` hidden ones above.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Hidden {
    first: usize,
    end: usize,
    before: usize,
}

/// The rows on screen of the lines of a text: the same numbers, as long as
/// nothing is folded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rows(Vec<Hidden>);

impl Rows {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The row of a line; of a hidden one, that of the line it is folded under.
    pub fn row_of(&self, line: usize) -> usize {
        let k = self.0.partition_point(|h| h.first <= line);
        match k.checked_sub(1).map(|k| self.0[k]) {
            None => line,
            Some(h) if line < h.end => h.first - 1 - h.before,
            Some(h) => line - h.before - (h.end - h.first),
        }
    }

    pub fn line_of(&self, row: usize) -> usize {
        let k = self.0.partition_point(|h| h.first - h.before <= row);
        match k.checked_sub(1).map(|k| self.0[k]) {
            None => row,
            Some(h) => row + h.before + (h.end - h.first),
        }
    }

    pub fn is_hidden(&self, line: usize) -> bool {
        self.line_of(self.row_of(line)) != line
    }

    /// The hidden lines right under `line`.
    pub fn folded_under(&self, line: usize) -> Option<Range<usize>> {
        let k = self.0.binary_search_by_key(&(line + 1), |h| h.first).ok()?;
        Some(self.0[k].first..self.0[k].end)
    }

    /// How many rows a text of `lines` lines takes.
    pub fn count(&self, lines: usize) -> usize {
        self.row_of(lines.saturating_sub(1)) + 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUST: &str = "fn a() {\n    if x {\n        y;\n    } else {\n        z;\n    }\n\n    w;\n}\n\nfn b() {}\n";

    #[test]
    fn blocks_come_from_the_indentation() {
        let rope = Rope::from_str(RUST);
        assert_eq!(region(&rope, 0), Some(1..8));
        assert_eq!(region(&rope, 1), Some(2..3));
        assert_eq!(region(&rope, 3), Some(4..5));
        assert_eq!(region(&rope, 2), None);
        assert_eq!(region(&rope, 10), None);
        // The blank lines after a block are not part of it.
        let python = Rope::from_str("def a():\n    b\n\n    c\n\n\nd\n");
        assert_eq!(region(&python, 0), Some(1..4));
        // C#: the `{` on its own line goes with the line before.
        let cs = Rope::from_str("class A\n{\n    int B()\n    {\n        c;\n    }\n}\n");
        assert_eq!(region(&cs, 0), Some(1..6));
        assert_eq!(region(&cs, 1), None);
        assert_eq!(region(&cs, 2), Some(3..5));
        let lone = Rope::from_str("a;\n{\n    b;\n}\n");
        assert_eq!(region(&lone, 0), None);
        assert_eq!(region(&lone, 1), Some(2..3));
    }

    #[test]
    fn the_innermost_open_block_is_folded_first() {
        let rope = Rope::from_str(RUST);
        let mut folds = Folds::default();
        folds.fold_around(&rope, 2);
        assert_eq!(folds.rows(&rope).folded_under(1), Some(2..3));
        folds.fold_around(&rope, 2);
        assert_eq!(folds.rows(&rope).folded_under(0), Some(1..8));
        let cs = Rope::from_str("class A\n{\n    int B()\n    {\n        c;\n    }\n}\n");
        for (line, header) in [(4, 2), (3, 2), (1, 0), (5, 0)] {
            assert_eq!(enclosing(&cs, line, |_| true), Some(header), "{line}");
        }
        assert_eq!(enclosing(&cs, 6, |_| true), None);
    }

    #[test]
    fn rows_skip_what_is_hidden() {
        let rope = Rope::from_str(RUST);
        let mut folds = Folds::default();
        folds.fold(&rope, 1);
        folds.fold(&rope, 3);
        let rows = folds.rows(&rope);
        let lines: Vec<usize> = (0..rows.count(rope.len_lines()))
            .map(|r| rows.line_of(r))
            .collect();
        assert_eq!(lines, [0, 1, 3, 5, 6, 7, 8, 9, 10, 11]);
        for (row, line) in lines.iter().enumerate() {
            assert_eq!(rows.row_of(*line), row);
        }
        assert_eq!((rows.row_of(2), rows.is_hidden(2)), (1, true));
        folds.fold_all(&rope);
        assert_eq!(folds.rows(&rope).line_of(1), 8);
        // Down to the end of the text.
        let open = Rope::from_str("a:\n  b\n  c");
        folds.fold_all(&open);
        assert_eq!(folds.rows(&open).count(3), 1);
    }
}

#[cfg(test)]
mod view_tests {
    use std::time::Instant;

    use crate::grapheme::line_end;
    use crate::selection::Range;
    use crate::{Command, Ctx, Document, Movement, PaneId};

    const TEXT: &str = "a {\n  b\n  c\n}\nd";

    fn run(doc: &mut Document, cmd: Command) {
        let ctx = Ctx {
            page_lines: 10,
            now: Instant::now(),
        };
        doc.execute(PaneId::default(), cmd, &ctx);
    }

    fn go(doc: &mut Document, movement: Movement) -> usize {
        let extend = false;
        run(doc, Command::Move { movement, extend });
        doc.selection(PaneId::default()).primary().head
    }

    fn at(doc: &mut Document, pos: usize) {
        run(doc, Command::SetCursor { pos, extend: false });
    }

    fn folded(doc: &Document) -> bool {
        !doc.rows(PaneId::default()).is_empty()
    }

    #[test]
    fn cursors_go_over_a_folded_block() {
        let mut doc = Document::from_text(TEXT);
        at(&mut doc, 6);
        run(&mut doc, Command::Fold);
        assert!(folded(&doc));
        assert_eq!(doc.selection(PaneId::default()).ranges(), [Range::point(3)]);
        // To the `}` and back, by line and by char.
        assert_eq!(go(&mut doc, Movement::Down), 13);
        assert_eq!(go(&mut doc, Movement::Up), 3);
        assert_eq!(go(&mut doc, Movement::Right), 12);
        assert_eq!(go(&mut doc, Movement::Left), 3);
        assert!(folded(&doc));
        run(&mut doc, Command::AddCursorVertical { down: true });
        assert_eq!(doc.selection(PaneId::default()).ranges()[1].head, 13);
        // Going there on purpose opens it.
        at(&mut doc, 6);
        assert!(!folded(&doc));
        // At the end of the text there is nowhere to go.
        let mut doc = Document::from_text("a:\n  b");
        run(&mut doc, Command::ToggleFold { line: 0 });
        at(&mut doc, 2);
        assert_eq!(go(&mut doc, Movement::Right), 2);
        assert_eq!(go(&mut doc, Movement::Down), 2);
        assert!(folded(&doc));
        run(&mut doc, Command::ToggleFold { line: 0 });
        assert!(!folded(&doc));
    }

    #[test]
    fn folds_follow_the_text_until_it_changes_inside() {
        let mut doc = Document::from_text(TEXT);
        run(&mut doc, Command::FoldAll);
        at(&mut doc, 0);
        run(&mut doc, Command::InsertText("x\ny".into()));
        let rows = doc.rows(PaneId::default());
        assert_eq!(rows.folded_under(1), Some(2..4));
        // Writing at the end of the line leaves it folded, Enter does not.
        at(&mut doc, 6);
        run(&mut doc, Command::InsertText(" z".into()));
        assert!(folded(&doc));
        run(&mut doc, Command::InsertNewline);
        assert!(!folded(&doc));
        run(&mut doc, Command::Undo);
        // Deleting into it opens it, from both sides.
        let rope = doc.rope().clone();
        let (end, after) = (line_end(&rope, 1), rope.line_to_char(4));
        for (pos, cmd) in [
            (end, Command::DeleteForward),
            (after, Command::DeleteBackward),
        ] {
            run(&mut doc, Command::FoldAll);
            at(&mut doc, pos);
            assert!(folded(&doc));
            run(&mut doc, cmd);
            assert!(!folded(&doc));
            run(&mut doc, Command::Undo);
        }
        // Everything selected: nothing opens.
        run(&mut doc, Command::FoldAll);
        run(&mut doc, Command::SelectAll);
        assert!(folded(&doc));
        run(&mut doc, Command::UnfoldAll);
        assert!(!folded(&doc));
    }
}
