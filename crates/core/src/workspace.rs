//! Insieme dei documenti aperti (le tab), con la radice del workspace e i
//! file usati di recente.

use std::io;
use std::path::{Path, PathBuf};

use crate::document::Document;

/// Massimo numero di file ricordati come recenti.
const MAX_RECENT: usize = 100;

/// Identifica un documento aperto finché resta aperto (non è riusato).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DocId(u64);

/// Esito di [`Workspace::close`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Close {
    Closed,
    /// Il documento ha modifiche non salvate: non è stato chiuso.
    NeedsConfirmation,
    /// Nessun documento con quell'id.
    NotFound,
}

#[derive(Debug)]
struct Entry {
    id: DocId,
    doc: Document,
    /// Numero mostrato per i buffer senza file ("untitled-2").
    untitled: u64,
}

/// Le tab aperte, in ordine. C'è sempre almeno un documento: chiudendo
/// l'ultimo ne nasce uno vuoto.
#[derive(Debug)]
pub struct Workspace {
    /// None: no folder open (started from the Finder for the first time).
    root: Option<PathBuf>,
    entries: Vec<Entry>,
    active: usize,
    /// Percorsi assoluti, il più recente per primo.
    recent: Vec<PathBuf>,
    next_id: u64,
}

impl Workspace {
    /// A workspace rooted at `root` with one empty buffer.
    pub fn new(root: impl AsRef<Path>) -> Self {
        let mut ws = Self::without_root();
        ws.set_root(root);
        ws
    }

    /// A workspace with no folder open and one empty buffer.
    pub fn without_root() -> Self {
        let mut ws = Self {
            root: None,
            entries: Vec::new(),
            active: 0,
            recent: Vec::new(),
            next_id: 0,
        };
        ws.push(Document::default());
        ws
    }

    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// Moves the workspace to another folder ("open folder"). Open documents
    /// stay open; their labels become relative to the new root.
    pub fn set_root(&mut self, root: impl AsRef<Path>) {
        self.root = Some(absolute(root.as_ref()));
    }

    /// Opens `path`, or activates its tab if it is already open. An empty,
    /// untouched buffer in the active tab is replaced instead of kept.
    pub fn open(&mut self, path: impl AsRef<Path>) -> io::Result<DocId> {
        let path = absolute(path.as_ref());
        if let Some(id) = self.find_path(&path) {
            self.activate(id);
            return Ok(id);
        }
        let doc = Document::open(&path)?;
        let id = if self.active_doc().is_pristine() {
            let id = self.alloc_id();
            self.entries[self.active] = Entry {
                id,
                doc,
                untitled: 0,
            };
            id
        } else {
            let id = self.push_after_active(doc);
            self.activate(id);
            id
        };
        self.touch_recent(path);
        Ok(id)
    }

    /// Opens `path` in a new last tab without activating it (edits to files
    /// that are not open, such as a rename). An open file keeps its tab.
    pub fn open_background(&mut self, path: impl AsRef<Path>) -> io::Result<DocId> {
        let path = absolute(path.as_ref());
        if let Some(id) = self.find_path(&path) {
            return Ok(id);
        }
        let doc = Document::open(&path)?;
        let id = self.alloc_id();
        self.entries.push(Entry {
            id,
            doc,
            untitled: 0,
        });
        Ok(id)
    }

    /// Opens a new empty buffer after the active tab and activates it.
    pub fn new_untitled(&mut self) -> DocId {
        let id = self.push_after_active(Document::default());
        self.activate(id);
        id
    }

    /// The open document bound to `path`, comparing canonical paths.
    pub fn find_path(&self, path: &Path) -> Option<DocId> {
        let key = path_key(path);
        self.entries
            .iter()
            .find(|e| e.doc.buffer().path().is_some_and(|p| path_key(p) == key))
            .map(|e| e.id)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Ids in tab order.
    pub fn ids(&self) -> impl Iterator<Item = DocId> + '_ {
        self.entries.iter().map(|e| e.id)
    }

    pub fn get(&self, id: DocId) -> Option<&Document> {
        self.entries.iter().find(|e| e.id == id).map(|e| &e.doc)
    }

    pub fn get_mut(&mut self, id: DocId) -> Option<&mut Document> {
        self.entries
            .iter_mut()
            .find(|e| e.id == id)
            .map(|e| &mut e.doc)
    }

    pub fn active_id(&self) -> DocId {
        self.entries[self.active].id
    }

    pub fn active_doc(&self) -> &Document {
        &self.entries[self.active].doc
    }

    pub fn active_doc_mut(&mut self) -> &mut Document {
        &mut self.entries[self.active].doc
    }

    pub fn activate(&mut self, id: DocId) {
        if let Some(i) = self.index(id) {
            self.active = i;
            if let Some(path) = self.entries[i].doc.buffer().path() {
                self.touch_recent(path.to_path_buf());
            }
        }
    }

    /// Activates the next (or previous) tab, wrapping around.
    pub fn cycle(&mut self, forward: bool) {
        let n = self.entries.len();
        let i = if forward {
            (self.active + 1) % n
        } else {
            (self.active + n - 1) % n
        };
        self.activate(self.entries[i].id);
    }

    /// Closes `id` unless it has unsaved changes.
    pub fn close(&mut self, id: DocId) -> Close {
        match self.get(id) {
            None => Close::NotFound,
            Some(doc) if doc.is_modified() => Close::NeedsConfirmation,
            Some(_) => self.force_close(id),
        }
    }

    /// Closes `id`, discarding unsaved changes. The tab to the right (or
    /// else to the left) becomes active if `id` was.
    pub fn force_close(&mut self, id: DocId) -> Close {
        let Some(i) = self.index(id) else {
            return Close::NotFound;
        };
        self.entries.remove(i);
        if self.entries.is_empty() {
            self.push(Document::default());
            self.active = 0;
        } else if i < self.active || self.active == self.entries.len() {
            self.active -= 1;
        }
        Close::Closed
    }

    /// Documents with unsaved changes, in tab order.
    pub fn modified(&self) -> Vec<DocId> {
        self.entries
            .iter()
            .filter(|e| e.doc.is_modified())
            .map(|e| e.id)
            .collect()
    }

    /// Files moved on disk from `from` to `to` (a file, or a folder and
    /// everything in it): open documents and recent files follow. Returns
    /// the documents that moved, with their old paths.
    pub fn rename_path(&mut self, from: &Path, to: &Path) -> Vec<(DocId, PathBuf)> {
        let (from, to) = (absolute(from), absolute(to));
        let moved = |p: &Path| {
            p.strip_prefix(&from).ok().map(|rest| {
                if rest.as_os_str().is_empty() {
                    to.clone()
                } else {
                    to.join(rest)
                }
            })
        };
        let mut changed = Vec::new();
        for e in &mut self.entries {
            let Some(old) = e.doc.buffer().path().map(Path::to_path_buf) else {
                continue;
            };
            if let Some(new) = moved(&old) {
                e.doc.set_path(new);
                changed.push((e.id, old));
            }
        }
        for p in &mut self.recent {
            if let Some(new) = moved(p) {
                *p = new;
            }
        }
        changed
    }

    /// Recently opened or activated files, most recent first.
    pub fn recent(&self) -> &[PathBuf] {
        &self.recent
    }

    /// Records `path` as the most recent file (e.g. after "save as").
    pub fn touch_recent(&mut self, path: PathBuf) {
        self.recent.retain(|p| *p != path);
        self.recent.insert(0, path);
        self.recent.truncate(MAX_RECENT);
    }

    /// Tab labels in tab order: the file name, or the path relative to the
    /// root when several open files share that name.
    pub fn labels(&self) -> Vec<(DocId, String)> {
        let names: Vec<String> = self.entries.iter().map(|e| self.name(e)).collect();
        self.entries
            .iter()
            .zip(&names)
            .map(|(e, name)| {
                let clash = names.iter().filter(|n| *n == name).count() > 1;
                let label = match e.doc.buffer().path() {
                    Some(path) if clash => self.relative(path),
                    _ => name.clone(),
                };
                (e.id, label)
            })
            .collect()
    }

    /// `path` relative to the root with `/` separators, or the full path if
    /// it is outside the root.
    pub fn relative(&self, path: &Path) -> String {
        match self.root().and_then(|r| path.strip_prefix(r).ok()) {
            Some(rel) => rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/"),
            None => path.display().to_string(),
        }
    }

    fn name(&self, e: &Entry) -> String {
        match e.doc.buffer().path() {
            Some(_) => e.doc.buffer().display_name(),
            None if e.untitled <= 1 => "untitled".to_owned(),
            None => format!("untitled-{}", e.untitled),
        }
    }

    fn index(&self, id: DocId) -> Option<usize> {
        self.entries.iter().position(|e| e.id == id)
    }

    fn alloc_id(&mut self) -> DocId {
        self.next_id += 1;
        DocId(self.next_id)
    }

    fn entry(&mut self, doc: Document) -> Entry {
        // The smallest number not used by an open untitled buffer.
        let untitled = if doc.buffer().path().is_none() {
            (1..)
                .find(|n| self.entries.iter().all(|e| e.untitled != *n))
                .unwrap_or(1)
        } else {
            0
        };
        Entry {
            id: self.alloc_id(),
            doc,
            untitled,
        }
    }

    fn push(&mut self, doc: Document) -> DocId {
        let entry = self.entry(doc);
        let id = entry.id;
        self.entries.push(entry);
        id
    }

    fn push_after_active(&mut self, doc: Document) -> DocId {
        let entry = self.entry(doc);
        let id = entry.id;
        let at = (self.active + 1).min(self.entries.len());
        self.entries.insert(at, entry);
        id
    }
}

/// The workspace root for `path`: the closest ancestor directory holding a
/// `.git` (directory or file, for worktrees), else the directory itself
/// (`path` if it is a directory, its parent if it is a file).
pub fn find_root(path: &Path) -> PathBuf {
    let path = absolute(path);
    let start = if path.is_dir() {
        path.clone()
    } else {
        path.parent()
            .map_or_else(|| path.clone(), Path::to_path_buf)
    };
    start
        .ancestors()
        .find(|dir| dir.join(".git").exists())
        .map_or(start.clone(), Path::to_path_buf)
}

/// Absolute path without resolving symlinks (and without the `\\?\` prefix
/// that `canonicalize` adds on Windows), for display.
fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Key to compare paths: canonical if the file exists.
fn path_key(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| absolute(path))
}

#[cfg(test)]
mod rename_tests {
    use super::*;

    #[test]
    fn open_documents_follow_a_rename() {
        let dir = std::env::temp_dir().join(format!("editor-ws-rename-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("a")).unwrap();
        std::fs::write(dir.join("a/x.txt"), "x").unwrap();
        std::fs::write(dir.join("y.txt"), "y").unwrap();
        let mut ws = Workspace::new(&dir);
        let x = ws.open(dir.join("a/x.txt")).unwrap();
        let y = ws.open(dir.join("y.txt")).unwrap();
        // A folder: everything in it moves.
        let changed = ws.rename_path(&dir.join("a"), &dir.join("b"));
        assert_eq!(changed, [(x, dir.join("a/x.txt"))]);
        assert_eq!(
            ws.get(x).unwrap().buffer().path(),
            Some(dir.join("b/x.txt").as_path())
        );
        assert!(ws.recent().contains(&dir.join("b/x.txt")));
        // A file.
        ws.rename_path(&dir.join("y.txt"), &dir.join("z.txt"));
        assert_eq!(
            ws.get(y).unwrap().buffer().path(),
            Some(dir.join("z.txt").as_path())
        );
        // Not a prefix by name: "a" does not move "ab".
        assert!(ws.rename_path(&dir.join("z"), &dir.join("w")).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Command;
    use crate::document::Ctx;
    use std::fs;
    use std::time::Instant;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("editor-ws-test-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn type_text(ws: &mut Workspace, text: &str) {
        let ctx = Ctx {
            page_lines: 10,
            now: Instant::now(),
        };
        ws.active_doc_mut()
            .execute(Command::InsertText(text.into()), &ctx);
    }

    #[test]
    fn open_replaces_pristine_buffer_and_dedupes() -> io::Result<()> {
        let dir = temp_dir("open");
        fs::write(dir.join("a.rs"), "a")?;
        fs::write(dir.join("b.rs"), "b")?;
        let mut ws = Workspace::new(&dir);
        let a = ws.open(dir.join("a.rs"))?;
        assert_eq!(ws.len(), 1, "the empty buffer was replaced");
        let b = ws.open(dir.join("b.rs"))?;
        assert_eq!(ws.len(), 2);
        assert_eq!(ws.active_id(), b);
        // Same file through another spelling of the path: no duplicate.
        let again = ws.open(dir.join(".").join("a.rs"))?;
        assert_eq!(again, a);
        assert_eq!(ws.len(), 2);
        assert_eq!(ws.active_id(), a);
        assert_eq!(ws.recent()[0], dir.join("a.rs"));
        assert_eq!(ws.recent()[1], dir.join("b.rs"));
        fs::remove_dir_all(&dir)
    }

    #[test]
    fn close_with_unsaved_changes_needs_confirmation() -> io::Result<()> {
        let dir = temp_dir("close");
        fs::write(dir.join("a.txt"), "a")?;
        let mut ws = Workspace::new(&dir);
        let a = ws.open(dir.join("a.txt"))?;
        let u = ws.new_untitled();
        type_text(&mut ws, "x");
        assert_eq!(ws.modified(), vec![u]);
        assert_eq!(ws.close(u), Close::NeedsConfirmation);
        assert_eq!(ws.len(), 2);
        assert!(ws.get(u).is_some());
        // The unmodified one closes; the other becomes active.
        assert_eq!(ws.close(a), Close::Closed);
        assert_eq!(ws.active_id(), u);
        assert_eq!(ws.force_close(u), Close::Closed);
        // Never empty: a fresh buffer replaces the last tab.
        assert_eq!(ws.len(), 1);
        assert!(!ws.active_doc().is_modified());
        assert_eq!(ws.close(u), Close::NotFound);
        fs::remove_dir_all(&dir)
    }

    #[test]
    fn saving_clears_the_need_for_confirmation() -> io::Result<()> {
        let dir = temp_dir("save");
        let mut ws = Workspace::new(&dir);
        let a = ws.open(dir.join("new.txt"))?;
        type_text(&mut ws, "hi");
        assert_eq!(ws.close(a), Close::NeedsConfirmation);
        ws.active_doc_mut().save()?;
        assert_eq!(ws.close(a), Close::Closed);
        assert_eq!(fs::read_to_string(dir.join("new.txt"))?, "hi");
        fs::remove_dir_all(&dir)
    }

    #[test]
    fn closing_activates_the_neighbour() {
        let mut ws = Workspace::new(".");
        let first = ws.active_id();
        type_text(&mut ws, "keep"); // not pristine
        let b = ws.new_untitled();
        let c = ws.new_untitled();
        ws.activate(b);
        ws.force_close(b);
        assert_eq!(ws.active_id(), c, "the tab to the right");
        ws.force_close(c);
        assert_eq!(ws.active_id(), first, "the last tab: the one on the left");
        let ids: Vec<_> = ws.ids().collect();
        assert_eq!(ids, vec![first]);
    }

    #[test]
    fn cycle_wraps() {
        let mut ws = Workspace::new(".");
        let a = ws.active_id();
        let b = ws.new_untitled();
        ws.cycle(true);
        assert_eq!(ws.active_id(), a);
        ws.cycle(false);
        assert_eq!(ws.active_id(), b);
    }

    #[test]
    fn labels_disambiguate_same_names() -> io::Result<()> {
        let dir = temp_dir("labels");
        fs::create_dir_all(dir.join("core/src"))?;
        fs::create_dir_all(dir.join("app/src"))?;
        let mut ws = Workspace::new(&dir);
        ws.open(dir.join("core/src/lib.rs"))?;
        ws.open(dir.join("app/src/lib.rs"))?;
        ws.open(dir.join("main.rs"))?;
        ws.new_untitled();
        ws.new_untitled();
        let labels: Vec<String> = ws.labels().into_iter().map(|(_, l)| l).collect();
        assert_eq!(
            labels,
            vec![
                "core/src/lib.rs",
                "app/src/lib.rs",
                "main.rs",
                "untitled",
                "untitled-2"
            ]
        );
        fs::remove_dir_all(&dir)
    }

    #[test]
    fn without_root_paths_are_shown_in_full() {
        let mut ws = Workspace::without_root();
        assert_eq!((ws.root(), ws.len()), (None, 1));
        let path = std::env::temp_dir().join("x.rs");
        assert_eq!(ws.relative(&path), path.display().to_string());
        ws.set_root(std::env::temp_dir());
        assert_eq!(ws.relative(&path), "x.rs");
    }

    #[test]
    fn set_root_keeps_documents_and_relabels() -> io::Result<()> {
        let dir = temp_dir("set-root");
        fs::create_dir_all(dir.join("a/x"))?;
        fs::create_dir_all(dir.join("b/x"))?;
        fs::write(dir.join("a/x/lib.rs"), "")?;
        fs::write(dir.join("b/x/lib.rs"), "")?;
        let mut ws = Workspace::new(dir.join("a"));
        ws.open(dir.join("a/x/lib.rs"))?;
        ws.open(dir.join("b/x/lib.rs"))?;
        assert_eq!(ws.relative(&dir.join("a/x/lib.rs")), "x/lib.rs");

        ws.set_root(dir.join("b"));
        assert_eq!(ws.root(), Some(dir.join("b").as_path()));
        assert_eq!(ws.len(), 2);
        let labels: Vec<String> = ws.labels().into_iter().map(|(_, l)| l).collect();
        let outside = dir.join("a").join("x").join("lib.rs").display().to_string();
        assert_eq!(labels, [outside, "x/lib.rs".to_owned()]);
        Ok(())
    }

    #[test]
    fn root_is_the_git_repository() -> io::Result<()> {
        let dir = temp_dir("root");
        fs::create_dir_all(dir.join("repo/.git"))?;
        fs::create_dir_all(dir.join("repo/src"))?;
        fs::create_dir_all(dir.join("plain"))?;
        fs::write(dir.join("repo/src/main.rs"), "")?;
        fs::write(dir.join("plain/x.txt"), "")?;
        assert_eq!(find_root(&dir.join("repo/src/main.rs")), dir.join("repo"));
        assert_eq!(find_root(&dir.join("repo/src")), dir.join("repo"));
        assert_eq!(find_root(&dir.join("plain/x.txt")), dir.join("plain"));
        assert_eq!(find_root(&dir.join("plain")), dir.join("plain"));
        fs::remove_dir_all(&dir)
    }

    #[test]
    fn open_in_background_keeps_the_active_tab() -> io::Result<()> {
        let dir = temp_dir("background");
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("a.rs"), "a")?;
        fs::write(dir.join("b.rs"), "b")?;
        let mut ws = Workspace::new(&dir);
        let pristine = ws.active_id();
        let b = ws.open_background(dir.join("b.rs"))?;
        // The empty buffer is not replaced, nothing is activated or recent.
        assert_eq!(ws.active_id(), pristine);
        assert_eq!(ws.len(), 2);
        assert!(ws.recent().is_empty());
        let a = ws.open(dir.join("a.rs"))?;
        assert_eq!(ws.open_background(dir.join("b.rs"))?, b);
        assert_eq!(ws.active_id(), a);
        assert_eq!(ws.ids().last(), Some(b));
        fs::remove_dir_all(&dir)
    }
}
