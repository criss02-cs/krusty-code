//! Lo stato di un documento che appartiene a chi lo guarda: selezioni e tab
//! stop dello snippet. Lo stesso documento in due pannelli ha un testo e una
//! cronologia soli, ma due viste.

use std::sync::LazyLock;

use ropey::Rope;

use super::Document;
use crate::folding::{Folds, Rows};
use crate::selection::{Range, Selection};
use crate::transaction::{Assoc, Change, Transaction};

/// A pane of the workspace; a document has at most one view in each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct PaneId(pub(crate) u64);

#[derive(Debug, Clone)]
pub(super) struct View {
    pub selection: Selection,
    /// I tab stop dello snippet inserito per ultimo, finché ci si lavora.
    pub tab_stops: Option<TabStops>,
    /// Where the closing brackets and quotes inserted by the editor are,
    /// while the cursor is before them: typing one skips it.
    pub auto_closed: Vec<usize>,
    pub folds: Folds,
}

/// A cursor at the start: the view of a pane that never showed the document.
static START: LazyLock<View> = LazyLock::new(|| View {
    selection: Selection::point(0),
    tab_stops: None,
    auto_closed: Vec::new(),
    folds: Folds::default(),
});

impl Default for View {
    fn default() -> Self {
        START.clone()
    }
}

impl View {
    /// Forgets the closing brackets the cursors have left behind.
    pub fn sync_auto_closed(&mut self, rope: &Rope) {
        let ranges = self.selection.ranges();
        self.auto_closed.retain(|&p| {
            p < rope.len_chars()
                && ranges
                    .iter()
                    .any(|r| r.head <= p && rope.char_to_line(r.head) == rope.char_to_line(p))
        });
    }

    /// Follows an edit made elsewhere (another view, the disk, a rename).
    pub fn map(&mut self, txn: &Transaction) {
        self.selection = self.selection.map(txn);
        self.auto_closed.retain(|p| {
            let deleted = |c: &Change| c.at <= *p && *p < c.at + c.deleted.chars().count();
            !txn.changes().iter().any(deleted)
        });
        for p in &mut self.auto_closed {
            *p = txn.map_pos(*p, Assoc::After);
        }
        if let Some(t) = &mut self.tab_stops {
            t.map(txn);
        }
        self.folds.map(txn);
    }

    /// The selections leave what was just folded, for the end of the line
    /// that stays.
    pub fn leave_folds(&mut self) {
        let out = |pos| self.folds.around(pos).map_or(pos, |(line, _)| line);
        self.selection = self.selection.transform(|r| Range {
            anchor: out(r.anchor),
            head: out(r.head),
            horiz: r.horiz,
        });
    }

    /// Whatever hides a cursor opens.
    pub fn reveal_cursors(&mut self) {
        if !self.folds.is_empty() {
            for r in self.selection.ranges() {
                self.folds.reveal(r.head);
            }
        }
    }
}

/// The tab stops of an inserted snippet, kept in step with every edit.
#[derive(Debug, Clone)]
pub(super) struct TabStops {
    /// In tab order, each with its ranges at every cursor and the index of
    /// the primary's; the last is where the cursors end (`$0`).
    pub stops: Vec<(Vec<(usize, usize)>, usize)>,
    pub current: usize,
    /// The text inserted at each cursor: the snippet ends when the primary
    /// leaves it.
    pub extents: Vec<(usize, usize)>,
}

impl TabStops {
    pub fn map(&mut self, txn: &Transaction) {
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
    pub fn selection(&self, i: usize) -> Option<Selection> {
        let (ranges, primary) = self.stops.get(i)?;
        let ranges = ranges.iter().map(|&(s, e)| Range::new(s, e)).collect();
        Some(Selection::new(ranges, *primary))
    }
}

impl Document {
    /// The selection of `pane`'s view: a cursor at the start if the pane
    /// never did anything with the document.
    pub fn selection(&self, pane: PaneId) -> &Selection {
        &self.views.get(&pane).unwrap_or(&START).selection
    }

    /// Which lines `pane` shows, and where: some may be folded.
    pub fn rows(&self, pane: PaneId) -> Rows {
        let view = self.views.get(&pane).unwrap_or(&START);
        view.folds.rows(self.rope())
    }

    /// Inside a snippet: Tab goes to its next tab stop.
    pub fn in_snippet(&self, pane: PaneId) -> bool {
        self.views.get(&pane).is_some_and(|v| v.tab_stops.is_some())
    }

    /// `to` starts where `from` is (a split).
    pub(crate) fn copy_view(&mut self, from: PaneId, to: PaneId) {
        let view = self.views.get(&from).unwrap_or(&START);
        let copy = View {
            selection: view.selection.clone(),
            // Two views filling the same placeholders would fight.
            tab_stops: None,
            auto_closed: Vec::new(),
            folds: view.folds.clone(),
        };
        self.views.insert(to, copy);
    }

    /// The view `pane` had in the last session (the text may be shorter now).
    pub(crate) fn restore_view(&mut self, pane: PaneId, selection: &Selection) {
        let view = View {
            selection: selection.clamp(self.rope().len_chars()),
            ..View::default()
        };
        self.views.insert(pane, view);
    }

    /// The document moved to another pane with its tab.
    pub(crate) fn move_view(&mut self, from: PaneId, to: PaneId) {
        if let Some(view) = self.views.remove(&from) {
            self.views.insert(to, view);
        }
    }

    /// The pane no longer shows the document.
    pub(crate) fn remove_view(&mut self, pane: PaneId) {
        self.views.remove(&pane);
    }
}
