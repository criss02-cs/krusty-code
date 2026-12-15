use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// A file that starts again when it gets too big: `a.log` becomes `a.1.log`,
/// that one `a.2.log`, up to the number kept. Nothing is buffered.
#[derive(Debug)]
pub struct RotatingFile {
    path: PathBuf,
    file: File,
    size: u64,
    max: u64,
    keep: usize,
}

impl RotatingFile {
    /// Appends to `path`, created with its folder if missing.
    pub fn open(path: &Path, max: u64, keep: usize) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = append(path)?;
        Ok(Self {
            path: path.to_owned(),
            size: file.metadata()?.len(),
            file,
            max,
            keep,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// An entry is never split between two files.
    pub fn write(&mut self, entry: &[u8]) -> io::Result<()> {
        if self.size > 0 && self.size + entry.len() as u64 > self.max {
            // If it fails (another program has the file open) this one goes
            // on, and it is tried again after as many bytes.
            let _ = self.rotate();
            self.size = 0;
        }
        self.size += entry.len() as u64;
        self.file.write_all(entry)
    }

    fn old(&self, n: usize) -> PathBuf {
        self.path.with_extension(format!("{n}.log"))
    }

    fn rotate(&mut self) -> io::Result<()> {
        for n in (1..self.keep).rev() {
            // The first times there are fewer.
            let _ = fs::rename(self.old(n), self.old(n + 1));
        }
        fs::rename(&self.path, self.old(1))?;
        self.file = append(&self.path)?;
        Ok(())
    }
}

fn append(path: &Path) -> io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_files_are_kept_up_to_a_number() {
        let dir = std::env::temp_dir().join(format!("krusty-rotate-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("log/a.log");
        let read = |name: &str| fs::read_to_string(dir.join("log").join(name)).ok();
        let mut log = RotatingFile::open(&path, 10, 2).unwrap();
        for entry in ["uno1\n", "uno2\n", "due1\n", "una voce lunga\n", "tre\n"] {
            log.write(entry.as_bytes()).unwrap();
        }
        assert_eq!(read("a.log").unwrap(), "tre\n");
        assert_eq!(read("a.1.log").unwrap(), "una voce lunga\n");
        assert_eq!(read("a.2.log").unwrap(), "due1\n");
        assert_eq!(read("a.3.log"), None);
        // Opened again it goes on from its size.
        let mut log = RotatingFile::open(&path, 10, 2).unwrap();
        log.write(b"dopo\n").unwrap();
        log.write(b"poi\n").unwrap();
        assert_eq!(read("a.1.log").unwrap(), "tre\ndopo\n");
        fs::remove_dir_all(&dir).unwrap();
    }
}
