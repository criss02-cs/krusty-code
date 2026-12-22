//! I conflitti che git lascia in un file (`<<<<<<<`, `=======`, `>>>>>>>`, e
//! `|||||||` prima dell'originale con diff3): trovarli e sceglierne una parte.

use std::ops::Range;

use ropey::{Rope, RopeSlice};

/// All in lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    /// Markers included.
    pub lines: Range<usize>,
    /// The first version: usually that of the branch in use (with a rebase,
    /// that of the other one).
    pub first: Range<usize>,
    pub second: Range<usize>,
    /// What git calls the two versions, after the markers; maybe empty.
    pub names: (String, String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    First,
    Second,
    Both,
}

/// The name after a marker, if `line` is that marker.
fn marker(line: RopeSlice<'_>, c: char) -> Option<String> {
    let mut chars = line.chars();
    if !(0..7).all(|_| chars.next() == Some(c)) {
        return None;
    }
    match chars.next() {
        None | Some('\n') => Some(String::new()),
        Some(' ') => Some(chars.collect::<String>().trim().to_owned()),
        Some(_) => None,
    }
}

/// The conflicts of the text, in order; one without all of its markers is
/// not one.
pub fn conflicts(rope: &Rope) -> Vec<Conflict> {
    let mut out = Vec::new();
    // Start, name, end of the first version, start of the second.
    let mut open: Option<(usize, String, Option<usize>, Option<usize>)> = None;
    for (i, line) in rope.lines().enumerate() {
        if let Some(name) = marker(line, '<') {
            open = Some((i, name, None, None));
            continue;
        }
        let Some((start, name, end, second)) = &mut open else {
            continue;
        };
        match second {
            None if marker(line, '|').is_some() => *end = end.or(Some(i)),
            None if marker(line, '=').is_some() => {
                *end = end.or(Some(i));
                *second = Some(i + 1);
            }
            None => {}
            Some(second) => {
                let Some(other) = marker(line, '>') else {
                    continue;
                };
                out.push(Conflict {
                    lines: *start..i + 1,
                    first: *start + 1..end.unwrap_or(*second - 1),
                    second: *second..i,
                    names: (std::mem::take(name), other),
                });
                open = None;
            }
        }
    }
    out
}

/// The change that leaves only `keep` of `conflict`: from, to (chars), text.
pub fn keep(rope: &Rope, conflict: &Conflict, keep: Keep) -> (usize, usize, String) {
    let chars = |lines: &Range<usize>| rope.line_to_char(lines.start)..rope.line_to_char(lines.end);
    let mut text = String::new();
    for (lines, wanted) in [
        (&conflict.first, keep != Keep::Second),
        (&conflict.second, keep != Keep::First),
    ] {
        if wanted {
            text.extend(rope.slice(chars(lines)).chunks());
        }
    }
    let whole = chars(&conflict.lines);
    (whole.start, whole.end, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "a\n<<<<<<< HEAD\nmia\n=======\nsua 1\nsua 2\n>>>>>>> altro ramo\nb\n\
                        <<<<<<< x\n||||||| base\nprima\n=======\n>>>>>>> y";

    fn kept(text: &str, i: usize, what: Keep) -> String {
        let mut rope = Rope::from_str(text);
        let (from, to, new) = keep(&rope, &conflicts(&rope)[i], what);
        rope.remove(from..to);
        rope.insert(from, &new);
        rope.to_string()
    }

    #[test]
    fn conflicts_are_found_with_their_names() {
        let found = conflicts(&Rope::from_str(TEXT));
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].lines, 1..7);
        assert_eq!((&found[0].first, &found[0].second), (&(2..3), &(4..6)));
        assert_eq!(found[0].names, ("HEAD".into(), "altro ramo".into()));
        // Empty on both sides; the original is not one of them.
        assert_eq!((&found[1].first, &found[1].second), (&(9..9), &(12..12)));
        assert_eq!(found[1].lines, 8..13);
    }

    #[test]
    fn what_only_looks_like_a_conflict_is_not() {
        for text in [
            "Titolo\n=======\n",
            "<<<<<<< HEAD\na\n",
            "<<<<<<< HEAD\na\n>>>>>>> b\n",
            "<<<<<<<<\na\n=======\nb\n>>>>>>> b\n",
            " <<<<<<< HEAD\n=======\n>>>>>>> b\n",
        ] {
            assert_eq!(conflicts(&Rope::from_str(text)), [], "{text}");
        }
    }

    #[test]
    fn a_side_or_both_are_kept() {
        let rest = "b\n<<<<<<< x\n||||||| base\nprima\n=======\n>>>>>>> y";
        let with = |middle: &str| format!("a\n{middle}{rest}");
        assert_eq!(kept(TEXT, 0, Keep::First), with("mia\n"));
        assert_eq!(kept(TEXT, 0, Keep::Second), with("sua 1\nsua 2\n"));
        assert_eq!(kept(TEXT, 0, Keep::Both), with("mia\nsua 1\nsua 2\n"));
        assert!(kept(TEXT, 1, Keep::Both).ends_with("altro ramo\nb\n"));
    }
}
