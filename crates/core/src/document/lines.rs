//! Comandi sulle righe intere: rientro, commenti, sposta, duplica, elimina,
//! copia e incolla senza selezione. Lavorano sui blocchi di righe toccati
//! dai range.

use std::time::Instant;

use ropey::Rope;

use super::paste::adapt;
use super::typing::leading;
use super::view::View;
use super::{Document, PaneId};
use crate::command::Unit;
use crate::grapheme::{TAB_WIDTH, line_end, line_start, line_text, visual_col};
use crate::history::EditKind;
use crate::indent::Indent;
use crate::movement;
use crate::selection::{Range, Selection};
use crate::transaction::{Assoc, Transaction};

/// The first and last line of a range. A selection ending at the start of a
/// line does not touch it.
fn lines_of(rope: &Rope, r: &Range) -> (usize, usize) {
    let first = rope.char_to_line(r.from());
    let last = rope.char_to_line(r.to());
    if last > first && r.to() == line_start(rope, last) {
        (first, last - 1)
    } else {
        (first, last)
    }
}

/// The lines touched by the ranges, as sorted blocks; adjacent ones are one.
fn blocks(rope: &Rope, selection: &Selection) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for r in selection.ranges() {
        let (first, last) = lines_of(rope, r);
        match out.last_mut() {
            Some(b) if first <= b.1 + 1 => b.1 = b.1.max(last),
            _ => out.push((first, last)),
        }
    }
    out
}

/// The block with line `line`.
fn block_of(blocks: &[(usize, usize)], line: usize) -> usize {
    blocks.partition_point(|b| b.1 < line)
}

fn text_of(rope: &Rope, (first, last): (usize, usize)) -> String {
    rope.slice(line_start(rope, first)..line_end(rope, last))
        .to_string()
}

/// Moves both ends of a range by `delta` chars.
fn shifted(r: &Range, delta: isize, len: usize) -> Range {
    let at = |p: usize| p.saturating_add_signed(delta).min(len);
    Range::new(at(r.anchor), at(r.head))
}

/// The selection after edits inside its lines: what starts at the beginning
/// of a line still does.
fn map_lines(rope: &Rope, selection: &Selection, txn: &Transaction) -> Selection {
    let at_start = |p: usize| p == line_start(rope, rope.char_to_line(p));
    let edge = |p: usize| {
        let assoc = if at_start(p) {
            Assoc::Before
        } else {
            Assoc::After
        };
        txn.map_pos(p, assoc)
    };
    selection.transform(|r| {
        if r.is_empty() {
            Range::point(txn.map_pos(r.head, Assoc::After))
        } else {
            Range::new(edge(r.anchor), edge(r.head))
        }
    })
}

impl Document {
    /// One undo entry for `txn`, leaving `selection`.
    pub(super) fn commit(
        &mut self,
        v: &mut View,
        txn: &Transaction,
        selection: Selection,
        now: Instant,
    ) {
        if txn.is_empty() {
            return;
        }
        let before = v.selection.clone();
        self.apply(v, txn);
        v.selection = selection.clamp(self.rope().len_chars());
        self.history.break_group();
        let after = v.selection.clone();
        self.history
            .record(txn.clone(), before, after, EditKind::Other, now);
    }

    /// Double and triple click: from the word (line) at `origin` to the one
    /// at `pos`, both whole.
    pub(super) fn select_units(&mut self, v: &mut View, unit: Unit, origin: usize, pos: usize) {
        self.history.break_group();
        let rope = self.buffer.rope();
        let len = rope.len_chars();
        let around = |p: usize| {
            let p = p.min(len);
            match unit {
                Unit::Word => movement::run_at(rope, p),
                Unit::Line => {
                    let line = rope.char_to_line(p);
                    let end = line_end(rope, line);
                    (line_start(rope, line), (end + 1).min(len))
                }
            }
        };
        let (from, to) = around(origin);
        let (start, end) = around(pos);
        v.selection = Selection::single(if start < from {
            Range::new(to, start)
        } else {
            Range::new(from, end.max(to))
        });
    }

    /// Text for the clipboard when nothing is selected: the lines of the
    /// cursors, each with its newline.
    pub fn copy_lines(&self, pane: PaneId) -> String {
        let rope = self.rope();
        blocks(rope, self.selection(pane))
            .into_iter()
            .map(|b| text_of(rope, b) + "\n")
            .collect()
    }

    /// Pastes whole lines above those of the cursors, which stay on their
    /// text: a line each if there are as many.
    pub(super) fn paste_lines(&mut self, v: &mut View, text: &str, now: Instant) {
        if v.selection.ranges().iter().any(|r| !r.is_empty()) || !text.ends_with('\n') {
            return self.paste(v, text, now);
        }
        let rope = self.buffer.rope();
        let mut lines: Vec<usize> = v
            .selection
            .ranges()
            .iter()
            .map(|r| rope.char_to_line(r.head))
            .collect();
        lines.dedup();
        let pieces: Vec<&str> = text.split_inclusive('\n').collect();
        let one_each = lines.len() > 1 && pieces.len() == lines.len();
        let edits = lines.iter().enumerate().map(|(i, line)| {
            let at = line_start(rope, *line);
            let text = if one_each { pieces[i] } else { text };
            let adapted = adapt(rope, at, at, text, &self.settings, &self.editing);
            (at, at, adapted.unwrap_or_else(|| text.to_owned()))
        });
        let txn = Transaction::replace(rope, edits);
        let selection = v.selection.map(&txn);
        self.commit(v, &txn, selection, now);
    }

    /// One level more (or less) for every line touched; blank lines are left
    /// alone when indenting.
    pub(super) fn indent_lines(&mut self, v: &mut View, more: bool, now: Instant) {
        let rope = self.buffer.rope();
        let indent = self.settings.indent;
        let width = match indent {
            Indent::Spaces(n) => (n as usize).max(1),
            Indent::Tabs => TAB_WIDTH,
        };
        let mut edits = Vec::new();
        for line in blocks(rope, &v.selection)
            .into_iter()
            .flat_map(|(a, b)| a..=b)
        {
            let (start, end) = (line_start(rope, line), line_end(rope, line));
            let current = leading(rope, line, end);
            let text_at = start + current.chars().count();
            if more {
                if text_at < end {
                    let col = visual_col(rope, text_at);
                    edits.push((start, start, indent.tab_text(col)));
                }
            } else if current.starts_with('\t') {
                edits.push((start, start + 1, String::new()));
            } else {
                let spaces = current.chars().take_while(|c| *c == ' ').count();
                if spaces > 0 {
                    let extra = (spaces - 1) % width + 1;
                    edits.push((start, start + extra, String::new()));
                }
            }
        }
        let txn = Transaction::replace(rope, edits);
        let selection = map_lines(rope, &v.selection, &txn);
        self.commit(v, &txn, selection, now);
    }

    /// Comments the lines (`add`) or uncomments those that are; `None`:
    /// uncomments them if they all are, otherwise comments. Nothing in a
    /// language without comments.
    pub(super) fn comment(&mut self, v: &mut View, add: Option<bool>, now: Instant) {
        let Some((open, close)) = self.editing.comment else {
            return;
        };
        let rope = self.buffer.rope();
        let mut edits = Vec::new();
        for (first, last) in blocks(rope, &v.selection) {
            // (start of the text, its content), without the blank lines
            // unless there is nothing else.
            let content = |line: usize| {
                let text = line_text(rope, line);
                let body = text.trim_start_matches([' ', '\t']);
                let indent = text.chars().count() - body.chars().count();
                (line_start(rope, line), indent, body.trim_end().to_owned())
            };
            let all: Vec<_> = (first..=last).map(content).collect();
            let some_text = all.iter().any(|(_, _, body)| !body.is_empty());
            let mut lines: Vec<_> = all
                .into_iter()
                .filter(|(_, _, body)| !some_text || !body.is_empty())
                .collect();
            let commented = |body: &str| {
                body.strip_prefix(open)
                    .is_some_and(|rest| rest.ends_with(close))
            };
            let remove = match add {
                Some(add) => !add,
                None => lines.iter().all(|(_, _, body)| commented(body)),
            };
            if remove {
                lines.retain(|(_, _, body)| commented(body));
            }
            let column = lines.iter().map(|(_, i, _)| *i).min().unwrap_or(0);
            for (start, indent, body) in lines {
                let text = start + indent;
                let end = text + body.chars().count();
                if !remove {
                    let at = start + column;
                    edits.push((at, at, format!("{open} ")));
                    if !close.is_empty() {
                        edits.push((end, end, format!(" {close}")));
                    }
                    continue;
                }
                let rest = &body[open.len()..];
                let space = usize::from(rest.starts_with(' '));
                let after_open = text + open.chars().count() + space;
                edits.push((text, after_open, String::new()));
                if !close.is_empty() {
                    let inner = &rest[space..rest.len() - close.len()];
                    let space = usize::from(inner.ends_with(' '));
                    edits.push((end - close.chars().count() - space, end, String::new()));
                }
            }
        }
        let txn = Transaction::replace(rope, edits);
        let selection = map_lines(rope, &v.selection, &txn);
        self.commit(v, &txn, selection, now);
    }

    /// Alt+↑/↓: every block of lines swaps place with the line above
    /// (below); one at the edge of the document stays.
    pub(super) fn move_lines(&mut self, v: &mut View, down: bool, now: Instant) {
        let rope = self.buffer.rope();
        let blocks = blocks(rope, &v.selection);
        let mut edits = Vec::new();
        let mut deltas = Vec::new();
        for &(first, last) in &blocks {
            let (start, end) = (line_start(rope, first), line_end(rope, last));
            if down && last + 1 < rope.len_lines() {
                let other = line_text(rope, last + 1);
                let len = other.chars().count() + 1;
                edits.push((start, start, format!("{other}\n")));
                edits.push((end, end + len, String::new()));
                deltas.push(len as isize);
            } else if !down && first > 0 {
                let other = line_text(rope, first - 1);
                let len = other.chars().count() + 1;
                edits.push((start - len, start, String::new()));
                edits.push((end, end, format!("\n{other}")));
                deltas.push(-(len as isize));
            } else {
                deltas.push(0);
            }
        }
        let txn = Transaction::replace(rope, edits);
        let len = rope.len_chars();
        let selection = v.selection.transform(|r| {
            let block = block_of(&blocks, rope.char_to_line(r.from()));
            shifted(&r, deltas[block], len)
        });
        self.commit(v, &txn, selection, now);
    }

    /// Shift+Alt+↑/↓: a copy of every block of lines, with the selection on
    /// the lower (upper) one.
    pub(super) fn duplicate_lines(&mut self, v: &mut View, down: bool, now: Instant) {
        let rope = self.buffer.rope();
        let blocks = blocks(rope, &v.selection);
        let mut edits = Vec::new();
        let mut deltas = Vec::new();
        let mut added = 0;
        for &b in &blocks {
            let at = line_start(rope, b.0);
            let text = text_of(rope, b) + "\n";
            let len = text.chars().count() as isize;
            deltas.push(added + if down { len } else { 0 });
            added += len;
            edits.push((at, at, text));
        }
        let txn = Transaction::replace(rope, edits);
        let len = rope.len_chars().saturating_add_signed(added);
        let selection = v.selection.transform(|r| {
            let block = block_of(&blocks, rope.char_to_line(r.from()));
            shifted(&r, deltas[block], len)
        });
        self.commit(v, &txn, selection, now);
    }

    /// The lines go, with their newline (the one before for the last).
    pub(super) fn delete_lines(&mut self, v: &mut View, now: Instant) {
        let rope = self.buffer.rope();
        let edits = blocks(rope, &v.selection).into_iter().map(|(a, b)| {
            let (start, end) = (line_start(rope, a), line_end(rope, b));
            if b + 1 < rope.len_lines() {
                (start, end + 1, String::new())
            } else {
                (start.saturating_sub(1), end, String::new())
            }
        });
        let txn = Transaction::replace(rope, edits);
        let selection = v
            .selection
            .transform(|r| Range::point(txn.map_pos(r.head, Assoc::After)));
        self.commit(v, &txn, selection, now);
    }
}
