use std::time::{Duration, Instant};

use ropey::Rope;
use serde::{Deserialize, Serialize};

use crate::selection::Selection;
use crate::transaction::Transaction;

/// Pausa oltre la quale due modifiche dello stesso tipo non si raggruppano.
pub const GROUP_TIMEOUT: Duration = Duration::from_secs(1);

/// Tipo di modifica, per decidere il raggruppamento nell'undo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditKind {
    /// Digitazione: si raggruppa con la precedente.
    Insert,
    /// Backspace/Canc ripetuti: si raggruppano tra loro.
    Delete,
    /// Tutto il resto (incolla, taglia, ...): sempre una voce a sé.
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Entry {
    /// Applicate in ordine; l'undo applica le inverse in ordine inverso.
    /// Tenerle separate evita di dover comporre transazioni.
    txns: Vec<Transaction>,
    sel_before: Selection,
    sel_after: Selection,
    id: u64,
}

impl Entry {
    fn bytes(&self) -> usize {
        let changes = self.txns.iter().flat_map(Transaction::changes);
        changes.map(|c| c.deleted.len() + c.inserted.len()).sum()
    }
}

/// The undo of a document, to go on after a restart. Only for the same text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedHistory {
    undo: Vec<Entry>,
    redo: Vec<Entry>,
    next_id: u64,
    /// The state (`History::state_id`) that is in the file.
    pub(crate) saved_state: u64,
}

/// Undo/redo come due stack di transazioni (mai copie del testo).
#[derive(Debug, Clone, Default)]
pub struct History {
    undo: Vec<Entry>,
    redo: Vec<Entry>,
    last_kind: Option<EditKind>,
    last_edit: Option<Instant>,
    next_id: u64,
}

impl History {
    /// Records `txn`, already applied to the text.
    pub fn record(
        &mut self,
        txn: Transaction,
        sel_before: Selection,
        sel_after: Selection,
        kind: EditKind,
        now: Instant,
    ) {
        if txn.is_empty() {
            return;
        }
        self.redo.clear();
        self.next_id += 1;
        let id = self.next_id;

        let groups = kind != EditKind::Other
            && self.last_kind == Some(kind)
            && self
                .last_edit
                .is_some_and(|t| now.saturating_duration_since(t) < GROUP_TIMEOUT);
        match self.undo.last_mut() {
            Some(entry) if groups => {
                entry.txns.push(txn);
                entry.sel_after = sel_after;
                // A fresh id: the merged entry is a different text state.
                entry.id = id;
            }
            _ => self.undo.push(Entry {
                txns: vec![txn],
                sel_before,
                sel_after,
                id,
            }),
        }
        self.last_kind = Some(kind);
        self.last_edit = Some(now);
    }

    /// The next edit starts a new undo entry.
    pub fn break_group(&mut self) {
        self.last_kind = None;
    }

    /// Reverts the last entry; returns the selection to restore.
    pub fn undo(&mut self, rope: &mut Rope) -> Option<Selection> {
        self.undo_with(|txn| txn.apply(rope))
    }

    /// Like [`Self::undo`], with `apply` called on each transaction to apply
    /// (the inverses, in reverse order).
    pub fn undo_with(&mut self, mut apply: impl FnMut(&Transaction)) -> Option<Selection> {
        let entry = self.undo.pop()?;
        for txn in entry.txns.iter().rev() {
            apply(&txn.invert());
        }
        let sel = entry.sel_before.clone();
        self.redo.push(entry);
        self.break_group();
        Some(sel)
    }

    /// Re-applies the last undone entry; returns the selection to restore.
    pub fn redo(&mut self, rope: &mut Rope) -> Option<Selection> {
        self.redo_with(|txn| txn.apply(rope))
    }

    /// Like [`Self::redo`], with `apply` called on each transaction to apply.
    pub fn redo_with(&mut self, mut apply: impl FnMut(&Transaction)) -> Option<Selection> {
        let entry = self.redo.pop()?;
        for txn in &entry.txns {
            apply(txn);
        }
        let sel = entry.sel_after.clone();
        self.undo.push(entry);
        self.break_group();
        Some(sel)
    }

    /// Identifies the current text state (0 = as loaded). Used for the
    /// "modified" flag: undoing back to the saved state clears it.
    pub fn state_id(&self) -> u64 {
        self.undo.last().map_or(0, |e| e.id)
    }

    /// What to keep of it, up to `max` bytes of text: the steps closest to
    /// now. `None`: there is nothing.
    pub fn saved(&self, saved_state: u64, max: usize) -> Option<SavedHistory> {
        if self.undo.is_empty() && self.redo.is_empty() {
            return None;
        }
        let mut left = max;
        let mut closest = |entries: &[Entry]| {
            let fits = entries.iter().rev().take_while(|e| {
                let bytes = e.bytes();
                let fits = bytes <= left;
                left = if fits { left - bytes } else { 0 };
                fits
            });
            entries.len() - fits.count()
        };
        let (undo, redo) = (closest(&self.undo), closest(&self.redo));
        // Below the oldest step kept the state is 0, whatever it was.
        let bottom = undo.checked_sub(1).map_or(0, |i| self.undo[i].id);
        let (undo, redo) = (&self.undo[undo..], &self.redo[redo..]);
        let saved_state = if saved_state == bottom {
            0
        } else if undo.iter().chain(redo).any(|e| e.id == saved_state) {
            saved_state
        } else {
            u64::MAX
        };
        Some(SavedHistory {
            undo: undo.to_vec(),
            redo: redo.to_vec(),
            next_id: self.next_id,
            saved_state,
        })
    }

    pub fn restore(saved: SavedHistory) -> Self {
        Self {
            undo: saved.undo,
            redo: saved.redo,
            next_id: saved.next_id,
            ..Self::default()
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn insert(rope: &mut Rope, at: usize, s: &str) -> Transaction {
        let txn = Transaction::replace(rope, [(at, at, s.to_owned())]);
        txn.apply(rope);
        txn
    }

    #[test]
    fn groups_fast_typing_and_splits_on_pause() {
        let t0 = Instant::now();
        let mut rope = Rope::new();
        let mut h = History::default();
        let sel = Selection::point(0);
        for (i, c) in ["a", "b", "c"].iter().enumerate() {
            let txn = insert(&mut rope, i, c);
            h.record(
                txn,
                sel.clone(),
                sel.clone(),
                EditKind::Insert,
                t0 + Duration::from_millis(100 * i as u64),
            );
        }
        // Pause > 1s: new group.
        let txn = insert(&mut rope, 3, "d");
        h.record(
            txn,
            sel.clone(),
            sel.clone(),
            EditKind::Insert,
            t0 + Duration::from_secs(3),
        );
        assert_eq!(rope.to_string(), "abcd");

        h.undo(&mut rope);
        assert_eq!(rope.to_string(), "abc");
        h.undo(&mut rope);
        assert_eq!(rope.to_string(), "");
        assert!(h.undo(&mut rope).is_none());

        h.redo(&mut rope);
        assert_eq!(rope.to_string(), "abc");
        h.redo(&mut rope);
        assert_eq!(rope.to_string(), "abcd");
        assert!(h.redo(&mut rope).is_none());
    }

    #[test]
    fn break_group_and_kind_change_split() {
        let t = Instant::now();
        let mut rope = Rope::new();
        let mut h = History::default();
        let sel = Selection::point(0);
        let txn = insert(&mut rope, 0, "a");
        h.record(txn, sel.clone(), sel.clone(), EditKind::Insert, t);
        h.break_group();
        let txn = insert(&mut rope, 1, "b");
        h.record(txn, sel.clone(), sel.clone(), EditKind::Insert, t);
        let txn = Transaction::replace(&rope, [(1, 2, String::new())]);
        txn.apply(&mut rope);
        h.record(txn, sel.clone(), sel.clone(), EditKind::Delete, t);

        assert_eq!(rope.to_string(), "a");
        h.undo(&mut rope);
        assert_eq!(rope.to_string(), "ab");
        h.undo(&mut rope);
        assert_eq!(rope.to_string(), "a");
    }

    #[test]
    fn new_edit_clears_redo() {
        let t = Instant::now();
        let mut rope = Rope::new();
        let mut h = History::default();
        let sel = Selection::point(0);
        let txn = insert(&mut rope, 0, "a");
        h.record(txn, sel.clone(), sel.clone(), EditKind::Other, t);
        h.undo(&mut rope);
        assert!(h.can_redo());
        let txn = insert(&mut rope, 0, "b");
        h.record(txn, sel.clone(), sel, EditKind::Other, t);
        assert!(!h.can_redo());
    }

    #[test]
    fn state_ids_track_text_states() {
        let t = Instant::now();
        let mut rope = Rope::new();
        let mut h = History::default();
        let sel = Selection::point(0);
        assert_eq!(h.state_id(), 0);
        let txn = insert(&mut rope, 0, "a");
        h.record(txn, sel.clone(), sel.clone(), EditKind::Insert, t);
        let saved = h.state_id();
        // Merged into the same entry, but the state still changes.
        let txn = insert(&mut rope, 1, "b");
        h.record(txn, sel.clone(), sel, EditKind::Insert, t);
        assert_ne!(h.state_id(), saved);
        h.undo(&mut rope);
        assert_eq!(h.state_id(), 0);
    }
}
