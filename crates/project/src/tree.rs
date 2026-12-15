//! Albero dei file del workspace: cartelle lette quando si aprono (una alla
//! volta), file ignorati da `.gitignore` marcati (l'interfaccia li mostra in
//! grigio o li nasconde), `.git` escluso.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

use ignore::WalkBuilder;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    /// Ignored by `.gitignore` (or `.ignore`).
    pub ignored: bool,
}

/// The entries of `dir`: folders first, then files, by name (case ignored).
pub fn list_dir(dir: &Path) -> io::Result<Vec<Entry>> {
    // What `ignore` keeps at depth 1 (it reads the `.gitignore` of `dir` and
    // of its parents); the rest of `read_dir` is ignored.
    let kept: HashSet<PathBuf> = WalkBuilder::new(dir)
        .max_depth(Some(1))
        .hidden(false)
        .require_git(false)
        .filter_entry(|e| e.file_name() != ".git")
        .build()
        .filter_map(Result::ok)
        .filter(|e| e.depth() == 1)
        .map(ignore::DirEntry::into_path)
        .collect();
    let mut entries: Vec<Entry> = std::fs::read_dir(dir)?
        .filter_map(Result::ok)
        .filter(|e| e.file_name() != ".git")
        .map(|e| {
            let path = e.path();
            // Links to folders are folders.
            let is_dir = path.is_dir();
            Entry {
                name: e.file_name().to_string_lossy().into_owned(),
                ignored: !kept.contains(&path),
                path,
                is_dir,
            }
        })
        .collect();
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(entries)
}

/// A visible row: an entry and its depth (0 = in the root).
#[derive(Debug, Clone, Copy)]
pub struct Row<'a> {
    pub entry: &'a Entry,
    pub depth: usize,
    pub expanded: bool,
}

#[derive(Debug)]
pub struct Tree {
    root: PathBuf,
    /// The entries of every folder read so far.
    loaded: HashMap<PathBuf, Vec<Entry>>,
    expanded: HashSet<PathBuf>,
    pub selected: Option<PathBuf>,
    /// Hide ignored files instead of dimming them.
    pub hide_ignored: bool,
}

impl Tree {
    pub fn new(root: &Path) -> Self {
        let mut tree = Self {
            root: root.to_path_buf(),
            ..Self::empty()
        };
        tree.load(root);
        tree
    }

    /// The tree of no folder: no rows, and it reads nothing from the disk.
    pub fn empty() -> Self {
        Self {
            root: PathBuf::new(),
            loaded: HashMap::new(),
            expanded: HashSet::new(),
            selected: None,
            hide_ignored: false,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn load(&mut self, dir: &Path) {
        // An unreadable folder shows as empty.
        let entries = list_dir(dir).unwrap_or_default();
        self.loaded.insert(dir.to_path_buf(), entries);
    }

    /// The visible rows, in order.
    pub fn rows(&self) -> Vec<Row<'_>> {
        let mut rows = Vec::new();
        self.push_rows(&self.root, 0, &mut rows);
        rows
    }

    fn push_rows<'a>(&'a self, dir: &Path, depth: usize, rows: &mut Vec<Row<'a>>) {
        let Some(entries) = self.loaded.get(dir) else {
            return;
        };
        for entry in entries {
            if self.hide_ignored && entry.ignored {
                continue;
            }
            let expanded = entry.is_dir && self.expanded.contains(&entry.path);
            rows.push(Row {
                entry,
                depth,
                expanded,
            });
            if expanded {
                self.push_rows(&entry.path, depth + 1, rows);
            }
        }
    }

    pub fn is_expanded(&self, dir: &Path) -> bool {
        self.expanded.contains(dir)
    }

    pub fn expand(&mut self, dir: &Path) {
        if !self.loaded.contains_key(dir) {
            self.load(dir);
        }
        self.expanded.insert(dir.to_path_buf());
    }

    pub fn collapse(&mut self, dir: &Path) {
        self.expanded.remove(dir);
    }

    pub fn toggle(&mut self, dir: &Path) {
        if self.is_expanded(dir) {
            self.collapse(dir);
        } else {
            self.expand(dir);
        }
    }

    /// Expands the folders down to `path` and selects it (if it is in the
    /// root).
    pub fn reveal(&mut self, path: &Path) {
        // Every path "is in" the empty root.
        if self.root.as_os_str().is_empty() {
            return;
        }
        let Ok(relative) = path.strip_prefix(&self.root) else {
            return;
        };
        let mut dir = self.root.clone();
        let mut parts = relative.components().peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                break;
            }
            dir.push(part);
            self.expand(&dir.clone());
        }
        self.selected = Some(path.to_path_buf());
    }

    /// Reads `dir` again if it was read (after changes on disk).
    pub fn refresh(&mut self, dir: &Path) {
        if self.loaded.contains_key(dir) {
            self.load(dir);
        }
    }

    /// Reads every loaded folder again; those gone are forgotten.
    pub fn refresh_all(&mut self) {
        let dirs: Vec<PathBuf> = self.loaded.keys().cloned().collect();
        for dir in dirs {
            if dir == self.root || dir.is_dir() {
                self.load(&dir);
            } else {
                self.loaded.remove(&dir);
                self.expanded.remove(&dir);
            }
        }
    }

    /// The selected row's index among `rows`.
    fn selected_index(&self, rows: &[Row<'_>]) -> Option<usize> {
        let selected = self.selected.as_deref()?;
        rows.iter().position(|r| r.entry.path == selected)
    }

    /// ↑/↓: the previous or next visible row.
    pub fn step(&mut self, down: bool) {
        let rows = self.rows();
        let next = match self.selected_index(&rows) {
            Some(i) if down => (i + 1).min(rows.len().saturating_sub(1)),
            Some(i) => i.saturating_sub(1),
            None => 0,
        };
        self.selected = rows.get(next).map(|r| r.entry.path.clone());
    }

    /// ←: closes the selected folder, or goes to the parent.
    pub fn left(&mut self) {
        let Some(selected) = self.selected.clone() else {
            return;
        };
        if self.is_expanded(&selected) {
            self.collapse(&selected);
        } else if let Some(parent) = selected.parent().filter(|p| *p != self.root) {
            self.selected = Some(parent.to_path_buf());
        }
    }

    /// →: opens the selected folder, or goes to its first entry.
    pub fn right(&mut self) {
        let Some(selected) = self.selected.clone() else {
            return;
        };
        if !selected.is_dir() {
            return;
        }
        if self.is_expanded(&selected) {
            self.step(true);
        } else {
            self.expand(&selected);
        }
    }

    /// The folder where "new file" goes: the selected folder, or the
    /// selected file's, or the root.
    pub fn target_dir(&self) -> PathBuf {
        match &self.selected {
            Some(p) if p.is_dir() => p.clone(),
            Some(p) => p
                .parent()
                .map_or_else(|| self.root.clone(), Path::to_path_buf),
            None => self.root.clone(),
        }
    }

    /// A folder was renamed: what was known under `from` is now under `to`.
    pub fn renamed(&mut self, from: &Path, to: &Path) {
        let moved = |p: &Path| p.strip_prefix(from).ok().map(|rest| to.join(rest));
        self.expanded = self
            .expanded
            .iter()
            .map(|p| moved(p).unwrap_or_else(|| p.clone()))
            .collect();
        if let Some(sel) = &self.selected
            && let Some(new) = moved(sel)
        {
            self.selected = Some(new);
        }
        self.loaded.retain(|p, _| !p.starts_with(from));
        self.refresh_all();
        let expanded: Vec<PathBuf> = self.expanded.iter().cloned().collect();
        for dir in expanded {
            if dir.is_dir() && !self.loaded.contains_key(&dir) {
                self.load(&dir);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("editor-tree-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn file(&self, rel: &str, text: &str) {
            let path = self.0.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn names(tree: &Tree) -> Vec<String> {
        tree.rows()
            .iter()
            .map(|r| {
                let mark = if r.entry.ignored { "~" } else { "" };
                format!("{}{}{mark}", "  ".repeat(r.depth), r.entry.name)
            })
            .collect()
    }

    #[test]
    fn the_empty_tree_reads_nothing() {
        let dir = TempDir::new("empty");
        dir.file("src/main.rs", "");
        let mut tree = Tree::empty();
        tree.reveal(&dir.0.join("src/main.rs"));
        tree.refresh_all();
        assert!(tree.loaded.is_empty() && tree.rows().is_empty() && tree.selected.is_none());
    }

    #[test]
    fn folders_first_and_ignored_files_marked() {
        let dir = TempDir::new("list");
        dir.file(".gitignore", "*.log\nbuild/\n");
        dir.file("b.rs", "");
        dir.file("a.log", "");
        dir.file("Z.md", "");
        dir.file("src/main.rs", "");
        dir.file("src/sub/x.log", "");
        dir.file("build/out.bin", "");
        dir.file(".git/HEAD", "");
        let mut tree = Tree::new(&dir.0);
        assert_eq!(
            names(&tree),
            ["build~", "src", ".gitignore", "a.log~", "b.rs", "Z.md"]
        );
        // The root's .gitignore applies in subfolders too.
        tree.expand(&dir.0.join("src"));
        tree.expand(&dir.0.join("src/sub"));
        assert_eq!(names(&tree)[1..4], ["src", "  sub", "    x.log~"]);
        tree.hide_ignored = true;
        assert_eq!(
            names(&tree),
            ["src", "  sub", "  main.rs", ".gitignore", "b.rs", "Z.md"]
        );
    }

    #[test]
    fn keyboard_and_reveal() {
        let dir = TempDir::new("keys");
        dir.file("a/b/c.txt", "");
        dir.file("z.txt", "");
        let mut tree = Tree::new(&dir.0);
        tree.reveal(&dir.0.join("a/b/c.txt"));
        assert_eq!(names(&tree), ["a", "  b", "    c.txt", "z.txt"]);
        assert_eq!(tree.selected, Some(dir.0.join("a/b/c.txt")));
        tree.step(true);
        assert_eq!(tree.selected, Some(dir.0.join("z.txt")));
        tree.step(false);
        tree.left();
        assert_eq!(tree.selected, Some(dir.0.join("a/b")));
        tree.left();
        assert_eq!(names(&tree), ["a", "  b", "z.txt"]);
        tree.right();
        assert_eq!(names(&tree).len(), 4);
        tree.right();
        assert_eq!(tree.selected, Some(dir.0.join("a/b/c.txt")));
        assert_eq!(tree.target_dir(), dir.0.join("a/b"));
    }

    #[test]
    fn refresh_and_rename() {
        let dir = TempDir::new("refresh");
        dir.file("a/x.txt", "");
        let mut tree = Tree::new(&dir.0);
        tree.expand(&dir.0.join("a"));
        dir.file("a/y.txt", "");
        tree.refresh(&dir.0.join("a"));
        assert_eq!(names(&tree), ["a", "  x.txt", "  y.txt"]);
        std::fs::rename(dir.0.join("a"), dir.0.join("b")).unwrap();
        tree.selected = Some(dir.0.join("a/y.txt"));
        tree.renamed(&dir.0.join("a"), &dir.0.join("b"));
        assert_eq!(names(&tree), ["b", "  x.txt", "  y.txt"]);
        assert_eq!(tree.selected, Some(dir.0.join("b/y.txt")));
    }
}
