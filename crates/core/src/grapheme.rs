//! Confini di grafema e colonne visive.
//!
//! Tre unità diverse, da non confondere:
//! - **char**: offset nel `Rope` (unità di `Range`, `Change`, ...);
//! - **grafema**: ciò che l'utente percepisce come un carattere (`é` combinata,
//!   emoji ZWJ). Il cursore si muove sempre per grafemi;
//! - **colonna visiva**: celle monospace occupate (CJK ed emoji = 2, tab fino al
//!   prossimo tab stop). Serve per la colonna "desiderata" su/giù.

use ropey::{Rope, RopeSlice};
use unicode_segmentation::{GraphemeCursor, GraphemeIncomplete, UnicodeSegmentation};
use unicode_width::UnicodeWidthStr;

/// Larghezza del tab stop in colonne visive.
pub const TAB_WIDTH: usize = 4;

fn chunk_byte_to_char(chunk: &str, byte: usize) -> usize {
    chunk[..byte].chars().count()
}

/// Start of the grapheme before `char_idx` (0 at the start of the text).
pub fn prev_grapheme_boundary(text: RopeSlice, char_idx: usize) -> usize {
    let char_idx = char_idx.min(text.len_chars());
    if char_idx == 0 {
        return 0;
    }
    let byte_idx = text.char_to_byte(char_idx);
    let (mut chunk, mut chunk_byte, mut chunk_char, _) = text.chunk_at_byte(byte_idx);
    let mut cursor = GraphemeCursor::new(byte_idx, text.len_bytes(), true);
    loop {
        match cursor.prev_boundary(chunk, chunk_byte) {
            Ok(None) => return 0,
            Ok(Some(b)) => return chunk_char + chunk_byte_to_char(chunk, b - chunk_byte),
            Err(GraphemeIncomplete::PrevChunk) => {
                (chunk, chunk_byte, chunk_char, _) = text.chunk_at_byte(chunk_byte - 1);
            }
            Err(GraphemeIncomplete::PreContext(n)) => {
                let (ctx, ctx_byte, _, _) = text.chunk_at_byte(n - 1);
                cursor.provide_context(ctx, ctx_byte);
            }
            // Not produced by `prev_boundary`; fall back to a single char step.
            Err(_) => return char_idx - 1,
        }
    }
}

/// End of the grapheme starting at `char_idx` (the text length at the end).
pub fn next_grapheme_boundary(text: RopeSlice, char_idx: usize) -> usize {
    let len = text.len_chars();
    if char_idx >= len {
        return len;
    }
    let byte_idx = text.char_to_byte(char_idx);
    let (mut chunk, mut chunk_byte, mut chunk_char, _) = text.chunk_at_byte(byte_idx);
    let mut cursor = GraphemeCursor::new(byte_idx, text.len_bytes(), true);
    loop {
        match cursor.next_boundary(chunk, chunk_byte) {
            Ok(None) => return len,
            Ok(Some(b)) => return chunk_char + chunk_byte_to_char(chunk, b - chunk_byte),
            Err(GraphemeIncomplete::NextChunk) => {
                chunk_byte += chunk.len();
                (chunk, _, chunk_char, _) = text.chunk_at_byte(chunk_byte);
            }
            Err(GraphemeIncomplete::PreContext(n)) => {
                let (ctx, ctx_byte, _, _) = text.chunk_at_byte(n - 1);
                cursor.provide_context(ctx, ctx_byte);
            }
            Err(_) => return char_idx + 1,
        }
    }
}

/// Char offset of the first char of `line`.
pub fn line_start(rope: &Rope, line: usize) -> usize {
    rope.line_to_char(line.min(rope.len_lines().saturating_sub(1)))
}

/// Char offset just before the `\n` ending `line` (or the text end).
pub fn line_end(rope: &Rope, line: usize) -> usize {
    let line = line.min(rope.len_lines().saturating_sub(1));
    if line + 1 < rope.len_lines() {
        rope.line_to_char(line + 1) - 1
    } else {
        rope.len_chars()
    }
}

/// Text of `line` without its terminating `\n`.
pub fn line_text(rope: &Rope, line: usize) -> String {
    rope.slice(line_start(rope, line)..line_end(rope, line))
        .to_string()
}

/// Visual width of one grapheme placed at visual column `col`.
pub fn grapheme_width(g: &str, col: usize) -> usize {
    if g == "\t" {
        TAB_WIDTH - col % TAB_WIDTH
    } else {
        g.width()
    }
}

/// Visual column of `pos` within its line.
pub fn visual_col(rope: &Rope, pos: usize) -> usize {
    let line = rope.char_to_line(pos);
    let start = line_start(rope, line);
    let prefix = rope.slice(start..pos).to_string();
    prefix
        .graphemes(true)
        .fold(0, |col, g| col + grapheme_width(g, col))
}

/// Char offset in `line` closest to visual column `col`, never past the line end
/// and never inside a grapheme. A wide grapheme straddling `col` snaps to its start.
pub fn pos_at_visual_col(rope: &Rope, line: usize, col: usize) -> usize {
    let start = line_start(rope, line);
    let text = line_text(rope, line);
    let mut cur_col = 0;
    let mut offset = 0;
    for g in text.graphemes(true) {
        let w = grapheme_width(g, cur_col);
        if cur_col + w > col {
            break;
        }
        cur_col += w;
        offset += g.chars().count();
    }
    start + offset
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(s: &str) -> Rope {
        Rope::from_str(s)
    }

    #[test]
    fn boundaries_on_empty_text() {
        let rope = r("");
        assert_eq!(next_grapheme_boundary(rope.slice(..), 0), 0);
        assert_eq!(prev_grapheme_boundary(rope.slice(..), 0), 0);
    }

    #[test]
    fn combining_character_is_one_grapheme() {
        // "e" + COMBINING ACUTE ACCENT = 2 chars, 1 grapheme.
        let rope = r("ae\u{301}b");
        let s = rope.slice(..);
        assert_eq!(next_grapheme_boundary(s, 1), 3);
        assert_eq!(prev_grapheme_boundary(s, 3), 1);
        assert_eq!(next_grapheme_boundary(s, 3), 4);
    }

    #[test]
    fn emoji_sequences_are_one_grapheme() {
        // Family emoji: man ZWJ woman ZWJ girl = 5 chars.
        let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
        let rope = r(&format!("x{family}y"));
        let s = rope.slice(..);
        assert_eq!(next_grapheme_boundary(s, 1), 6);
        assert_eq!(prev_grapheme_boundary(s, 6), 1);
        // Flag = two regional indicators.
        let rope = r("\u{1F1EE}\u{1F1F9}");
        assert_eq!(next_grapheme_boundary(rope.slice(..), 0), 2);
    }

    #[test]
    fn boundaries_across_rope_chunks() {
        // Long enough to span several chunks; check every boundary agrees with
        // unicode-segmentation on the flat string.
        let unit = "ab\u{1F468}\u{200D}\u{1F469}e\u{301}\u{1F1EE}\u{1F1F9}\n";
        let text = unit.repeat(400);
        let rope = r(&text);
        let s = rope.slice(..);
        let mut expected = vec![0];
        let mut acc = 0;
        for g in text.graphemes(true) {
            acc += g.chars().count();
            expected.push(acc);
        }
        let mut pos = 0;
        let mut got = vec![0];
        while pos < rope.len_chars() {
            pos = next_grapheme_boundary(s, pos);
            got.push(pos);
        }
        assert_eq!(got, expected);
        let mut back = vec![rope.len_chars()];
        let mut pos = rope.len_chars();
        while pos > 0 {
            pos = prev_grapheme_boundary(s, pos);
            back.push(pos);
        }
        back.reverse();
        assert_eq!(back, expected);
    }

    #[test]
    fn line_helpers() {
        let rope = r("ab\ncde\n");
        assert_eq!(rope.len_lines(), 3);
        assert_eq!(line_end(&rope, 0), 2);
        assert_eq!(line_start(&rope, 1), 3);
        assert_eq!(line_end(&rope, 1), 6);
        assert_eq!(line_start(&rope, 2), 7);
        assert_eq!(line_end(&rope, 2), 7);
        assert_eq!(line_text(&rope, 1), "cde");
    }

    #[test]
    fn visual_columns() {
        let rope = r("a\tb\n日本x\n😀e\u{301}z");
        assert_eq!(visual_col(&rope, 1), 1);
        assert_eq!(visual_col(&rope, 2), 4); // tab to next stop
        assert_eq!(visual_col(&rope, 6), 4); // "日本" = 4 cells
        assert_eq!(visual_col(&rope, 11), 3); // emoji 2 + é 1

        // Column 3 falls in the middle of "本": snap to its start.
        assert_eq!(pos_at_visual_col(&rope, 1, 3), 5);
        assert_eq!(pos_at_visual_col(&rope, 1, 99), 7);
        assert_eq!(pos_at_visual_col(&rope, 2, 3), 11);
        assert_eq!(pos_at_visual_col(&rope, 0, 2), 1); // inside the tab
    }
}
