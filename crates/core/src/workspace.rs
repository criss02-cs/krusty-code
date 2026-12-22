//! I documenti aperti e i pannelli che li mostrano, ognuno con le sue tab;
//! la radice del workspace e i file usati di recente. Come i pannelli sono
//! disposti sullo schermo lo sa solo la UI.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::command::Command;
use crate::document::{Ctx, Document, PaneId};
use crate::selection::Selection;

/// Massimo numero di file ricordati come recenti.
const MAX_RECENT: usize = 100;

/// Identifica un documento aperto finché resta aperto (non è riusato).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DocId(u64);

/// Not reused while the workspace lives: a key for what depends on it.
impl From<DocId> for u64 {
    fn from(id: DocId) -> Self {
        id.0
    }
}

/// A pane to restore: see [`Workspace::restore`].
#[derive(Debug, Clone)]
pub struct PaneTabs {
    /// The index of each tab's document, and its selection.
    pub tabs: Vec<(usize, Selection)>,
    pub active: usize,
}

/// Esito di [`Workspace::close_tab`].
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

/// A pane: its tabs in order (never none) and the active one.
#[derive(Debug)]
struct Pane {
    id: PaneId,
    tabs: Vec<DocId>,
    active: usize,
}

impl Pane {
    fn active(&self) -> DocId {
        self.tabs[self.active]
    }

    fn position(&self, id: DocId) -> Option<usize> {
        self.tabs.iter().position(|t| *t == id)
    }

    /// Removes the tab; the one to its right (or else to its left) becomes
    /// active if it was.
    fn remove(&mut self, i: usize) {
        self.tabs.remove(i);
        if i < self.active || (self.active == self.tabs.len() && self.active > 0) {
            self.active -= 1;
        }
    }
}

/// C'è sempre almeno un pannello, e ogni pannello ha almeno una tab:
/// chiudendo l'ultima il pannello sparisce, o, se è l'unico, nasce un buffer
/// vuoto. Un documento vive finché almeno un pannello lo mostra.
#[derive(Debug)]
pub struct Workspace {
    /// None: no folder open (started from the Finder for the first time).
    root: Option<PathBuf>,
    entries: Vec<Entry>,
    panes: Vec<Pane>,
    /// Index of the pane with the focus: "active" below means its tab.
    focused: usize,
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
            panes: Vec::new(),
            focused: 0,
            recent: Vec::new(),
            next_id: 0,
        };
        let doc = ws.add(Document::default());
        let id = ws.alloc_pane();
        ws.panes.push(Pane {
            id,
            tabs: vec![doc],
            active: 0,
        });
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

    /// Opens `path` in the focused pane, or activates its tab there. A file
    /// open only in another pane gets a second view. An empty, untouched
    /// buffer in the active tab is replaced instead of kept.
    pub fn open(&mut self, path: impl AsRef<Path>) -> io::Result<DocId> {
        let path = absolute(path.as_ref());
        let id = match self.find_path(&path) {
            Some(id) => id,
            None => {
                let doc = Document::open(&path)?;
                self.add(doc)
            }
        };
        self.show(id);
        self.touch_recent(path);
        Ok(id)
    }

    /// `id` in the focused pane, activated: in place of an untouched empty
    /// buffer, otherwise after the active tab.
    fn show(&mut self, id: DocId) {
        let pristine = self.active_doc().is_pristine();
        let pane = &mut self.panes[self.focused];
        if pane.position(id).is_none() {
            if pristine {
                let active = pane.active;
                let old = std::mem::replace(&mut pane.tabs[active], id);
                let pane = pane.id;
                self.forget(old, pane);
            } else {
                pane.tabs.insert(pane.active + 1, id);
            }
        }
        self.activate(id);
    }

    /// A document without a file of its own (an old text of a file) in a new
    /// tab, activated; it replaces an untouched empty buffer, like `open`.
    pub fn add_tab(&mut self, doc: Document) -> DocId {
        let id = self.add(doc);
        self.show(id);
        id
    }

    /// Opens `path` in a new last tab without activating it (edits to files
    /// that are not open, such as a rename). An open file keeps its tab.
    pub fn open_background(&mut self, path: impl AsRef<Path>) -> io::Result<DocId> {
        let path = absolute(path.as_ref());
        if let Some(id) = self.find_path(&path) {
            return Ok(id);
        }
        let doc = Document::open(&path)?;
        let id = self.add(doc);
        self.panes[self.focused].tabs.push(id);
        Ok(id)
    }

    /// Adds a document that comes from no file, in a new last tab.
    pub fn add_background(&mut self, doc: Document) -> DocId {
        let id = self.add(doc);
        self.panes[self.focused].tabs.push(id);
        id
    }

    /// Replaces every document and pane with those of another session.
    /// Returns the new id of each pane, none for those left without tabs.
    /// Without documents nothing changes.
    pub fn restore(
        &mut self,
        docs: Vec<Document>,
        panes: Vec<PaneTabs>,
        focused: usize,
    ) -> Vec<Option<PaneId>> {
        if docs.is_empty() || panes.is_empty() {
            return vec![None; panes.len()];
        }
        self.entries.clear();
        let ids: Vec<DocId> = docs.into_iter().map(|doc| self.add(doc)).collect();
        for e in self.entries.iter().rev() {
            if let Some(path) = e.doc.buffer().path() {
                let path = path.to_path_buf();
                self.recent.retain(|p| *p != path);
                self.recent.insert(0, path);
            }
        }
        self.recent.truncate(MAX_RECENT);
        self.panes.clear();
        let mut new = Vec::with_capacity(panes.len());
        for saved in panes {
            let id = self.alloc_pane();
            let mut tabs: Vec<DocId> = Vec::new();
            for (i, selection) in &saved.tabs {
                if let Some(&doc) = ids.get(*i)
                    && !tabs.contains(&doc)
                {
                    tabs.push(doc);
                    self.entries[*i].doc.restore_view(id, selection);
                }
            }
            let active = saved.active.min(tabs.len().saturating_sub(1));
            new.push((!tabs.is_empty()).then_some(id));
            self.panes.push(Pane { id, tabs, active });
        }
        self.focused = focused.min(self.panes.len() - 1);
        // Never a document that nobody shows.
        for id in ids {
            if self.panes.iter().all(|p| p.position(id).is_none()) {
                let pane = &mut self.panes[self.focused];
                pane.tabs.push(id);
                new[self.focused] = Some(pane.id);
            }
        }
        self.drop_empty_panes();
        self.activate(self.active_id());
        new
    }

    /// Opens a new empty buffer after the active tab and activates it.
    pub fn new_untitled(&mut self) -> DocId {
        let id = self.add(Document::default());
        let pane = &mut self.panes[self.focused];
        pane.tabs.insert(pane.active + 1, id);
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

    /// Every open document, whatever pane shows it.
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

    /// The pane with the focus.
    pub fn pane(&self) -> PaneId {
        self.panes[self.focused].id
    }

    /// In the order they were created.
    pub fn panes(&self) -> impl Iterator<Item = PaneId> + '_ {
        self.panes.iter().map(|p| p.id)
    }

    /// Moves the focus; a pane that no longer exists is ignored.
    pub fn focus_pane(&mut self, pane: PaneId) {
        if let Some(i) = self.pane_index(pane) {
            self.focused = i;
        }
    }

    /// The tabs of `pane`, in order.
    pub fn tabs(&self, pane: PaneId) -> &[DocId] {
        self.pane_index(pane)
            .map_or(&[], |i| self.panes[i].tabs.as_slice())
    }

    /// The document `pane` shows.
    pub fn active_in(&self, pane: PaneId) -> Option<DocId> {
        self.pane_index(pane).map(|i| self.panes[i].active())
    }

    /// The documents on screen, each once.
    pub fn visible(&self) -> Vec<DocId> {
        let mut ids: Vec<DocId> = self.panes.iter().map(Pane::active).collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// A new pane with the active document, its view starting as a copy of
    /// this one; the new pane has the focus.
    pub fn split(&mut self) -> PaneId {
        let (from, doc) = (self.pane(), self.active_id());
        let id = self.alloc_pane();
        self.active_doc_mut().copy_view(from, id);
        self.panes.push(Pane {
            id,
            tabs: vec![doc],
            active: 0,
        });
        self.focused = self.panes.len() - 1;
        id
    }

    /// Moves a tab to the end of another pane, with its view, and activates
    /// it there. If that pane already shows the document, its own view wins.
    /// A pane left without tabs closes.
    pub fn move_tab(&mut self, from: PaneId, id: DocId, to: PaneId) {
        let (Some(f), Some(t)) = (self.pane_index(from), self.pane_index(to)) else {
            return;
        };
        let Some(i) = self.panes[f].position(id) else {
            return;
        };
        if f == t {
            return;
        }
        if self.panes[t].position(id).is_none() {
            self.panes[t].tabs.push(id);
            if let Some(doc) = self.get_mut(id) {
                doc.move_view(from, to);
            }
        } else if let Some(doc) = self.get_mut(id) {
            doc.remove_view(from);
        }
        self.panes[f].remove(i);
        self.focused = t;
        self.drop_empty_panes();
        self.activate(id);
    }

    /// Moves a tab before that of `before` (`None`: at the end), in its pane
    /// or in another.
    pub fn place_tab(&mut self, from: PaneId, id: DocId, to: PaneId, before: Option<DocId>) {
        self.move_tab(from, id, to);
        let Some(p) = self.pane_index(to) else {
            return;
        };
        let pane = &mut self.panes[p];
        let Some(i) = pane.position(id).filter(|_| before != Some(id)) else {
            return;
        };
        let active = pane.active();
        pane.tabs.remove(i);
        let at = before.and_then(|b| pane.position(b));
        pane.tabs.insert(at.unwrap_or(pane.tabs.len()), id);
        pane.active = pane.position(active).unwrap_or(0);
    }

    /// The active tab one place to the right (or left).
    pub fn shift_tab(&mut self, right: bool) {
        let pane = &mut self.panes[self.focused];
        let other = if right {
            pane.active + 1
        } else {
            pane.active.wrapping_sub(1)
        };
        if other < pane.tabs.len() {
            pane.tabs.swap(pane.active, other);
            pane.active = other;
        }
    }

    pub fn active_id(&self) -> DocId {
        self.panes[self.focused].active()
    }

    pub fn active_doc(&self) -> &Document {
        &self.entries[self.active_entry()].doc
    }

    pub fn active_doc_mut(&mut self) -> &mut Document {
        let i = self.active_entry();
        &mut self.entries[i].doc
    }

    /// A tab always has its document (see `forget`).
    fn active_entry(&self) -> usize {
        self.index(self.active_id()).unwrap_or(0)
    }

    /// The selection of the active view.
    pub fn selection(&self) -> &Selection {
        self.active_doc().selection(self.pane())
    }

    /// Runs `cmd` in the active view.
    pub fn execute(&mut self, cmd: Command, page_lines: usize, now: Instant) {
        let pane = self.pane();
        self.active_doc_mut()
            .execute(pane, cmd, &Ctx { page_lines, now });
    }

    /// Activates the tab of `id` in the focused pane or else, moving the
    /// focus, in the first pane that has one.
    pub fn activate(&mut self, id: DocId) {
        let pane = if self.panes[self.focused].position(id).is_some() {
            self.focused
        } else {
            match self.panes.iter().position(|p| p.position(id).is_some()) {
                Some(i) => i,
                None => return,
            }
        };
        self.focused = pane;
        if let Some(i) = self.panes[pane].position(id) {
            self.panes[pane].active = i;
        }
        if let Some(path) = self.active_doc().buffer().path() {
            self.touch_recent(path.to_path_buf());
        }
    }

    /// Activates the next (or previous) tab of the pane, wrapping around.
    pub fn cycle(&mut self, forward: bool) {
        let pane = &self.panes[self.focused];
        let n = pane.tabs.len();
        let i = if forward {
            (pane.active + 1) % n
        } else {
            (pane.active + n - 1) % n
        };
        self.activate(pane.tabs[i]);
    }

    /// Closes the tab of `id` in `pane`. The last view of a document with
    /// unsaved changes (or whose file was deleted) does not close.
    pub fn close_tab(&mut self, pane: PaneId, id: DocId) -> Close {
        let Some(p) = self.pane_index(pane) else {
            return Close::NotFound;
        };
        let Some(i) = self.panes[p].position(id) else {
            return Close::NotFound;
        };
        let views = self.panes.iter().filter(|p| p.position(id).is_some());
        if views.count() == 1 && self.get(id).is_some_and(Document::needs_saving) {
            return Close::NeedsConfirmation;
        }
        self.panes[p].remove(i);
        self.forget(id, pane);
        self.drop_empty_panes();
        Close::Closed
    }

    /// Closes the document in every pane, discarding unsaved changes.
    pub fn force_close(&mut self, id: DocId) -> Close {
        if self.index(id).is_none() {
            return Close::NotFound;
        }
        for pane in &mut self.panes {
            if let Some(i) = pane.position(id) {
                pane.remove(i);
            }
        }
        self.entries.retain(|e| e.id != id);
        self.drop_empty_panes();
        Close::Closed
    }

    /// `pane` no longer has a tab for `id`: so goes its view, and the
    /// document if that was the last one.
    fn forget(&mut self, id: DocId, pane: PaneId) {
        if self.panes.iter().all(|p| p.position(id).is_none()) {
            self.entries.retain(|e| e.id != id);
        } else if let Some(doc) = self.get_mut(id) {
            doc.remove_view(pane);
        }
    }

    /// Panes without tabs close; the only one gets an empty buffer. If the
    /// focused pane closes, the focus goes to the one created before it.
    fn drop_empty_panes(&mut self) {
        if self.panes.iter().all(|p| p.tabs.is_empty()) {
            self.panes.truncate(1);
            let id = self.add(Document::default());
            self.panes[0].tabs.push(id);
            self.panes[0].active = 0;
            self.focused = 0;
            return;
        }
        let focused = self.panes[self.focused].id;
        let before = self.panes[..self.focused]
            .iter()
            .filter(|p| !p.tabs.is_empty())
            .count();
        self.panes.retain(|p| !p.tabs.is_empty());
        self.focused = self
            .pane_index(focused)
            .unwrap_or_else(|| before.saturating_sub(1));
    }

    /// Documents with unsaved changes.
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

    /// The labels of `pane`'s tabs, in order: the file name, or the path
    /// relative to the root when several open files share that name.
    pub fn labels(&self, pane: PaneId) -> Vec<(DocId, String)> {
        let names: Vec<String> = self.entries.iter().map(|e| self.name(e)).collect();
        self.tabs(pane)
            .iter()
            .filter_map(|&id| {
                let i = self.index(id)?;
                let name = &names[i];
                let clash = names.iter().filter(|n| *n == name).count() > 1;
                let label = match self.entries[i].doc.buffer().path() {
                    Some(path) if clash => self.relative(path),
                    _ => name.clone(),
                };
                Some((id, label))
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
            None if e.doc.buffer().version_of().is_some() => e.doc.buffer().display_name(),
            None if e.untitled <= 1 => "untitled".to_owned(),
            None => format!("untitled-{}", e.untitled),
        }
    }

    fn index(&self, id: DocId) -> Option<usize> {
        self.entries.iter().position(|e| e.id == id)
    }

    fn pane_index(&self, id: PaneId) -> Option<usize> {
        self.panes.iter().position(|p| p.id == id)
    }

    fn alloc_pane(&mut self) -> PaneId {
        self.next_id += 1;
        PaneId(self.next_id)
    }

    /// Adds a document, still without a tab.
    fn add(&mut self, doc: Document) -> DocId {
        // The smallest number not used by an open untitled buffer.
        let untitled = if doc.buffer().path().is_none() && doc.buffer().version_of().is_none() {
            (1..)
                .find(|n| self.entries.iter().all(|e| e.untitled != *n))
                .unwrap_or(1)
        } else {
            0
        };
        self.next_id += 1;
        let id = DocId(self.next_id);
        self.entries.push(Entry { id, doc, untitled });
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
    use crate::selection::Range;
    use std::fs;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("editor-ws-test-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn type_text(ws: &mut Workspace, text: &str) {
        ws.execute(Command::InsertText(text.into()), 10, Instant::now());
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
        assert_eq!(ws.close_tab(ws.pane(), u), Close::NeedsConfirmation);
        assert_eq!(ws.len(), 2);
        assert!(ws.get(u).is_some());
        // The unmodified one closes; the other becomes active.
        assert_eq!(ws.close_tab(ws.pane(), a), Close::Closed);
        assert_eq!(ws.active_id(), u);
        assert_eq!(ws.force_close(u), Close::Closed);
        // Never empty: a fresh buffer replaces the last tab.
        assert_eq!(ws.len(), 1);
        assert!(!ws.active_doc().is_modified());
        assert_eq!(ws.close_tab(ws.pane(), u), Close::NotFound);
        fs::remove_dir_all(&dir)
    }

    #[test]
    fn saving_clears_the_need_for_confirmation() -> io::Result<()> {
        let dir = temp_dir("save");
        let mut ws = Workspace::new(&dir);
        let a = ws.open(dir.join("new.txt"))?;
        type_text(&mut ws, "hi");
        assert_eq!(ws.close_tab(ws.pane(), a), Close::NeedsConfirmation);
        ws.active_doc_mut().save()?;
        assert_eq!(ws.close_tab(ws.pane(), a), Close::Closed);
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
        assert_eq!(ws.tabs(ws.pane()), [first]);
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
        let labels: Vec<String> = ws.labels(ws.pane()).into_iter().map(|(_, l)| l).collect();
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
        let labels: Vec<String> = ws.labels(ws.pane()).into_iter().map(|(_, l)| l).collect();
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
        assert_eq!(ws.tabs(ws.pane()), [a, b]);
        fs::remove_dir_all(&dir)
    }

    fn select(ws: &mut Workspace, anchor: usize, head: usize) {
        let sel = Selection::single(Range::new(anchor, head));
        ws.execute(Command::SetSelection(sel), 10, Instant::now());
    }

    fn text(ws: &Workspace) -> String {
        ws.active_doc().rope().to_string()
    }

    #[test]
    fn two_views_share_text_and_undo_but_not_the_selection() {
        let mut ws = Workspace::new(".");
        type_text(&mut ws, "uno due tre");
        select(&mut ws, 4, 7);
        let left = ws.pane();
        let right = ws.split();
        assert_eq!((ws.pane(), ws.len()), (right, 1));
        // The new view starts as the old one, then goes its own way.
        assert_eq!(ws.selection().primary(), Range::new(4, 7));
        select(&mut ws, 0, 0);
        type_text(&mut ws, "zero ");
        assert_eq!(text(&ws), "zero uno due tre");
        // The other view still selects "due".
        let doc = ws.active_doc();
        assert_eq!(doc.selection(left).primary(), Range::new(9, 12));
        assert_eq!(doc.selection(right).primary(), Range::point(5));
        // Undo from the left: the right's edit goes, its text is shared.
        ws.focus_pane(left);
        ws.execute(Command::Undo, 10, Instant::now());
        assert_eq!(text(&ws), "uno due tre");
        assert_eq!(ws.active_doc().selection(right).primary(), Range::point(0));
        // Typing in one view and then in the other: two undo entries.
        select(&mut ws, 11, 11);
        type_text(&mut ws, "!");
        ws.focus_pane(right);
        type_text(&mut ws, "?");
        assert_eq!(text(&ws), "?uno due tre!");
        ws.execute(Command::Undo, 10, Instant::now());
        assert_eq!(text(&ws), "uno due tre!");
    }

    #[test]
    fn closing_the_last_tab_closes_the_pane() {
        let mut ws = Workspace::new(".");
        type_text(&mut ws, "x");
        let (left, doc) = (ws.pane(), ws.active_id());
        let right = ws.split();
        // Modified, but the left pane still shows it: no question.
        assert_eq!(ws.close_tab(right, doc), Close::Closed);
        assert_eq!(ws.panes().collect::<Vec<_>>(), [left]);
        assert_eq!((ws.pane(), ws.active_id()), (left, doc));
        assert_eq!(ws.close_tab(left, doc), Close::NeedsConfirmation);
        assert_eq!(ws.close_tab(right, doc), Close::NotFound);
        // Discarded everywhere: one pane remains, with an empty buffer.
        ws.split();
        ws.force_close(doc);
        assert_eq!((ws.panes().count(), ws.len()), (1, 1));
        assert!(ws.active_doc().is_pristine());
    }

    #[test]
    fn closing_a_pane_in_the_middle_keeps_the_focus() {
        let mut ws = Workspace::new(".");
        let doc = ws.active_id();
        let a = ws.pane();
        let b = ws.split();
        let c = ws.split();
        ws.close_tab(b, doc);
        assert_eq!(ws.pane(), c, "another pane closed: the focus stays");
        ws.close_tab(c, doc);
        assert_eq!(ws.pane(), a);
    }

    #[test]
    fn a_tab_moves_to_another_pane_with_its_view() {
        let mut ws = Workspace::new(".");
        type_text(&mut ws, "primo");
        let (left, first) = (ws.pane(), ws.active_id());
        let right = ws.split();
        let second = ws.new_untitled();
        type_text(&mut ws, "secondo");
        select(&mut ws, 1, 3);
        ws.move_tab(right, second, left);
        assert_eq!(ws.tabs(left), [first, second]);
        assert_eq!(ws.tabs(right), [first]);
        assert_eq!((ws.pane(), ws.active_id()), (left, second));
        assert_eq!(ws.selection().primary(), Range::new(1, 3));
        // Already there: no double tab, and the emptied pane closes.
        ws.move_tab(right, first, left);
        assert_eq!(ws.panes().collect::<Vec<_>>(), [left]);
        assert_eq!(ws.tabs(left), [first, second]);
        assert_eq!(ws.active_id(), first);
        // On itself: nothing.
        ws.move_tab(left, first, left);
        assert_eq!(ws.tabs(left), [first, second]);
    }

    #[test]
    fn open_gives_a_second_view_in_the_focused_pane() -> io::Result<()> {
        let dir = temp_dir("second-view");
        fs::write(dir.join("a.rs"), "a")?;
        fs::write(dir.join("b.rs"), "b")?;
        let mut ws = Workspace::new(&dir);
        let a = ws.open(dir.join("a.rs"))?;
        let left = ws.pane();
        let right = ws.split();
        let b = ws.open(dir.join("b.rs"))?;
        ws.focus_pane(left);
        assert_eq!(ws.open(dir.join("b.rs"))?, b);
        assert_eq!((ws.tabs(left), ws.tabs(right)), (&[a, b][..], &[a, b][..]));
        assert_eq!(ws.len(), 2);
        assert_eq!(ws.visible(), [b]);
        fs::remove_dir_all(&dir)
    }
}

#[cfg(test)]
mod restore_tests {
    use super::*;
    use crate::{Encoding, LineEnding, Range};

    fn pane(tabs: &[(usize, usize)], active: usize) -> PaneTabs {
        let tab = |&(doc, pos): &(usize, usize)| (doc, Selection::point(pos));
        PaneTabs {
            tabs: tabs.iter().map(tab).collect(),
            active,
        }
    }

    fn doc(text: &str) -> Document {
        Document::recovered(None, text, LineEnding::Lf, Encoding::Utf8, None)
    }

    #[test]
    fn a_session_replaces_documents_and_panes() {
        let mut ws = Workspace::without_root();
        let old = ws.active_id();
        let panes = vec![pane(&[(0, 1), (1, 99)], 1), pane(&[(0, 2)], 0)];
        let ids = ws.restore(vec![doc("aaa"), doc("bb")], panes, 1);
        let ids: Vec<PaneId> = ids.into_iter().flatten().collect();
        assert_eq!(ws.panes().collect::<Vec<_>>(), ids);
        assert!(ws.get(old).is_none());
        assert_eq!(ws.pane(), ids[1]);
        assert_eq!(ws.selection().primary(), Range::point(2));
        // The text is shorter than it was.
        ws.focus_pane(ids[0]);
        assert_eq!(ws.active_doc().rope(), "bb");
        assert_eq!(ws.selection().primary(), Range::point(2));
        assert!(ws.active_doc().is_modified());
    }

    #[test]
    fn a_wrong_session_loses_no_document() {
        let mut ws = Workspace::without_root();
        // An empty pane, a document that does not exist, one nobody shows.
        let panes = vec![pane(&[], 3), pane(&[(7, 0), (0, 0), (0, 0)], 9)];
        let ids = ws.restore(vec![doc("a"), doc("b")], panes, 5);
        assert_eq!(ids[0], None);
        let tabs = ws.tabs(ids[1].unwrap());
        assert_eq!(tabs.len(), 2);
        // Nothing to restore.
        let before = ws.active_id();
        assert_eq!(ws.restore(Vec::new(), vec![pane(&[], 0)], 0), [None]);
        assert_eq!(ws.active_id(), before);
    }

    #[test]
    fn tabs_change_place() {
        let mut ws = Workspace::new(".");
        let pane = ws.pane();
        let a = ws.active_id();
        let [b, c] = [(); 2].map(|()| ws.new_untitled());
        assert_eq!(ws.tabs(pane), [a, b, c]);
        ws.place_tab(pane, c, pane, Some(a));
        assert_eq!((ws.tabs(pane), ws.active_id()), (&[c, a, b][..], c));
        ws.place_tab(pane, a, pane, None);
        assert_eq!((ws.tabs(pane), ws.active_id()), (&[c, b, a][..], c));
        ws.place_tab(pane, b, pane, Some(b));
        ws.shift_tab(false);
        assert_eq!(ws.tabs(pane), [c, b, a]);
        ws.shift_tab(true);
        assert_eq!((ws.tabs(pane), ws.active_id()), (&[b, c, a][..], c));
        let other = ws.split();
        ws.place_tab(pane, a, other, Some(c));
        assert_eq!(ws.tabs(other), [a, c]);
        assert_eq!(ws.tabs(pane), [b, c]);
        assert_eq!(ws.active_id(), a);
    }
}
