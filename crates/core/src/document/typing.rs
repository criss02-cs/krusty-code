//! Digitazione: rientro automatico, parentesi e virgolette a coppie,
//! cancellazione di parole.

use std::time::Instant;

use ropey::Rope;

use super::Document;
use super::view::View;
use crate::editing::{Tags, closing, opening};
use crate::grapheme::{line_end, line_start, prev_grapheme_boundary};
use crate::history::EditKind;
use crate::movement;
use crate::selection::{Range, Selection};
use crate::transaction::{Assoc, Transaction};

/// How far back the opening bracket of a typed closing one is searched.
const MAX_BRACKET_SCAN: usize = 100_000;

/// The longest tag whose `<` is searched.
const MAX_TAG: usize = 10_000;

/// The elements without a closing tag.
const VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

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

pub(super) fn is_blank(c: char) -> bool {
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
        if c == '>' && self.editing.tags != Tags::None && self.editing.auto_close {
            return self.close_tags(v, now);
        }
        if c == '/' && self.editing.tags != Tags::None && self.editing.auto_close {
            return self.end_tags(v, now);
        }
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

    /// A typed `>`: where it ends an opening tag, also the closing one.
    fn close_tags(&mut self, v: &mut View, now: Instant) {
        if v.selection.ranges().iter().any(|r| !r.is_empty()) {
            self.history.break_group();
        }
        let tags = self.editing.tags;
        self.edit_at(v, EditKind::Insert, now, |rope, _, r| {
            let mut edit = Insertion::plain(r, ">".to_owned());
            if r.is_empty()
                && let Some(name) = open_tag(rope, r.head, tags)
            {
                let close = format!("</{name}>");
                let line = rope.char_to_line(r.head);
                let rest = rope.slice(r.head..line_end(rope, line)).to_string();
                // Already there: the `>` was typed again.
                if !rest.contains(&close) {
                    edit.back = close.chars().count();
                    edit.text.push_str(&close);
                }
            }
            Some(edit)
        });
    }

    /// A typed `/`: after a `<`, also the rest of the closing tag.
    fn end_tags(&mut self, v: &mut View, now: Instant) {
        if v.selection.ranges().iter().any(|r| !r.is_empty()) {
            self.history.break_group();
        }
        let tags = self.editing.tags;
        self.edit_at(v, EditKind::Insert, now, |rope, _, r| {
            let mut edit = Insertion::plain(r, "/".to_owned());
            let start = r.head.checked_sub(1);
            let start = start.filter(|&p| r.is_empty() && rope.get_char(p) == Some('<'));
            // Before a name or a `>` the rest is already there.
            let free = rope
                .get_char(r.head)
                .is_none_or(|c| !is_jsx_name(c) && c != '>');
            if let Some(name) = start.filter(|_| free).and_then(|p| unclosed(rope, p, tags)) {
                edit.text = format!("/{name}>");
            }
            Some(edit)
        });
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
        let tags = self.editing.tags;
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
            // After an opening tag, whose closing one may be next.
            let tag = last == Some('>') && open_tag(rope, end - 1, tags).is_some();
            let mut text = format!("\n{indent}");
            let mut back = 0;
            if close.is_some() || tag || (colon && last == Some(':')) {
                text.push_str(&unit);
            }
            let blanks = rope.chars_at(to).take_while(|c| is_blank(*c)).count();
            let next = to + blanks;
            let closes = match close {
                Some(_) => rope.get_char(next) == close,
                None => tag && rope.chars_at(next).take(2).eq("</".chars()),
            };
            if closes {
                (from, to) = (end, next);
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

/// The name of the opening tag that a `>` at `pos` ends; none for an element
/// without a closing tag, a `/>`, a `>` in a value or in the text.
pub(super) fn open_tag(rope: &Rope, pos: usize, tags: Tags) -> Option<String> {
    match tags {
        Tags::None => None,
        Tags::Html => html_tag(rope, pos),
        Tags::Jsx => jsx_tag(rope, pos),
    }
}

/// How far back a JSX tag is looked for: this many `<`.
const MAX_JSX_TAGS: usize = 8;

/// [`open_tag`] among code: a `<` right after a name is a type's or a
/// comparison (`Array<string>`). The name of a fragment (`<>`) is empty.
fn jsx_tag(rope: &Rope, pos: usize) -> Option<String> {
    let starts = |at: usize| {
        let before = at.checked_sub(1).and_then(|p| rope.get_char(p));
        !before.is_some_and(|c| c.is_alphanumeric() || "_$)].<".contains(c))
    };
    let last = pos.checked_sub(1)?;
    if rope.get_char(last) == Some('<') {
        return starts(last).then(String::new);
    }
    let mut chars = rope.chars_at(pos);
    let mut next = None;
    let mut found: Option<(usize, String)> = None;
    let mut tries = 0;
    for back in 1..=pos.min(MAX_TAG) {
        let c = chars.prev()?;
        let at = pos - back;
        if c == '<' && next.is_some_and(char::is_alphabetic) && starts(at) {
            let whole = rope.slice(at + 1..pos).to_string();
            if let Some((inner, _)) = &found {
                // It may be in a value of this one.
                let before = rope.slice(at + 1..*inner).to_string();
                if jsx_scan(&before) == Some(Inside::Quotes) {
                    found = Some((at, whole));
                }
                break;
            }
            if jsx_scan(&whole) == Some(Inside::Tag) {
                found = Some((at, whole));
            }
            tries += 1;
            if tries == MAX_JSX_TAGS {
                break;
            }
        }
        next = Some(c);
    }
    let (_, tag) = found?;
    if jsx_scan(&tag) != Some(Inside::Tag) {
        return None;
    }
    let name = tag.split(|c: char| !is_jsx_name(c)).next()?;
    // Components have a capital letter: `Link` is not `link`.
    (!VOID.contains(&name)).then(|| name.to_owned())
}

fn is_jsx_name(c: char) -> bool {
    c.is_alphanumeric() || "_$.-:".contains(c)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Inside {
    Tag,
    Quotes,
    Braces,
}

/// Where the JSX tag `text`, without its `<`, stops; `None`: it already
/// ended, or it is not one.
fn jsx_scan(text: &str) -> Option<Inside> {
    let mut quote = None;
    let mut depth = 0usize;
    let mut last = None;
    for c in text.chars() {
        match (quote, c) {
            (Some(q), _) if q == c => quote = None,
            (Some(_), _) => {}
            (None, '{') => depth += 1,
            (None, '}') => depth = depth.checked_sub(1)?,
            (None, '"' | '\'' | '`') if depth > 0 => quote = Some(c),
            (None, _) if depth > 0 => {}
            (None, '"' | '\'') if last == Some('=') => quote = Some(c),
            (None, _) if is_jsx_name(c) || c == '=' || c.is_whitespace() => {}
            _ => return None,
        }
        if !c.is_whitespace() {
            last = Some(c);
        }
    }
    // The parameter of a generic function.
    if text.split_whitespace().nth(1) == Some("extends") {
        return None;
    }
    Some(match (quote, depth) {
        (Some(_), 0) => Inside::Quotes,
        (_, 0) => Inside::Tag,
        _ => Inside::Braces,
    })
}

/// The name of the innermost tag still open at `pos`.
fn unclosed(rope: &Rope, pos: usize, tags: Tags) -> Option<String> {
    let mut closed: Vec<String> = Vec::new();
    let mut chars = rope.chars_at(pos);
    let mut comment = false;
    for back in 1..=pos.min(MAX_BRACKET_SCAN) {
        let c = chars.prev()?;
        let at = pos - back;
        if comment {
            comment = !(c == '<' && rope.chars_at(at).take(4).eq("<!--".chars()));
            continue;
        }
        if c != '>' {
            continue;
        }
        let mut before = rope.chars_at(at);
        before.reverse();
        if tags == Tags::Html && before.clone().take(2).eq("--".chars()) {
            comment = true;
            continue;
        }
        let name: String = before
            .by_ref()
            .take(MAX_TAG)
            .take_while(|c| is_jsx_name(*c))
            .collect();
        let start = at.saturating_sub(name.chars().count() + 2);
        if rope.chars_at(start).take(2).eq("</".chars()) {
            closed.push(name.chars().rev().collect());
        } else if let Some(name) = open_tag(rope, at, tags) {
            match closed.last() {
                None => return Some(name),
                // Another one was left open (`<p>`, `<li>`).
                Some(last) if *last != name => {}
                Some(_) => drop(closed.pop()),
            }
        }
    }
    None
}

/// [`open_tag`] in HTML.
fn html_tag(rope: &Rope, pos: usize) -> Option<String> {
    let mut chars = rope.chars_at(pos);
    let mut next = None;
    let mut found: Option<(usize, Option<String>)> = None;
    for back in 1..=pos.min(MAX_TAG) {
        let Some(c) = chars.prev() else { break };
        // Not the `<` of a comparison, nor of a closing tag.
        if c == '<' && next.is_some_and(char::is_alphabetic) {
            let start = pos - back + 1;
            let tag = rope.slice(start..pos).to_string();
            match &found {
                None => found = Some((start, tag_name(&tag))),
                Some((inner, _)) => {
                    // The nearest one may be in a value of this one.
                    let before = rope.slice(start..*inner).to_string();
                    if matches!(unquoted(&before), Some(Some(_))) {
                        found = Some((start, tag_name(&tag)));
                    }
                    break;
                }
            }
        }
        next = Some(c);
    }
    found?.1
}

/// Reads a tag, without its `<`: `None` if it ends in `text`, otherwise the
/// quote of the value it stops in.
fn unquoted(text: &str) -> Option<Option<char>> {
    let mut quote = None;
    let mut last = None;
    for c in text.chars() {
        match quote {
            Some(q) if q == c => quote = None,
            Some(_) => {}
            None if c == '>' => return None,
            // Quotes only open a value.
            None if last == Some('=') && (c == '"' || c == '\'') => quote = Some(c),
            None => {}
        }
        if !c.is_whitespace() {
            last = Some(c);
        }
    }
    Some(quote)
}

/// The name in a whole opening tag, without `<` and `>`.
fn tag_name(tag: &str) -> Option<String> {
    if unquoted(tag)?.is_some() || tag.trim_end().ends_with('/') {
        return None;
    }
    let ends = |c: char| c.is_whitespace() || "/\"'=".contains(c);
    let name = tag.split(ends).next()?;
    let void = VOID.iter().any(|v| v.eq_ignore_ascii_case(name));
    (!void).then(|| name.to_owned())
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
