//! Differenze per righe tra il testo di riferimento e quello in memoria.

use std::ops::Range;
use std::time::{Duration, Instant};

use similar::{Algorithm, DiffTag, capture_diff_slices_deadline};

/// Past it the diff is coarser (still right, not minimal).
const DEADLINE: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Added,
    Modified,
    Removed,
}

/// Lines `old` of the reference text became lines `new`; one of the two may
/// be empty. Lines are those ended by `\n`, plus the last if it has none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    pub old: Range<usize>,
    pub new: Range<usize>,
}

impl Hunk {
    pub fn kind(&self) -> Kind {
        if self.old.is_empty() {
            Kind::Added
        } else if self.new.is_empty() {
            Kind::Removed
        } else {
            Kind::Modified
        }
    }
}

fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

pub fn hunks(base: &str, text: &str) -> Vec<Hunk> {
    let (old, new) = (lines(base), lines(text));
    let deadline = Some(Instant::now() + DEADLINE);
    capture_diff_slices_deadline(Algorithm::Myers, &old, &new, deadline)
        .into_iter()
        .filter(|op| op.tag() != DiffTag::Equal)
        .map(|op| Hunk {
            old: op.old_range(),
            new: op.new_range(),
        })
        .collect()
}

/// To undo a hunk: lines `lines` of the text are replaced by `text`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revert {
    pub lines: Range<usize>,
    pub text: String,
}

pub fn revert(base: &str, hunk: &Hunk) -> Revert {
    let text = base
        .split_inclusive('\n')
        .skip(hunk.old.start)
        .take(hunk.old.len())
        .collect();
    Revert {
        lines: hunk.new.clone(),
        text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(text: &str, r: &Revert) -> String {
        let all = lines(text);
        let mut out = all[..r.lines.start].concat();
        out.push_str(&r.text);
        out.push_str(&all[r.lines.end..].concat());
        out
    }

    #[test]
    fn kinds() {
        let hunks = |a, b| -> Vec<_> {
            hunks(a, b)
                .into_iter()
                .map(|h| (h.kind(), h.old, h.new))
                .collect()
        };
        assert_eq!(hunks("a\nb\n", "a\nb\n"), []);
        assert_eq!(hunks("a\nb\n", "a\nx\nb\n"), [(Kind::Added, 1..1, 1..2)]);
        assert_eq!(hunks("a\nb\nc\n", "a\nc\n"), [(Kind::Removed, 1..2, 1..1)]);
        assert_eq!(hunks("a\nb\n", "a\nB\n"), [(Kind::Modified, 1..2, 1..2)]);
        // Only the end of the last line.
        assert_eq!(hunks("a\nb\n", "a\nb"), [(Kind::Modified, 1..2, 1..2)]);
        assert_eq!(hunks("", "a\n"), [(Kind::Added, 0..0, 0..1)]);
        assert_eq!(hunks("a\n", ""), [(Kind::Removed, 0..1, 0..0)]);
    }

    /// On pseudo-random texts: undoing every hunk, from the last, gives the
    /// reference text back.
    #[test]
    fn reverting_gives_the_base_back() {
        let mut seed = 7_u32;
        let mut random = move |n: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) % n
        };
        for _ in 0..500 {
            let mut text = || -> String {
                let count = random(8);
                let lines = (0..count).map(|_| ["a\n", "b\n", "c\n", "\n"][random(4) as usize]);
                let mut text: String = lines.collect();
                if random(3) == 0 {
                    text.pop();
                }
                text
            };
            let (base, new) = (text(), text());
            let all = hunks(&base, &new);
            let mut reverted = new.clone();
            for h in all.iter().rev() {
                reverted = apply(&reverted, &revert(&base, h));
            }
            assert_eq!(reverted, base, "{base:?} {new:?}");
            // Never two that touch: they would be one.
            assert!(all.windows(2).all(|w| w[0].new.end < w[1].new.start));
        }
    }
}
