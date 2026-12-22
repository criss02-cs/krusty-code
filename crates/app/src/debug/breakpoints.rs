//! I breakpoint: per file e riga, anche di file non aperti. Seguono il testo
//! dei documenti aperti e restano nella sessione della cartella.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use editor_core::transaction::Assoc;
use editor_core::{AppliedTxn, Rope};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Breakpoint {
    /// From 0.
    pub line: usize,
    /// Given by the adapter, while a session runs.
    pub id: Option<i64>,
    /// The adapter found no code there: why, if it says it.
    pub refused: Option<String>,
}

#[derive(Debug, Default)]
pub struct Breakpoints {
    /// Sorted by line, one per line; never an empty list.
    files: BTreeMap<PathBuf, Vec<Breakpoint>>,
}

impl Breakpoints {
    pub fn of(&self, path: &Path) -> &[Breakpoint] {
        self.files.get(path).map_or(&[], Vec::as_slice)
    }

    pub fn files(&self) -> impl Iterator<Item = (&PathBuf, &Vec<Breakpoint>)> {
        self.files.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// The lines of a file from 1, for the adapter.
    pub fn lines(&self, path: &Path) -> Vec<usize> {
        self.of(path).iter().map(|b| b.line + 1).collect()
    }

    pub fn toggle(&mut self, path: &Path, line: usize) {
        let list = self.files.entry(path.to_path_buf()).or_default();
        match list.binary_search_by_key(&line, |b| b.line) {
            Ok(i) => {
                list.remove(i);
            }
            Err(i) => list.insert(
                i,
                Breakpoint {
                    line,
                    ..Breakpoint::default()
                },
            ),
        }
        self.files.retain(|_, list| !list.is_empty());
    }

    /// Removes them all; the files that had some.
    pub fn clear(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.files).into_keys().collect()
    }

    pub fn set(&mut self, path: PathBuf, mut lines: Vec<usize>) {
        lines.sort_unstable();
        lines.dedup();
        let new = |line| Breakpoint {
            line,
            ..Breakpoint::default()
        };
        if !lines.is_empty() {
            self.files
                .insert(path, lines.into_iter().map(new).collect());
        }
    }

    /// A file, or a folder with files inside, has another name.
    pub fn renamed(&mut self, from: &Path, to: &Path) {
        let moved: Vec<PathBuf> = self
            .files
            .keys()
            .filter(|p| p.starts_with(from))
            .cloned()
            .collect();
        for old in moved {
            if let (Some(list), Ok(rest)) = (self.files.remove(&old), old.strip_prefix(from)) {
                let new = if rest.as_os_str().is_empty() {
                    to.to_path_buf()
                } else {
                    to.join(rest)
                };
                self.files.insert(new, list);
            }
        }
    }

    /// Follows the text of an open document.
    pub fn map(&mut self, path: &Path, changes: &[AppliedTxn]) {
        let Some(list) = self.files.get_mut(path) else {
            return;
        };
        for a in changes {
            for b in list.iter_mut() {
                b.line = map_line(b.line, a);
            }
        }
        list.dedup_by_key(|b| b.line);
    }

    /// The answer of the adapter for a file, in the order of its lines.
    pub fn answered(&mut self, path: &Path, states: &[editor_dap::types::Breakpoint]) {
        let list = self.files.get_mut(path).into_iter().flatten();
        for (b, state) in list.zip(states) {
            b.id = state.id;
            b.refused = refused(state);
        }
    }

    /// The adapter changed its mind about one (a library was loaded).
    pub fn changed(&mut self, state: &editor_dap::types::Breakpoint) {
        if state.id.is_none() {
            return;
        }
        let mut all = self.files.values_mut().flatten();
        if let Some(b) = all.find(|b| b.id == state.id) {
            b.refused = refused(state);
        }
    }

    /// The session is over: nothing is known about them any more.
    pub fn forget(&mut self) {
        for b in self.files.values_mut().flatten() {
            b.id = None;
            b.refused = None;
        }
    }
}

/// Where the code of `line` is after a change.
pub fn map_line(line: usize, a: &AppliedTxn) -> usize {
    let pos = a.txn.map_pos(code_start(&a.before, line), Assoc::After);
    a.after.char_to_line(pos.min(a.after.len_chars()))
}

fn refused(state: &editor_dap::types::Breakpoint) -> Option<String> {
    let why = || state.message.clone().unwrap_or_default();
    (!state.verified).then(why)
}

/// The first char of the line that is not a blank: what is typed before it
/// pushes the code, and its breakpoint, away.
fn code_start(rope: &Rope, line: usize) -> usize {
    let line = line.min(rope.len_lines() - 1);
    let blanks = rope.line(line).chars();
    let blanks = blanks.take_while(|c| matches!(c, ' ' | '\t')).count();
    rope.line_to_char(line) + blanks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_per_line_in_order() {
        let mut all = Breakpoints::default();
        let a = Path::new("a");
        for line in [7, 2, 5, 2] {
            all.toggle(a, line);
        }
        assert_eq!(all.lines(a), [6, 8]);
        all.toggle(a, 7);
        all.toggle(a, 5);
        assert!(all.is_empty());
    }

    #[test]
    fn they_follow_a_folder() {
        let mut all = Breakpoints::default();
        all.set("src/a/b.x".into(), vec![3, 1, 3]);
        all.set("src/ab.x".into(), vec![1]);
        all.renamed(Path::new("src/a"), Path::new("src/c"));
        assert_eq!(all.lines(Path::new("src/c/b.x")), [2, 4]);
        assert_eq!(all.lines(Path::new("src/ab.x")), [2]);
        all.renamed(Path::new("src/ab.x"), Path::new("z.x"));
        assert_eq!(all.lines(Path::new("z.x")), [2]);
    }

    #[test]
    fn the_adapter_says_which_are_good() {
        let state = |id, verified| editor_dap::types::Breakpoint {
            id: Some(id),
            verified,
            message: None,
        };
        let mut all = Breakpoints::default();
        let a = Path::new("a");
        all.set(a.into(), vec![1, 2]);
        all.answered(a, &[state(10, false), state(11, true)]);
        let bad = |all: &Breakpoints| -> Vec<bool> {
            all.of(a).iter().map(|b| b.refused.is_some()).collect()
        };
        assert_eq!(bad(&all), [true, false]);
        all.changed(&state(10, true));
        assert_eq!(bad(&all), [false, false]);
        all.changed(&state(11, false));
        all.forget();
        assert_eq!(bad(&all), [false, false]);
    }
}
