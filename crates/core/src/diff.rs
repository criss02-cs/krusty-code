//! Modifiche minime: una sostituzione grande (un formatter che riscrive
//! righe intere o tutto il file) diventa tante piccole, così cursori,
//! diagnostiche e segnalibri mappati attraverso la transazione restano dove
//! il testo non cambia. Diff per righe (Myers, con una scadenza), poi per le
//! righe cambiate una a una un diff per caratteri.

use std::time::{Duration, Instant};

use ropey::Rope;
use similar::{Algorithm, DiffOp, DiffTag, capture_diff_slices_deadline};

/// Beyond this the line diff gives up and stops refining (a still correct,
/// coarser result).
const DEADLINE: Duration = Duration::from_millis(100);

/// The same replacements as `edits` (sorted, disjoint `(from, to, text)` in
/// chars of `rope`), split into the smallest edits we can find.
pub fn minimize(rope: &Rope, edits: Vec<(usize, usize, String)>) -> Vec<(usize, usize, String)> {
    let deadline = Instant::now() + DEADLINE;
    let mut out = Vec::new();
    for (from, to, new) in edits {
        let to = to.min(rope.len_chars());
        let from = from.min(to);
        let old = rope.slice(from..to).to_string();
        split(&old, &new, from, deadline, &mut out);
    }
    out
}

/// Like [`minimize`], but only what changes lines `first..=last` (formatting
/// a selection with a server that formats whole files). A group of lines
/// that changes in more than its spaces is taken whole: a part of it would
/// not make sense.
pub fn minimize_lines(
    rope: &Rope,
    edits: Vec<(usize, usize, String)>,
    first: usize,
    last: usize,
) -> Vec<(usize, usize, String)> {
    let deadline = Instant::now() + DEADLINE;
    let old = rope.to_string();
    let new = crate::transaction::Transaction::replace(rope, edits);
    let mut changed = rope.clone();
    new.apply(&mut changed);
    let new = changed.to_string();
    let a: Vec<&str> = old.split_inclusive('\n').collect();
    let b: Vec<&str> = new.split_inclusive('\n').collect();
    let start = |line: usize| match line {
        l if l < a.len() => rope.line_to_char(l),
        _ => rope.len_chars(),
    };
    let squeezed = |s: &str| s.split_whitespace().collect::<String>();
    let mut out = Vec::new();
    for op in capture_diff_slices_deadline(Algorithm::Myers, &a, &b, Some(deadline)) {
        let (_, from, to) = op.as_tag_tuple();
        if op.tag() == DiffTag::Equal {
            continue;
        }
        let spaces = from.len() == to.len()
            && from
                .clone()
                .zip(to.clone())
                .all(|(o, n)| squeezed(a[o]) == squeezed(b[n]));
        if spaces {
            for (o, n) in from.zip(to) {
                if (first..=last).contains(&o) {
                    chars(a[o], b[n], start(o), deadline, &mut out);
                }
            }
            continue;
        }
        let touched = if from.is_empty() {
            first < from.start && from.start <= last
        } else {
            from.start <= last && first < from.end
        };
        if touched {
            let old = a[from.clone()].concat();
            let new = b[to].concat();
            split(&old, &new, start(from.start), deadline, &mut out);
        }
    }
    out
}

fn split(
    old: &str,
    new: &str,
    at: usize,
    deadline: Instant,
    out: &mut Vec<(usize, usize, String)>,
) {
    let a: Vec<&str> = old.split_inclusive('\n').collect();
    let b: Vec<&str> = new.split_inclusive('\n').collect();
    if a.len() <= 1 && b.len() <= 1 {
        chars(old, new, at, deadline, out);
        return;
    }
    // Char offset (from `at`) of each old line, and of the end.
    let mut starts = Vec::with_capacity(a.len() + 1);
    let mut pos = at;
    for line in &a {
        starts.push(pos);
        pos += line.chars().count();
    }
    starts.push(pos);
    for op in capture_diff_slices_deadline(Algorithm::Myers, &a, &b, Some(deadline)) {
        match op {
            DiffOp::Equal { .. } => {}
            DiffOp::Delete {
                old_index, old_len, ..
            } => out.push((
                starts[old_index],
                starts[old_index + old_len],
                String::new(),
            )),
            DiffOp::Insert {
                old_index,
                new_index,
                new_len,
            } => out.push((
                starts[old_index],
                starts[old_index],
                b[new_index..new_index + new_len].concat(),
            )),
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                if old_len == new_len {
                    // Line by line (reindentation): each keeps its unchanged part.
                    for k in 0..old_len {
                        let at = starts[old_index + k];
                        chars(a[old_index + k], b[new_index + k], at, deadline, out);
                    }
                } else {
                    let old = a[old_index..old_index + old_len].concat();
                    let new = b[new_index..new_index + new_len].concat();
                    chars(&old, &new, starts[old_index], deadline, out);
                }
            }
        }
    }
}

/// `old` (at char `at`) becomes `new`: a diff of the chars.
fn chars(
    old: &str,
    new: &str,
    at: usize,
    deadline: Instant,
    out: &mut Vec<(usize, usize, String)>,
) {
    if old == new {
        return;
    }
    let a: Vec<char> = old.chars().collect();
    let b: Vec<char> = new.chars().collect();
    for op in capture_diff_slices_deadline(Algorithm::Myers, &a, &b, Some(deadline)) {
        let (o, ol, n, nl) = match op {
            DiffOp::Equal { .. } => continue,
            DiffOp::Delete {
                old_index, old_len, ..
            } => (old_index, old_len, 0, 0),
            DiffOp::Insert {
                old_index,
                new_index,
                new_len,
            } => (old_index, 0, new_index, new_len),
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => (old_index, old_len, new_index, new_len),
        };
        out.push((at + o, at + o + ol, b[n..n + nl].iter().collect()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Transaction;
    use crate::transaction::Assoc;

    /// Minimizing keeps the result and returns small edits.
    fn check(text: &str, edits: Vec<(usize, usize, &str)>) -> Vec<(usize, usize, String)> {
        let rope = Rope::from_str(text);
        let edits: Vec<_> = edits
            .into_iter()
            .map(|(a, b, s)| (a, b, s.to_owned()))
            .collect();
        let mut expected = rope.clone();
        Transaction::replace(&rope, edits.clone()).apply(&mut expected);
        let small = minimize(&rope, edits);
        let mut got = rope.clone();
        Transaction::replace(&rope, small.clone()).apply(&mut got);
        assert_eq!(got, expected);
        small
    }

    #[test]
    fn whole_file_rewrite_keeps_positions_in_unchanged_text() {
        let old = "fn  é() {\n\tlet x=1;\nlet 😀 = 2;\n}\n";
        let new = "fn é() {\n    let x = 1;\nlet 😀 = 2;\n}\n";
        let len = old.chars().count();
        let small = check(old, vec![(0, len, new)]);
        let changed: usize = small
            .iter()
            .map(|(a, b, t)| b - a + t.chars().count())
            .sum();
        assert!(changed <= 8, "{small:?}");
        // A cursor on `x`, on `1` and on the emoji stays on them.
        let txn = Transaction::replace(&Rope::from_str(old), small);
        let pos = |text: &str, c: char| text.chars().position(|x| x == c).unwrap();
        for c in ['x', '1', '😀', '}'] {
            assert_eq!(txn.map_pos(pos(old, c), Assoc::After), pos(new, c), "{c}");
        }
    }

    #[test]
    fn inserted_and_deleted_lines() {
        let small = check("a\nb\nc\n", vec![(0, 6, "a\nx\nb\n")]);
        assert_eq!(small, vec![(2, 2, "x\n".into()), (4, 6, String::new())]);
        // Several edits, also without a final newline.
        let small = check("uno due\ntre", vec![(0, 3, "UNO"), (8, 11, "tre\n")]);
        assert_eq!(small.last(), Some(&(11, 11, "\n".into())));
        assert!(check("abc", vec![(0, 3, "abc")]).is_empty());
    }

    #[test]
    fn only_the_lines_asked_change() {
        let rope = Rope::from_str("a  b\n  c\nd( e,\n f)\n  g\n");
        let new = "a b\nc\nd(e, f)\n\ng\n";
        let only = |first, last| {
            let edits = vec![(0, rope.len_chars(), new.to_owned())];
            let mut rope = rope.clone();
            for (from, to, text) in minimize_lines(&rope, edits, first, last).into_iter().rev() {
                rope.remove(from..to);
                rope.insert(from, &text);
            }
            rope.to_string()
        };
        assert_eq!(only(0, 4), new);
        assert_ne!(only(3, 3), rope.to_string());
        let rope2 = Rope::from_str("  a\n  b\n  c\n");
        let edits = vec![(0, rope2.len_chars(), "a\nb\nc\n".to_owned())];
        assert_eq!(minimize_lines(&rope2, edits, 1, 1), [(4, 6, String::new())]);
    }
}
