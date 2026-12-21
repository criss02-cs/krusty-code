//! Inlay hint dentro una riga: l'etichetta entra nel testo di cui si fa lo
//! shaping, e [`Slots`] traduce tra i byte della riga e quelli del testo con
//! le etichette. Il documento non le contiene: cursore e selezioni passano
//! accanto, mai dentro.

use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

use editor_core::grapheme::{line_end, line_start};
use editor_core::ropey::Rope;
use editor_syntax::Span;

use crate::theme::INLAY;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hint {
    /// The char it is before.
    pub pos: usize,
    /// It belongs to the text after it (the name of a parameter): the caret
    /// stays between the two. Otherwise (a type) to the text before it.
    pub leads: bool,
    /// With the spaces around the label.
    pub text: Arc<str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Slot {
    /// Of the line.
    byte: usize,
    leads: bool,
    /// Where it is in the shaped text.
    shaped: Range<usize>,
    /// The same, without the spaces around.
    label: Range<usize>,
}

/// The hints of a line, in order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Slots(Vec<Slot>);

impl Slots {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn shift(&self, byte: usize, passed: impl Fn(&Slot) -> bool) -> usize {
        let passed = self.0.iter().take_while(|s| passed(s));
        byte + passed.map(|s| s.shaped.len()).sum::<usize>()
    }

    /// Where the caret before `byte` is in the shaped text.
    pub fn caret(&self, byte: usize) -> usize {
        self.shift(byte, |s| s.byte < byte || (s.byte == byte && s.leads))
    }

    /// `byte`, past the hints that are there.
    pub fn after(&self, byte: usize) -> usize {
        self.shift(byte, |s| s.byte <= byte)
    }

    /// `byte`, before the hints that are there.
    pub fn before(&self, byte: usize) -> usize {
        self.shift(byte, |s| s.byte < byte)
    }

    /// The byte of the line at `shaped`; over a hint, the one it is at.
    pub fn byte(&self, shaped: usize) -> usize {
        let mut shift = 0;
        for s in &self.0 {
            if shaped < s.shaped.start {
                break;
            }
            if shaped < s.shaped.end {
                return s.byte;
            }
            shift += s.shaped.len();
        }
        shaped - shift
    }

    pub fn labels(&self) -> impl Iterator<Item = Range<usize>> {
        self.0.iter().map(|s| s.label.clone())
    }
}

/// `text` (line `line` of `rope`) and its colors with the hints inside.
/// `hints`: of the whole document, sorted by position, at each position
/// those that do not lead first.
pub fn weave<'a>(
    text: &'a str,
    spans: &'a [Span],
    rope: &Rope,
    line: usize,
    hints: &[Hint],
) -> (Cow<'a, str>, Cow<'a, [Span]>, Slots) {
    let (start, end) = (line_start(rope, line), line_end(rope, line));
    let from = hints.partition_point(|h| h.pos < start);
    let here = hints[from..].iter().take_while(|h| h.pos <= end);
    let line_byte = rope.line_to_byte(line);
    let mut woven = String::new();
    let mut slots = Vec::new();
    let mut at = 0;
    for hint in here {
        let byte = rope.char_to_byte(hint.pos) - line_byte;
        woven.push_str(&text[at..byte]);
        at = byte;
        let shaped = woven.len()..woven.len() + hint.text.len();
        let lead = hint.text.len() - hint.text.trim_start().len();
        slots.push(Slot {
            byte,
            leads: hint.leads,
            label: shaped.start + lead..shaped.start + hint.text.trim_end().len(),
            shaped,
        });
        woven.push_str(&hint.text);
    }
    if slots.is_empty() {
        return (text.into(), spans.into(), Slots::default());
    }
    woven.push_str(&text[at..]);
    let slots = Slots(slots);
    let colored = color(spans, &slots);
    (woven.into(), colored.into(), slots)
}

/// `spans` moved past the hints (cut by those inside them), and the hints.
fn color(spans: &[Span], slots: &Slots) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::with_capacity(spans.len() + slots.0.len());
    for s in spans {
        let mut start = s.start;
        let inside = slots
            .0
            .iter()
            .filter(|h| s.start < h.byte && h.byte < s.end);
        for end in inside.map(|h| h.byte).chain([s.end]) {
            if start < end {
                out.push(Span {
                    start: slots.after(start),
                    end: slots.before(end),
                    highlight: s.highlight,
                });
            }
            start = end;
        }
    }
    out.extend(slots.0.iter().map(|s| Span {
        start: s.shaped.start,
        end: s.shaped.end,
        highlight: INLAY,
    }));
    out.sort_by_key(|s| s.start);
    out
}

#[cfg(test)]
mod tests {
    use editor_syntax::Highlight;

    use super::*;

    fn hint(pos: usize, leads: bool, text: &str) -> Hint {
        Hint {
            pos,
            leads,
            text: text.into(),
        }
    }

    #[test]
    fn hints_enter_the_line_and_bytes_go_around_them() {
        // The second line; `è` is two bytes.
        let rope = Rope::from_str("zero\nlet è = f(x)\nfine");
        let hints = [
            hint(0, false, "altrove"),
            hint(10, false, ": u8"),
            hint(15, true, "a: "),
            hint(17, false, "!"),
        ];
        let text = "let è = f(x)";
        let blue = Highlight(1);
        let span = |start, end, highlight| Span {
            start,
            end,
            highlight,
        };
        let spans = [span(0, 3, blue), span(4, 13, blue)];
        let (woven, colors, slots) = weave(text, &spans, &rope, 1, &hints);
        assert_eq!(woven, "let è: u8 = f(a: x)!");
        // The caret: before a type, after the name of a parameter.
        assert_eq!(&woven[slots.caret(6)..], ": u8 = f(a: x)!");
        assert_eq!(&woven[slots.caret(11)..], "x)!");
        assert_eq!(&woven[slots.after(6)..slots.before(11)], " = f(");
        assert_eq!(&woven[slots.caret(13)..], "!");
        // Back; from inside a hint, where it is.
        for byte in [0, 4, 6, 7, 10, 11, 12, 13] {
            assert_eq!(slots.byte(slots.caret(byte)), byte);
        }
        assert_eq!(slots.byte(8), 6);
        assert_eq!(slots.byte(woven.len()), 13);
        let labels: Vec<_> = slots.labels().map(|l| &woven[l]).collect();
        assert_eq!(labels, [": u8", "a:", "!"]);
        let colored: Vec<_> = colors
            .iter()
            .map(|s| (&woven[s.start..s.end], s.highlight == INLAY))
            .collect();
        assert_eq!(
            colored,
            [
                ("let", false),
                ("è", false),
                (": u8", true),
                (" = f(", false),
                ("a: ", true),
                ("x)", false),
                ("!", true),
            ]
        );
        // A line without: as it is.
        let (woven, _, slots) = weave("fine", &[], &rope, 2, &hints);
        assert!(matches!(woven, Cow::Borrowed("fine")) && slots.is_empty());
    }
}
