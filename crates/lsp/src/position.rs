//! Posizioni LSP (riga, colonna in unità della codifica negoziata) ↔ offset
//! in char del core.

use editor_core::ropey::Rope;
use lsp_types::{Position, PositionEncodingKind};

/// The position encoding agreed with the server in `initialize`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Encoding {
    Utf8,
    /// The default of the protocol, when the server says nothing.
    #[default]
    Utf16,
}

impl Encoding {
    /// The server's choice; anything we did not offer means utf-16.
    pub fn from_kind(kind: Option<&PositionEncodingKind>) -> Self {
        match kind {
            Some(k) if *k == PositionEncodingKind::UTF8 => Self::Utf8,
            _ => Self::Utf16,
        }
    }

    fn units(self, c: char) -> usize {
        match self {
            Self::Utf8 => c.len_utf8(),
            Self::Utf16 => c.len_utf16(),
        }
    }

    fn units_of(self, s: &str) -> usize {
        match self {
            Self::Utf8 => s.len(),
            Self::Utf16 => s.chars().map(char::len_utf16).sum(),
        }
    }
}

fn to_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The LSP position of char `pos` (clamped to the text).
pub fn to_lsp(rope: &Rope, pos: usize, enc: Encoding) -> Position {
    let pos = pos.min(rope.len_chars());
    let line = rope.char_to_line(pos);
    let start = rope.line_to_char(line);
    let character = match enc {
        // O(log n) with ropey's byte index.
        Encoding::Utf8 => rope.char_to_byte(pos) - rope.line_to_byte(line),
        Encoding::Utf16 => rope.char_to_utf16_cu(pos) - rope.char_to_utf16_cu(start),
    };
    Position::new(to_u32(line), to_u32(character))
}

/// The char offset of an LSP position. Out-of-range values are snapped:
/// a line past the end is the end of the text, a column past the end of its
/// line is the end of the line, a column in the middle of a character (half
/// a surrogate pair, a byte inside a utf-8 sequence) is that character's start.
pub fn from_lsp(rope: &Rope, p: Position, enc: Encoding) -> usize {
    let line = p.line as usize;
    if line >= rope.len_lines() {
        return rope.len_chars();
    }
    let start = rope.line_to_char(line);
    let mut units = 0;
    let target = p.character as usize;
    for (i, c) in rope.line(line).chars().enumerate() {
        let n = enc.units(c);
        if c == '\n' || units + n > target {
            return start + i;
        }
        units += n;
    }
    start + rope.line(line).len_chars()
}

/// Where `text` ends if it starts at `start`.
pub fn advance(start: Position, text: &str, enc: Encoding) -> Position {
    match text.rfind('\n') {
        Some(last) => Position::new(
            start.line + to_u32(text.bytes().filter(|&b| b == b'\n').count()),
            to_u32(enc.units_of(&text[last + 1..])),
        ),
        None => Position::new(start.line, start.character + to_u32(enc.units_of(text))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "aé😀\ne\u{301}x👨\u{200d}👩\u{200d}👧z\n\nfin";

    fn p(line: u32, character: u32) -> Position {
        Position::new(line, character)
    }

    #[test]
    fn utf16_with_emoji_and_accents() {
        let rope = Rope::from_str(TEXT);
        let enc = Encoding::Utf16;
        // Line 0: a(1) é(1) 😀(2) — the emoji is a surrogate pair.
        assert_eq!(to_lsp(&rope, 2, enc), p(0, 2));
        assert_eq!(to_lsp(&rope, 3, enc), p(0, 4));
        // Line 1: e + combining acute (2 chars, 1 unit each), x, family
        // emoji (3 emoji of 2 units + 2 ZWJ), z.
        assert_eq!(to_lsp(&rope, 4, enc), p(1, 0));
        assert_eq!(to_lsp(&rope, 6, enc), p(1, 2));
        assert_eq!(to_lsp(&rope, 7, enc), p(1, 3));
        assert_eq!(to_lsp(&rope, 12, enc), p(1, 11));
        for pos in 0..=rope.len_chars() {
            assert_eq!(from_lsp(&rope, to_lsp(&rope, pos, enc), enc), pos);
        }
    }

    #[test]
    fn utf8_columns_are_bytes() {
        let rope = Rope::from_str(TEXT);
        let enc = Encoding::Utf8;
        assert_eq!(to_lsp(&rope, 2, enc), p(0, 3));
        assert_eq!(to_lsp(&rope, 3, enc), p(0, 7));
        assert_eq!(to_lsp(&rope, 6, enc), p(1, 3));
        for pos in 0..=rope.len_chars() {
            assert_eq!(from_lsp(&rope, to_lsp(&rope, pos, enc), enc), pos);
        }
    }

    #[test]
    fn out_of_range_positions_are_snapped() {
        let rope = Rope::from_str(TEXT);
        // Middle of the 😀 surrogate pair → its start.
        assert_eq!(from_lsp(&rope, p(0, 3), Encoding::Utf16), 2);
        // Inside é's utf-8 bytes → its start.
        assert_eq!(from_lsp(&rope, p(0, 2), Encoding::Utf8), 1);
        // Past the end of a line → the end of the line, before '\n'.
        assert_eq!(from_lsp(&rope, p(0, 99), Encoding::Utf16), 3);
        assert_eq!(from_lsp(&rope, p(2, 5), Encoding::Utf16), 14);
        // Past the last line → end of the text.
        assert_eq!(from_lsp(&rope, p(9, 0), Encoding::Utf16), rope.len_chars());
        assert_eq!(from_lsp(&rope, p(3, 99), Encoding::Utf8), rope.len_chars());
    }

    #[test]
    fn advance_counts_units_of_the_last_line() {
        let start = p(3, 5);
        assert_eq!(advance(start, "é😀", Encoding::Utf16), p(3, 8));
        assert_eq!(advance(start, "é😀", Encoding::Utf8), p(3, 11));
        assert_eq!(advance(start, "x\n\ny😀", Encoding::Utf16), p(5, 3));
        assert_eq!(advance(start, "x\n", Encoding::Utf8), p(4, 0));
        assert_eq!(advance(start, "", Encoding::Utf8), start);
    }

    #[test]
    fn encoding_from_the_server_choice() {
        assert_eq!(
            Encoding::from_kind(Some(&PositionEncodingKind::UTF8)),
            Encoding::Utf8
        );
        assert_eq!(Encoding::from_kind(None), Encoding::Utf16);
        assert_eq!(
            Encoding::from_kind(Some(&PositionEncodingKind::UTF32)),
            Encoding::Utf16
        );
    }
}
