use ropey::Rope;
use serde::{Deserialize, Serialize};

/// Sostituisce `deleted` (che inizia all'offset `at`) con `inserted`.
/// Il testo cancellato è salvato per poter invertire la modifica.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub at: usize,
    pub deleted: String,
    pub inserted: String,
}

impl Change {
    fn deleted_len(&self) -> usize {
        self.deleted.chars().count()
    }

    fn inserted_len(&self) -> usize {
        self.inserted.chars().count()
    }
}

/// Dove finisce una posizione che cade esattamente su una modifica.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Assoc {
    /// Resta prima del testo inserito.
    Before,
    /// Va dopo il testo inserito.
    After,
}

/// Una transazione applicata a un documento, con il testo prima e dopo
/// (cloni O(1) del rope). La consumano syntax (`ByteEdit`), LSP
/// (`didChange`) e chi mappa posizioni (diagnostiche, cronologia).
#[derive(Debug, Clone)]
pub struct AppliedTxn {
    pub before: Rope,
    pub after: Rope,
    pub txn: Transaction,
}

/// Insieme atomico di modifiche. Le `Change` sono ordinate, disgiunte e
/// espresse nelle coordinate del documento *prima* della transazione.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transaction {
    changes: Vec<Change>,
}

impl Transaction {
    /// Builds a transaction replacing each `(from, to, text)` in `rope`.
    /// Ranges must be sorted; overlapping ranges are clipped to stay disjoint.
    pub fn replace(rope: &Rope, edits: impl IntoIterator<Item = (usize, usize, String)>) -> Self {
        let len = rope.len_chars();
        let mut changes: Vec<Change> = Vec::new();
        let mut min_from = 0;
        for (from, to, inserted) in edits {
            let from = from.clamp(min_from, len);
            let to = to.clamp(from, len);
            if from == to && inserted.is_empty() {
                continue;
            }
            changes.push(Change {
                at: from,
                deleted: rope.slice(from..to).to_string(),
                inserted,
            });
            min_from = to;
        }
        Self { changes }
    }

    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    pub fn apply(&self, rope: &mut Rope) {
        // Back to front, so earlier offsets stay valid.
        for c in self.changes.iter().rev() {
            rope.remove(c.at..c.at + c.deleted_len());
            rope.insert(c.at, &c.inserted);
        }
    }

    /// The transaction that undoes `self`, expressed in post-`self` coordinates.
    pub fn invert(&self) -> Self {
        let mut delta: isize = 0;
        let changes = self
            .changes
            .iter()
            .map(|c| {
                let at = c.at.saturating_add_signed(delta);
                delta += c.inserted_len() as isize - c.deleted_len() as isize;
                Change {
                    at,
                    deleted: c.inserted.clone(),
                    inserted: c.deleted.clone(),
                }
            })
            .collect();
        Self { changes }
    }

    /// Where the text inserted by each change is after the transaction, in
    /// the order of the changes.
    pub fn inserted_ranges(&self) -> Vec<(usize, usize)> {
        let mut delta: isize = 0;
        self.changes
            .iter()
            .map(|c| {
                let start = c.at.saturating_add_signed(delta);
                delta += c.inserted_len() as isize - c.deleted_len() as isize;
                (start, start + c.inserted_len())
            })
            .collect()
    }

    /// Maps a position from before the transaction to after it.
    ///
    /// Several changes may start at `pos` (pure insertions, possibly followed
    /// by a deletion): `Before` lands before all of them, `After` after every
    /// text inserted there.
    pub fn map_pos(&self, pos: usize, assoc: Assoc) -> usize {
        let mut delta: isize = 0;
        for c in &self.changes {
            if pos < c.at {
                break;
            }
            let (del, ins) = (c.deleted_len(), c.inserted_len());
            let end = c.at + del;
            // Past the change: also when `pos` is the end of deleted text.
            if pos > end || (pos == end && del > 0) {
                delta += ins as isize - del as isize;
                continue;
            }
            // `pos` is at the start of the change or inside the deleted text.
            let start = c.at.saturating_add_signed(delta);
            match assoc {
                Assoc::Before => return start,
                // A pure insertion: a later change may still start at `pos`.
                Assoc::After if del == 0 => delta += ins as isize,
                Assoc::After => return start + ins,
            }
        }
        pos.saturating_add_signed(delta)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(text: &str, edits: Vec<(usize, usize, &str)>) -> (Rope, Transaction) {
        let rope = Rope::from_str(text);
        let txn = Transaction::replace(
            &rope,
            edits.into_iter().map(|(a, b, s)| (a, b, s.to_owned())),
        );
        (rope, txn)
    }

    #[test]
    fn apply_and_invert_round_trip() {
        let original = "hello brave new world";
        let (mut rope, txn) = edit(original, vec![(0, 5, "HI"), (6, 11, ""), (16, 16, "big ")]);
        txn.apply(&mut rope);
        assert_eq!(rope.to_string(), "HI  new big world");
        txn.invert().apply(&mut rope);
        assert_eq!(rope.to_string(), original);
    }

    #[test]
    fn unicode_change() {
        let (mut rope, txn) = edit("ae\u{301}😀z", vec![(1, 4, "ü👍")]);
        txn.apply(&mut rope);
        assert_eq!(rope.to_string(), "aü👍z");
        txn.invert().apply(&mut rope);
        assert_eq!(rope.to_string(), "ae\u{301}😀z");
    }

    #[test]
    fn empty_and_noop_edits() {
        let (mut rope, txn) = edit("", vec![(0, 0, "")]);
        assert!(txn.is_empty());
        txn.apply(&mut rope);
        let (mut rope, txn) = edit("", vec![(0, 0, "x")]);
        txn.apply(&mut rope);
        assert_eq!(rope.to_string(), "x");
    }

    #[test]
    fn out_of_range_and_overlapping_are_clipped() {
        let (mut rope, txn) = edit("abcdef", vec![(1, 4, "X"), (2, 99, "Y")]);
        txn.apply(&mut rope);
        assert_eq!(rope.to_string(), "aXY");
        txn.invert().apply(&mut rope);
        assert_eq!(rope.to_string(), "abcdef");
    }

    #[test]
    fn map_positions() {
        // "0123456789": replace 2..4 with "abc", insert "Z" at 7.
        let (_, txn) = edit("0123456789", vec![(2, 4, "abc"), (7, 7, "Z")]);
        assert_eq!(txn.map_pos(1, Assoc::After), 1);
        assert_eq!(txn.map_pos(2, Assoc::Before), 2);
        assert_eq!(txn.map_pos(2, Assoc::After), 5);
        assert_eq!(txn.map_pos(3, Assoc::Before), 2);
        assert_eq!(txn.map_pos(4, Assoc::Before), 5);
        assert_eq!(txn.map_pos(5, Assoc::Before), 6);
        assert_eq!(txn.map_pos(7, Assoc::Before), 8);
        assert_eq!(txn.map_pos(7, Assoc::After), 9);
        assert_eq!(txn.map_pos(9, Assoc::After), 11);
        assert_eq!(txn.inserted_ranges(), vec![(2, 5), (8, 9)]);
    }

    #[test]
    fn map_several_changes_at_the_same_position() {
        // Deletion ending where an insertion starts: "ab|cd" -> "X|cd".
        let (mut rope, txn) = edit("abcd", vec![(0, 2, ""), (2, 2, "X")]);
        txn.apply(&mut rope);
        assert_eq!(rope.to_string(), "Xcd");
        assert_eq!(txn.map_pos(2, Assoc::Before), 0);
        assert_eq!(txn.map_pos(2, Assoc::After), 1);
        assert_eq!(txn.map_pos(1, Assoc::After), 0);

        // Two insertions and a deletion starting at 1.
        let (mut rope, txn) = edit("abcd", vec![(1, 1, "X"), (1, 1, "YZ"), (1, 3, "")]);
        txn.apply(&mut rope);
        assert_eq!(rope.to_string(), "aXYZd");
        assert_eq!(txn.map_pos(1, Assoc::Before), 1);
        assert_eq!(txn.map_pos(1, Assoc::After), 4);
        assert_eq!(txn.map_pos(3, Assoc::After), 4);
        assert_eq!(txn.map_pos(4, Assoc::Before), 5);
        txn.invert().apply(&mut rope);
        assert_eq!(rope.to_string(), "abcd");
    }

    #[test]
    fn map_through_emoji_on_one_line() {
        // Chars: 😀=1 char. Insert after each emoji of "😀😀".
        let (mut rope, txn) = edit("😀😀", vec![(1, 1, "a"), (2, 2, "b")]);
        txn.apply(&mut rope);
        assert_eq!(rope.to_string(), "😀a😀b");
        assert_eq!(txn.map_pos(1, Assoc::After), 2);
        assert_eq!(txn.map_pos(2, Assoc::After), 4);
        assert_eq!(txn.map_pos(2, Assoc::Before), 3);
    }
}
