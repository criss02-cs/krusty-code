//! Movimenti del cursore. Tutte le funzioni lavorano per grafemi.

use ropey::Rope;
use unicode_segmentation::UnicodeSegmentation;

use crate::folding::Rows;
use crate::grapheme::{
    line_end, line_start, line_text, next_grapheme_boundary, pos_at_visual_col,
    prev_grapheme_boundary, visual_col,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Movement {
    Left,
    Right,
    Up,
    Down,
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    DocStart,
    DocEnd,
    PageUp,
    PageDown,
}

impl Movement {
    pub fn is_vertical(self) -> bool {
        matches!(
            self,
            Movement::Up | Movement::Down | Movement::PageUp | Movement::PageDown
        )
    }
}

/// New head position (and desired column) after moving `head` by `m`.
/// `horiz` is the desired visual column kept by vertical moves, which go by
/// the `rows` on screen.
pub fn move_head(
    rope: &Rope,
    rows: &Rows,
    head: usize,
    horiz: Option<usize>,
    m: Movement,
    page_lines: usize,
) -> (usize, Option<usize>) {
    let head = head.min(rope.len_chars());
    let page = page_lines.max(1) as isize;
    let pos = match m {
        Movement::Left => prev_grapheme_boundary(rope.slice(..), head),
        Movement::Right => next_grapheme_boundary(rope.slice(..), head),
        Movement::Up => return vertical(rope, rows, head, horiz, -1),
        Movement::Down => return vertical(rope, rows, head, horiz, 1),
        Movement::PageUp => return vertical(rope, rows, head, horiz, -page),
        Movement::PageDown => return vertical(rope, rows, head, horiz, page),
        Movement::WordLeft => word_left(rope, head),
        Movement::WordRight => word_right(rope, head),
        Movement::LineStart => smart_line_start(rope, head),
        Movement::LineEnd => line_end(rope, rope.char_to_line(head)),
        Movement::DocStart => 0,
        Movement::DocEnd => rope.len_chars(),
    };
    (pos, None)
}

fn vertical(
    rope: &Rope,
    rows: &Rows,
    head: usize,
    horiz: Option<usize>,
    delta: isize,
) -> (usize, Option<usize>) {
    let col = horiz.unwrap_or_else(|| visual_col(rope, head));
    let line = rows.row_of(rope.char_to_line(head)) as isize;
    let last = rows.count(rope.len_lines()) as isize - 1;
    let target = line + delta;
    // Past the first/last line: go to the document edge, keeping the column.
    let pos = if target < 0 {
        0
    } else if target > last {
        // The end of the text, or of the last line shown.
        line_end(rope, rows.line_of(last as usize))
    } else {
        pos_at_visual_col(rope, rows.line_of(target as usize), col)
    };
    (pos, Some(col))
}

/// Home: first non-blank char of the line; if already there, column 0.
fn smart_line_start(rope: &Rope, head: usize) -> usize {
    let line = rope.char_to_line(head);
    let start = line_start(rope, line);
    let indent = line_text(rope, line)
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .count();
    let first = start + indent;
    if head == first { start } else { first }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Word,
    Space,
    Punct,
}

fn class(g: &str) -> CharClass {
    match g.chars().next() {
        Some(c) if c.is_alphanumeric() || c == '_' => CharClass::Word,
        Some(c) if c.is_whitespace() => CharClass::Space,
        _ => CharClass::Punct,
    }
}

/// Skips leading graphemes of class `Space`, then a run of one class.
/// Returns the number of chars skipped.
fn skip_word<'a>(graphemes: impl Iterator<Item = &'a str>) -> usize {
    let mut iter = graphemes.peekable();
    let mut chars = 0;
    while let Some(g) = iter.next_if(|g| class(g) == CharClass::Space) {
        chars += g.chars().count();
    }
    if let Some(first) = iter.peek() {
        let run = class(first);
        while let Some(g) = iter.next_if(|g| class(g) == run) {
            chars += g.chars().count();
        }
    }
    chars
}

/// Ctrl+Right: end of the next word (or punctuation run). At the end of a line,
/// steps onto the next line.
pub fn word_right(rope: &Rope, pos: usize) -> usize {
    let line = rope.char_to_line(pos);
    let end = line_end(rope, line);
    if pos >= end {
        return (end + 1).min(rope.len_chars());
    }
    let text = rope.slice(pos..end).to_string();
    pos + skip_word(text.graphemes(true))
}

/// Ctrl+Left: start of the previous word. At the start of a line, steps onto
/// the end of the previous line.
pub fn word_left(rope: &Rope, pos: usize) -> usize {
    let line = rope.char_to_line(pos);
    let start = line_start(rope, line);
    if pos <= start {
        return pos.saturating_sub(1);
    }
    let text = rope.slice(start..pos).to_string();
    pos - skip_word(text.graphemes(true).rev())
}

/// The word (letters, digits, `_`) under or just before `pos`, as char offsets.
pub fn word_at(rope: &Rope, pos: usize) -> Option<(usize, usize)> {
    let pos = pos.min(rope.len_chars());
    let line = rope.char_to_line(pos);
    let start = line_start(rope, line);
    let text = line_text(rope, line);
    let mut runs = Vec::new();
    let mut at = start;
    let mut run: Option<usize> = None;
    for g in text.graphemes(true) {
        let is_word = class(g) == CharClass::Word;
        match (run, is_word) {
            (None, true) => run = Some(at),
            (Some(s), false) => {
                runs.push((s, at));
                run = None;
            }
            _ => {}
        }
        at += g.chars().count();
    }
    if let Some(s) = run {
        runs.push((s, at));
    }
    // Inside a word first, then a word ending at the cursor.
    runs.iter()
        .find(|(s, e)| *s <= pos && pos < *e)
        .or_else(|| runs.iter().find(|(_, e)| *e == pos))
        .copied()
}

/// What a double click at `pos` selects: the word there, or the run of
/// spaces or punctuation (empty only on an empty line).
pub fn run_at(rope: &Rope, pos: usize) -> (usize, usize) {
    if let Some(word) = word_at(rope, pos) {
        return word;
    }
    let pos = pos.min(rope.len_chars());
    let line = rope.char_to_line(pos);
    let mut at = line_start(rope, line);
    let mut run = (at, at, None);
    for g in line_text(rope, line).graphemes(true) {
        let kind = Some(class(g));
        if run.2 != kind {
            if at > pos {
                break;
            }
            run = (at, at, kind);
        }
        at += g.chars().count();
        run.1 = at;
    }
    (run.0, run.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mv(text: &str, head: usize, m: Movement) -> usize {
        move_head(&Rope::from_str(text), &Rows::default(), head, None, m, 10).0
    }

    #[test]
    fn left_right_by_grapheme() {
        let t = "ae\u{301}😀\u{1F468}\u{200D}\u{1F469}";
        assert_eq!(mv(t, 0, Movement::Left), 0);
        assert_eq!(mv(t, 1, Movement::Right), 3);
        assert_eq!(mv(t, 3, Movement::Right), 4);
        assert_eq!(mv(t, 4, Movement::Right), 7);
        assert_eq!(mv(t, 7, Movement::Right), 7);
        assert_eq!(mv(t, 7, Movement::Left), 4);
        assert_eq!(mv(t, 3, Movement::Left), 1);
        // Across the newline.
        assert_eq!(mv("ab\ncd", 2, Movement::Right), 3);
        assert_eq!(mv("ab\ncd", 3, Movement::Left), 2);
    }

    #[test]
    fn empty_buffer() {
        for m in [
            Movement::Left,
            Movement::Right,
            Movement::Up,
            Movement::Down,
            Movement::WordLeft,
            Movement::WordRight,
            Movement::LineStart,
            Movement::LineEnd,
            Movement::PageUp,
            Movement::PageDown,
            Movement::DocEnd,
        ] {
            assert_eq!(mv("", 0, m), 0, "{m:?}");
        }
    }

    #[test]
    fn vertical_keeps_desired_column() {
        let rope = Rope::from_str("long line here\nab\nanother long line");
        // From col 10 on line 0, down to the short line, then down again.
        let (p, h) = move_head(&rope, &Rows::default(), 10, None, Movement::Down, 10);
        assert_eq!((p, h), (17, Some(10))); // end of "ab"
        let (p, h) = move_head(&rope, &Rows::default(), p, h, Movement::Down, 10);
        assert_eq!(p, 18 + 10);
        let (p, _) = move_head(&rope, &Rows::default(), p, h, Movement::Up, 10);
        assert_eq!(p, 17);
    }

    #[test]
    fn vertical_uses_visual_columns() {
        // "日本" is 4 cells: col 2 on line 1 lands after "日".
        let rope = Rope::from_str("abcd\n日本");
        let (p, _) = move_head(&rope, &Rows::default(), 2, None, Movement::Down, 10);
        assert_eq!(p, 6);
    }

    #[test]
    fn vertical_at_document_edges() {
        let t = "abc\ndef";
        assert_eq!(mv(t, 2, Movement::Up), 0);
        assert_eq!(mv(t, 5, Movement::Down), 7);
    }

    #[test]
    fn page_moves() {
        let text: String = (0..30).map(|i| format!("{i:02}\n")).collect();
        let rope = Rope::from_str(&text);
        let (p, _) = move_head(&rope, &Rows::default(), 1, None, Movement::PageDown, 10);
        assert_eq!((rope.char_to_line(p), p - rope.line_to_char(10)), (10, 1));
        let (p, _) = move_head(&rope, &Rows::default(), p, None, Movement::PageUp, 25);
        assert_eq!(p, 0);
    }

    #[test]
    fn home_end_and_doc_edges() {
        let t = "    let x;\nfoo";
        assert_eq!(mv(t, 8, Movement::LineStart), 4);
        assert_eq!(mv(t, 4, Movement::LineStart), 0);
        assert_eq!(mv(t, 0, Movement::LineStart), 4);
        assert_eq!(mv(t, 2, Movement::LineEnd), 10);
        assert_eq!(mv(t, 5, Movement::DocEnd), 14);
        assert_eq!(mv(t, 12, Movement::DocStart), 0);
    }

    #[test]
    fn word_moves() {
        let t = "foo_bar  (baz) qux\nnext";
        assert_eq!(mv(t, 0, Movement::WordRight), 7);
        assert_eq!(mv(t, 7, Movement::WordRight), 10); // spaces then "("
        assert_eq!(mv(t, 10, Movement::WordRight), 13);
        assert_eq!(mv(t, 18, Movement::WordRight), 19); // to next line
        assert_eq!(mv(t, 19, Movement::WordLeft), 18); // back to line end
        assert_eq!(mv(t, 18, Movement::WordLeft), 15);
        assert_eq!(mv(t, 9, Movement::WordLeft), 0);
        assert_eq!(mv(t, 0, Movement::WordLeft), 0);
        assert_eq!(mv(t, 23, Movement::WordRight), 23);
    }

    #[test]
    fn word_moves_unicode() {
        // Accented letters (precomposed and combining) are word chars.
        let t = "caffè cafe\u{301} 😀x";
        assert_eq!(mv(t, 0, Movement::WordRight), 5);
        assert_eq!(mv(t, 5, Movement::WordRight), 11);
        assert_eq!(mv(t, 11, Movement::WordLeft), 6);
    }

    #[test]
    fn word_at_cursor() {
        let rope = Rope::from_str("foo, cafe\u{301}_1 !\n");
        assert_eq!(word_at(&rope, 0), Some((0, 3)));
        assert_eq!(word_at(&rope, 3), Some((0, 3)));
        assert_eq!(word_at(&rope, 7), Some((5, 12)));
        assert_eq!(word_at(&rope, 12), Some((5, 12)));
        assert_eq!(word_at(&rope, 13), None);
        assert_eq!(word_at(&rope, 15), None);
    }
}
