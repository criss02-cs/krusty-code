mod disk;
mod lines;
#[cfg(test)]
mod lines_tests;
mod paste;
mod typing;
mod view;

use std::collections::{BTreeMap, VecDeque};
use std::io;
use std::path::PathBuf;
use std::time::Instant;

use ropey::Rope;

use crate::buffer::{Buffer, ContentHash};
use crate::command::{Command, Completion};
use crate::editing::{Editing, closing};
use crate::encoding::Encoding;
use crate::grapheme::{
    line_end, next_grapheme_boundary, pos_at_visual_col, prev_grapheme_boundary, visual_col,
};
use crate::history::{EditKind, History, SavedHistory};
use crate::indent::{Prefs, Settings};
use crate::line_ending::LineEnding;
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

/// Un buffer aperto con la sua cronologia e una vista per ogni pannello che
/// lo mostra. Ogni modifica del testo, da qualunque parte arrivi, sposta le
/// selezioni di tutte le viste (vedi `apply`).
#[derive(Debug, Clone)]
pub struct Document {
    buffer: Buffer,
    views: BTreeMap<PaneId, View>,
    /// The pane of the last command: typing in another one starts a new
    /// undo entry.
    last_pane: PaneId,
    history: History,
    saved_state: u64,
    /// The encoding was changed since the last save.
    converted: bool,
    log: Log,
    /// Rientro (Tab, snippet) e opzioni di formattazione: da `.editorconfig`
    /// o dal testo, all'apertura e a ogni "salva con nome".
    settings: Settings,
    /// Comments, brackets and quotes of its language.
    editing: Editing,
    /// The configured indentation (see `indent::Settings::for_file`).
    prefs: Prefs,
    /// The file was deleted on disk (see `check_disk`).
    deleted: bool,
}

pub use disk::DiskChange;
use typing::Insertion;
pub use view::PaneId;
use view::{TabStops, View};

impl Default for Document {
    fn default() -> Self {
        Self::from_buffer(Buffer::new())
    }
}

impl Document {
    pub fn from_buffer(buffer: Buffer) -> Self {
        Self {
            buffer,
            views: BTreeMap::new(),
            last_pane: PaneId::default(),
            history: History::default(),
            saved_state: 0,
            converted: false,
            log: Log::default(),
            settings: Settings::default(),
            editing: Editing::default(),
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
        doc.adopt_charset();
        Ok(doc)
    }

    /// A document from its backup copy: the changes are not saved, and no
    /// undo brings back the file. `text` is as it was in memory; `disk` is
    /// the [`Buffer::disk_hash`] of then, `encoding` that of the file.
    pub fn recovered(
        path: Option<PathBuf>,
        text: &str,
        line_ending: LineEnding,
        encoding: Encoding,
        disk: Option<u64>,
    ) -> Self {
        let mut doc = Self::from_buffer(Buffer::recovered(path, text, line_ending, disk));
        doc.settings = Settings::for_file(doc.buffer.path(), doc.rope(), &doc.prefs);
        doc.buffer.set_encoding(encoding);
        // No entry has this id.
        doc.saved_state = u64::MAX;
        doc
    }

    /// Its undo, to be given back to the same text by [`Self::restore_undo`].
    pub fn saved_undo(&self, max: usize) -> Option<SavedHistory> {
        self.history.saved(self.saved_state, max)
    }

    /// For a document just opened (or recovered) with the text of then.
    pub fn restore_undo(&mut self, saved: SavedHistory) {
        let modified = self.is_modified();
        let saved_state = saved.saved_state;
        self.history = History::restore(saved);
        self.saved_state = if modified {
            saved_state
        } else {
            self.history.state_id()
        };
    }

    /// Tells one text from another.
    pub fn text_hash(&self) -> u64 {
        let mut hash = ContentHash::new();
        for chunk in self.rope().chunks() {
            hash.write(chunk.as_bytes());
        }
        hash.finish()
    }

    /// The configured indentation: recomputes the settings with it.
    pub fn set_prefs(&mut self, prefs: Prefs) {
        self.prefs = prefs;
        self.settings = Settings::for_file(self.buffer.path(), self.rope(), &prefs);
    }

    pub fn set_editing(&mut self, editing: Editing) {
        self.editing = editing;
    }

    pub fn editing(&self) -> Editing {
        self.editing
    }

    pub fn settings(&self) -> Settings {
        self.settings
    }

    pub fn set_settings(&mut self, settings: Settings) {
        self.settings = settings;
    }

    /// The encoding of `.editorconfig`, for a file that does not say its own:
    /// a new one, or one that is the same in both. The others keep theirs.
    fn adopt_charset(&mut self) {
        let Some(charset) = self.settings.charset else {
            return;
        };
        let new = self.buffer.disk_hash().is_none();
        let same = charset == Encoding::Windows1252 && self.buffer.encoding() == Encoding::Utf8;
        let ascii = || self.rope().chunks().all(str::is_ascii);
        let fits = || self.rope().chunks().all(|c| charset.missing(c).is_none());
        if (new && fits()) || (same && ascii()) {
            self.buffer.set_encoding(charset);
        }
    }

    pub fn save(&mut self) -> io::Result<()> {
        if let Some(line_ending) = self.settings.line_ending {
            self.buffer.set_line_ending(line_ending);
        }
        self.buffer.save()?;
        self.mark_saved();
        Ok(())
    }

    /// Saves to `path` and binds the document to it (only if saving worked).
    pub fn save_as(&mut self, path: PathBuf) -> io::Result<()> {
        // Another name, maybe another `.editorconfig` section.
        let settings = Settings::for_file(Some(&path), self.rope(), &self.prefs);
        let before = (self.settings, self.buffer.line_ending());
        let encoding = self.buffer.encoding();
        self.settings = settings;
        self.adopt_charset();
        if let Some(line_ending) = settings.line_ending {
            self.buffer.set_line_ending(line_ending);
        }
        if let Err(e) = self.buffer.save_to(&path) {
            self.settings = before.0;
            self.buffer.set_line_ending(before.1);
            self.buffer.set_encoding(encoding);
            return Err(e);
        }
        self.buffer.set_path(path);
        self.mark_saved();
        Ok(())
    }

    fn mark_saved(&mut self) {
        self.deleted = false;
        self.converted = false;
        self.saved_state = self.history.state_id();
        // Typing after a save must not merge into the saved undo entry.
        self.history.break_group();
    }

    /// From the next save the file has this encoding: until then the document
    /// is modified. Not part of the undo, which is of the text.
    pub fn set_encoding(&mut self, encoding: Encoding) {
        if self.buffer.encoding() != encoding {
            self.buffer.set_encoding(encoding);
            self.converted = true;
        }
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

    /// Grows at every change of the text (one per transaction).
    pub fn revision(&self) -> u64 {
        self.log.revision
    }

    /// Where line `line` of the text at `revision` is now: what was drawn or
    /// computed for an older text (the scroll of a view, the changed lines)
    /// stays on its lines. Too old a revision: the line unchanged.
    pub fn map_line(&self, revision: u64, line: usize) -> usize {
        let mut line = line;
        for (r, a) in &self.log.recent {
            if *r > revision && line < a.before.len_lines() {
                let pos = a.txn.map_pos(a.before.line_to_char(line), Assoc::After);
                line = a.after.char_to_line(pos.min(a.after.len_chars()));
            }
        }
        line.min(self.rope().len_lines() - 1)
    }

    /// From now on every change of the text (edits, undo, redo) is recorded
    /// as an [`AppliedTxn`], in the order they apply, for
    /// [`Self::take_changes`].
    pub fn track_changes(&mut self) {
        self.log.changes.get_or_insert_with(Vec::new);
    }

    pub fn is_tracking_changes(&self) -> bool {
        self.log.changes.is_some()
    }

    /// The transactions applied since the last call (empty unless tracking).
    pub fn take_changes(&mut self) -> Vec<AppliedTxn> {
        self.log
            .changes
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    pub fn is_modified(&self) -> bool {
        self.converted || self.history.state_id() != self.saved_state
    }

    /// An empty buffer without a file that was never edited: opening a file
    /// can take its place.
    pub fn is_pristine(&self) -> bool {
        self.buffer.path().is_none() && self.rope().len_chars() == 0 && !self.history.can_undo()
    }

    /// Text of every range (empty for cursors), in document order.
    pub fn selected_texts(&self, pane: PaneId) -> Vec<String> {
        let rope = self.rope();
        self.selection(pane)
            .ranges()
            .iter()
            .map(|r| rope.slice(r.from()..r.to()).to_string())
            .collect()
    }

    /// Text for the clipboard: one line per range, or `None` if nothing is
    /// selected. Pasting it with as many cursors puts one line on each.
    pub fn copy_text(&self, pane: PaneId) -> Option<String> {
        let texts = self.selected_texts(pane);
        texts
            .iter()
            .any(|t| !t.is_empty())
            .then(|| texts.join("\n"))
    }

    /// Runs a command from the view of `pane`.
    pub fn execute(&mut self, pane: PaneId, cmd: Command, ctx: &Ctx) {
        if self.last_pane != pane {
            self.last_pane = pane;
            self.history.break_group();
        }
        // Out of the map while it works: `apply` maps the other views.
        let mut view = self.views.remove(&pane).unwrap_or_default();
        let v = &mut view;
        let keeps_snippet = matches!(
            cmd,
            Command::InsertTab | Command::BackTab | Command::Complete(_)
        ) || v.tab_stops.is_some()
            && matches!(
                cmd,
                Command::InsertText(_)
                    | Command::Paste(_)
                    | Command::DeleteBackward
                    | Command::DeleteForward
                    | Command::DeleteWord { .. }
                    | Command::DeleteToLineStart
                    | Command::Move { .. }
                    | Command::SetCursor { .. }
                    | Command::InsertNewline
                    | Command::DeleteSelection
                    | Command::ReplaceRanges(_)
            );
        if !keeps_snippet {
            v.tab_stops = None;
        }
        let everything = cmd == Command::SelectAll;
        self.run(v, cmd, ctx);
        v.sync_auto_closed(self.buffer.rope());
        if !everything {
            v.reveal_cursors();
        }
        // Leaving the inserted text ends the snippet.
        if let Some(t) = &v.tab_stops {
            let head = v.selection.primary().head;
            if !t.extents.iter().any(|&(s, e)| s <= head && head <= e) {
                v.tab_stops = None;
            }
        }
        self.views.insert(pane, view);
    }

    /// Edits that come from no view (a rename, the formatter, the file
    /// reloaded): `(from, to, text)` in chars, sorted, one undo entry.
    pub fn replace(&mut self, edits: Vec<(usize, usize, String)>, now: Instant) {
        // The undo entry needs a selection: that of the last view used.
        let pane = match self.views.keys().next() {
            Some(first) if !self.views.contains_key(&self.last_pane) => *first,
            _ => self.last_pane,
        };
        let known = self.views.remove(&pane);
        let keep = known.is_some();
        let mut view = known.unwrap_or_default();
        self.replace_ranges(&mut view, edits, now);
        if keep {
            self.views.insert(pane, view);
        }
    }

    fn run(&mut self, v: &mut View, cmd: Command, ctx: &Ctx) {
        match cmd {
            Command::Move { movement, extend } => {
                self.move_selection(v, movement, extend, ctx.page_lines)
            }
            Command::SetCursor { pos, extend } => self.set_cursor(v, pos, extend),
            Command::AddCursor { pos } => self.add_cursor(v, pos),
            Command::AddCursorVertical { down } => self.add_cursor_vertical(v, down),
            Command::SelectNextOccurrence => self.select_next_occurrence(v),
            Command::SelectAllOccurrences => self.select_all_occurrences(v),
            Command::SelectAll => {
                self.history.break_group();
                v.selection = Selection::single(Range::new(0, self.rope().len_chars()));
            }
            Command::SelectColumns { from, to } => self.select_columns(v, from, to),
            Command::SelectUnits { unit, origin, pos } => self.select_units(v, unit, origin, pos),
            Command::ReplaceRanges(edits) => self.replace_ranges(v, edits, ctx.now),
            Command::CollapseToPrimary => {
                self.history.break_group();
                v.selection = Selection::single(v.selection.primary());
            }
            Command::SetSelection(sel) => {
                self.history.break_group();
                v.selection = sel.clamp(self.rope().len_chars());
            }
            Command::InsertText(text) => self.type_text(v, &normalize_input(&text), ctx.now),
            Command::Paste(text) => self.paste(v, &normalize_input(&text), ctx.now),
            Command::PasteLines(text) => self.paste_lines(v, &normalize_input(&text), ctx.now),
            Command::InsertNewline => self.newline(v, ctx.now),
            Command::InsertTab if v.tab_stops.is_some() => self.tab_stop(v, true),
            Command::InsertTab if self.spans_lines(v) => self.indent_lines(v, true, ctx.now),
            Command::InsertTab => self.insert_tab(v, ctx.now),
            Command::BackTab if v.tab_stops.is_some() => self.tab_stop(v, false),
            Command::BackTab | Command::OutdentLines => self.indent_lines(v, false, ctx.now),
            Command::IndentLines => self.indent_lines(v, true, ctx.now),
            Command::ToggleComment => self.comment(v, None, ctx.now),
            Command::AddComment => self.comment(v, Some(true), ctx.now),
            Command::RemoveComment => self.comment(v, Some(false), ctx.now),
            Command::MoveLines { down } => self.move_lines(v, down, ctx.now),
            Command::DuplicateLines { down } => self.duplicate_lines(v, down, ctx.now),
            Command::DeleteLines => self.delete_lines(v, ctx.now),
            Command::LeaveSnippet => v.tab_stops = None,
            Command::ToggleFold { line } => {
                let rope = self.buffer.rope();
                if !v.folds.unfold(rope, line) {
                    v.folds.fold(rope, line);
                    v.leave_folds();
                }
            }
            Command::Fold | Command::Unfold | Command::ToggleFoldHere => {
                let rope = self.buffer.rope();
                for r in v.selection.ranges() {
                    let line = rope.char_to_line(r.head);
                    let opened = cmd != Command::Fold && v.folds.unfold(rope, line);
                    if !opened && cmd != Command::Unfold {
                        v.folds.fold_around(rope, line);
                    }
                }
                v.leave_folds();
            }
            Command::FoldAll => {
                v.folds.fold_all(self.buffer.rope());
                v.leave_folds();
            }
            Command::UnfoldAll => v.folds.clear(),
            Command::Complete(c) => self.complete(v, c, ctx.now),
            Command::DeleteBackward => self.delete(v, false, ctx.now),
            Command::DeleteForward => self.delete(v, true, ctx.now),
            Command::DeleteWord { forward } => self.delete_word(v, forward, ctx.now),
            Command::DeleteToLineStart => self.delete_to_line_start(v, ctx.now),
            Command::DeleteSelection => {
                self.edit(v, EditKind::Other, ctx.now, |_, _, r| {
                    (!r.is_empty()).then(|| (r.from(), r.to(), String::new()))
                });
            }
            Command::Undo | Command::Redo => {
                let Self {
                    buffer, log, views, ..
                } = self;
                let mut apply = |t: &Transaction| apply(buffer, log, views, v, t);
                let sel = if cmd == Command::Undo {
                    self.history.undo_with(&mut apply)
                } else {
                    self.history.redo_with(&mut apply)
                };
                // This view goes back to where the edit was made; the others
                // were mapped.
                if let Some(sel) = sel {
                    v.selection = sel.clamp(self.rope().len_chars());
                }
            }
        }
    }

    fn apply(&mut self, v: &mut View, txn: &Transaction) {
        apply(&mut self.buffer, &mut self.log, &mut self.views, v, txn);
    }

    fn move_selection(&mut self, v: &mut View, m: Movement, extend: bool, page_lines: usize) {
        self.history.break_group();
        let rope = self.buffer.rope();
        let rows = v.folds.rows(rope);
        let folds = &v.folds;
        v.selection = v.selection.transform(|r| {
            // Left/Right without Shift collapse a selection to its edge.
            if !extend && !r.is_empty() {
                match m {
                    Movement::Left => return Range::point(r.from()),
                    Movement::Right => return Range::point(r.to()),
                    _ => {}
                }
            }
            let horiz = if m.is_vertical() { r.horiz } else { None };
            let (head, horiz) = movement::move_head(rope, &rows, r.head, horiz, m, page_lines);
            // Over a folded block, not into it.
            let head = match (m, folds.around(head)) {
                (Movement::Left | Movement::WordLeft, Some((line, _))) => line,
                (Movement::Right | Movement::WordRight, Some((_, after))) => {
                    if after > rope.len_chars() {
                        r.head
                    } else {
                        after
                    }
                }
                _ => head,
            };
            Range {
                anchor: if extend { r.anchor } else { head },
                head,
                horiz,
            }
        });
    }

    fn set_cursor(&mut self, v: &mut View, pos: usize, extend: bool) {
        self.history.break_group();
        let pos = snap_to_grapheme(self.rope(), pos);
        let anchor = if extend {
            v.selection.primary().anchor
        } else {
            pos
        };
        v.selection = Selection::single(Range::new(anchor, pos));
    }

    fn add_cursor(&mut self, v: &mut View, pos: usize) {
        self.history.break_group();
        let pos = snap_to_grapheme(self.rope(), pos);
        let ranges = v.selection.ranges();
        // Alt+click on an existing cursor/selection removes it (not the last one).
        if ranges.len() > 1
            && let Some(i) = ranges.iter().position(|r| r.from() <= pos && pos <= r.to())
        {
            let mut rest = ranges.to_vec();
            rest.remove(i);
            let primary = rest.len() - 1;
            v.selection = Selection::new(rest, primary);
            return;
        }
        v.selection = v.selection.with_primary(Range::point(pos));
    }

    /// The rectangle between two corners, `(line, visual column)`: a range
    /// per line, a cursor if it has no width. The lines that end before it
    /// are left out.
    fn select_columns(&mut self, v: &mut View, from: (usize, usize), to: (usize, usize)) {
        self.history.break_group();
        let rope = self.rope();
        let last = rope.len_lines() - 1;
        let (first, end) = (from.0.min(last), to.0.min(last));
        let left = from.1.min(to.1);
        let rows = v.folds.rows(rope);
        let mut ranges: Vec<Range> = (first.min(end)..=first.max(end))
            .filter(|&line| !rows.is_hidden(line))
            .filter(|&line| left == 0 || visual_col(rope, line_end(rope, line)) >= left)
            .map(|line| {
                Range::new(
                    pos_at_visual_col(rope, line, from.1),
                    pos_at_visual_col(rope, line, to.1),
                )
            })
            .collect();
        // The view follows the mouse.
        let primary = if end >= first {
            ranges.len().saturating_sub(1)
        } else {
            0
        };
        if ranges.is_empty() {
            ranges.push(Range::point(line_end(rope, end)));
        }
        v.selection = Selection::new(ranges, primary);
    }

    fn add_cursor_vertical(&mut self, v: &mut View, down: bool) {
        self.history.break_group();
        let rope = self.buffer.rope();
        let ranges = v.selection.ranges();
        // Ranges are sorted: the first is the topmost, the last the bottommost.
        let edge = if down { ranges.last() } else { ranges.first() };
        let Some(&edge) = edge else { return };
        let rows = v.folds.rows(rope);
        let row = rows.row_of(rope.char_to_line(edge.head));
        if (!down && row == 0) || (down && row + 1 >= rows.count(rope.len_lines())) {
            return;
        }
        let m = if down { Movement::Down } else { Movement::Up };
        let (head, horiz) = movement::move_head(rope, &rows, edge.head, edge.horiz, m, 1);
        // The new cursor keeps the desired column: further steps stay aligned.
        v.selection = v.selection.with_primary(Range {
            anchor: head,
            head,
            horiz,
        });
    }

    /// The searcher for Ctrl+D/Ctrl+Shift+L: the primary's text, exact.
    fn occurrence_searcher(&self, v: &View) -> Option<Searcher> {
        let p = v.selection.primary();
        let text = self.rope().slice(p.from()..p.to()).to_string();
        if text.is_empty() {
            return None;
        }
        Searcher::new(SearchQuery::literal(text)).ok()
    }

    /// With a cursor, selects the word under it; returns false otherwise.
    fn select_word_under_primary(&mut self, v: &mut View) -> bool {
        let p = v.selection.primary();
        if !p.is_empty() {
            return false;
        }
        if let Some((from, to)) = movement::word_at(self.rope(), p.head) {
            let mut ranges = v.selection.ranges().to_vec();
            ranges[v.selection.primary_index()] = Range::new(from, to);
            v.selection = Selection::new(ranges, v.selection.primary_index());
        }
        true
    }

    fn select_next_occurrence(&mut self, v: &mut View) {
        self.history.break_group();
        if self.select_word_under_primary(v) {
            return;
        }
        let Some(searcher) = self.occurrence_searcher(v) else {
            return;
        };
        let rope = self.buffer.rope();
        let mut pos = v.selection.primary().to();
        // Skip occurrences already selected; at most one lap of the document.
        for _ in 0..=v.selection.ranges().len() {
            let Some((from, to)) = searcher.find_next(rope, pos, true) else {
                return;
            };
            let taken = v
                .selection
                .ranges()
                .iter()
                .any(|r| r.from() == from && r.to() == to);
            if !taken {
                v.selection = v.selection.with_primary(Range::new(from, to));
                return;
            }
            pos = to;
        }
    }

    fn select_all_occurrences(&mut self, v: &mut View) {
        self.history.break_group();
        self.select_word_under_primary(v);
        let Some(searcher) = self.occurrence_searcher(v) else {
            return;
        };
        let primary = v.selection.primary();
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
        v.selection = Selection::new(ranges, index);
    }

    /// An edit not tied to the cursors: the selection is mapped, not reset.
    fn replace_ranges(&mut self, v: &mut View, edits: Vec<(usize, usize, String)>, now: Instant) {
        let before = v.selection.clone();
        let txn = Transaction::replace(self.rope(), edits);
        if txn.is_empty() {
            return;
        }
        self.apply(v, &txn);
        v.selection = before.map(&txn);
        self.history.break_group();
        self.history
            .record(txn, before, v.selection.clone(), EditKind::Other, now);
    }

    fn paste(&mut self, v: &mut View, text: &str, now: Instant) {
        if text.is_empty() {
            return;
        }
        let n = v.selection.ranges().len();
        let mut lines: Vec<&str> = text.split('\n').collect();
        // Text copied from N lines may end with a newline: N + 1 pieces.
        if lines.len() == n + 1 && lines.last() == Some(&"") {
            lines.pop();
        }
        self.history.break_group();
        if n > 1 && lines.len() == n {
            self.edit(v, EditKind::Other, now, |_, i, r| {
                Some((r.from(), r.to(), lines[i].to_owned()))
            });
        } else {
            let (settings, editing) = (self.settings, self.editing);
            self.edit(v, EditKind::Other, now, |rope, _, r| {
                let adapted = paste::adapt(rope, r.from(), r.to(), text, &settings, &editing);
                let text = adapted.unwrap_or_else(|| text.to_owned());
                Some((r.from(), r.to(), text))
            });
        }
    }

    fn insert(&mut self, v: &mut View, text: &str, now: Instant) {
        if text.is_empty() {
            return;
        }
        // Replacing a selection is never merged with previous typing.
        if v.selection.ranges().iter().any(|r| !r.is_empty()) {
            self.history.break_group();
        }
        self.edit(v, EditKind::Insert, now, |_, _, r| {
            Some((r.from(), r.to(), text.to_owned()))
        });
        // Spaces and newlines close the current typing group.
        if text.chars().all(char::is_whitespace) {
            self.history.break_group();
        }
    }

    /// Tab indents the lines instead of replacing them.
    fn spans_lines(&self, v: &View) -> bool {
        let line = |pos| self.rope().char_to_line(pos);
        let ranges = v.selection.ranges();
        ranges.iter().any(|r| line(r.from()) != line(r.to()))
    }

    /// Tab: the document's indentation, up to the next level (spaces) or a
    /// tab, at every cursor; a selection is replaced.
    fn insert_tab(&mut self, v: &mut View, now: Instant) {
        if v.selection.ranges().iter().any(|r| !r.is_empty()) {
            self.history.break_group();
        }
        let indent = self.settings.indent;
        self.edit(v, EditKind::Insert, now, |rope, _, r| {
            let text = indent.tab_text(visual_col(rope, r.from()));
            Some((r.from(), r.to(), text))
        });
        self.history.break_group();
    }

    fn delete(&mut self, v: &mut View, forward: bool, now: Instant) {
        let closers = v.auto_closed.clone();
        self.delete_with(v, now, |rope, head| {
            if forward {
                return (head, next_grapheme_boundary(rope.slice(..), head));
            }
            // An empty pair inserted by the editor goes whole.
            let pair = head > 0 && closers.contains(&head) && {
                let open = rope.char(head - 1);
                rope.get_char(head) == Some(closing(open).unwrap_or(open))
            };
            let from = prev_grapheme_boundary(rope.slice(..), head);
            (from, head + usize::from(pair))
        });
    }

    /// Inserts a completion at every range: one transaction with the extra
    /// edits, the cursors on the snippet's first tab stop (or its end).
    fn complete(&mut self, v: &mut View, c: Completion, now: Instant) {
        self.history.break_group();
        let before = v.selection.clone();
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
            self.apply(v, &txn);
            v.tab_stops = Some(tab_stops);
        } else {
            // Completing inside a snippet's placeholder keeps that snippet.
            self.apply(v, &txn);
        }
        v.selection = selection;
        self.history
            .record(txn, before, v.selection.clone(), EditKind::Other, now);
        self.history.break_group();
    }

    /// Tab / Shift+Tab in a snippet: the next (previous) tab stop. The last
    /// one ends the snippet.
    fn tab_stop(&mut self, v: &mut View, forward: bool) {
        self.history.break_group();
        let Some(t) = &mut v.tab_stops else {
            return;
        };
        t.current = if forward {
            t.current + 1
        } else {
            t.current.saturating_sub(1)
        };
        let last = t.current + 1 >= t.stops.len();
        if let Some(sel) = t.selection(t.current) {
            v.selection = sel.clamp(self.buffer.rope().len_chars());
        }
        if last {
            v.tab_stops = None;
        }
    }

    /// [`Self::edit_at`] with every cursor after its replacement.
    fn edit(
        &mut self,
        v: &mut View,
        kind: EditKind,
        now: Instant,
        f: impl Fn(&Rope, usize, &Range) -> Option<(usize, usize, String)>,
    ) {
        self.edit_at(v, kind, now, |rope, i, r| {
            f(rope, i, r).map(|(from, to, text)| Insertion {
                from,
                to,
                text,
                back: 0,
            })
        });
    }
}

/// What changed in the text, for those who follow it.
#[derive(Debug, Clone, Default)]
struct Log {
    /// Incrementata a ogni transazione (per le cache della UI).
    revision: u64,
    /// Transazioni applicate non ancora lette con `take_changes`; `None`
    /// se nessuno le segue (vedi `track_changes`).
    changes: Option<Vec<AppliedTxn>>,
    /// The last ones, with the revision each led to (see `map_line`).
    recent: VecDeque<(u64, AppliedTxn)>,
}

/// Enough for what can happen between two frames, or during a diff.
const MAX_RECENT: usize = 64;

/// The only place where the text changes: applies `txn`, records it and maps
/// every view through it: `v`, the one at work (which then sets its own
/// selection), and the others.
fn apply(
    buffer: &mut Buffer,
    log: &mut Log,
    views: &mut BTreeMap<PaneId, View>,
    v: &mut View,
    txn: &Transaction,
) {
    for view in views.values_mut().chain([v]) {
        view.map(txn);
    }
    let before = buffer.rope().clone();
    txn.apply(buffer.rope_mut());
    let applied = AppliedTxn {
        before,
        after: buffer.rope().clone(),
        txn: txn.clone(),
    };
    log.revision += 1;
    if let Some(changes) = &mut log.changes {
        changes.push(applied.clone());
    }
    log.recent.push_back((log.revision, applied));
    if log.recent.len() > MAX_RECENT {
        log.recent.pop_front();
    }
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

    const PANE: PaneId = PaneId(1);
    const OTHER: PaneId = PaneId(2);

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
                PANE,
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
            self.doc.selection(PANE).primary().head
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
        assert_eq!(t.doc.copy_text(PANE).unwrap_or_default(), "hello");
        t.typ("bye");
        assert_eq!(t.text(), "bye world");
        t.run(Command::Undo);
        assert_eq!(t.text(), "hello world");
        assert_eq!(t.doc.selection(PANE).primary(), Range::new(0, 5));
    }

    #[test]
    fn shift_selection_and_collapse() {
        let mut t = T::new("abcdef");
        t.mv(Movement::Right, false)
            .mv(Movement::Right, true)
            .mv(Movement::Right, true);
        assert_eq!(t.doc.selection(PANE).primary(), Range::new(1, 3));
        t.mv(Movement::Left, false);
        assert_eq!(t.doc.selection(PANE).primary(), Range::point(1));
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
        assert_eq!(t.doc.selection(PANE).primary(), Range::new(1, 4));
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
        assert_eq!(t.doc.copy_text(PANE).unwrap_or_default(), "two");
        t.run(Command::DeleteSelection);
        assert_eq!(t.text(), "one ");
        t.run(Command::DeleteSelection);
        assert_eq!(t.text(), "one ");
    }

    #[test]
    fn multiple_cursors_edit_together() {
        // The UI has a single cursor in M1, but the model supports many.
        let mut t = T::new("ab\ncd");
        set_sel(&mut t, vec![Range::point(1), Range::point(4)], 0);
        t.typ("X");
        assert_eq!(t.text(), "aXb\ncXd");
        assert_eq!(
            t.doc.selection(PANE).ranges(),
            &[Range::point(2), Range::point(6)]
        );
        t.run(Command::DeleteBackward);
        assert_eq!(t.text(), "ab\ncd");
        t.run(Command::Undo);
        assert_eq!(t.text(), "aXb\ncXd");
    }

    fn set_sel(t: &mut T, ranges: Vec<Range>, primary: usize) {
        t.run(Command::SetSelection(Selection::new(ranges, primary)));
    }

    #[test]
    fn cursors_on_the_same_line() {
        let mut t = T::new("abc");
        set_sel(&mut t, (0..=3).map(Range::point).collect(), 3);
        t.typ("é😀");
        assert_eq!(t.text(), "é😀aé😀bé😀cé😀");
        let heads: Vec<usize> = t
            .doc
            .selection(PANE)
            .ranges()
            .iter()
            .map(|r| r.head)
            .collect();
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
        assert_eq!(t.doc.selection(PANE).ranges(), &[Range::point(0)]);
        // Delete forward on two cursors whose graphemes touch.
        let mut t = T::new("abcd");
        set_sel(&mut t, vec![Range::point(1), Range::point(2)], 0);
        t.run(Command::DeleteForward);
        assert_eq!(t.text(), "ad");
        assert_eq!(t.doc.selection(PANE).ranges(), &[Range::point(1)]);
    }

    #[test]
    fn selections_merge_after_movement() {
        // "ab cd": selections growing word by word end up touching, then merge.
        let mut t = T::new("ab cd ef");
        set_sel(&mut t, vec![Range::point(0), Range::point(3)], 0);
        t.mv(Movement::WordRight, true);
        assert_eq!(
            t.doc.selection(PANE).ranges(),
            &[Range::new(0, 2), Range::new(3, 5)]
        );
        t.mv(Movement::Right, true);
        assert_eq!(t.doc.selection(PANE).ranges(), &[Range::new(0, 6)]);
    }

    #[test]
    fn multi_cursor_undo_restores_selections() {
        let mut t = T::new("one\ntwo\nthree");
        let before = vec![Range::new(0, 3), Range::point(5), Range::new(13, 8)];
        set_sel(&mut t, before.clone(), 2);
        let sel_before = t.doc.selection(PANE).clone();
        t.typ("X");
        assert_eq!(t.text(), "X\ntXwo\nX");
        t.typ("Y");
        assert_eq!(t.text(), "XY\ntXYwo\nXY");
        t.run(Command::Undo);
        assert_eq!(t.text(), "one\ntwo\nthree");
        assert_eq!(t.doc.selection(PANE), &sel_before);
        assert_eq!(t.doc.selection(PANE).primary(), Range::new(13, 8));
        t.run(Command::Redo);
        assert_eq!(t.text(), "XY\ntXYwo\nXY");
        assert_eq!(t.doc.selection(PANE).ranges().len(), 3);
    }

    fn ranges(t: &T) -> Vec<Range> {
        t.doc.selection(PANE).ranges().to_vec()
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
    fn a_rectangle_of_columns() {
        let mut t = T::new("abcdef\nab\n\tcd\nabc\n");
        let corners = |t: &mut T, from, to| {
            t.run(Command::SelectColumns { from, to });
            ranges(t)
                .iter()
                .map(|r| (r.anchor, r.head))
                .collect::<Vec<_>>()
        };
        // The tab is 4 columns wide; "ab" is too short.
        assert_eq!(
            corners(&mut t, (0, 3), (3, 5)),
            [(3, 5), (10, 12), (17, 17)]
        );
        assert_eq!(t.head(), 17);
        // Upwards and to the left: the heads on the left, the primary above.
        assert_eq!(corners(&mut t, (1, 2), (0, 1)), [(2, 1), (9, 8)]);
        assert_eq!(t.head(), 1);
        // Without width: cursors, also on empty lines at column 0.
        assert_eq!(corners(&mut t, (3, 0), (9, 0)), [(14, 14), (18, 18)]);
        assert_eq!(corners(&mut t, (1, 9), (1, 9)), [(9, 9)]);
    }

    #[test]
    fn the_undo_survives_a_restart() {
        let mut t = T::new("a");
        t.mv(Movement::DocEnd, false).typ("b");
        t.run(Command::InsertNewline).typ("c");
        let old = &t.doc;
        let reopen = |max| {
            let mut doc = Document::recovered(
                None,
                &old.rope().to_string(),
                LineEnding::Lf,
                Encoding::Utf8,
                None,
            );
            assert_eq!(doc.text_hash(), old.text_hash());
            doc.restore_undo(old.saved_undo(max).unwrap());
            doc
        };
        let mut doc = reopen(1000);
        assert!(doc.is_modified());
        let ctx = Ctx {
            page_lines: 10,
            now: Instant::now(),
        };
        while doc.history.can_undo() {
            assert!(doc.is_modified());
            doc.execute(PANE, Command::Undo, &ctx);
        }
        assert_eq!(doc.rope().to_string(), "a");
        assert!(!doc.is_modified());
        doc.execute(PANE, Command::Redo, &ctx);
        assert!(doc.is_modified());
        // Cut short, the text of the file cannot be reached any more.
        let mut doc = reopen(1);
        doc.execute(PANE, Command::Undo, &ctx);
        assert!(!doc.history.can_undo() && doc.is_modified());
        assert_ne!(doc.rope().to_string(), "a");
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
        assert_eq!(t.doc.copy_text(PANE).as_deref(), Some("one\n\nthree"));
        set_sel(&mut t, vec![Range::point(0), Range::point(5)], 0);
        assert_eq!(t.doc.copy_text(PANE), None);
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
        assert_eq!(t.doc.selection(PANE).primary(), Range::new(16, 19));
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
        assert_eq!(t.doc.selection(PANE).primary(), Range::new(0, 2));
    }

    #[test]
    fn select_all_occurrences() {
        let mut t = T::new("città, Città, città");
        t.run(Command::SelectAllOccurrences);
        // Exact case: "Città" is left out; the primary stays on the first word.
        assert_eq!(ranges(&t), [Range::new(0, 5), Range::new(14, 19)]);
        assert_eq!(t.doc.selection(PANE).primary(), Range::new(0, 5));
        // Also of a selection on several lines.
        let mut t = T::new("a\nb a\nb");
        set_sel(&mut t, vec![Range::new(0, 3)], 0);
        t.run(Command::SelectAllOccurrences);
        assert_eq!(ranges(&t), [Range::new(0, 3), Range::new(4, 7)]);
    }

    #[test]
    fn replace_all_with_groups_is_one_undo() {
        let text = "let a = 1;\nlet bb = 22; // 😀 let c = 3;\nlet = 4;";
        let mut t = T::new(text);
        let end = text.chars().count();
        set_sel(&mut t, vec![Range::new(4, 5), Range::point(end)], 0);
        let sel_before = t.doc.selection(PANE).clone();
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
        assert_eq!(t.doc.selection(PANE).primary(), Range::point(16));
        t.run(Command::Undo);
        assert_eq!(t.text(), text);
        assert_eq!(t.doc.selection(PANE), &sel_before);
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
        assert_eq!(t.doc.selection(PANE).primary(), Range::new(14, 16));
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
            .selection(PANE)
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
        assert!(!t.doc.in_snippet(PANE));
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
        assert_eq!(t.doc.selection(PANE).primary_index(), 1);
        assert!(t.doc.in_snippet(PANE));
        // Typing replaces all placeholders, Tab goes to $0 and ends.
        t.run(Command::InsertText("bb".into()));
        t.run(Command::InsertTab);
        assert_eq!(
            t.doc.rope().to_string(),
            "esempio(bb)\nesempio(bb)\nxesempio(bb)\n"
        );
        assert_eq!(sel(&t), [(11, 11), (23, 23), (36, 36)]);
        assert!(!t.doc.in_snippet(PANE));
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
        t.run(Command::BackTab);
        assert_eq!(sel(&t), [(6, 7)]);
        // An empty placeholder grows while typing.
        t.run(Command::DeleteBackward);
        t.run(Command::InsertText("abc".into()));
        t.run(Command::InsertTab);
        t.run(Command::BackTab);
        assert_eq!(sel(&t), [(6, 9)]);
        // A completion without tab stops inside the snippet keeps it.
        t.run(Command::Move {
            movement: Movement::Right,
            extend: false,
        });
        t.run(completion(3, 0, "abcdef"));
        assert!(t.doc.in_snippet(PANE));
        t.run(Command::InsertTab);
        assert_eq!(sel(&t), [(14, 15)]);
        t.run(Command::InsertTab);
        assert_eq!(sel(&t), [(27, 27)]);
        assert!(!t.doc.in_snippet(PANE));

        // Moving out of the inserted text ends it; so does Esc.
        let mut t = T::new("\n");
        t.run(completion(0, 0, "g(${1:x})"));
        assert!(t.doc.in_snippet(PANE));
        t.mv(Movement::DocEnd, false);
        assert!(!t.doc.in_snippet(PANE));
        t.run(Command::SetCursor {
            pos: 0,
            extend: false,
        });
        t.run(completion(0, 0, "h(${1:x})"));
        t.run(Command::LeaveSnippet);
        assert!(!t.doc.in_snippet(PANE));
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

    fn go(t: &mut T, pane: PaneId, cmd: Command) {
        let ctx = Ctx {
            page_lines: 10,
            now: t.now,
        };
        t.doc.execute(pane, cmd, &ctx);
    }

    #[test]
    fn every_edit_moves_the_other_views() {
        let mut t = T::new("aa bb cc");
        let sel = Selection::new(vec![Range::new(3, 5), Range::point(8)], 0);
        go(&mut t, OTHER, Command::SetSelection(sel.clone()));
        let other = |t: &T| t.doc.selection(OTHER).clone();
        // Typing, an edit of no view, undo and redo.
        t.typ("x");
        assert_eq!(other(&t).ranges(), [Range::new(4, 6), Range::point(9)]);
        t.doc.replace(vec![(0, 1, "yyy".into())], t.now);
        assert_eq!(other(&t).ranges(), [Range::new(6, 8), Range::point(11)]);
        t.run(Command::Undo).run(Command::Undo);
        assert_eq!((t.text().as_str(), other(&t)), ("aa bb cc", sel));
        t.run(Command::Redo);
        assert_eq!(other(&t).ranges(), [Range::new(4, 6), Range::point(9)]);
        // The text it selects is deleted: it becomes a cursor.
        t.doc.replace(vec![(3, 7, String::new())], t.now);
        assert_eq!(other(&t).primary(), Range::point(3));
    }

    #[test]
    fn a_snippet_survives_edits_in_another_view() {
        let mut t = T::new("\n\n");
        t.run(Command::SetCursor {
            pos: 1,
            extend: false,
        });
        t.run(completion(0, 0, "f(${1:x}, ${2:y})"));
        go(&mut t, OTHER, Command::InsertText("// nota".into()));
        assert!(t.doc.in_snippet(PANE));
        t.run(Command::InsertTab);
        assert_eq!(t.doc.copy_text(PANE).as_deref(), Some("y"));
    }

    #[test]
    fn lines_follow_the_text() {
        let mut t = T::new("a\nb\nc\nd\n");
        let before = t.doc.revision();
        t.run(Command::InsertText("x\ny\n".into()));
        assert_eq!(t.doc.map_line(before, 2), 4);
        // "x", "y" and "a" go: "c" is the second line.
        t.doc.replace(vec![(0, 6, String::new())], t.now);
        assert_eq!(t.text(), "b\nc\nd\n");
        assert_eq!(t.doc.map_line(before, 2), 1);
        assert_eq!(t.doc.map_line(t.doc.revision(), 1), 1);
        t.run(Command::Undo).run(Command::Undo);
        assert_eq!(t.doc.map_line(t.doc.revision() - 2, 0), 1);
    }
}
