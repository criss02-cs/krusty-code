use serde::{Deserialize, Serialize};

use crate::transaction::{Assoc, Transaction};

/// Un intervallo selezionato. `head` è la posizione del cursore, `anchor`
/// l'estremo fisso; se coincidono è un semplice cursore. Offset in char.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Range {
    pub anchor: usize,
    pub head: usize,
    /// Colonna visiva "desiderata" conservata dai movimenti verticali.
    pub horiz: Option<usize>,
}

impl Range {
    pub fn new(anchor: usize, head: usize) -> Self {
        Self {
            anchor,
            head,
            horiz: None,
        }
    }

    pub fn point(pos: usize) -> Self {
        Self::new(pos, pos)
    }

    pub fn from(&self) -> usize {
        self.anchor.min(self.head)
    }

    pub fn to(&self) -> usize {
        self.anchor.max(self.head)
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    /// Overlapping or touching ranges (and cursors in the same spot) merge.
    fn overlaps(&self, other: &Range) -> bool {
        self.from() <= other.to() && other.from() <= self.to()
    }

    /// Maps the range through `txn`. The edges stay inside the selected text:
    /// text inserted right at an edge does not extend the selection.
    pub fn map(&self, txn: &Transaction) -> Range {
        if self.is_empty() {
            return Range::point(txn.map_pos(self.head, Assoc::After));
        }
        let from = txn.map_pos(self.from(), Assoc::After);
        let to = txn.map_pos(self.to(), Assoc::Before).max(from);
        if self.anchor <= self.head {
            Range::new(from, to)
        } else {
            Range::new(to, from)
        }
    }

    fn merge(self, other: Range) -> Range {
        let from = self.from().min(other.from());
        let to = self.to().max(other.to());
        if self.anchor <= self.head {
            Range::new(from, to)
        } else {
            Range::new(to, from)
        }
    }
}

/// Insieme di range ordinati e disgiunti, con un indice di quello primario.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    ranges: Vec<Range>,
    primary: usize,
}

impl Selection {
    pub fn point(pos: usize) -> Self {
        Self::single(Range::point(pos))
    }

    pub fn single(range: Range) -> Self {
        Self {
            ranges: vec![range],
            primary: 0,
        }
    }

    /// Builds a normalized selection: sorted, overlapping ranges merged.
    /// An empty `ranges` becomes a cursor at 0.
    pub fn new(ranges: Vec<Range>, primary: usize) -> Self {
        if ranges.is_empty() {
            return Self::point(0);
        }
        let primary = primary.min(ranges.len() - 1);
        let primary_range = ranges[primary];
        let mut indexed: Vec<(usize, Range)> = ranges.into_iter().enumerate().collect();
        indexed.sort_by_key(|(_, r)| (r.from(), r.to()));

        let mut out: Vec<Range> = Vec::with_capacity(indexed.len());
        let mut new_primary = 0;
        for (i, range) in indexed {
            match out.last_mut() {
                Some(last) if last.overlaps(&range) => *last = last.merge(range),
                _ => out.push(range),
            }
            if i == primary {
                new_primary = out.len() - 1;
            }
        }
        // Keep the primary's own direction/horiz when it was not merged.
        if out[new_primary].from() == primary_range.from()
            && out[new_primary].to() == primary_range.to()
        {
            out[new_primary] = primary_range;
        }
        Self {
            ranges: out,
            primary: new_primary,
        }
    }

    pub fn ranges(&self) -> &[Range] {
        &self.ranges
    }

    pub fn primary(&self) -> Range {
        self.ranges[self.primary]
    }

    pub fn primary_index(&self) -> usize {
        self.primary
    }

    /// Adds `range` and makes it the primary one.
    pub fn with_primary(&self, range: Range) -> Self {
        let mut ranges = self.ranges.clone();
        ranges.push(range);
        let primary = ranges.len() - 1;
        Self::new(ranges, primary)
    }

    /// Applies `f` to every range and re-normalizes.
    pub fn transform(&self, mut f: impl FnMut(Range) -> Range) -> Self {
        Self::new(self.ranges.iter().map(|r| f(*r)).collect(), self.primary)
    }

    /// Maps every range through `txn` (an edit not tied to the cursors).
    pub fn map(&self, txn: &Transaction) -> Self {
        self.transform(|r| r.map(txn))
    }

    /// Clamps every position to `len` (used after undo/redo as a safety net).
    pub fn clamp(&self, len: usize) -> Self {
        self.transform(|r| Range {
            anchor: r.anchor.min(len),
            head: r.head.min(len),
            horiz: r.horiz,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_and_merges() {
        let sel = Selection::new(
            vec![
                Range::new(10, 12),
                Range::new(0, 3),
                Range::new(2, 5),
                Range::point(12),
            ],
            0,
        );
        assert_eq!(sel.ranges(), &[Range::new(0, 5), Range::new(10, 12)]);
        assert_eq!(sel.primary(), Range::new(10, 12));
    }

    #[test]
    fn touching_selections_merge() {
        let sel = Selection::new(vec![Range::new(0, 3), Range::new(3, 6)], 1);
        assert_eq!(sel.ranges(), &[Range::new(0, 6)]);
        assert_eq!(sel.primary_index(), 0);
        // A cursor touching a selection merges too; disjoint ones do not.
        let sel = Selection::new(vec![Range::new(5, 2), Range::point(5), Range::point(7)], 2);
        assert_eq!(sel.ranges(), &[Range::new(5, 2), Range::point(7)]);
        assert_eq!(sel.primary(), Range::point(7));
    }

    #[test]
    fn map_through_unrelated_edit() {
        use ropey::Rope;
        // "aa foo bb": replace "foo" with "barbaz" and insert at the edges.
        let rope = Rope::from_str("aa foo bb");
        let txn = Transaction::replace(
            &rope,
            [
                (0, 0, "X".to_owned()),
                (3, 6, "barbaz".to_owned()),
                (9, 9, "!".to_owned()),
            ],
        );
        let sel = Selection::new(vec![Range::new(0, 2), Range::new(9, 7), Range::point(4)], 1);
        let mapped = sel.map(&txn);
        // "Xaa barbaz bb!": the selections keep "aa" and "bb", the cursor
        // inside the replaced text moves after it.
        assert_eq!(
            mapped.ranges(),
            &[Range::new(1, 3), Range::point(10), Range::new(13, 11)]
        );
        assert_eq!(mapped.primary(), Range::new(13, 11));
    }

    #[test]
    fn duplicate_cursors_merge() {
        let sel = Selection::new(vec![Range::point(4), Range::point(4)], 1);
        assert_eq!(sel.ranges(), &[Range::point(4)]);
    }

    #[test]
    fn backward_range() {
        let r = Range::new(8, 3);
        assert_eq!((r.from(), r.to()), (3, 8));
        assert!(!r.is_empty());
    }
}
