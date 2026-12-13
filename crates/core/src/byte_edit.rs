//! Modifiche in byte e punti (riga, colonna in byte), il formato di
//! tree-sitter (`InputEdit`) e delle posizioni LSP utf-8.
//!
//! Il core lavora in char; qui si convertono le `Change` di una
//! [`Transaction`]. Le modifiche sono emesse dall'ultima alla prima: ognuna
//! è così valida nelle coordinate del testo in cui le precedenti (più avanti
//! nel documento) sono già state applicate, senza accumulare spostamenti.

use ropey::Rope;

use crate::transaction::{AppliedTxn, Assoc, Transaction};

/// Oltre questo numero di modifiche una transazione diventa una sola
/// modifica che le copre tutte (sostituisci tutto con migliaia di occorrenze).
pub const MAX_FINE_EDITS: usize = 64;

/// Posizione come riga e colonna in byte dall'inizio della riga.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Point {
    pub row: usize,
    pub col: usize,
}

/// Una modifica: `[start, old_end)` del testo di prima diventa
/// `[start, new_end)` del testo di dopo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteEdit {
    pub start_byte: usize,
    pub old_end_byte: usize,
    pub new_end_byte: usize,
    pub start_point: Point,
    pub old_end_point: Point,
    pub new_end_point: Point,
}

/// Byte offset and point of char `pos`. O(log n).
pub fn position(rope: &Rope, pos: usize) -> (usize, Point) {
    let byte = rope.char_to_byte(pos);
    let row = rope.byte_to_line(byte);
    let col = byte - rope.line_to_byte(row);
    (byte, Point { row, col })
}

/// Where `text` ends if it starts at `start`.
fn advance(start: Point, text: &str) -> Point {
    match text.rfind('\n') {
        Some(last) => Point {
            row: start.row + text.bytes().filter(|&b| b == b'\n').count(),
            col: text.len() - last - 1,
        },
        None => Point {
            row: start.row,
            col: start.col + text.len(),
        },
    }
}

impl Transaction {
    /// The edits of `self`, from the last change to the first. `old` is the
    /// text before the transaction.
    pub fn byte_edits(&self, old: &Rope) -> Vec<ByteEdit> {
        self.changes()
            .iter()
            .rev()
            .map(|c| {
                let (start_byte, start_point) = position(old, c.at);
                ByteEdit {
                    start_byte,
                    old_end_byte: start_byte + c.deleted.len(),
                    new_end_byte: start_byte + c.inserted.len(),
                    start_point,
                    old_end_point: advance(start_point, &c.deleted),
                    new_end_point: advance(start_point, &c.inserted),
                }
            })
            .collect()
    }

    /// Applies `self` to `rope` and returns its edits (see
    /// [`AppliedTxn::byte_edits`]).
    pub fn apply_with_edits(&self, rope: &mut Rope) -> Vec<ByteEdit> {
        let before = rope.clone();
        self.apply(rope);
        edits_between(self, &before, rope)
    }
}

impl AppliedTxn {
    /// One edit per change, from the last to the first, or a single edit
    /// spanning all of them when there are more than [`MAX_FINE_EDITS`].
    pub fn byte_edits(&self) -> Vec<ByteEdit> {
        edits_between(&self.txn, &self.before, &self.after)
    }
}

/// The edits of every applied transaction, in order.
pub fn byte_edits(applied: &[AppliedTxn]) -> Vec<ByteEdit> {
    applied.iter().flat_map(AppliedTxn::byte_edits).collect()
}

fn edits_between(txn: &Transaction, before: &Rope, after: &Rope) -> Vec<ByteEdit> {
    let changes = txn.changes();
    let (Some(first), Some(last)) = (changes.first(), changes.last()) else {
        return Vec::new();
    };
    if changes.len() <= MAX_FINE_EDITS {
        return txn.byte_edits(before);
    }
    let old_end = last.at + last.deleted.chars().count();
    let (start_byte, start_point) = position(before, first.at);
    let (old_end_byte, old_end_point) = position(before, old_end);
    // The end of the last change, after it: past its inserted text.
    let (new_end_byte, new_end_point) = position(after, txn.map_pos(old_end, Assoc::After));
    vec![ByteEdit {
        start_byte,
        old_end_byte,
        new_end_byte,
        start_point,
        old_end_point,
        new_end_point,
    }]
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn txn(rope: &Rope, edits: &[(usize, usize, &str)]) -> Transaction {
        Transaction::replace(rope, edits.iter().map(|&(a, b, s)| (a, b, s.to_owned())))
    }

    fn p(row: usize, col: usize) -> Point {
        Point { row, col }
    }

    /// Replays `edits` on the old text as byte splices, checking each edit
    /// against the text it applies to; must give the new text.
    pub(crate) fn replay(old: &str, new: &str, edits: &[ByteEdit]) {
        let mut text = old.as_bytes().to_vec();
        for e in edits {
            let rope = Rope::from_str(std::str::from_utf8(&text).unwrap());
            let point_of = |byte: usize| {
                let row = rope.byte_to_line(byte);
                p(row, byte - rope.line_to_byte(row))
            };
            assert_eq!(point_of(e.start_byte), e.start_point, "{e:?}");
            assert_eq!(point_of(e.old_end_byte), e.old_end_point, "{e:?}");
            let new_bytes = new.as_bytes();
            // The inserted bytes are at the same offset of the final text only
            // for the first change; take them from the edit's own length.
            let inserted_len = e.new_end_byte - e.start_byte;
            let tail = text.len() - e.old_end_byte;
            let from_end = new_bytes.len() - tail;
            let inserted = new_bytes[from_end - inserted_len..from_end].to_vec();
            text.splice(e.start_byte..e.old_end_byte, inserted);
            let rope = Rope::from_str(std::str::from_utf8(&text).unwrap());
            let row = rope.byte_to_line(e.new_end_byte);
            assert_eq!(
                p(row, e.new_end_byte - rope.line_to_byte(row)),
                e.new_end_point,
                "{e:?}"
            );
        }
        assert_eq!(std::str::from_utf8(&text).unwrap(), new);
    }

    fn check(old: &str, edits: &[(usize, usize, &str)]) -> Vec<ByteEdit> {
        let mut rope = Rope::from_str(old);
        let t = txn(&rope, edits);
        let byte_edits = t.apply_with_edits(&mut rope);
        replay(old, &rope.to_string(), &byte_edits);
        byte_edits
    }

    #[test]
    fn emoji_replaced_by_two_lines() {
        // "aé😀\nb": é = 2 bytes, 😀 = 4 bytes. Replace the emoji (char 2).
        let edits = check("aé😀\nb", &[(2, 3, "x\ny")]);
        assert_eq!(
            edits,
            vec![ByteEdit {
                start_byte: 3,
                old_end_byte: 7,
                new_end_byte: 6,
                start_point: p(0, 3),
                old_end_point: p(0, 7),
                new_end_point: p(1, 1),
            }]
        );
    }

    #[test]
    fn deleting_across_lines_with_accents() {
        // "àè\nì😀ò\nù": delete from after "à" to after "😀".
        let edits = check("àè\nì😀ò\nù", &[(1, 5, "")]);
        assert_eq!(edits[0].start_point, p(0, 2));
        assert_eq!(edits[0].old_end_point, p(1, 6));
        assert_eq!(edits[0].new_end_point, p(0, 2));
        assert_eq!((edits[0].start_byte, edits[0].old_end_byte), (2, 11));
    }

    #[test]
    fn multi_cursor_edits_are_emitted_back_to_front() {
        // Typing "é" at three cursors on different lines and one twice on a line.
        let old = "😀a\nb😀\n\ne\u{301}";
        let edits = check(old, &[(1, 1, "é"), (2, 2, "é"), (5, 5, "é"), (6, 6, "é")]);
        assert_eq!(edits.len(), 4);
        assert!(edits.windows(2).all(|w| w[0].start_byte > w[1].start_byte));
        // Combining accent: "e\u{301}" is 3 bytes; a change after it.
        check("e\u{301}\ne\u{301}", &[(2, 2, "👍"), (3, 5, "")]);
    }

    #[test]
    fn several_changes_at_the_same_position() {
        // Pure insertions then a deletion, all starting at char 1.
        check("a😀cd", &[(1, 1, "X"), (1, 1, "ÿZ"), (1, 3, "")]);
        // A deletion ending where an insertion starts.
        check("ab\ncd", &[(0, 3, ""), (3, 3, "\n\n")]);
    }

    #[test]
    fn many_changes_become_one_spanning_edit() {
        let old = "é a\n".repeat(200);
        let rope = Rope::from_str(&old);
        let ranges: Vec<(usize, usize, &str)> =
            (0..200).map(|i| (i * 4 + 2, i * 4 + 3, "😀\n")).collect();
        let t = txn(&rope, &ranges);
        assert!(t.changes().len() > MAX_FINE_EDITS);
        let edits = check(&old, &ranges);
        assert_eq!(edits.len(), 1);
        let e = edits[0];
        assert_eq!(e.start_point, p(0, 3));
        assert_eq!(e.old_end_point, p(199, 4));
        assert_eq!(e.new_end_point, p(399, 0));
    }

    #[test]
    fn inverse_edits_restore_the_text() {
        let old = "fn main() {\n    let s = \"è😀\";\n}\n";
        let mut rope = Rope::from_str(old);
        let t = txn(&rope, &[(4, 8, "principale"), (25, 27, "ü\n")]);
        t.apply_with_edits(&mut rope);
        let changed = rope.to_string();
        let edits = t.invert().apply_with_edits(&mut rope);
        assert_eq!(rope.to_string(), old);
        replay(&changed, old, &edits);
    }
}
