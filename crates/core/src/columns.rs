//! Le righe troppo lunghe per essere misurate intere a ogni frame: le colonne
//! visive ogni [`BLOCK`] caratteri, con una sola passata sui chunk del rope
//! (mai una `String` della riga). Tra due segni si va in proporzione.

use ropey::Rope;
use unicode_width::UnicodeWidthChar;

use crate::grapheme::{TAB_WIDTH, line_end, line_start};

const BLOCK: usize = 256;

/// Byte and column at the start of each block of a line, and at its end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Columns {
    marks: Vec<(usize, usize)>,
}

impl Columns {
    pub fn new(rope: &Rope, line: usize) -> Self {
        let mut marks = Vec::new();
        let (mut byte, mut col, mut n) = (0, 0, 0);
        for chunk in rope
            .slice(line_start(rope, line)..line_end(rope, line))
            .chunks()
        {
            for c in chunk.chars() {
                if n % BLOCK == 0 {
                    marks.push((byte, col));
                }
                n += 1;
                byte += c.len_utf8();
                col += match c {
                    '\t' => TAB_WIDTH - col % TAB_WIDTH,
                    ' '..='~' => 1,
                    c => c.width().unwrap_or(0),
                };
            }
        }
        marks.push((byte, col));
        Self { marks }
    }

    /// The width of the whole line.
    pub fn width(&self) -> usize {
        self.marks.last().map_or(0, |m| m.1)
    }

    /// The column of `byte`, exact at the marks.
    pub fn column(&self, byte: usize) -> f64 {
        self.between(byte as f64, |m| m.0 as f64, |m| m.1 as f64)
    }

    /// The byte at `column`: maybe inside a char.
    pub fn byte(&self, column: f64) -> usize {
        self.between(column, |m| m.1 as f64, |m| m.0 as f64) as usize
    }

    fn between(
        &self,
        at: f64,
        from: impl Fn(&(usize, usize)) -> f64,
        to: impl Fn(&(usize, usize)) -> f64,
    ) -> f64 {
        let i = self.marks.partition_point(|m| from(m) <= at);
        let Some(next) = self.marks.get(i) else {
            return self.marks.last().map_or(0.0, to);
        };
        let Some(prev) = i.checked_sub(1).map(|i| &self.marks[i]) else {
            return to(next);
        };
        let t = (at - from(prev)) / (from(next) - from(prev));
        to(prev) + t * (to(next) - to(prev))
    }

    /// The whole blocks that cover `columns` columns from `column`: bytes of
    /// the line, and the column where they start.
    pub fn window(&self, column: usize, columns: usize) -> (std::ops::Range<usize>, usize) {
        let first = self.marks.partition_point(|m| m.1 <= column);
        let first = first.saturating_sub(1).min(self.marks.len() - 1);
        let last = self.marks.partition_point(|m| m.1 < column + columns);
        let last = last.min(self.marks.len() - 1).max(first);
        let (start, col) = self.marks[first];
        (start..self.marks[last].0, col)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_tell_columns_and_bytes() {
        // 1000 times: 5 bytes, 4 columns ("è" is one, "漢" two).
        let line = "aè漢".repeat(1000);
        assert_eq!(line.len(), 6000);
        let rope = Rope::from_str(&format!("prima\n{line}\ndopo"));
        let c = Columns::new(&rope, 1);
        assert_eq!(c.width(), 4000);
        // Block 3 starts at char 768 = 256 repetitions.
        assert_eq!(c.column(256 * 6), 1024.0);
        assert_eq!(c.byte(1024.0), 256 * 6);
        assert!((c.column(300 * 6) - 1200.0).abs() < 3.0);
        assert_eq!((c.column(99_999), c.byte(9e9)), (4000.0, 6000));
        let (bytes, col) = c.window(1500, 100);
        assert!(col <= 1500 && c.column(bytes.end) >= 1600.0);
        assert!(line.is_char_boundary(bytes.start) && line.is_char_boundary(bytes.end));
        assert_eq!(c.window(3999, 500).0.end, 6000);
        assert_eq!(c.window(90_000, 500).0.end, 6000);
        assert_eq!(Columns::new(&rope, 0).window(0, 80), (0..5, 0));
        assert_eq!(Columns::new(&Rope::new(), 0).window(0, 80), (0..0, 0));
    }
}
