//! The file changed on disk (file watcher): reload, conflict, deleted.

use std::io;
use std::time::Instant;

use super::Document;
use crate::buffer::ContentHash;
use crate::diff;
use crate::encoding::Encoding;
use crate::line_ending::{self, LineEnding};

/// What [`Document::check_disk`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskChange {
    /// Same content as we know (our own save, or a touch).
    Unchanged,
    /// The document had no changes: it now holds the new content.
    Reloaded,
    /// Changed on disk and here: the user chooses ([`Document::reload_from_disk`]
    /// or [`Document::keep_mine`] with this hash).
    Conflict(u64),
    /// The file is gone: the document stays, marked.
    Deleted,
}

impl Document {
    /// Compares the file with what we know of it and reloads it if the
    /// document has no changes of its own.
    pub fn check_disk(&mut self, now: Instant) -> io::Result<DiskChange> {
        let Some(path) = self.buffer.path().map(ToOwned::to_owned) else {
            return Ok(DiskChange::Unchanged);
        };
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if self.deleted {
                    return Ok(DiskChange::Unchanged);
                }
                self.deleted = true;
                self.buffer.set_disk_hash(None);
                return Ok(DiskChange::Deleted);
            }
            Err(e) => return Err(e),
        };
        self.deleted = false;
        let hash = ContentHash::of(&bytes);
        if self.buffer.disk_hash() == Some(hash) {
            return Ok(DiskChange::Unchanged);
        }
        let (text, encoding) = Encoding::decode(bytes)?;
        let normalized = line_ending::normalize(&text);
        if self.rope() == normalized.as_str() {
            self.buffer.set_disk_hash(Some(hash));
            // Converted by another program: saving must not bring it back.
            if !self.converted {
                self.buffer.set_encoding(encoding);
            }
            return Ok(DiskChange::Unchanged);
        }
        if self.is_modified() {
            return Ok(DiskChange::Conflict(hash));
        }
        self.replace_with(&text, encoding, hash, now);
        Ok(DiskChange::Reloaded)
    }

    /// To be asked before saving: the hash of the file if it is not the one we
    /// know and has another text. The watcher may not have told us yet (or
    /// not at all, outside the root). A file that cannot be read is not a
    /// conflict: saving it will say why.
    pub fn disk_conflict(&self) -> Option<u64> {
        let bytes = std::fs::read(self.buffer.path()?).ok()?;
        let hash = ContentHash::of(&bytes);
        if self.buffer.disk_hash() == Some(hash) {
            return None;
        }
        let same_text = Encoding::decode(bytes)
            .is_ok_and(|(text, _)| self.rope() == line_ending::normalize(&text).as_str());
        (!same_text).then_some(hash)
    }

    /// "Reload": the file's content replaces ours (one undo step).
    pub fn reload_from_disk(&mut self, now: Instant) -> io::Result<()> {
        let Some(path) = self.buffer.path().map(ToOwned::to_owned) else {
            return Ok(());
        };
        let bytes = std::fs::read(&path)?;
        let hash = ContentHash::of(&bytes);
        let (text, encoding) = Encoding::decode(bytes)?;
        self.deleted = false;
        self.replace_with(&text, encoding, hash, now);
        Ok(())
    }

    /// "Keep mine": the file with this hash is known; ours stays modified.
    pub fn keep_mine(&mut self, hash: u64) {
        self.buffer.set_disk_hash(Some(hash));
    }

    /// The file was deleted on disk (and not saved again since).
    pub fn is_deleted(&self) -> bool {
        self.deleted
    }

    /// Closing the document would lose text: changes not saved, or a file
    /// that is no longer there.
    pub fn needs_saving(&self) -> bool {
        self.is_modified() || self.deleted
    }

    /// The smallest edits from our text to `text`, as one transaction:
    /// cursors outside the changed parts stay where they are.
    fn replace_with(&mut self, text: &str, encoding: Encoding, hash: u64, now: Instant) {
        let normalized = line_ending::normalize(text);
        let edits = diff::minimize(self.rope(), vec![(0, self.rope().len_chars(), normalized)]);
        self.history.break_group();
        self.replace(edits, now);
        self.buffer.set_encoding(encoding);
        self.buffer.set_line_ending(LineEnding::detect(text));
        self.buffer.set_disk_hash(Some(hash));
        self.mark_saved();
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::command::Command;
    use crate::document::{Ctx, PaneId};

    struct TempFile(PathBuf);

    impl TempFile {
        fn new(name: &str, text: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("editor-disk-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(name);
            std::fs::write(&path, text).unwrap();
            Self(path)
        }

        fn write(&self, text: &str) {
            std::fs::write(&self.0, text).unwrap();
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn ctx() -> Ctx {
        Ctx {
            page_lines: 10,
            now: Instant::now(),
        }
    }

    fn text(doc: &Document) -> String {
        doc.rope().to_string()
    }

    #[test]
    fn unmodified_documents_reload_keeping_the_cursor() {
        let file = TempFile::new("reload.txt", "uno\ndue\ntre\n");
        let mut doc = Document::open(&file.0).unwrap();
        // The cursor on "tre".
        doc.execute(
            PaneId::default(),
            Command::SetCursor {
                pos: 9,
                extend: false,
            },
            &ctx(),
        );
        file.write("zero\nuno\ndue\ntre\n");
        assert_eq!(
            doc.check_disk(Instant::now()).unwrap(),
            DiskChange::Reloaded
        );
        assert_eq!(text(&doc), "zero\nuno\ndue\ntre\n");
        assert!(!doc.is_modified());
        // Moved with its line.
        assert_eq!(doc.selection(PaneId::default()).primary().head, 14);
        // The same content again: nothing to do.
        assert_eq!(
            doc.check_disk(Instant::now()).unwrap(),
            DiskChange::Unchanged
        );
        // Undo goes back to the old text (and the document is modified).
        doc.execute(PaneId::default(), Command::Undo, &ctx());
        assert_eq!(text(&doc), "uno\ndue\ntre\n");
        assert!(doc.is_modified());
    }

    #[test]
    fn local_changes_make_a_conflict() {
        let file = TempFile::new("conflict.txt", "a\n");
        let mut doc = Document::open(&file.0).unwrap();
        doc.execute(
            PaneId::default(),
            Command::InsertText("mio ".into()),
            &ctx(),
        );
        file.write("b\n");
        let DiskChange::Conflict(hash) = doc.check_disk(Instant::now()).unwrap() else {
            panic!("expected a conflict");
        };
        assert_eq!(text(&doc), "mio a\n");
        // Keep mine: asked once, not again for the same content.
        doc.keep_mine(hash);
        assert!(doc.is_modified());
        assert_eq!(
            doc.check_disk(Instant::now()).unwrap(),
            DiskChange::Unchanged
        );
        // A newer content asks again; reload takes it.
        file.write("c\n");
        assert!(matches!(
            doc.check_disk(Instant::now()).unwrap(),
            DiskChange::Conflict(_)
        ));
        doc.reload_from_disk(Instant::now()).unwrap();
        assert_eq!(text(&doc), "c\n");
        assert!(!doc.is_modified());
    }

    #[test]
    fn a_conflict_is_seen_before_saving() {
        let file = TempFile::new("before.txt", "a\n");
        let mut doc = Document::open(&file.0).unwrap();
        doc.execute(PaneId::default(), Command::InsertText("b".into()), &ctx());
        assert_eq!(doc.disk_conflict(), None);
        // The same text as ours, with other line endings.
        file.write("ba\r\n");
        assert_eq!(doc.disk_conflict(), None);
        // Also what is not text.
        std::fs::write(&file.0, b"\xff").unwrap();
        let hash = doc.disk_conflict().unwrap();
        doc.keep_mine(hash);
        assert_eq!(doc.disk_conflict(), None);
        std::fs::remove_file(&file.0).unwrap();
        assert_eq!(doc.disk_conflict(), None);
        // A file created by others where ours was to be.
        let mut doc = Document::open(&file.0).unwrap();
        file.write("di altri\n");
        doc.execute(PaneId::default(), Command::InsertText("c".into()), &ctx());
        assert!(doc.disk_conflict().is_some());
    }

    #[test]
    fn the_encoding_follows_the_file() {
        let file = TempFile::new("encoding.txt", "");
        let read = || std::fs::read(&file.0).unwrap();
        std::fs::write(&file.0, b"\xe8\n").unwrap();
        let mut doc = Document::open(&file.0).unwrap();
        // Converted here: to be saved, and an undo does not matter.
        doc.set_encoding(Encoding::Utf8);
        assert!(doc.is_modified());
        doc.save().unwrap();
        assert!(!doc.is_modified());
        assert_eq!(read(), "è\n".as_bytes());
        // Converted by others, with the same text and with another.
        std::fs::write(&file.0, b"\xe8\n").unwrap();
        let change = doc.check_disk(Instant::now()).unwrap();
        assert_eq!(change, DiskChange::Unchanged);
        assert_eq!(doc.buffer().encoding(), Encoding::Windows1252);
        file.write("è😀\n");
        let change = doc.check_disk(Instant::now()).unwrap();
        assert_eq!(change, DiskChange::Reloaded);
        assert_eq!(doc.buffer().encoding(), Encoding::Utf8);
        assert_eq!(text(&doc), "è😀\n");
    }

    #[test]
    fn own_saves_are_not_changes() {
        let file = TempFile::new("own.txt", "x\r\ny\r\n");
        let mut doc = Document::open(&file.0).unwrap();
        doc.execute(PaneId::default(), Command::InsertText("z".into()), &ctx());
        doc.save().unwrap();
        assert_eq!(std::fs::read_to_string(&file.0).unwrap(), "zx\r\ny\r\n");
        assert_eq!(
            doc.check_disk(Instant::now()).unwrap(),
            DiskChange::Unchanged
        );
        // Same text with other line endings: no reload, nothing modified.
        file.write("zx\ny\n");
        assert_eq!(
            doc.check_disk(Instant::now()).unwrap(),
            DiskChange::Unchanged
        );
        assert!(!doc.is_modified());
    }

    #[test]
    fn deleted_files_stay_open_and_marked() {
        let file = TempFile::new("deleted.txt", "testo\n");
        let mut doc = Document::open(&file.0).unwrap();
        std::fs::remove_file(&file.0).unwrap();
        assert_eq!(doc.check_disk(Instant::now()).unwrap(), DiskChange::Deleted);
        assert!(doc.is_deleted());
        // Not modified, but this is the only copy.
        assert!(!doc.is_modified() && doc.needs_saving());
        assert_eq!(text(&doc), "testo\n");
        // Saving brings it back.
        doc.save().unwrap();
        assert!(!doc.needs_saving());
        assert_eq!(
            doc.check_disk(Instant::now()).unwrap(),
            DiskChange::Unchanged
        );
    }

    #[test]
    fn editorconfig_says_how_files_are_written() {
        let dir = std::env::temp_dir().join(format!("editor-eol-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let config = "root = true\n[*.txt]\nend_of_line = crlf\ncharset = latin1\n\
                      [*.sh]\nend_of_line = lf\n";
        std::fs::write(dir.join(".editorconfig"), config).unwrap();
        let type_in = |doc: &mut Document, text: &str| {
            doc.execute(PaneId::default(), Command::InsertText(text.into()), &ctx());
        };
        let read = |name: &str| std::fs::read(dir.join(name)).unwrap();
        // A new file, and one that is the same in both encodings.
        std::fs::write(dir.join("ascii.txt"), "x\n").unwrap();
        for (name, after) in [
            ("nuovo.txt", &b"\xe0\r\n"[..]),
            ("ascii.txt", b"\xe0\r\nx\r\n"),
        ] {
            let mut doc = Document::open(dir.join(name)).unwrap();
            assert!(!doc.is_modified());
            type_in(&mut doc, "à\n");
            doc.save().unwrap();
            assert_eq!(read(name), after, "{name}");
            assert_eq!(
                doc.check_disk(Instant::now()).unwrap(),
                DiskChange::Unchanged
            );
        }
        // One that is already something else keeps its encoding.
        std::fs::write(dir.join("utf8.txt"), "è\n").unwrap();
        let mut doc = Document::open(dir.join("utf8.txt")).unwrap();
        doc.save().unwrap();
        assert_eq!(read("utf8.txt"), "è\r\n".as_bytes());
        // "Save as": the rules of the new name; undone if it cannot be saved.
        assert!(doc.save_as(dir.join("manca/x.sh")).is_err());
        doc.save().unwrap();
        assert_eq!(read("utf8.txt"), "è\r\n".as_bytes());
        doc.save_as(dir.join("a.sh")).unwrap();
        assert_eq!(read("a.sh"), "è\n".as_bytes());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
