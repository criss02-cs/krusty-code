//! File watcher del workspace: `notify` con debounce, eventi semplificati
//! (creato, cambiato, eliminato, rinominato), file ignorati da `.gitignore`,
//! `.git/` e i file temporanei dei nostri salvataggi esclusi.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use notify_debouncer_full::notify::event::{ModifyKind, RenameMode};
use notify_debouncer_full::notify::{EventKind, RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{DebounceEventResult, Debouncer, RecommendedCache, new_debouncer};

pub use notify_debouncer_full::notify::Error;

const DEBOUNCE: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FsEvent {
    Created(PathBuf),
    Changed(PathBuf),
    Removed(PathBuf),
    Renamed(PathBuf, PathBuf),
    /// Events were lost (buffer overflow): everything may have changed.
    Rescan,
}

/// Which paths under the root the watcher reports.
#[derive(Debug)]
pub struct Filter {
    root: PathBuf,
    /// The `.gitignore` of each folder seen (`None`: it has none).
    gitignores: HashMap<PathBuf, Option<Gitignore>>,
    /// Ends of our own temporary files (`.<name>.<pid>.tmp`, see `save.rs`).
    tmp_suffix: String,
}

impl Filter {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            gitignores: HashMap::new(),
            tmp_suffix: format!(".{}.tmp", std::process::id()),
        }
    }

    fn gitignore(&mut self, dir: &Path) -> Option<&Gitignore> {
        self.gitignores
            .entry(dir.to_path_buf())
            .or_insert_with(|| {
                let file = dir.join(".gitignore");
                if !file.is_file() {
                    return None;
                }
                let mut builder = GitignoreBuilder::new(dir);
                builder.add(file);
                builder.build().ok()
            })
            .as_ref()
    }

    /// Whether to report `path`. A changed `.gitignore` is read again.
    pub fn accepts(&mut self, path: &Path) -> bool {
        let name = path.file_name().map(|n| n.to_string_lossy());
        if name.as_deref() == Some(".gitignore")
            && let Some(dir) = path.parent()
        {
            self.gitignores.remove(dir);
        }
        if name.is_some_and(|n| n.starts_with('.') && n.ends_with(&self.tmp_suffix)) {
            return false;
        }
        let Ok(relative) = path.strip_prefix(&self.root) else {
            // Outside the root (the global configuration): always.
            return true;
        };
        let mut parts = relative.components();
        match parts.next().map(|c| c.as_os_str()) {
            Some(first) if first == ".git" => return false,
            // The project's configuration, even if ignored.
            Some(first) if first == ".krustycode" => return true,
            _ => {}
        }
        // The deepest `.gitignore` with an opinion decides.
        let is_dir = path.is_dir();
        let mut ignored = false;
        let mut dir = self.root.clone();
        let dirs = relative.parent().into_iter().flat_map(Path::components);
        let mut chain = vec![dir.clone()];
        for part in dirs {
            dir.push(part);
            chain.push(dir.clone());
        }
        for dir in chain {
            if let Some(gi) = self.gitignore(&dir) {
                match gi.matched_path_or_any_parents(path, is_dir) {
                    Match::Ignore(_) => ignored = true,
                    Match::Whitelist(_) => ignored = false,
                    Match::None => {}
                }
            }
        }
        !ignored
    }

    /// The events `notify` gave, simplified and filtered.
    fn translate(&mut self, events: &[notify_debouncer_full::DebouncedEvent]) -> Vec<FsEvent> {
        let mut out: Vec<FsEvent> = Vec::new();
        for event in events {
            if event.need_rescan() {
                out.push(FsEvent::Rescan);
                continue;
            }
            let paths = &event.paths;
            let simple = match (event.kind, paths.as_slice()) {
                (EventKind::Access(_), _) | (_, []) => continue,
                (EventKind::Modify(ModifyKind::Name(RenameMode::Both)), [from, to, ..]) => {
                    match (self.accepts(from), self.accepts(to)) {
                        (true, true) => FsEvent::Renamed(from.clone(), to.clone()),
                        (true, false) => FsEvent::Removed(from.clone()),
                        (false, true) => FsEvent::Created(to.clone()),
                        (false, false) => continue,
                    }
                }
                (kind, [path, ..]) => {
                    if !self.accepts(path) {
                        continue;
                    }
                    let path = path.clone();
                    match kind {
                        EventKind::Create(_)
                        | EventKind::Modify(ModifyKind::Name(RenameMode::To)) => {
                            FsEvent::Created(path)
                        }
                        EventKind::Remove(_)
                        | EventKind::Modify(ModifyKind::Name(RenameMode::From)) => {
                            FsEvent::Removed(path)
                        }
                        EventKind::Modify(ModifyKind::Name(_)) if path.exists() => {
                            FsEvent::Created(path)
                        }
                        EventKind::Modify(ModifyKind::Name(_)) => FsEvent::Removed(path),
                        _ if path.exists() => FsEvent::Changed(path),
                        _ => FsEvent::Removed(path),
                    }
                }
            };
            if out.last() != Some(&simple) {
                out.push(simple);
            }
        }
        out
    }
}

/// Watches the root (recursively) and some more folders (the global
/// configuration); stops when dropped.
pub struct Watcher {
    _debouncer: Debouncer<RecommendedWatcher, RecommendedCache>,
}

impl Watcher {
    /// Without a `root` only the `extra` folders are watched.
    /// Reads all the folders (on macOS and Windows), so it can be slow: not
    /// for the UI thread. What changes meanwhile is reported at the end.
    /// `on_events` is called on the watcher's thread with each batch.
    pub fn new(
        root: Option<&Path>,
        extra: &[PathBuf],
        on_events: impl Fn(Vec<FsEvent>) + Send + 'static,
    ) -> Result<Self, Error> {
        let filter = Arc::new(Mutex::new(Filter::new(root.unwrap_or(Path::new("")))));
        let mut debouncer = new_debouncer(DEBOUNCE, None, move |result: DebounceEventResult| {
            let events = match result {
                Ok(events) => {
                    let Ok(mut filter) = filter.lock() else {
                        return;
                    };
                    filter.translate(&events)
                }
                // Errors of the backend: better look at everything again.
                Err(_) => vec![FsEvent::Rescan],
            };
            if !events.is_empty() {
                on_events(events);
            }
        })?;
        // The root last: on macOS each new folder restarts the stream of
        // events, and those of a long scan of the root could be lost.
        for dir in extra {
            if dir.is_dir() {
                debouncer.watch(dir, RecursiveMode::Recursive)?;
            }
        }
        if let Some(root) = root {
            debouncer.watch(root, RecursiveMode::Recursive)?;
        }
        Ok(Self {
            _debouncer: debouncer,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Instant;

    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("editor-watch-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            // Without `\\?\` (as the workspace has it).
            Self(std::path::absolute(&dir).unwrap())
        }

        fn file(&self, rel: &str, text: &str) -> PathBuf {
            let path = self.0.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_filter_follows_gitignore() {
        let dir = TempDir::new("filter");
        dir.file(".gitignore", "*.log\ntarget/\n");
        dir.file("sub/.gitignore", "!keep.log\nlocal.txt\n");
        dir.file("target/debug/x", "");
        let mut filter = Filter::new(&dir.0);
        let accepts = |f: &mut Filter, rel: &str| f.accepts(&dir.0.join(rel));
        assert!(accepts(&mut filter, "src/main.rs"));
        assert!(!accepts(&mut filter, "a.log"));
        assert!(!accepts(&mut filter, "target/debug/x"));
        assert!(!accepts(&mut filter, ".git/index"));
        assert!(accepts(&mut filter, "sub/keep.log"));
        assert!(!accepts(&mut filter, "sub/local.txt"));
        assert!(accepts(&mut filter, "local.txt"));
        assert!(!accepts(
            &mut filter,
            &format!(".main.rs.{}.tmp", std::process::id())
        ));
        assert!(accepts(&mut filter, ".krustycode/config.toml"));
        // A new .gitignore is read when it changes.
        dir.file(".gitignore", "*.rs\n");
        assert!(accepts(&mut filter, ".gitignore"));
        assert!(!accepts(&mut filter, "src/main.rs"));
    }

    #[test]
    fn events_arrive_filtered() {
        let dir = TempDir::new("events");
        dir.file(".gitignore", "*.log\n");
        let (tx, rx) = mpsc::channel();
        let _watcher = Watcher::new(Some(&dir.0), &[], move |events| {
            let _ = tx.send(events);
        })
        .unwrap();
        // The watcher starts in its thread.
        std::thread::sleep(Duration::from_millis(100));
        let a = dir.file("a.txt", "1");
        dir.file("b.log", "1");
        let mut seen = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline
            && !seen
                .iter()
                .any(|e| matches!(e, FsEvent::Created(p) | FsEvent::Changed(p) if *p == a))
        {
            if let Ok(events) = rx.recv_timeout(Duration::from_millis(100)) {
                seen.extend(events);
            }
        }
        assert!(
            seen.iter()
                .any(|e| matches!(e, FsEvent::Created(p) | FsEvent::Changed(p) if *p == a)),
            "{seen:?}"
        );
        assert!(
            !seen.iter().any(|e| format!("{e:?}").contains("b.log")),
            "{seen:?}"
        );
        std::fs::remove_file(&a).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && !seen.contains(&FsEvent::Removed(a.clone())) {
            if let Ok(events) = rx.recv_timeout(Duration::from_millis(100)) {
                seen.extend(events);
            }
        }
        assert!(seen.contains(&FsEvent::Removed(a.clone())), "{seen:?}");
    }
}
