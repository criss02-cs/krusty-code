use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use ropey::Rope;

use crate::line_ending::{self, LineEnding};

/// Testo del documento più i metadati legati al file su disco.
#[derive(Debug, Clone, Default)]
pub struct Buffer {
    rope: Rope,
    path: Option<PathBuf>,
    line_ending: LineEnding,
}

impl Buffer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_text(text: &str) -> Self {
        Self {
            rope: Rope::from_str(&line_ending::normalize(text)),
            path: None,
            line_ending: LineEnding::detect(text),
        }
    }

    /// Opens `path`. A missing file yields an empty buffer bound to that path,
    /// so `editor new.txt` works like in most editors.
    pub fn open(path: impl Into<PathBuf>) -> io::Result<Self> {
        let path = path.into();
        let mut buffer = match fs::read_to_string(&path) {
            Ok(text) => Self::from_text(&text),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Self::new(),
            Err(e) => return Err(e),
        };
        buffer.path = Some(path);
        Ok(buffer)
    }

    /// Saves to the bound path.
    pub fn save(&self) -> io::Result<()> {
        match &self.path {
            Some(path) => self.write_atomic(path),
            None => Err(io::Error::other("buffer has no file path")),
        }
    }

    /// Writes to a temporary file in the same directory, then renames it over
    /// `path`, so a crash never leaves a half-written file.
    pub fn write_atomic(&self, path: &Path) -> io::Result<()> {
        let dir = match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => PathBuf::from("."),
        };
        let name = path
            .file_name()
            .ok_or_else(|| io::Error::other("invalid file path"))?;
        let mut tmp_name = std::ffi::OsString::from(".");
        tmp_name.push(name);
        tmp_name.push(format!(".{}.tmp", std::process::id()));
        let tmp = dir.join(tmp_name);

        let result = self.write_to(&tmp).and_then(|()| fs::rename(&tmp, path));
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result
    }

    fn write_to(&self, path: &Path) -> io::Result<()> {
        let file = File::create(path)?;
        let mut writer = BufWriter::new(file);
        let eol = self.line_ending.as_str();
        for chunk in self.rope.chunks() {
            if self.line_ending == LineEnding::Lf {
                writer.write_all(chunk.as_bytes())?;
            } else {
                let mut parts = chunk.split('\n');
                if let Some(first) = parts.next() {
                    writer.write_all(first.as_bytes())?;
                }
                for part in parts {
                    writer.write_all(eol.as_bytes())?;
                    writer.write_all(part.as_bytes())?;
                }
            }
        }
        let file = writer.into_inner().map_err(|e| e.into_error())?;
        file.sync_all()
    }

    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    pub(crate) fn rope_mut(&mut self) -> &mut Rope {
        &mut self.rope
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn set_path(&mut self, path: PathBuf) {
        self.path = Some(path);
    }

    pub fn line_ending(&self) -> LineEnding {
        self.line_ending
    }

    /// File name for display, or `"untitled"`.
    pub fn display_name(&self) -> String {
        self.path
            .as_deref()
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "untitled".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("editor-core-test-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn crlf_round_trip() -> io::Result<()> {
        let dir = temp_dir("crlf");
        let path = dir.join("a.txt");
        fs::write(&path, "one\r\ntwo\r\nthree")?;

        let buf = Buffer::open(&path)?;
        assert_eq!(buf.line_ending(), LineEnding::CrLf);
        assert_eq!(buf.rope().to_string(), "one\ntwo\nthree");
        assert_eq!(buf.rope().len_lines(), 3);

        buf.save()?;
        assert_eq!(fs::read_to_string(&path)?, "one\r\ntwo\r\nthree");
        // No temp file left behind.
        assert_eq!(fs::read_dir(&dir)?.count(), 1);
        fs::remove_dir_all(&dir)
    }

    #[test]
    fn lf_round_trip_and_overwrite() -> io::Result<()> {
        let dir = temp_dir("lf");
        let path = dir.join("b.txt");
        fs::write(&path, "x\ny\n")?;
        let mut buf = Buffer::open(&path)?;
        buf.rope_mut().insert(0, "é😀");
        buf.save()?;
        assert_eq!(fs::read_to_string(&path)?, "é😀x\ny\n");
        fs::remove_dir_all(&dir)
    }

    #[test]
    fn missing_file_opens_empty() -> io::Result<()> {
        let dir = temp_dir("missing");
        let path = dir.join("new.txt");
        let buf = Buffer::open(&path)?;
        assert_eq!(buf.rope().len_chars(), 0);
        assert_eq!(buf.display_name(), "new.txt");
        buf.save()?;
        assert!(path.exists());
        fs::remove_dir_all(&dir)
    }

    #[test]
    fn save_without_path_fails() {
        assert!(Buffer::new().save().is_err());
    }
}
