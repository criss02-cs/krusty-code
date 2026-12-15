//! I file del workspace per l'omnibar: scansionati in un thread e filtrati
//! con `nucleo`, che lavora nei suoi thread. La UI legge solo i primi
//! risultati di uno snapshot, quindi resta istantanea anche con 50.000 file.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use iced::Task;
use iced::futures::channel::mpsc;
use iced::task::Handle;

use crate::background;
use ignore::{WalkBuilder, WalkState};
use nucleo::pattern::{CaseMatching, Normalization};
use nucleo::{Config, Matcher, Nucleo, Utf32String};

pub struct Files {
    root: PathBuf,
    nucleo: Nucleo<Arc<str>>,
    /// For the matched char indices of the visible rows.
    matcher: Matcher,
    query: String,
    /// Recent files (relative paths), first in the list with an empty query.
    recent: Vec<Arc<str>>,
    scan_done: Arc<AtomicBool>,
    /// Stops the scan when the omnibar closes.
    cancel: Arc<AtomicBool>,
    /// A tick is already queued: nucleo calls notify once per file.
    tick_pending: Arc<AtomicBool>,
    ticks: Handle,
}

impl Drop for Files {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.ticks.abort();
    }
}

impl Files {
    /// Starts scanning `root`. `recent` are
    /// absolute paths, most recent first.
    pub fn open(root: &Path, recent: &[PathBuf]) -> (Self, Task<()>) {
        let (tx, rx) = mpsc::unbounded();
        let tick_pending = Arc::new(AtomicBool::new(false));
        let notify = {
            let pending = Arc::clone(&tick_pending);
            Arc::new(move || {
                if !pending.swap(true, Ordering::AcqRel) {
                    let _ = tx.unbounded_send(());
                }
            })
        };
        let mut config = Config::DEFAULT;
        config.set_match_paths();
        let nucleo = Nucleo::new(config.clone(), notify.clone(), None, 1);

        let cancel = Arc::new(AtomicBool::new(false));
        let scan_done = Arc::new(AtomicBool::new(false));
        {
            let injector = nucleo.injector();
            let (root, cancel, done) = (root.to_path_buf(), cancel.clone(), scan_done.clone());
            background::start("picker", move || {
                // Even after a panic the scan is over.
                background::guard(|| {
                    scan(&root, &cancel, |rel| {
                        injector.push(rel, |rel, cols| cols[0] = Utf32String::from(&**rel));
                    })
                });
                done.store(true, Ordering::Release);
                // One more tick, for the "scanning" label.
                notify();
            });
        }

        let recent = recent
            .iter()
            .filter(|p| p.is_file())
            .filter_map(|p| p.strip_prefix(root).ok())
            .map(|rel| Arc::from(relative(rel)))
            .collect();
        let (task, ticks) = Task::run(rx, |()| ()).abortable();
        let files = Self {
            root: root.to_path_buf(),
            nucleo,
            matcher: Matcher::new(config),
            query: String::new(),
            recent,
            scan_done,
            cancel,
            tick_pending,
            ticks,
        };
        (files, task)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn scanning(&self) -> bool {
        !self.scan_done.load(Ordering::Acquire)
    }

    pub fn search(&mut self, query: &str) {
        let append = query.starts_with(&self.query);
        self.nucleo
            .pattern
            .reparse(0, query, CaseMatching::Smart, Normalization::Smart, append);
        query.clone_into(&mut self.query);
        self.nucleo.tick(10);
    }

    /// Nucleo has news (new files or new matches).
    pub fn tick(&mut self) {
        self.tick_pending.store(false, Ordering::Release);
        self.nucleo.tick(10);
    }

    /// The paths to show, with the chars that match: with an empty query the
    /// recent files first, then the matches by score.
    pub fn rows(&self, max: usize) -> Vec<(Arc<str>, Vec<u32>)> {
        let snapshot = self.nucleo.snapshot();
        let count = snapshot.matched_item_count();
        let matches = snapshot
            .matched_items(..count.min(max as u32 * 2))
            .map(|item| item.data.clone());
        let paths: Vec<Arc<str>> = if self.query.is_empty() {
            ordered_rows(&self.recent, matches, max)
        } else {
            matches.take(max).collect()
        };
        let pattern = snapshot.pattern().column_pattern(0);
        let mut matcher = self.matcher.clone();
        let with_hits = |path: Arc<str>| {
            let mut hits = Vec::new();
            let haystack = Utf32String::from(&*path);
            pattern.indices(haystack.slice(..), &mut matcher, &mut hits);
            hits.sort_unstable();
            hits.dedup();
            (path, hits)
        };
        paths.into_iter().map(with_hits).collect()
    }
}

/// Recent files first (those that exist in the workspace), then the other
/// matches, without duplicates, at most `max`.
fn ordered_rows(
    recent: &[Arc<str>],
    matches: impl Iterator<Item = Arc<str>>,
    max: usize,
) -> Vec<Arc<str>> {
    let mut rows: Vec<Arc<str>> = recent.iter().take(max).cloned().collect();
    for rel in matches {
        if rows.len() >= max {
            break;
        }
        if !rows.contains(&rel) {
            rows.push(rel);
        }
    }
    rows
}

/// Calls `found` with the path (relative to `root`, `/` separators) of every
/// file under `root`, skipping what `.gitignore` & co. exclude, `.git/` and
/// `target/`. Parallel; stops early if `cancel` is set.
pub fn scan(root: &Path, cancel: &AtomicBool, found: impl Fn(Arc<str>) + Sync) {
    WalkBuilder::new(root)
        // Dotfiles (.gitignore, .github/...) are wanted; .git is not.
        .hidden(false)
        // .gitignore applies even outside a git repository.
        .require_git(false)
        .filter_entry(|entry| {
            let is_dir = entry.file_type().is_some_and(|t| t.is_dir());
            !(is_dir && matches!(entry.file_name().to_str(), Some(".git" | "target")))
        })
        .build_parallel()
        .run(|| {
            Box::new(|entry| {
                if cancel.load(Ordering::Relaxed) {
                    return WalkState::Quit;
                }
                if let Ok(entry) = entry
                    && entry.file_type().is_some_and(|t| t.is_file())
                    && let Ok(rel) = entry.path().strip_prefix(root)
                {
                    found(Arc::from(relative(rel)));
                }
                WalkState::Continue
            })
        });
}

/// A relative path with `/` separators.
fn relative(rel: &Path) -> String {
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::Mutex;

    #[test]
    fn scan_respects_gitignore_and_skips_git_and_target() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("editor-picker-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for d in [
            "src/nested",
            ".git/objects",
            "target/debug",
            "sub/target",
            "logs",
            ".github",
        ] {
            fs::create_dir_all(dir.join(d))?;
        }
        for f in [
            "src/main.rs",
            "src/nested/è.rs",
            ".git/HEAD",
            ".git/objects/x",
            "target/debug/editor.exe",
            "sub/target/out",
            "logs/a.log",
            "notes.tmp",
            ".gitignore",
            ".github/ci.yml",
        ] {
            fs::write(dir.join(f), "")?;
        }
        fs::write(dir.join(".gitignore"), "logs/\n*.tmp\n")?;

        let found = Mutex::new(Vec::new());
        scan(&dir, &AtomicBool::new(false), |rel| {
            found.lock().expect("lock").push(rel.to_string());
        });
        let mut found = found.into_inner().expect("lock");
        found.sort();
        assert_eq!(
            found,
            vec![
                ".github/ci.yml",
                ".gitignore",
                "src/main.rs",
                "src/nested/è.rs"
            ]
        );
        fs::remove_dir_all(&dir)
    }

    #[test]
    fn recent_files_come_first_without_duplicates() {
        let a: Arc<str> = Arc::from("src/a.rs");
        let b: Arc<str> = Arc::from("src/b.rs");
        let c: Arc<str> = Arc::from("c.rs");
        let rows = ordered_rows(
            std::slice::from_ref(&b),
            [a.clone(), b.clone(), c.clone()].into_iter(),
            3,
        );
        assert_eq!(rows, vec![b, a, c]);
    }
}
