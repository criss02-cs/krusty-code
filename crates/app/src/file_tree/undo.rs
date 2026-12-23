//! Annullare ciò che si fa nell'albero. Eliminare: prima di mandare un file o una
//! cartella nel cestino se ne tiene una copia in memoria, e Ctrl+Z la
//! riscrive. Il cestino non dice dove ha messo un file (su macOS) e non lo
//! restituisce allo stesso modo ovunque: la copia funziona dappertutto, e il
//! cestino conserva comunque la sua.

use std::io;
use std::path::{Path, PathBuf};

/// Above this the deletion is not kept: the tree asks first.
pub const MAX_BYTES: u64 = 64 * 1024 * 1024;
/// The steps that can be undone, the last at the end.
const MAX_KEPT: usize = 20;

/// What was at a path.
#[derive(Debug)]
enum Entry {
    File(Vec<u8>),
    /// The entries inside, relative to it, in the order they were read.
    Dir(Vec<(PathBuf, Option<Vec<u8>>)>),
}

#[derive(Debug)]
pub struct Deleted {
    pub path: PathBuf,
    entry: Entry,
}

/// What Ctrl+Z in the tree goes back on.
#[derive(Debug)]
pub enum Step {
    Deleted(Vec<Deleted>),
    /// Moved or renamed: from and to.
    Moved(Vec<(PathBuf, PathBuf)>),
}

impl Deleted {
    /// A copy of `paths`; None if they are too large, have links or cannot
    /// be read.
    pub fn read_all(paths: &[PathBuf]) -> Option<Vec<Self>> {
        let mut total = 0;
        paths.iter().map(|p| Self::read(p, &mut total)).collect()
    }

    fn read(path: &Path, total: &mut u64) -> Option<Self> {
        let meta = std::fs::symlink_metadata(path).ok()?;
        let entry = if meta.is_file() {
            *total += meta.len();
            if *total > MAX_BYTES {
                return None;
            }
            Entry::File(std::fs::read(path).ok()?)
        } else if meta.is_dir() {
            let mut entries = Vec::new();
            read_dir(path, Path::new(""), &mut entries, total)?;
            Entry::Dir(entries)
        } else {
            return None;
        };
        Some(Self {
            path: path.to_path_buf(),
            entry,
        })
    }

    /// Writes it back; an error if something is there again.
    pub fn restore(&self) -> io::Result<()> {
        if std::fs::symlink_metadata(&self.path).is_ok() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                tf!("{name} already exists", name = self.path.display()),
            ));
        }
        match &self.entry {
            Entry::File(bytes) => {
                if let Some(parent) = self.path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&self.path, bytes)
            }
            Entry::Dir(entries) => {
                std::fs::create_dir_all(&self.path)?;
                for (rel, bytes) in entries {
                    let at = self.path.join(rel);
                    match bytes {
                        Some(bytes) => std::fs::write(at, bytes)?,
                        None => std::fs::create_dir_all(at)?,
                    }
                }
                Ok(())
            }
        }
    }
}

/// Folders before what they contain; None past `MAX_BYTES` or on a link.
fn read_dir(
    dir: &Path,
    rel: &Path,
    out: &mut Vec<(PathBuf, Option<Vec<u8>>)>,
    total: &mut u64,
) -> Option<()> {
    for entry in std::fs::read_dir(dir).ok()? {
        let entry = entry.ok()?;
        let meta = std::fs::symlink_metadata(entry.path()).ok()?;
        let rel = rel.join(entry.file_name());
        if meta.is_dir() {
            out.push((rel.clone(), None));
            read_dir(&entry.path(), &rel, out, total)?;
        } else if meta.is_file() {
            *total += meta.len();
            if *total > MAX_BYTES {
                return None;
            }
            out.push((rel, Some(std::fs::read(entry.path()).ok()?)));
        } else {
            return None;
        }
    }
    Some(())
}

/// The steps that Ctrl+Z in the tree undoes, the last first.
#[derive(Debug, Default)]
pub struct Trash {
    kept: Vec<Step>,
}

impl Trash {
    pub fn push(&mut self, step: Step) {
        if self.kept.len() == MAX_KEPT {
            self.kept.remove(0);
        }
        self.kept.push(step);
    }

    pub fn pop(&mut self) -> Option<Step> {
        self.kept.pop()
    }
}

/// Into the system's trash; the tests only remove it, without touching
/// the user's trash.
pub fn to_trash(path: &Path) -> Result<(), String> {
    if cfg!(test) {
        let removed = if path.is_dir() {
            std::fs::remove_dir_all(path)
        } else {
            std::fs::remove_file(path)
        };
        return removed.map_err(|e| e.to_string());
    }
    trash::delete(path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_test::TempDir;

    #[test]
    fn a_folder_comes_back_as_it_was() {
        let dir = TempDir::new("undo-delete");
        dir.write("a/b/c.txt", "ciao");
        dir.write("a/d.txt", "");
        std::fs::create_dir_all(dir.0.join("a/vuota")).unwrap();
        let deleted = Deleted::read(&dir.0.join("a"), &mut 0).unwrap();
        to_trash(&dir.0.join("a")).unwrap();
        assert!(!dir.0.join("a").exists());
        deleted.restore().unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.0.join("a/b/c.txt")).unwrap(),
            "ciao"
        );
        assert_eq!(std::fs::read_to_string(dir.0.join("a/d.txt")).unwrap(), "");
        assert!(dir.0.join("a/vuota").is_dir());
        // Something there again: nothing is overwritten.
        assert!(deleted.restore().is_err());
    }
}
