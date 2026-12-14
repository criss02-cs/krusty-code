//! Rientro di un documento ricavato dal testo: tabulazioni o spazi, e
//! quanti spazi per livello. Serve alla formattazione (le opzioni mandate al
//! server), così un progetto con 2 spazi non viene rientrato a 4.

use ropey::Rope;

/// Lines looked at: enough to decide, cheap on huge files.
const MAX_LINES: usize = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Indent {
    Tabs,
    Spaces(u32),
}

/// Used when the text says nothing (no indented lines).
pub const DEFAULT: Indent = Indent::Spaces(4);

/// The indentation most lines use. Spaces: the most frequent change of
/// indentation between consecutive lines (2, 4, 8...), so that alignment
/// (a continuation under an opening parenthesis) counts little.
pub fn detect(rope: &Rope) -> Indent {
    let mut tabs = 0usize;
    let mut spaced = 0usize;
    // counts[d] = changes of d spaces between consecutive lines (d in 1..=8).
    let mut counts = [0usize; 9];
    let mut previous = 0usize;
    for line in rope.lines().take(MAX_LINES) {
        let mut spaces = 0usize;
        let mut first = None;
        for c in line.chars() {
            match c {
                ' ' => spaces += 1,
                _ => {
                    first = Some(c);
                    break;
                }
            }
        }
        // Blank lines say nothing.
        let Some(first) = first.filter(|c| !matches!(c, '\n' | '\r')) else {
            continue;
        };
        if first == '\t' {
            tabs += 1;
            continue;
        }
        if spaces > 0 {
            spaced += 1;
        }
        let delta = spaces.abs_diff(previous);
        if (1..=8).contains(&delta) {
            counts[delta] += 1;
        }
        previous = spaces;
    }
    if tabs > spaced {
        return Indent::Tabs;
    }
    // Single spaces are alignment (e.g. ` *` in doc comments), not levels.
    let best = (2..=8)
        .filter(|&d| counts[d] > 0)
        .max_by_key(|&d| (counts[d], usize::from(d == 4)));
    match best {
        Some(d) => Indent::Spaces(d as u32),
        None => DEFAULT,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detect_str(text: &str) -> Indent {
        detect(&Rope::from_str(text))
    }

    #[test]
    fn two_spaces() {
        let text = "class A {\n  f() {\n    if (x) {\n      y();\n    }\n  }\n}\n";
        assert_eq!(detect_str(text), Indent::Spaces(2));
    }

    #[test]
    fn four_spaces_with_alignment() {
        let text = "fn main() {\n    let x = f(a,\n              b);\n    if x {\n        y();\n    }\n}\n";
        assert_eq!(detect_str(text), Indent::Spaces(4));
    }

    #[test]
    fn tabs() {
        let text = "func main() {\n\tif x {\n\t\ty()\n\t}\n}\n";
        assert_eq!(detect_str(text), Indent::Tabs);
    }

    #[test]
    fn no_indentation_is_the_default() {
        assert_eq!(detect_str(""), DEFAULT);
        assert_eq!(detect_str("a\nb\n\n   \nc"), DEFAULT);
    }

    #[test]
    fn doc_comments_do_not_count_as_one_space() {
        let text = "/**\n * doc\n */\nclass A {\n  b() {}\n  c() {}\n}\n";
        assert_eq!(detect_str(text), Indent::Spaces(2));
    }
}
