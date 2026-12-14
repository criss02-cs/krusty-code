mod disk;

use std::io;
use std::path::PathBuf;
use std::time::Instant;

use ropey::Rope;

use crate::buffer::Buffer;
use crate::command::{Command, Completion};
use crate::grapheme::{next_grapheme_boundary, prev_grapheme_boundary, visual_col};
use crate::history::{EditKind, History};
use crate::indent::{Prefs, Settings};
use crate::movement::{self, Movement};
use crate::search::{SearchQuery, Searcher};
use crate::selection::{Range, Selection};
use crate::snippet::Snippet;
use crate::transaction::{AppliedTxn, Assoc, Transaction};

/// Informazioni dal mondo esterno necessarie ad alcuni comandi.
#[derive(Debug, Clone, Copy)]
pub struct Ctx {
    /// Righe visibili, per PageUp/PageDown.
    pub page_lines: usize,
    /// Ora corrente, per il raggruppamento dell'undo.
    pub now: Instant,
}

/// Un buffer aperto con le sue selezioni e la sua cronologia.
#[derive(Debug, Clone)]
pub struct Document {
    buffer: Buffer,
    selection: Selection,
    history: History,
    saved_state: u64,
    /// Incrementata a ogni modifica del testo (per le cache della UI).
    revision: u64,
    /// Transazioni applicate non ancora lette con `take_changes`; `None`
    /// se nessuno le segue (vedi `track_changes`).
    changes: Option<Vec<AppliedTxn>>,
    /// I tab stop dello snippet inserito per ultimo, finché ci si lavora.
    tab_stops: Option<TabStops>,
    /// Rientro (Tab, snippet) e opzioni di formattazione: da `.editorconfig`
    /// o dal testo, all'apertura e a ogni "salva con nome".
    settings: Settings,
    /// The configured indentation (see `indent::Settings::for_file`).
    prefs: Prefs,
    /// The file was deleted on disk (see `check_disk`).
    deleted: bool,
}

pub use disk::DiskChange;

/// The tab stops of an inserted snippet, kept in step with every edit.
#[derive(Debug, Clone)]
struct TabStops {
    /// In tab order, each with its ranges at every cursor and the index of
    /// the primary's; the last is where the cursors end (`$0`).
    stops: Vec<(Vec<(usize, usize)>, usize)>,
    current: usize,
    /// The text inserted at each cursor: the snippet ends when the primary
    /// leaves it.
    extents: Vec<(usize, usize)>,
}

impl TabStops {
    fn map(&mut self, txn: &Transaction) {
        let map = |(s, e): (usize, usize)| {
            let s = txn.map_pos(s, Assoc::Before);
            (s, txn.map_pos(e, Assoc::After).max(s))
        };
        for (ranges, _) in &mut self.stops {
            for r in ranges.iter_mut() {
                *r = map(*r);
            }
        }
        for r in &mut self.extents {
            *r = map(*r);
        }
    }

    /// The selection of stop `i` (each range selected, the primary's primary).
    fn selection(&self, i: usize) -> Option<Selection> {
        let (ranges, primary) = self.stops.get(i)?;
        let ranges = ranges.iter().map(|&(s, e)| Range::new(s, e)).collect();
        Some(Selection::new(ranges, *primary))
    }
}

impl Default for Document {
    fn default() -> Self {
        Self::from_buffer(Buffer::new())
    }
}

impl Document {
    pub fn from_buffer(buffer: Buffer) -> Self {
        Self {
            buffer,
            selection: Selection::point(0),
            history: History::default(),
            saved_state: 0,
            revision: 0,
            changes: None,
            tab_stops: None,
            settings: Settings::default(),
            prefs: Prefs::default(),
            deleted: false,
        }
    }

    pub fn from_text(text: &str) -> Self {
        Self::from_buffer(Buffer::from_text(text))
    }

    /// Opens the file; its indentation comes from `.editorconfig` or the text.
    pub fn open(path: impl Into<PathBuf>) -> io::Result<Self> {
        let mut doc = Buffer::open(path).map(Self::from_buffer)?;
        doc.settings = Settings::for_file(doc.buffer.path(), doc.rope(), &doc.prefs);
        Ok(doc)
    }

    /// The configured indentation: recomputes the settings with it.
    pub fn set_prefs(&mut self, prefs: Prefs) {
        self.prefs = prefs;
        self.settings = Settings::for_file(self.buffer.path(), self.rope(), &prefs);
    }

    pub fn settings(&self) -> Settings {
        self.settings
    }

    pub fn set_settings(&mut self, settings: Settings) {
        self.settings = settings;
    }

    pub fn save(&mut self) -> io::Result<()> {
        self.buffer.save()?;
        self.mark_saved();
        Ok(())
    }

    /// Saves to `path` and binds the document to it (only if saving worked).
    pub fn save_as(&mut self, path: PathBuf) -> io::Result<()> {
        self.buffer.save_to(&path)?;
        self.buffer.set_path(path);
        // Another name, maybe another `.editorconfig` section.
        self.settings = Settings::for_file(self.buffer.path(), self.rope(), &self.prefs);
        self.mark_saved();
        Ok(())
    }

    fn mark_saved(&mut self) {
        self.deleted = false;
        self.saved_state = self.history.state_id();
        // Typing after a save must not merge into the saved undo entry.
        self.history.break_group();
    }

    /// The file was moved on disk: the document follows it (nothing saved).
    pub fn set_path(&mut self, path: PathBuf) {
        self.buffer.set_path(path);
    }

    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    pub fn rope(&self) -> &Rope {
        self.buffer.rope()
    }

    pub fn selection(&self) -> &Selection {
        &self.selection
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// From now on every change of the text (edits, undo, redo) is recorded
    /// as an [`AppliedTxn`], in the order they apply, for
    /// [`Self::take_changes`].
    pub fn track_changes(&mut self) {
        self.changes.get_or_insert_with(Vec::new);
    }

    pub fn is_tracking_changes(&self) -> bool {
        self.changes.is_some()
    }

    /// The transactions applied since the last call (empty unless tracking).
    pub fn take_changes(&mut self) -> Vec<AppliedTxn> {
        self.changes
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    pub fn is_modified(&self) -> bool {
        self.history.state_id() != self.saved_state
    }

    /// An empty buffer without a file that was never edited: opening a file
    /// can take its place.
    pub fn is_pristine(&self) -> bool {
        self.buffer.path().is_none() && self.rope().len_chars() == 0 && !self.history.can_undo()
    }

    /// Text of every range (empty for cursors), in document order.
    pub fn selected_texts(&self) -> Vec<String> {
        let rope = self.rope();
        self.selection
            .ranges()
            .iter()
            .map(|r| rope.slice(r.from()..r.to()).to_string())
            .collect()
    }

    /// Text for the clipboard: one line per range, or `None` if nothing is
    /// selected. Pasting it with as many cursors puts one line on each.
    pub fn copy_text(&self) -> Option<String> {
        let texts = self.selected_texts();
        texts
            .iter()
            .any(|t| !t.is_empty())
            .then(|| texts.join("\n"))
    }

    /// Inside a snippet: Tab goes to its next tab stop.
    pub fn in_snippet(&self) -> bool {
        self.tab_stops.is_some()
    }

    pub fn execute(&mut self, cmd: Command, ctx: &Ctx) {
        let keeps_snippet = matches!(
            cmd,
            Command::InsertTab | Command::PrevTabStop | Command::Complete(_)
        ) || self.tab_stops.is_some()
            && matches!(
                cmd,
                Command::InsertText(_)
                    | Command::Paste(_)
                    | Command::DeleteBackward
                    | Command::DeleteForward
                    | Command::Move { .. }
                    | Command::SetCursor { .. }
                    | Command::InsertNewline
                    | Command::DeleteSelection
                    | Command::ReplaceRanges(_)
            );
        if !keeps_snippet {
            self.tab_stops = None;
        }
        self.run(cmd, ctx);
        // Leaving the inserted text ends the snippet.
        if let Some(t) = &self.tab_stops {
            let head = self.selection.primary().head;
            if !t.extents.iter().any(|&(s, e)| s <= head && head <= e) {
                self.tab_stops = None;
            }
        }
    }

    fn run(&mut self, cmd: Command, ctx: &Ctx) {
        match cmd {
            Command::Move { movement, extend } => {
                self.move_selection(movement, extend, ctx.page_lines)
            }
            Command::SetCursor { pos, extend } => self.set_cursor(pos, extend),
            Command::AddCursor { pos } => self.add_cursor(pos),
            Command::AddCursorVertical { down } => self.add_cursor_vertical(down),
            Command::SelectNextOccurrence => self.select_next_occurrence(),
            Command::SelectAllOccurrences => self.select_all_occurrences(),
            Command::ReplaceRanges(edits) => self.replace_ranges(edits, ctx.now),
            Command::CollapseToPrimary => {
                self.history.break_group();
                self.selection = Selection::single(self.selection.primary());
            }
            Command::SetSelection(sel) => {
                self.history.break_group();
                self.selection = sel.clamp(self.rope().len_chars());
            }
            Command::InsertText(text) => self.insert(&normalize_input(&text), ctx.now),
            Command::Paste(text) => self.paste(&normalize_input(&text), ctx.now),
            Command::InsertNewline => self.insert("\n", ctx.now),
            Command::InsertTab if self.tab_stops.is_some() => self.tab_stop(true),
            Command::InsertTab => self.insert_tab(ctx.now),
            Command::PrevTabStop => self.tab_stop(false),
            Command::LeaveSnippet => self.tab_stops = None,
            Command::Complete(c) => self.complete(c, ctx.now),
            Command::DeleteBackward => self.delete(false, ctx.now),
            Command::DeleteForward => self.delete(true, ctx.now),
            Command::DeleteSelection => {
                self.edit(EditKind::Other, ctx.now, |_, _, r| {
                    (!r.is_empty()).then(|| (r.from(), r.to(), String::new()))
                });
            }
            Command::Undo => {
                let (buffer, changes) = (&mut self.buffer, &mut self.changes);
                if let Some(sel) = self
                    .history
                    .undo_with(|t| apply(buffer, changes, &mut None, t))
                {
                    self.after_history(sel);
                }
            }
            Command::Redo => {
                let (buffer, changes) = (&mut self.buffer, &mut self.changes);
                if let Some(sel) = self
                    .history
                    .redo_with(|t| apply(buffer, changes, &mut None, t))
                {
                    self.after_history(sel);
                }
            }
        }
    }

    fn after_history(&mut self, sel: Selection) {
        self.selection = sel.clamp(self.rope().len_chars());
        self.revision += 1;
    }

    fn move_selection(&mut self, m: Movement, extend: bool, page_lines: usize) {
        self.history.break_group();
        let rope = self.buffer.rope();
        self.selection = self.selection.transform(|r| {
            // Left/Right without Shift collapse a selection to its edge.
            if !extend && !r.is_empty() {
                match m {
                    Movement::Left => return Range::point(r.from()),
                    Movement::Right => return Range::point(r.to()),
                    _ => {}
                }
            }
            let horiz = if m.is_vertical() { r.horiz } else { None };
            let (head, horiz) = movement::move_head(rope, r.head, horiz, m, page_lines);
            Range {
                anchor: if extend { r.anchor } else { head },
                head,
                horiz,
            }
        });
    }

    fn set_cursor(&mut self, pos: usize, extend: bool) {
        self.history.break_group();
        let pos = snap_to_grapheme(self.rope(), pos);
        let anchor = if extend {
            self.selection.primary().anchor
        } else {
            pos
        };
        self.selection = Selection::single(Range::new(anchor, pos));
    }

    fn add_cursor(&mut self, pos: usize) {
        self.history.break_group();
        let pos = snap_to_grapheme(self.rope(), pos);
        let ranges = self.selection.ranges();
        // Alt+click on an existing cursor/selection removes it (not the last one).
        if ranges.len() > 1
            && let Some(i) = ranges.iter().position(|r| r.from() <= pos && pos <= r.to())
        {
            let mut rest = ranges.to_vec();
            rest.remove(i);
            let primary = rest.len() - 1;
            self.selection = Selection::new(rest, primary);
            return;
        }
        self.selection = self.selection.with_primary(Range::point(pos));
    }

    fn add_cursor_vertical(&mut self, down: bool) {
        self.history.break_group();
        let rope = self.buffer.rope();
        let ranges = self.selection.ranges();
        // Ranges are sorted: the first is the topmost, the last the bottommost.
        let edge = if down { ranges.last() } else { ranges.first() };
        let Some(&edge) = edge else { return };
        let line = rope.char_to_line(edge.head);
        if (!down && line == 0) || (down && line + 1 >= rope.len_lines()) {
            return;
        }
        let m = if down { Movement::Down } else { Movement::Up };
        let (head, horiz) = movement::move_head(rope, edge.head, edge.horiz, m, 1);
        // The new cursor keeps the desired column: further steps stay aligned.
        self.selection = self.selection.with_primary(Range {
            anchor: head,
            head,
            horiz,
        });
    }

    /// The searcher for Ctrl+D/Ctrl+Shift+L: the primary's text, exact.
    /// Multi-line selections are not searchable (matches stay on one line).
    fn occurrence_searcher(&self) -> Option<Searcher> {
        let p = self.selection.primary();
        let text = self.rope().slice(p.from()..p.to()).to_string();
        if text.is_empty() || text.contains('\n') {
            return None;
        }
        Searcher::new(SearchQuery::literal(text)).ok()
    }

    /// With a cursor, selects the word under it; returns false otherwise.
    fn select_word_under_primary(&mut self) -> bool {
        let p = self.selection.primary();
        if !p.is_empty() {
            return false;
        }
        if let Some((from, to)) = movement::word_at(self.rope(), p.head) {
            let mut ranges = self.selection.ranges().to_vec();
            ranges[self.selection.primary_index()] = Range::new(from, to);
            self.selection = Selection::new(ranges, self.selection.primary_index());
        }
        true
    }

    fn select_next_occurrence(&mut self) {
        self.history.break_group();
        if self.select_word_under_primary() {
            return;
        }
        let Some(searcher) = self.occurrence_searcher() else {
            return;
        };
        let rope = self.buffer.rope();
        let mut pos = self.selection.primary().to();
        // Skip occurrences already selected; at most one lap of the document.
        for _ in 0..=self.selection.ranges().len() {
            let Some((from, to)) = searcher.find_next(rope, pos, true) else {
                return;
            };
            let taken = self
                .selection
                .ranges()
                .iter()
                .any(|r| r.from() == from && r.to() == to);
            if !taken {
                self.selection = self.selection.with_primary(Range::new(from, to));
                return;
            }
            pos = to;
        }
    }

    fn select_all_occurrences(&mut self) {
        self.history.break_group();
        self.select_word_under_primary();
        let Some(searcher) = self.occurrence_searcher() else {
            return;
        };
        let primary = self.selection.primary();
        let Some(matches) = searcher.find_all(self.rope(), || false) else {
            return;
        };
        let index = matches
            .iter()
            .position(|&(from, to)| from == primary.from() && to == primary.to())
            .unwrap_or(0);
        let ranges = matches
            .into_iter()
            .map(|(from, to)| Range::new(from, to))
            .collect();
        self.selection = Selection::new(ranges, index);
    }

    /// An edit not tied to the cursors: the selection is mapped, not reset.
    fn replace_ranges(&mut self, edits: Vec<(usize, usize, String)>, now: Instant) {
        let before = self.selection.clone();
        let txn = Transaction::replace(self.rope(), edits);
        if txn.is_empty() {
            return;
        }
        apply(
            &mut self.buffer,
            &mut self.changes,
            &mut self.tab_stops,
            &txn,
        );
        self.selection = before.map(&txn);
        self.history.break_group();
        self.history
            .record(txn, before, self.selection.clone(), EditKind::Other, now);
        self.revision += 1;
    }

    fn paste(&mut self, text: &str, now: Instant) {
        if text.is_empty() {
            return;
        }
        let n = self.selection.ranges().len();
        let mut lines: Vec<&str> = text.split('\n').collect();
        // Text copied from N lines may end with a newline: N + 1 pieces.
        if lines.len() == n + 1 && lines.last() == Some(&"") {
            lines.pop();
        }
        self.history.break_group();
        if n > 1 && lines.len() == n {
            self.edit(EditKind::Other, now, |_, i, r| {
                Some((r.from(), r.to(), lines[i].to_owned()))
            });
        } else {
            self.edit(EditKind::Other, now, |_, _, r| {
                Some((r.from(), r.to(), text.to_owned()))
            });
        }
    }

    fn insert(&mut self, text: &str, now: Instant) {
        if text.is_empty() {
            return;
        }
        // Replacing a selection is never merged with previous typing.
        if self.selection.ranges().iter().any(|r| !r.is_empty()) {
            self.history.break_group();
        }
        self.edit(EditKind::Insert, now, |_, _, r| {
            Some((r.from(), r.to(), text.to_owned()))
        });
        // Spaces and newlines close the current typing group.
        if text.chars().all(char::is_whitespace) {
            self.history.break_group();
        }
    }

    /// Tab: the document's indentation, up to the next level (spaces) or a
    /// tab, at every cursor; a selection is replaced.
    fn insert_tab(&mut self, now: Instant) {
        if self.selection.ranges().iter().any(|r| !r.is_empty()) {
            self.history.break_group();
        }
        let indent = self.settings.indent;
        self.edit(EditKind::Insert, now, |rope, _, r| {
            let text = indent.tab_text(visual_col(rope, r.from()));
            Some((r.from(), r.to(), text))
        });
        self.history.break_group();
    }

    fn delete(&mut self, forward: bool, now: Instant) {
        let kind = if self.selection.ranges().iter().any(|r| !r.is_empty()) {
            EditKind::Other
        } else {
            EditKind::Delete
        };
        self.edit(kind, now, |rope, _, r| {
            let (from, to) = if !r.is_empty() {
                (r.from(), r.to())
            } else if forward {
                (r.head, next_grapheme_boundary(rope.slice(..), r.head))
            } else {
                (prev_grapheme_boundary(rope.slice(..), r.head), r.head)
            };
            (from != to).then(|| (from, to, String::new()))
        });
    }

    /// Inserts a completion at every range: one transaction with the extra
    /// edits, the cursors on the snippet's first tab stop (or its end).
    fn complete(&mut self, c: Completion, now: Instant) {
        self.history.break_group();
        let before = self.selection.clone();
        let rope = self.buffer.rope();
        let len = rope.len_chars();
        let pi = before.primary_index();
        let p = before.primary();
        let pre_start = p.from().saturating_sub(c.before);
        let suf_end = (p.to() + c.after).min(len);
        let prefix = rope.slice(pre_start..p.from());
        let suffix = rope.slice(p.to()..suf_end);
        let (nb, na) = (p.from() - pre_start, suf_end - p.to());
        // (from, to, snippet, cursor index or None for an extra edit)
        let mut edits: Vec<(usize, usize, Snippet, Option<usize>)> = Vec::new();
        for (i, r) in before.ranges().iter().enumerate() {
            let b = r.from() >= nb && rope.slice(r.from() - nb..r.from()) == prefix;
            let a = r.to() + na <= len && rope.slice(r.to()..r.to() + na) == suffix;
            let from = if i == pi || b {
                r.from() - nb
            } else {
                r.from()
            };
            let to = if i == pi || a { r.to() + na } else { r.to() };
            let line = rope.char_to_line(from);
            let indent: String = rope
                .line(line)
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            let unit = self.settings.indent.unit();
            edits.push((from, to, c.snippet.indented(&indent, &unit), Some(i)));
        }
        for (from, to, text) in c.extra {
            let (from, to) = (from.min(len), to.min(len));
            let touches = edits
                .iter()
                .any(|e| e.3.is_some() && from <= e.1 && e.0 <= to);
            if !touches && from <= to {
                edits.push((from, to, Snippet::plain(text), None));
            }
        }
        edits.sort_by_key(|e| (e.0, e.1, e.3.is_some()));
        // Widened ranges of nearby cursors may overlap: clip them here, so
        // that every edit is one change of the transaction.
        let mut min = 0;
        for e in &mut edits {
            e.0 = e.0.max(min);
            e.1 = e.1.max(e.0);
            min = e.1;
        }
        edits.retain(|e| e.0 < e.1 || !e.2.text.is_empty());
        let txn = Transaction::replace(rope, edits.iter().map(|e| (e.0, e.1, e.2.text.clone())));
        if txn.is_empty() || txn.changes().len() != edits.len() {
            return;
        }
        let inserted = txn.inserted_ranges();
        // Per cursor (in order): where its snippet starts, and the snippet.
        let mut at: Vec<(usize, &Snippet, bool)> = Vec::new();
        for (e, &(start, _)) in edits.iter().zip(&inserted) {
            if let Some(i) = e.3 {
                at.push((start, &e.2, i == pi));
            }
        }
        let primary = at.iter().position(|a| a.2).unwrap_or(0);
        let shift = |start: usize, ranges: &[(usize, usize)]| -> Vec<(usize, usize)> {
            ranges
                .iter()
                .map(|&(s, e)| (start + s, start + e))
                .collect()
        };
        let n_stops = c.snippet.stops.len();
        let mut stops: Vec<(Vec<(usize, usize)>, usize)> = Vec::new();
        for k in 0..=n_stops {
            let mut ranges = Vec::new();
            let mut primary_range = 0;
            for (j, (start, snippet, _)) in at.iter().enumerate() {
                if j == primary {
                    primary_range = ranges.len();
                }
                match snippet.stops.get(k) {
                    Some(r) => ranges.extend(shift(*start, r)),
                    None => ranges.push((start + snippet.end(), start + snippet.end())),
                }
            }
            stops.push((ranges, primary_range));
        }
        let extents = at
            .iter()
            .map(|(start, s, _)| (*start, start + s.text.chars().count()))
            .collect();
        let tab_stops = TabStops {
            stops,
            current: 0,
            extents,
        };
        let Some(selection) = tab_stops.selection(0) else {
            return;
        };
        if n_stops > 0 {
            apply(&mut self.buffer, &mut self.changes, &mut None, &txn);
            self.tab_stops = Some(tab_stops);
        } else {
            // Completing inside a snippet's placeholder keeps that snippet.
            apply(
                &mut self.buffer,
                &mut self.changes,
                &mut self.tab_stops,
                &txn,
            );
        }
        self.selection = selection;
        self.history
            .record(txn, before, self.selection.clone(), EditKind::Other, now);
        self.history.break_group();
        self.revision += 1;
    }

    /// Tab / Shift+Tab in a snippet: the next (previous) tab stop. The last
    /// one ends the snippet.
    fn tab_stop(&mut self, forward: bool) {
        self.history.break_group();
        let Some(t) = &mut self.tab_stops else {
            return;
        };
        t.current = if forward {
            t.current + 1
        } else {
            t.current.saturating_sub(1)
        };
        let last = t.current + 1 >= t.stops.len();
        if let Some(sel) = t.selection(t.current) {
            self.selection = sel.clamp(self.buffer.rope().len_chars());
        }
        if last {
            self.tab_stops = None;
        }
    }

    /// Replaces each range as decided by `f(rope, index, range)`, all in one
    /// transaction built on the text *before* the edit, then maps every cursor
    /// through it (never adjusting offsets by hand) and puts one after each
    /// replacement.
    fn edit(
        &mut self,
        kind: EditKind,
        now: Instant,
        f: impl Fn(&Rope, usize, &Range) -> Option<(usize, usize, String)>,
    ) {
        let before = self.selection.clone();
        let rope = self.buffer.rope();
        let mut edits = Vec::new();
        let mut cursor_src = Vec::new();
        for (i, r) in before.ranges().iter().enumerate() {
            match f(rope, i, r) {
                Some(e) => {
                    cursor_src.push(e.1);
                    edits.push(e);
                }
                None => cursor_src.push(r.head),
            }
        }
        let txn = Transaction::replace(rope, edits);
        if txn.is_empty() {
            return;
        }
        let ranges = cursor_src
            .into_iter()
            .map(|p| Range::point(txn.map_pos(p, Assoc::After)))
            .collect();
        apply(
            &mut self.buffer,
            &mut self.changes,
            &mut self.tab_stops,
            &txn,
        );
        self.selection = Selection::new(ranges, before.primary_index());
        self.history
            .record(txn, before, self.selection.clone(), kind, now);
        self.revision += 1;
    }
}

/// The only place where the text changes: applies `txn`, recording it if
/// someone tracks the changes and moving the snippet's tab stops.
fn apply(
    buffer: &mut Buffer,
    changes: &mut Option<Vec<AppliedTxn>>,
    tab_stops: &mut Option<TabStops>,
    txn: &Transaction,
) {
    if let Some(t) = tab_stops {
        t.map(txn);
    }
    let Some(changes) = changes else {
        txn.apply(buffer.rope_mut());
        return;
    };
    let before = buffer.rope().clone();
    txn.apply(buffer.rope_mut());
    changes.push(AppliedTxn {
        before,
        after: buffer.rope().clone(),
        txn: txn.clone(),
    });
}

/// Clipboard and IME text may carry CR/CRLF: the buffer only holds `\n`.
fn normalize_input(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn snap_to_grapheme(rope: &Rope, pos: usize) -> usize {
    let pos = pos.min(rope.len_chars());
    let prev = prev_grapheme_boundary(rope.slice(..), pos);
    if next_grapheme_boundary(rope.slice(..), prev) <= pos {
        pos
    } else {
        prev
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    struct T {
        doc: Document,
        now: Instant,
    }

    impl T {
        fn new(text: &str) -> Self {
            Self {
                doc: Document::from_text(text),
                now: Instant::now(),
            }
        }
        fn run(&mut self, cmd: Command) -> &mut Self {
            self.doc.execute(
                cmd,
                &Ctx {
                    page_lines: 10,
                    now: self.now,
                },
            );
            self
        }
        fn mv(&mut self, movement: Movement, extend: bool) -> &mut Self {
            self.run(Command::Move { movement, extend })
        }
        fn typ(&mut self, s: &str) -> &mut Self {
            for g in unicode_segmentation::UnicodeSegmentation::graphemes(s, true) {
                self.run(Command::InsertText(g.to_owned()));
                self.now += Duration::from_millis(50);
            }
            self
        }
        fn wait(&mut self, ms: u64) -> &mut Self {
            self.now += Duration::from_millis(ms);
            self
        }
        fn text(&self) -> String {
            self.doc.rope().to_string()
        }
        fn head(&self) -> usize {
            self.doc.selection().primary().head
        }
    }

    #[test]
    fn typing_unicode_and_emoji() {
        let mut t = T::new("");
        t.typ("é😀\u{1F468}\u{200D}\u{1F469}");
        assert_eq!(t.text(), "é😀\u{1F468}\u{200D}\u{1F469}");
        assert_eq!(t.head(), 5);
        t.run(Command::DeleteBackward);
        assert_eq!(t.text(), "é😀");
        t.run(Command::DeleteBackward).run(Command::DeleteBackward);
        assert_eq!(t.text(), "");
        t.run(Command::DeleteBackward);
        assert_eq!(t.text(), "");
    }

    #[test]
    fn backspace_removes_combined_grapheme() {
        let mut t = T::new("ae\u{301}");
        t.mv(Movement::DocEnd, false).run(Command::DeleteBackward);
        assert_eq!(t.text(), "a");
        let mut t = T::new("e\u{301}x");
        t.run(Command::DeleteForward);
        assert_eq!(t.text(), "x");
    }

    #[test]
    fn delete_at_document_edges() {
        let mut t = T::new("ab");
        t.run(Command::DeleteBackward);
        assert_eq!(t.text(), "ab");
        t.mv(Movement::DocEnd, false).run(Command::DeleteForward);
        assert_eq!(t.text(), "ab");
        assert!(!t.doc.is_modified());
    }

    #[test]
    fn newline_and_tab() {
        let mut t = T::new("ab");
        t.mv(Movement::Right, false)
            .run(Command::InsertNewline)
            .run(Command::InsertTab);
        assert_eq!(t.text(), "a\n    b");
        assert_eq!(t.head(), 6);
    }

    #[test]
    fn typing_replaces_selection() {
        let mut t = T::new("hello world");
        t.mv(Movement::WordRight, true);
        assert_eq!(t.doc.copy_text().unwrap_or_default(), "hello");
        t.typ("bye");
        assert_eq!(t.text(), "bye world");
        t.run(Command::Undo);
        assert_eq!(t.text(), "hello world");
        assert_eq!(t.doc.selection().primary(), Range::new(0, 5));
    }

    #[test]
    fn shift_selection_and_collapse() {
        let mut t = T::new("abcdef");
        t.mv(Movement::Right, false)
            .mv(Movement::Right, true)
            .mv(Movement::Right, true);
        assert_eq!(t.doc.selection().primary(), Range::new(1, 3));
        t.mv(Movement::Left, false);
        assert_eq!(t.doc.selection().primary(), Range::point(1));
        t.mv(Movement::LineEnd, true).run(Command::DeleteBackward);
        assert_eq!(t.text(), "a");
    }

    #[test]
    fn undo_groups_words() {
        let mut t = T::new("");
        t.typ("hello world");
        t.run(Command::Undo);
        assert_eq!(t.text(), "hello ");
        t.run(Command::Undo);
        assert_eq!(t.text(), "");
        t.run(Command::Redo).run(Command::Redo);
        assert_eq!(t.text(), "hello world");
        assert_eq!(t.head(), 11);
    }

    #[test]
    fn undo_group_broken_by_pause_and_movement() {
        let mut t = T::new("");
        t.typ("ab").wait(1500).typ("cd");
        t.mv(Movement::Left, false)
            .mv(Movement::Right, false)
            .typ("ef");
        assert_eq!(t.text(), "abcdef");
        t.run(Command::Undo);
        assert_eq!(t.text(), "abcd");
        t.run(Command::Undo);
        assert_eq!(t.text(), "ab");
        t.run(Command::Undo);
        assert_eq!(t.text(), "");
        t.run(Command::Undo);
        assert_eq!(t.text(), "");
    }

    #[test]
    fn repeated_backspace_groups() {
        let mut t = T::new("abcdef");
        t.mv(Movement::DocEnd, false);
        for _ in 0..3 {
            t.run(Command::DeleteBackward);
        }
        assert_eq!(t.text(), "abc");
        t.run(Command::Undo);
        assert_eq!(t.text(), "abcdef");
        assert_eq!(t.head(), 6);
    }

    #[test]
    fn modified_flag_follows_undo() {
        let mut t = T::new("x");
        assert!(!t.doc.is_modified());
        t.typ("a");
        assert!(t.doc.is_modified());
        t.run(Command::Undo);
        assert!(!t.doc.is_modified());
        t.run(Command::Redo);
        assert!(t.doc.is_modified());
    }

    #[test]
    fn set_cursor_snaps_and_extends() {
        let mut t = T::new("ae\u{301}b");
        t.run(Command::SetCursor {
            pos: 2,
            extend: false,
        });
        assert_eq!(t.head(), 1);
        t.run(Command::SetCursor {
            pos: 99,
            extend: true,
        });
        assert_eq!(t.doc.selection().primary(), Range::new(1, 4));
    }

    #[test]
    fn paste_normalizes_line_endings() {
        let mut t = T::new("");
        t.run(Command::InsertText("a\r\nb\rc".to_owned()));
        assert_eq!(t.text(), "a\nb\nc");
        assert_eq!(t.head(), 5);
    }

    #[test]
    fn delete_selection_and_selected_text() {
        let mut t = T::new("one two");
        t.mv(Movement::DocEnd, false).mv(Movement::WordLeft, true);
        assert_eq!(t.doc.copy_text().unwrap_or_default(), "two");
        t.run(Command::DeleteSelection);
        assert_eq!(t.text(), "one ");
        t.run(Command::DeleteSelection);
        assert_eq!(t.text(), "one ");
    }

    #[test]
    fn multiple_cursors_edit_together() {
        // The UI has a single cursor in M1, but the model supports many.
        let mut t = T::new("ab\ncd");
        t.doc.selection = Selection::new(vec![Range::point(1), Range::point(4)], 0);
        t.typ("X");
        assert_eq!(t.text(), "aXb\ncXd");
        assert_eq!(
            t.doc.selection().ranges(),
            &[Range::point(2), Range::point(6)]
        );
        t.run(Command::DeleteBackward);
        assert_eq!(t.text(), "ab\ncd");
        t.run(Command::Undo);
        assert_eq!(t.text(), "aXb\ncXd");
    }

    fn set_sel(t: &mut T, ranges: Vec<Range>, primary: usize) {
        t.doc.selection = Selection::new(ranges, primary);
    }

    #[test]
    fn cursors_on_the_same_line() {
        let mut t = T::new("abc");
        set_sel(&mut t, (0..=3).map(Range::point).collect(), 3);
        t.typ("é😀");
        assert_eq!(t.text(), "é😀aé😀bé😀cé😀");
        let heads: Vec<usize> = t.doc.selection().ranges().iter().map(|r| r.head).collect();
        assert_eq!(heads, [2, 5, 8, 11]);
        assert_eq!(t.head(), 11);
        t.run(Command::DeleteBackward);
        assert_eq!(t.text(), "éaébécé");
        t.run(Command::InsertNewline);
        assert_eq!(t.text(), "é\naé\nbé\ncé\n");
    }

    #[test]
    fn adjacent_cursors_delete_and_merge() {
        // Backspace on cursors at 1, 2, 3 of "abcd": all three chars go and
        // the cursors collapse into one.
        let mut t = T::new("abcd");
        set_sel(
            &mut t,
            vec![Range::point(1), Range::point(2), Range::point(3)],
            1,
        );
        t.run(Command::DeleteBackward);
        assert_eq!(t.text(), "d");
        assert_eq!(t.doc.selection().ranges(), &[Range::point(0)]);
        // Delete forward on two cursors whose graphemes touch.
        let mut t = T::new("abcd");
        set_sel(&mut t, vec![Range::point(1), Range::point(2)], 0);
        t.run(Command::DeleteForward);
        assert_eq!(t.text(), "ad");
        assert_eq!(t.doc.selection().ranges(), &[Range::point(1)]);
    }

    #[test]
    fn selections_merge_after_movement() {
        // "ab cd": selections growing word by word end up touching, then merge.
        let mut t = T::new("ab cd ef");
        set_sel(&mut t, vec![Range::point(0), Range::point(3)], 0);
        t.mv(Movement::WordRight, true);
        assert_eq!(
            t.doc.selection().ranges(),
            &[Range::new(0, 2), Range::new(3, 5)]
        );
        t.mv(Movement::Right, true);
        assert_eq!(t.doc.selection().ranges(), &[Range::new(0, 6)]);
    }

    #[test]
    fn multi_cursor_undo_restores_selections() {
        let mut t = T::new("one\ntwo\nthree");
        let before = vec![Range::new(0, 3), Range::point(5), Range::new(13, 8)];
        set_sel(&mut t, before.clone(), 2);
        let sel_before = t.doc.selection().clone();
        t.typ("X");
        assert_eq!(t.text(), "X\ntXwo\nX");
        t.typ("Y");
        assert_eq!(t.text(), "XY\ntXYwo\nXY");
        t.run(Command::Undo);
        assert_eq!(t.text(), "one\ntwo\nthree");
        assert_eq!(t.doc.selection(), &sel_before);
        assert_eq!(t.doc.selection().primary(), Range::new(13, 8));
        t.run(Command::Redo);
        assert_eq!(t.text(), "XY\ntXYwo\nXY");
        assert_eq!(t.doc.selection().ranges().len(), 3);
    }

    fn ranges(t: &T) -> Vec<Range> {
        t.doc.selection().ranges().to_vec()
    }

    #[test]
    fn add_cursor_and_remove_it() {
        let mut t = T::new("abc\ndef");
        t.run(Command::AddCursor { pos: 5 });
        assert_eq!(ranges(&t), [Range::point(0), Range::point(5)]);
        assert_eq!(t.head(), 5);
        t.typ("X");
        assert_eq!(t.text(), "Xabc\ndXef");
        // Alt+click on an existing cursor removes it.
        t.run(Command::AddCursor { pos: 1 });
        assert_eq!(ranges(&t), [Range::point(7)]);
        // ...but never the last one.
        t.run(Command::AddCursor { pos: 7 });
        assert_eq!(ranges(&t), [Range::point(7)]);
    }

    #[test]
    fn add_cursor_vertical_keeps_column() {
        let mut t = T::new("abcdef\nab\nabcdef\nxyz");
        t.mv(Movement::Right, false).mv(Movement::Right, false);
        t.mv(Movement::Right, false).mv(Movement::Right, false);
        t.run(Command::AddCursorVertical { down: true });
        t.run(Command::AddCursorVertical { down: true });
        // Column 4 on the short line clamps to its end, then comes back.
        let heads: Vec<usize> = ranges(&t).iter().map(|r| r.head).collect();
        assert_eq!(heads, [4, 9, 14]);
        assert_eq!(t.head(), 14);
        t.run(Command::AddCursorVertical { down: true });
        t.run(Command::AddCursorVertical { down: true });
        assert_eq!(ranges(&t).len(), 4);
        t.typ("|");
        assert_eq!(t.text(), "abcd|ef\nab|\nabcd|ef\nxyz|");
        t.run(Command::CollapseToPrimary);
        assert_eq!(ranges(&t), [Range::point(24)]);
        // On the first line there is nothing above.
        t.mv(Movement::DocStart, false)
            .run(Command::AddCursorVertical { down: false });
        assert_eq!(ranges(&t).len(), 1);
    }

    #[test]
    fn copy_one_line_per_range() {
        let mut t = T::new("one two\nthree");
        set_sel(
            &mut t,
            vec![Range::new(0, 3), Range::point(5), Range::new(8, 13)],
            0,
        );
        assert_eq!(t.doc.copy_text().as_deref(), Some("one\n\nthree"));
        set_sel(&mut t, vec![Range::point(0), Range::point(5)], 0);
        assert_eq!(t.doc.copy_text(), None);
    }

    #[test]
    fn paste_distributes_lines() {
        let mut t = T::new("a\nb\nc");
        set_sel(
            &mut t,
            vec![Range::point(1), Range::point(3), Range::point(5)],
            0,
        );
        t.run(Command::Paste("1\r\n2\r\n3".to_owned()));
        assert_eq!(t.text(), "a1\nb2\nc3");
        // A trailing newline (lines copied whole) still matches.
        t.run(Command::Paste("x\ny\nz\n".to_owned()));
        assert_eq!(t.text(), "a1x\nb2y\nc3z");
        // A different count: the whole text on every cursor, one undo.
        t.run(Command::Paste("p\nq".to_owned()));
        assert_eq!(t.text(), "a1xp\nq\nb2yp\nq\nc3zp\nq");
        t.run(Command::Undo);
        assert_eq!(t.text(), "a1x\nb2y\nc3z");
        // A single cursor always gets the whole text.
        let mut t = T::new("");
        t.run(Command::Paste("x\ny".to_owned()));
        assert_eq!(t.text(), "x\ny");
    }

    #[test]
    fn select_next_occurrence() {
        let mut t = T::new("foo bar foo\nfoo😀foo");
        t.mv(Movement::Right, false);
        t.run(Command::SelectNextOccurrence);
        assert_eq!(ranges(&t), [Range::new(0, 3)]);
        t.run(Command::SelectNextOccurrence);
        t.run(Command::SelectNextOccurrence);
        t.run(Command::SelectNextOccurrence);
        assert_eq!(
            ranges(&t),
            [
                Range::new(0, 3),
                Range::new(8, 11),
                Range::new(12, 15),
                Range::new(16, 19)
            ]
        );
        assert_eq!(t.doc.selection().primary(), Range::new(16, 19));
        // All taken: nothing changes.
        t.run(Command::SelectNextOccurrence);
        assert_eq!(ranges(&t).len(), 4);
        t.typ("é");
        assert_eq!(t.text(), "é bar é\né😀é");
        t.run(Command::Undo);
        assert_eq!(t.text(), "foo bar foo\nfoo😀foo");
        assert_eq!(ranges(&t).len(), 4);
    }

    #[test]
    fn select_next_wraps_from_the_middle() {
        let mut t = T::new("ab x ab x ab");
        set_sel(&mut t, vec![Range::new(5, 7)], 0);
        t.run(Command::SelectNextOccurrence);
        t.run(Command::SelectNextOccurrence);
        assert_eq!(
            ranges(&t),
            [Range::new(0, 2), Range::new(5, 7), Range::new(10, 12)]
        );
        assert_eq!(t.doc.selection().primary(), Range::new(0, 2));
    }

    #[test]
    fn select_all_occurrences() {
        let mut t = T::new("città, Città, città");
        t.run(Command::SelectAllOccurrences);
        // Exact case: "Città" is left out; the primary stays on the first word.
        assert_eq!(ranges(&t), [Range::new(0, 5), Range::new(14, 19)]);
        assert_eq!(t.doc.selection().primary(), Range::new(0, 5));
        // Multi-line selections are not searched.
        let mut t = T::new("a\nb a\nb");
        set_sel(&mut t, vec![Range::new(0, 3)], 0);
        t.run(Command::SelectAllOccurrences);
        assert_eq!(ranges(&t), [Range::new(0, 3)]);
    }

    #[test]
    fn replace_all_with_groups_is_one_undo() {
        let text = "let a = 1;\nlet bb = 22; // 😀 let c = 3;\nlet = 4;";
        let mut t = T::new(text);
        let end = text.chars().count();
        set_sel(&mut t, vec![Range::new(4, 5), Range::point(end)], 0);
        let sel_before = t.doc.selection().clone();
        let searcher = Searcher::new(SearchQuery {
            text: r"let (\w+) = (\d+)".into(),
            regex: true,
            ..SearchQuery::default()
        })
        .unwrap();
        let edits = searcher.replace_all_edits(t.doc.rope(), "const ${1}: i32 = $2");
        assert_eq!(edits.len(), 3);
        t.run(Command::ReplaceRanges(edits));
        assert_eq!(
            t.text(),
            "const a: i32 = 1;\nconst bb: i32 = 22; // 😀 const c: i32 = 3;\nlet = 4;"
        );
        // The selected "a" (inside a match) and the cursor at the end follow the text.
        let len = t.doc.rope().len_chars();
        assert_eq!(ranges(&t)[1], Range::point(len));
        // "a" was inside the first match: it collapses after the replacement.
        assert_eq!(t.doc.selection().primary(), Range::point(16));
        t.run(Command::Undo);
        assert_eq!(t.text(), text);
        assert_eq!(t.doc.selection(), &sel_before);
        t.run(Command::Redo);
        assert!(t.text().starts_with("const a"));
    }

    #[test]
    fn replace_keeps_selections_outside_the_matches() {
        let mut t = T::new("aa X bb X cc");
        set_sel(&mut t, vec![Range::new(0, 2), Range::new(10, 12)], 1);
        let searcher = Searcher::new(SearchQuery::literal("X")).unwrap();
        let edits = searcher.replace_all_edits(t.doc.rope(), "YYY");
        t.run(Command::ReplaceRanges(edits));
        assert_eq!(t.text(), "aa YYY bb YYY cc");
        assert_eq!(ranges(&t), [Range::new(0, 2), Range::new(14, 16)]);
        assert_eq!(t.doc.selection().primary(), Range::new(14, 16));
    }

    #[test]
    fn tracked_edits_follow_edits_undo_and_redo() {
        let mut t = T::new("aé\n😀b\n");
        t.doc.track_changes();
        set_sel(&mut t, vec![Range::point(1), Range::point(4)], 1);
        // One transaction per step (the pause keeps undo entries apart), so
        // the replay can find each inserted text in the final one.
        let steps = [
            Command::InsertText("ü👍".into()),
            Command::InsertNewline,
            Command::DeleteBackward,
            Command::DeleteBackward,
            Command::Undo,
            Command::Undo,
            Command::Redo,
            Command::Paste("x\ny".into()),
            Command::Undo,
            Command::Undo,
            Command::Undo,
            Command::Undo,
        ];
        for cmd in steps {
            let before = t.text();
            t.wait(2000).run(cmd);
            let edits = crate::byte_edit::byte_edits(&t.doc.take_changes());
            assert!(!edits.is_empty());
            crate::byte_edit::tests::replay(&before, &t.text(), &edits);
        }
        assert_eq!(t.text(), "aé\n😀b\n");
        assert!(t.doc.take_changes().is_empty());
    }

    fn completion(before: usize, after: usize, snippet: &str) -> Command {
        Command::Complete(Completion {
            before,
            after,
            snippet: Snippet::parse(snippet),
            extra: Vec::new(),
        })
    }

    fn sel(t: &T) -> Vec<(usize, usize)> {
        t.doc
            .selection()
            .ranges()
            .iter()
            .map(|r| (r.anchor, r.head))
            .collect()
    }

    #[test]
    fn completion_with_extra_edits_is_one_undo() {
        let mut t = T::new("fn f() {\n    es\n}\n");
        t.run(Command::SetCursor {
            pos: 15,
            extend: false,
        });
        t.run(Command::Complete(Completion {
            before: 2,
            after: 0,
            snippet: Snippet::plain("esempio"),
            extra: vec![(0, 0, "use x::esempio;\n".into())],
        }));
        assert_eq!(
            t.doc.rope().to_string(),
            "use x::esempio;\nfn f() {\n    esempio\n}\n"
        );
        assert_eq!(sel(&t), [(36, 36)]);
        assert!(!t.doc.in_snippet());
        t.run(Command::Undo);
        assert_eq!(t.doc.rope().to_string(), "fn f() {\n    es\n}\n");
        assert_eq!(sel(&t), [(15, 15)]);
    }

    #[test]
    fn completion_at_every_cursor_like_vs_code() {
        // Cursors after "x", "es" and "es" (primary): the one after "x" has
        // another prefix, so nothing is deleted there.
        let mut t = T::new("es\nes\nx\n");
        t.run(Command::SetCursor {
            pos: 7,
            extend: false,
        });
        t.run(Command::AddCursor { pos: 2 });
        t.run(Command::AddCursor { pos: 5 });
        t.run(completion(2, 0, "esempio(${1:a})$0"));
        assert_eq!(
            t.doc.rope().to_string(),
            "esempio(a)\nesempio(a)\nxesempio(a)\n"
        );
        // Every `a` selected; the primary is the primary cursor's.
        assert_eq!(sel(&t), [(8, 9), (19, 20), (31, 32)]);
        assert_eq!(t.doc.selection().primary_index(), 1);
        assert!(t.doc.in_snippet());
        // Typing replaces all placeholders, Tab goes to $0 and ends.
        t.run(Command::InsertText("bb".into()));
        t.run(Command::InsertTab);
        assert_eq!(
            t.doc.rope().to_string(),
            "esempio(bb)\nesempio(bb)\nxesempio(bb)\n"
        );
        assert_eq!(sel(&t), [(11, 11), (23, 23), (36, 36)]);
        assert!(!t.doc.in_snippet());
        // Outside the snippet Tab indents again: column 11 → 12.
        t.run(Command::InsertTab);
        assert!(t.doc.rope().to_string().starts_with("esempio(bb) \n"));
    }

    #[test]
    fn tab_stops_back_and_forth_and_leaving() {
        let mut t = T::new("    \n");
        t.run(Command::SetCursor {
            pos: 4,
            extend: false,
        });
        t.run(completion(0, 0, "f(${1:x}, ${2:y}) {\n\t$0\n}"));
        assert_eq!(t.doc.rope().to_string(), "    f(x, y) {\n        \n    }\n");
        assert_eq!(sel(&t), [(6, 7)]);
        t.run(Command::InsertTab);
        assert_eq!(sel(&t), [(9, 10)]);
        t.run(Command::PrevTabStop);
        assert_eq!(sel(&t), [(6, 7)]);
        // An empty placeholder grows while typing.
        t.run(Command::DeleteBackward);
        t.run(Command::InsertText("abc".into()));
        t.run(Command::InsertTab);
        t.run(Command::PrevTabStop);
        assert_eq!(sel(&t), [(6, 9)]);
        // A completion without tab stops inside the snippet keeps it.
        t.run(Command::Move {
            movement: Movement::Right,
            extend: false,
        });
        t.run(completion(3, 0, "abcdef"));
        assert!(t.doc.in_snippet());
        t.run(Command::InsertTab);
        assert_eq!(sel(&t), [(14, 15)]);
        t.run(Command::InsertTab);
        assert_eq!(sel(&t), [(27, 27)]);
        assert!(!t.doc.in_snippet());

        // Moving out of the inserted text ends it; so does Esc.
        let mut t = T::new("\n");
        t.run(completion(0, 0, "g(${1:x})"));
        assert!(t.doc.in_snippet());
        t.mv(Movement::DocEnd, false);
        assert!(!t.doc.in_snippet());
        t.run(Command::SetCursor {
            pos: 0,
            extend: false,
        });
        t.run(completion(0, 0, "h(${1:x})"));
        t.run(Command::LeaveSnippet);
        assert!(!t.doc.in_snippet());
        assert_eq!(sel(&t), [(2, 3)]);
    }

    #[test]
    fn completion_replaces_after_the_cursor_too() {
        // InsertReplaceEdit "replace": the rest of the word goes.
        let mut t = T::new("enumxx.");
        t.run(Command::SetCursor {
            pos: 4,
            extend: false,
        });
        t.run(completion(4, 2, "enumerato"));
        assert_eq!(t.doc.rope().to_string(), "enumerato.");
        assert_eq!(sel(&t), [(9, 9)]);
    }
}
