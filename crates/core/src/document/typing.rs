//! Digitazione: rientro automatico, parentesi e virgolette a coppie,
//! cancellazione di parole.

use std::time::Instant;

use ropey::Rope;

use super::Document;
use super::view::View;
use crate::editing::{closing, opening};
use crate::grapheme::{line_end, line_start, prev_grapheme_boundary};
use crate::history::EditKind;
use crate::movement;
use crate::selection::{Range, Selection};
use crate::transaction::{Assoc, Transaction};

/// How far back the opening bracket of a typed closing one is searched.
const MAX_BRACKET_SCAN: usize = 100_000;

/// What replaces a range, and how many chars before its end the cursor goes.
#[derive(Debug, Clone)]
pub(super) struct Insertion {
    pub from: usize,
    pub to: usize,
    pub text: String,
    pub back: usize,
}

impl Insertion {
    fn plain(r: &Range, text: String) -> Self {
        Self {
            from: r.from(),
            to: r.to(),
            text,
            back: 0,
        }
    }
}

fn is_blank(c: char) -> bool {
    c == ' ' || c == '\t'
}

/// The spaces and tabs line `line` starts with, up to `end`.
pub(super) fn leading(rope: &Rope, line: usize, end: usize) -> String {
    let start = line_start(rope, line);
    rope.slice(start..end.max(start))
        .chars()
        .take_while(|c| is_blank(*c))
        .collect()
}

impl Document {
    /// Typed text. A single char may close or skip a bracket, or surround
    /// the selections.
    pub(super) fn type_text(&mut self, v: &mut View, text: &str, now: Instant) {
        let mut chars = text.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return self.insert(v, text, now);
        };
        let is_quote = self.editing.quotes.contains(c);
        let close = closing(c).or(is_quote.then_some(c));
        if close.is_none() && opening(c).is_none() {
            return self.insert(v, text, now);
        }
        let ranges = v.selection.ranges();
        if let Some(close) = close
            && self.editing.auto_close
            && ranges.iter().all(|r| !r.is_empty())
        {
            return self.surround(v, c, close, now);
        }
        let rope = self.buffer.rope();
        let mut paired = Vec::new();
        let edits: Vec<Insertion> = ranges
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let plain = Insertion::plain(r, c.to_string());
                if !r.is_empty() {
                    return plain;
                }
                let head = r.head;
                let next = rope.get_char(head);
                // The closing one inserted before: typed over.
                if next == Some(c) && v.auto_closed.contains(&head) {
                    return Insertion {
                        to: head + 1,
                        ..plain
                    };
                }
                if let Some(close) = close {
                    if self.editing.auto_close && pairs(rope, head, c, is_quote) {
                        paired.push(i);
                        return Insertion {
                            text: format!("{c}{close}"),
                            back: 1,
                            ..plain
                        };
                    }
                    return plain;
                }
                // A closing bracket first on its line: at the level of the
                // line that opened it.
                let line = rope.char_to_line(head);
                let start = line_start(rope, line);
                let blank = head > start && rope.slice(start..head).chars().all(is_blank);
                if blank && let Some(open) = opener(rope, head, c) {
                    let at = rope.char_to_line(open);
                    return Insertion {
                        from: start,
                        text: format!("{}{c}", leading(rope, at, open)),
                        ..plain
                    };
                }
                plain
            })
            .collect();
        if ranges.iter().any(|r| !r.is_empty()) {
            self.history.break_group();
        }
        let carets = self.edit_at(v, EditKind::Insert, now, |_, i, _| Some(edits[i].clone()));
        v.auto_closed
            .extend(paired.into_iter().filter_map(|i| carets.get(i).copied()));
    }

    /// `open` before and `close` after every selection, which stays.
    fn surround(&mut self, v: &mut View, open: char, close: char, now: Instant) {
        let edits = v.selection.ranges().iter().flat_map(|r| {
            [
                (r.from(), r.from(), open.to_string()),
                (r.to(), r.to(), close.to_string()),
            ]
        });
        let txn = Transaction::replace(self.buffer.rope(), edits);
        let selection = v.selection.map(&txn);
        self.commit(v, &txn, selection, now);
    }

    /// Enter: the new line is indented like this one, one level more after
    /// an opening bracket (whose closing one, if next, goes on its own line).
    pub(super) fn newline(&mut self, v: &mut View, now: Instant) {
        if v.selection.ranges().iter().any(|r| !r.is_empty()) {
            self.history.break_group();
        }
        let unit = self.settings.indent.unit();
        let colon = self.editing.colon_indents;
        self.edit_at(v, EditKind::Insert, now, |rope, _, r| {
            let (mut from, mut to) = (r.from(), r.to());
            let line = rope.char_to_line(from);
            let start = line_start(rope, line);
            let indent = leading(rope, line, from);
            // The last char before the cursor that is not blank.
            let mut before = rope.chars_at(from);
            let mut end = from;
            let mut last = None;
            while end > start
                && let Some(c) = before.prev()
            {
                if !is_blank(c) {
                    last = Some(c);
                    break;
                }
                end -= 1;
            }
            let close = last.and_then(closing);
            let mut text = format!("\n{indent}");
            let mut back = 0;
            if close.is_some() || (colon && last == Some(':')) {
                text.push_str(&unit);
            }
            let blanks = rope.chars_at(to).take_while(|c| is_blank(*c)).count();
            if close.is_some() && rope.get_char(to + blanks) == close {
                (from, to) = (end, to + blanks);
                text.push_str(&format!("\n{indent}"));
                back = 1 + indent.chars().count();
            } else if last.is_none() && r.is_empty() && to == line_end(rope, line) {
                // A line of spaces only is left empty.
                from = start;
            }
            Some(Insertion {
                from,
                to,
                text,
                back,
            })
        });
        // Like spaces: Enter closes the typing it ends.
        self.history.break_group();
    }

    /// Ctrl+Backspace / Ctrl+Canc: to where Ctrl+← / Ctrl+→ would go.
    pub(super) fn delete_word(&mut self, v: &mut View, forward: bool, now: Instant) {
        self.delete_with(v, now, |rope, head| {
            if forward {
                (head, movement::word_right(rope, head))
            } else {
                (movement::word_left(rope, head), head)
            }
        });
    }

    /// Cmd+Backspace: to the start of the line, or the newline before it.
    pub(super) fn delete_to_line_start(&mut self, v: &mut View, now: Instant) {
        self.delete_with(v, now, |rope, head| {
            let start = line_start(rope, rope.char_to_line(head));
            let from = if head > start {
                start
            } else {
                prev_grapheme_boundary(rope.slice(..), head)
            };
            (from, head)
        });
    }

    /// Deletes every selection, and what `f` says at every cursor.
    pub(super) fn delete_with(
        &mut self,
        v: &mut View,
        now: Instant,
        f: impl Fn(&Rope, usize) -> (usize, usize),
    ) {
        let kind = if v.selection.ranges().iter().any(|r| !r.is_empty()) {
            EditKind::Other
        } else {
            EditKind::Delete
        };
        self.edit(v, kind, now, |rope, _, r| {
            let (from, to) = if r.is_empty() {
                f(rope, r.head)
            } else {
                (r.from(), r.to())
            };
            (from != to).then(|| (from, to, String::new()))
        });
    }

    /// Replaces each range as decided by `f(rope, index, range)`, all in one
    /// transaction built on the text *before* the edit, then maps every cursor
    /// through it (never adjusting offsets by hand) and puts one in each
    /// replacement. Returns where, by range (empty: nothing changed).
    pub(super) fn edit_at(
        &mut self,
        v: &mut View,
        kind: EditKind,
        now: Instant,
        f: impl Fn(&Rope, usize, &Range) -> Option<Insertion>,
    ) -> Vec<usize> {
        let before = v.selection.clone();
        let rope = self.buffer.rope();
        let mut edits = Vec::new();
        let mut cursor_src = Vec::new();
        for (i, r) in before.ranges().iter().enumerate() {
            match f(rope, i, r) {
                Some(e) => {
                    cursor_src.push((e.to, e.back));
                    edits.push((e.from, e.to, e.text));
                }
                None => cursor_src.push((r.head, 0)),
            }
        }
        let txn = Transaction::replace(rope, edits);
        if txn.is_empty() {
            return Vec::new();
        }
        let carets: Vec<usize> = cursor_src
            .into_iter()
            .map(|(p, back)| txn.map_pos(p, Assoc::After).saturating_sub(back))
            .collect();
        let ranges = carets.iter().map(|p| Range::point(*p)).collect();
        self.apply(v, &txn);
        v.selection = Selection::new(ranges, before.primary_index());
        self.history
            .record(txn, before, v.selection.clone(), kind, now);
        carets
    }
}

/// Whether typing `c` at `head` brings its closing one: not before a word,
/// and for quotes not after one (an apostrophe, the end of a string).
fn pairs(rope: &Rope, head: usize, c: char, is_quote: bool) -> bool {
    let free = rope
        .get_char(head)
        .is_none_or(|n| n.is_whitespace() || ")]},;:.".contains(n));
    let previous = head.checked_sub(1).and_then(|p| rope.get_char(p));
    free && !(is_quote && previous.is_some_and(|p| p.is_alphanumeric() || p == '_' || p == c))
}

/// Where the bracket closed by a `close` at `pos` is. Brackets in strings
/// and comments count too.
fn opener(rope: &Rope, pos: usize, close: char) -> Option<usize> {
    let open = opening(close)?;
    let mut chars = rope.chars_at(pos);
    let mut depth = 0usize;
    for back in 1..=pos.min(MAX_BRACKET_SCAN) {
        let c = chars.prev()?;
        if c == close {
            depth += 1;
        } else if c == open {
            if depth == 0 {
                return Some(pos - back);
            }
            depth -= 1;
        }
    }
    None
}
