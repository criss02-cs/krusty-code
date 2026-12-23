use std::cell::Cell;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use ropey::Rope;

use crate::encoding::Encoding;
use crate::line_ending::{self, LineEnding};

/// Testo del documento più i metadati legati al file su disco.
#[derive(Debug, Clone, Default)]
pub struct Buffer {
    rope: Rope,
    path: Option<PathBuf>,
    line_ending: LineEnding,
    encoding: Encoding,
    /// Hash of the file's bytes as we last read or wrote them: a change on
    /// disk with this hash is ours (a save) or no change at all.
    disk: Option<u64>,
    /// Without a path: the text of this file at another time (its name in
    /// the tab, its language), with what that time is ("HEAD").
    version_of: Option<(PathBuf, String)>,
}

/// FNV-1a over the file's bytes, fed in pieces: only to notice changes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ContentHash(u64);

impl ContentHash {
    pub(crate) fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    pub(crate) fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }

    pub(crate) fn finish(self) -> u64 {
        self.0
    }

    pub(crate) fn of(bytes: &[u8]) -> u64 {
        let mut h = Self::new();
        h.write(bytes);
        h.finish()
    }
}

/// Passes the bytes on and hashes them.
struct HashWriter<'a> {
    inner: &'a mut dyn Write,
    hash: ContentHash,
}

impl Write for HashWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.hash.write(&buf[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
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
            encoding: Encoding::default(),
            disk: None,
            version_of: None,
        }
    }

    /// `text` as `path` was at `when` (e.g. "HEAD"): no file of its own.
    pub fn version(text: &str, path: PathBuf, when: &str) -> Self {
        Self {
            version_of: Some((path, when.to_owned())),
            ..Self::from_text(text)
        }
    }

    /// The file this is an older text of, and when.
    pub fn version_of(&self) -> Option<(&Path, &str)> {
        self.version_of
            .as_ref()
            .map(|(path, when)| (path.as_path(), when.as_str()))
    }

    /// `text` is taken as it is: it was in memory, not in a file.
    pub(crate) fn recovered(
        path: Option<PathBuf>,
        text: &str,
        line_ending: LineEnding,
        disk: Option<u64>,
    ) -> Self {
        Self {
            rope: Rope::from_str(text),
            path,
            line_ending,
            encoding: Encoding::default(),
            disk,
            version_of: None,
        }
    }

    /// Opens `path`. A missing file yields an empty buffer bound to that path,
    /// so `editor new.txt` works like in most editors.
    pub fn open(path: impl Into<PathBuf>) -> io::Result<Self> {
        let path = path.into();
        let mut buffer = match fs::read(&path) {
            Ok(bytes) => {
                let hash = ContentHash::of(&bytes);
                let (text, encoding) = Encoding::decode(bytes)?;
                Self {
                    encoding,
                    disk: Some(hash),
                    ..Self::from_text(&text)
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Self::new(),
            Err(e) => return Err(e),
        };
        buffer.path = Some(path);
        Ok(buffer)
    }

    /// Saves to the bound path.
    pub fn save(&mut self) -> io::Result<()> {
        match self.path.clone() {
            Some(path) => self.save_to(&path),
            None => Err(io::Error::other("buffer has no file path")),
        }
    }

    /// Writes the buffer to `path` safely: see [`crate::save`]. An error, and
    /// the file untouched, if its encoding does not have some character.
    pub fn save_to(&mut self, path: &Path) -> io::Result<()> {
        self.check_encoding()?;
        // `save` may write twice (fallback in place): the last one counts.
        let written = Cell::new(None);
        crate::save::save(path, |w| {
            let mut w = HashWriter {
                inner: w,
                hash: ContentHash::new(),
            };
            self.write_content(&mut w)?;
            written.set(Some(w.hash.finish()));
            Ok(())
        })?;
        self.disk = written.get();
        Ok(())
    }

    /// Hash of the file's content as we last read or wrote it (`None`: the
    /// file did not exist, or the buffer has no file).
    pub fn disk_hash(&self) -> Option<u64> {
        self.disk
    }

    pub(crate) fn set_disk_hash(&mut self, hash: Option<u64>) {
        self.disk = hash;
    }

    pub(crate) fn set_line_ending(&mut self, line_ending: LineEnding) {
        self.line_ending = line_ending;
    }

    pub fn encoding(&self) -> Encoding {
        self.encoding
    }

    pub(crate) fn set_encoding(&mut self, encoding: Encoding) {
        self.encoding = encoding;
    }

    fn check_encoding(&self) -> io::Result<()> {
        let mut line = 1;
        for chunk in self.rope.chunks() {
            if let Some(c) = self.encoding.missing(chunk) {
                let before = chunk.split(c).next().unwrap_or_default();
                line += before.matches('\n').count();
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    tf!(
                        "The character “{c}” (line {line}) does not exist in {encoding}, the encoding of the file. Remove it, or use the command “File: Convert to UTF-8” and save again.",
                        c,
                        line,
                        encoding = self.encoding.label()
                    ),
                ));
            }
            line += chunk.matches('\n').count();
        }
        Ok(())
    }

    /// Text with the original encoding and line endings restored.
    fn write_content(&self, writer: &mut dyn Write) -> io::Result<()> {
        let eol = self.line_ending.as_str();
        writer.write_all(self.encoding.bom())?;
        for chunk in self.rope.chunks() {
            if self.line_ending == LineEnding::Lf {
                self.encoding.write(chunk, writer)?;
            } else {
                let mut parts = chunk.split('\n');
                if let Some(first) = parts.next() {
                    self.encoding.write(first, writer)?;
                }
                for part in parts {
                    self.encoding.write(eol, writer)?;
                    self.encoding.write(part, writer)?;
                }
            }
        }
        Ok(())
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
        if self.path.is_none()
            && let Some((path, when)) = &self.version_of
        {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            return format!("{name} ({when})");
        }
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

        let mut buf = Buffer::open(&path)?;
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
        let mut buf = Buffer::open(&path)?;
        assert_eq!(buf.rope().len_chars(), 0);
        assert_eq!(buf.display_name(), "new.txt");
        buf.save()?;
        assert!(path.exists());
        fs::remove_dir_all(&dir)
    }

    #[test]
    fn files_keep_their_encoding() -> io::Result<()> {
        let dir = temp_dir("encoding");
        let path = dir.join("a.txt");
        fs::write(&path, b"perch\xe9\r\n5 \x80\r\n")?;
        let mut buf = Buffer::open(&path)?;
        assert_eq!(buf.encoding(), Encoding::Windows1252);
        assert_eq!(buf.rope().to_string(), "perché\n5 €\n");
        buf.rope_mut().insert(0, "è ");
        buf.save()?;
        assert_eq!(fs::read(&path)?, b"\xe8 perch\xe9\r\n5 \x80\r\n");
        // A character it does not have: nothing is written.
        buf.rope_mut().insert(9, "😀");
        let e = buf.save().unwrap_err().to_string();
        assert!(e.contains("«😀» (riga 2)"), "{e}");
        assert_eq!(fs::read(&path)?, b"\xe8 perch\xe9\r\n5 \x80\r\n");
        // As PowerShell writes it.
        fs::write(&path, b"\xff\xfea\0\r\0\n\0")?;
        let mut buf = Buffer::open(&path)?;
        assert_eq!(buf.rope().to_string(), "a\n");
        buf.rope_mut().insert(1, "b");
        buf.save()?;
        assert_eq!(fs::read(&path)?, b"\xff\xfea\0b\0\r\0\n\0");
        fs::write(&path, b"\x89PNG\0")?;
        assert!(Buffer::open(&path).is_err());
        fs::remove_dir_all(&dir)
    }

    #[test]
    fn save_without_path_fails() {
        assert!(Buffer::new().save().is_err());
    }
}
