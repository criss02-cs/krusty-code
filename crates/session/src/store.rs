//! La cartella di una sessione: `<nome>-<hash della radice>/` con
//! `session.json`, le copie (`<n>.txt`) e `lock`, tenuto finché l'editor è
//! aperto. Un secondo editor sulla stessa cartella usa `<nome>-<hash>-2`.
//!
//! `session.json` è il punto di conferma: le copie nuove si scrivono prima,
//! con un nome mai usato, quelle vecchie si tolgono dopo. Un'interruzione in
//! qualsiasi momento lascia la sessione di prima o quella nuova, intere.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use crate::{Doc, Session, Snapshot, Undo, VERSION};

const SESSION: &str = "session.json";
/// Apart from the session: without it only the undo is lost.
const UNDO: &str = "undo.json";
const LOCK: &str = "lock";
/// Left by a crash; holds the path of its report.
const CRASH: &str = "crash";
/// From the start of a restore to the first write: if it is still there at
/// the next start, the restore itself did not end well.
const RESTORING: &str = "restoring";
const MAX_EDITORS: usize = 50;

#[derive(Debug)]
pub struct Store {
    dir: PathBuf,
    /// Locked as long as it is open.
    _lock: File,
    /// The copies in the current `session.json`.
    files: HashMap<(u64, u64), String>,
    /// The number of the next copy: names are never reused.
    next: u64,
    /// Folders of other editors, ended, whose copies were taken: removed
    /// once they are written here.
    absorbed: Vec<(PathBuf, File)>,
}

/// The session found in the folder.
#[derive(Debug, Default)]
pub struct Loaded {
    pub session: Option<Session>,
    /// The copies, in the order of its docs.
    pub texts: Vec<Option<String>>,
    /// Documents not saved by other editors that had the same folder open
    /// (or of a session that cannot be read), with their texts.
    pub orphans: Vec<(Doc, String)>,
    pub crash: Option<Crash>,
    pub undo: Vec<Undo>,
}

impl Loaded {
    pub fn is_empty(&self) -> bool {
        self.session.is_none() && self.orphans.is_empty()
    }

    /// How many documents have changes that are not in a file.
    pub fn unsaved(&self) -> usize {
        self.texts.iter().flatten().count() + self.orphans.len()
    }
}

/// The last time the editor did not end well.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crash {
    pub report: Option<PathBuf>,
}

impl Store {
    /// Takes the session of `root` (`None`: no folder open) in `base`.
    pub fn open(base: &Path, root: Option<&Path>) -> io::Result<(Self, Loaded)> {
        let name = folder_name(root);
        let mut mine = None;
        let mut others = Vec::new();
        for n in 1..=MAX_EDITORS {
            let dir = base.join(if n == 1 {
                name.clone()
            } else {
                format!("{name}-{n}")
            });
            if mine.is_some() && !dir.is_dir() {
                continue;
            }
            private_dir(&dir)?;
            let lock = File::create(dir.join(LOCK))?;
            // Held by another editor: the next one.
            if lock.try_lock().is_err() {
                continue;
            }
            if mine.is_none() {
                mine = Some((dir, lock));
            } else {
                others.push((dir, lock));
            }
        }
        let (dir, lock) =
            mine.ok_or_else(|| io::Error::other(t!("too many editors open on the same folder")))?;
        let (session, texts, mut orphans) = read(&dir);
        for (dir, _) in &others {
            let (session, texts, lost) = read(dir);
            let docs = session.map(|s| s.docs).unwrap_or_default();
            let unsaved = docs.into_iter().zip(texts);
            orphans.extend(unsaved.filter_map(|(doc, text)| Some((doc, text?))));
            orphans.extend(lost);
        }
        let crash = fs::read_to_string(dir.join(CRASH)).ok();
        let crash = match crash {
            Some(report) => Some(Crash {
                report: Some(PathBuf::from(report)).filter(|p| p.is_file()),
            }),
            None => dir
                .join(RESTORING)
                .exists()
                .then_some(Crash { report: None }),
        };
        let store = Self {
            next: copies(&dir).filter_map(|(n, _)| n).max().unwrap_or(0) + 1,
            dir,
            _lock: lock,
            files: HashMap::new(),
            absorbed: others,
        };
        let loaded = Loaded {
            session,
            texts,
            orphans,
            crash,
            undo: fs::read(store.dir.join(UNDO))
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or_default(),
        };
        Ok((store, loaded))
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// To be called before the documents of the session are opened again.
    pub fn restoring(&self) -> io::Result<()> {
        fs::write(self.dir.join(RESTORING), "")
    }

    /// The next start asks before restoring.
    pub fn crashed(&self, report: &Path) -> io::Result<()> {
        fs::write(self.dir.join(CRASH), report.to_string_lossy().as_bytes())
    }

    /// Writes `snapshot` in place of the session before. On an error that
    /// one stays.
    pub fn write(&mut self, snapshot: &Snapshot) -> io::Result<()> {
        let mut session = snapshot.session.clone();
        let mut files = HashMap::new();
        for (doc, text) in session.docs.iter_mut().zip(&snapshot.texts) {
            let (Some(backup), Some(text)) = (&mut doc.backup, text) else {
                doc.backup = None;
                continue;
            };
            let file = match self.files.get(&text.key) {
                Some(file) => file.clone(),
                None => {
                    let file = format!("{}.txt", self.next);
                    self.next += 1;
                    editor_core::save::save(&self.dir.join(&file), |w| {
                        text.rope
                            .chunks()
                            .try_for_each(|chunk| w.write_all(chunk.as_bytes()))
                    })?;
                    file
                }
            };
            backup.file.clone_from(&file);
            files.insert(text.key, file);
        }
        self.commit(&session, files)
    }

    pub fn write_undo(&self, undo: &[Undo]) -> io::Result<()> {
        let json = serde_json::to_vec(undo).map_err(io::Error::other)?;
        editor_core::save::save(&self.dir.join(UNDO), |w| w.write_all(&json))
    }

    /// The documents went on in the session of another folder: this one
    /// keeps its tabs, without the copies.
    pub fn moved_away(mut self) -> io::Result<()> {
        let (Some(mut session), _, _) = read(&self.dir) else {
            return Ok(());
        };
        for doc in &mut session.docs {
            doc.backup = None;
        }
        self.commit(&session, HashMap::new())
    }

    /// The user does not want the session back: it goes to `aside`, not to
    /// the trash. Returns its folder there.
    pub fn set_aside(&mut self, aside: &Path) -> io::Result<PathBuf> {
        let name = self.dir.file_name().unwrap_or_default().to_string_lossy();
        let to = (1..)
            .map(|n| aside.join(format!("{name}-{n}")))
            .find(|dir| !dir.exists())
            .unwrap_or_else(|| aside.to_path_buf());
        private_dir(&to)?;
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            if entry.file_name() != LOCK {
                fs::rename(entry.path(), to.join(entry.file_name()))?;
            }
        }
        for (i, (dir, _)) in self.absorbed.iter().enumerate() {
            for (n, path) in copies(dir) {
                let name = format!("altro-{i}-{}.txt", n.unwrap_or(0));
                fs::rename(path, to.join(name))?;
            }
        }
        Ok(to)
    }

    fn commit(&mut self, session: &Session, files: HashMap<(u64, u64), String>) -> io::Result<()> {
        let json = serde_json::to_vec(session).map_err(io::Error::other)?;
        editor_core::save::save(&self.dir.join(SESSION), |w| w.write_all(&json))?;
        self.files = files;
        // From here on the new session counts: what is left can only be
        // too much.
        for (_, path) in copies(&self.dir) {
            let used = |name: &String| path.file_name().is_some_and(|f| f == name.as_str());
            if !self.files.values().any(used) {
                let _ = fs::remove_file(path);
            }
        }
        for name in [CRASH, RESTORING] {
            let _ = fs::remove_file(self.dir.join(name));
        }
        for (dir, lock) in self.absorbed.drain(..) {
            drop(lock);
            let _ = fs::remove_dir_all(dir);
        }
        Ok(())
    }
}

/// The copies in `dir`, with their numbers.
fn copies(dir: &Path) -> impl Iterator<Item = (Option<u64>, PathBuf)> + use<> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    entries
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "txt"))
        .map(|p| {
            let number = p.file_stem().and_then(|s| s.to_str()?.parse().ok());
            (number, p)
        })
}

type Read = (Option<Session>, Vec<Option<String>>, Vec<(Doc, String)>);

/// The session in `dir`, its copies, and those that belong to none because
/// the session cannot be read.
fn read(dir: &Path) -> Read {
    let path = dir.join(SESSION);
    let session = match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<Session>(&bytes)
            .ok()
            .filter(|s| s.version == VERSION),
        Err(_) => None,
    };
    let Some(session) = session else {
        let lost = copies(dir).filter_map(|(_, path)| {
            let doc = Doc {
                path: None,
                backup: None,
            };
            Some((doc, fs::read_to_string(path).ok()?))
        });
        return (None, Vec::new(), lost.collect());
    };
    let texts = session.docs.iter().map(|doc| {
        let file = &doc.backup.as_ref()?.file;
        fs::read_to_string(dir.join(file)).ok()
    });
    let texts = texts.collect();
    (Some(session), texts, Vec::new())
}

/// Readable by the user only: it holds texts not saved anywhere.
fn private_dir(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)
}

/// The name of the folder, to recognize it, and the hash of its path.
fn folder_name(root: Option<&Path>) -> String {
    let Some(root) = root else {
        return "senza-cartella".to_owned();
    };
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let hash = root
        .to_string_lossy()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
    let name = root.file_name().unwrap_or_default().to_string_lossy();
    let name: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .take(40)
        .collect();
    format!("{name}-{hash:016x}")
}

#[cfg(test)]
pub(crate) mod tests {
    use editor_core::ropey::Rope;
    use editor_core::{Encoding, LineEnding};

    use super::*;
    use crate::{Backup, Layout, Pane, Text};

    pub struct TempDir(pub PathBuf);

    impl TempDir {
        pub fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("krusty-session-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// One file as it is on disk, and documents not saved.
    pub fn snapshot(texts: &[((u64, u64), &str)]) -> Snapshot {
        let mut docs = vec![Doc {
            path: Some("/tmp/salvato.txt".into()),
            backup: None,
        }];
        docs.extend(texts.iter().map(|_| Doc {
            path: None,
            backup: Some(Backup::new(
                LineEnding::CrLf,
                Encoding::Windows1252,
                Some(u64::MAX),
            )),
        }));
        let copies = texts.iter().map(|&(key, text)| {
            Some(Text {
                key,
                rope: Rope::from_str(text),
            })
        });
        Snapshot {
            session: Session::new(docs, Layout::Pane(Pane::default())),
            texts: std::iter::once(None).chain(copies).collect(),
        }
    }

    pub fn texts(loaded: &Loaded) -> Vec<&str> {
        loaded.texts.iter().flatten().map(String::as_str).collect()
    }

    fn files(store: &Store) -> Vec<PathBuf> {
        copies(&store.dir).map(|(_, p)| p).collect()
    }

    #[test]
    fn what_is_written_is_read_back() {
        let dir = TempDir::new("round");
        let root = Some(dir.0.as_path());
        let base = dir.0.join("base");
        let (mut store, loaded) = Store::open(&base, root).unwrap();
        assert!(loaded.is_empty());
        store
            .write(&snapshot(&[((1, 1), "uno è\n"), ((2, 1), "due\n")]))
            .unwrap();
        let before = files(&store);
        // Only the text that changed is written again; the closed one goes.
        store
            .write(&snapshot(&[((1, 1), "uno è\n"), ((3, 1), "tre\n")]))
            .unwrap();
        let after = files(&store);
        assert_eq!(after.len(), 2);
        assert_eq!(after.iter().filter(|f| before.contains(f)).count(), 1);
        drop(store);
        let (mut store, loaded) = Store::open(&base, root).unwrap();
        assert_eq!(texts(&loaded), ["uno è\n", "tre\n"]);
        assert_eq!(loaded.unsaved(), 2);
        let docs = &loaded.session.as_ref().unwrap().docs;
        assert_eq!(docs[0].path.as_deref(), Some(Path::new("/tmp/salvato.txt")));
        let backup = docs[1].backup.as_ref().unwrap();
        assert_eq!(backup.line_ending(), LineEnding::CrLf);
        assert_eq!(backup.disk, Some(u64::MAX));
        // Another folder has another session.
        let (_, other) = Store::open(&base, Some(&base)).unwrap();
        assert!(other.is_empty());
        // The ids start again with the editor: the old copies are not
        // taken for the new ones.
        store.write(&snapshot(&[((1, 1), "altro\n")])).unwrap();
        drop(store);
        let (_, loaded) = Store::open(&base, root).unwrap();
        assert_eq!(texts(&loaded), ["altro\n"]);
    }

    #[test]
    fn a_failed_write_leaves_the_session_before() {
        let dir = TempDir::new("failed");
        let (mut store, _) = Store::open(&dir.0, None).unwrap();
        store.write(&snapshot(&[((1, 1), "prima\n")])).unwrap();
        // The next copy cannot be created: there is a folder in its place.
        fs::create_dir(store.dir.join("2.txt")).unwrap();
        assert!(store.write(&snapshot(&[((1, 2), "dopo\n")])).is_err());
        drop(store);
        let (_, loaded) = Store::open(&dir.0, None).unwrap();
        assert_eq!(texts(&loaded), ["prima\n"]);
    }

    #[test]
    fn two_editors_on_the_same_folder() {
        let dir = TempDir::new("two");
        let (mut first, _) = Store::open(&dir.0, None).unwrap();
        let (mut second, loaded) = Store::open(&dir.0, None).unwrap();
        assert!(loaded.is_empty());
        assert_ne!(first.dir, second.dir);
        first.write(&snapshot(&[((1, 1), "primo\n")])).unwrap();
        second.write(&snapshot(&[((1, 1), "secondo\n")])).unwrap();
        // While the first is open its session is not touched.
        drop(second);
        let (second, loaded) = Store::open(&dir.0, None).unwrap();
        assert_eq!(texts(&loaded), ["secondo\n"]);
        drop(second);
        drop(first);
        // Then one editor gets everything, and nothing is lost until it has
        // written it.
        for _ in 0..2 {
            let (_, loaded) = Store::open(&dir.0, None).unwrap();
            assert_eq!(texts(&loaded), ["primo\n"]);
            assert_eq!(loaded.orphans[0].1, "secondo\n");
        }
        let (mut store, _) = Store::open(&dir.0, None).unwrap();
        let both = [((1, 1), "primo\n"), ((2, 1), "secondo\n")];
        store.write(&snapshot(&both)).unwrap();
        drop(store);
        let (_, loaded) = Store::open(&dir.0, None).unwrap();
        assert_eq!(texts(&loaded), ["primo\n", "secondo\n"]);
        assert!(loaded.orphans.is_empty());
    }

    #[test]
    fn copies_survive_a_session_that_cannot_be_read() {
        let dir = TempDir::new("broken");
        let (mut store, _) = Store::open(&dir.0, None).unwrap();
        store.write(&snapshot(&[((1, 1), "salvo\n")])).unwrap();
        fs::write(store.dir.join(SESSION), "{").unwrap();
        drop(store);
        let (_, loaded) = Store::open(&dir.0, None).unwrap();
        assert!(loaded.session.is_none());
        assert_eq!(loaded.orphans[0].1, "salvo\n");
    }

    #[test]
    fn crashes_are_asked_about_until_the_next_write() {
        let dir = TempDir::new("crash");
        let report = dir.0.join("rapporto.txt");
        fs::write(&report, "x").unwrap();
        let (mut store, _) = Store::open(&dir.0, None).unwrap();
        store.write(&snapshot(&[((1, 1), "salvo\n")])).unwrap();
        store.crashed(&report).unwrap();
        drop(store);
        let (store, loaded) = Store::open(&dir.0, None).unwrap();
        let report = Some(report);
        assert_eq!(loaded.crash, Some(Crash { report }));
        drop(store);
        // Restoring crashed in turn, without a report.
        let (mut store, _) = Store::open(&dir.0, None).unwrap();
        fs::remove_file(store.dir.join(CRASH)).unwrap();
        store.restoring().unwrap();
        drop(store);
        let (store_again, loaded) = Store::open(&dir.0, None).unwrap();
        assert_eq!(loaded.crash, Some(Crash { report: None }));
        store = store_again;
        // Not wanted: set aside, not deleted.
        let aside = store.set_aside(&dir.0.join("aside")).unwrap();
        assert_eq!(fs::read_to_string(aside.join("1.txt")).unwrap(), "salvo\n");
        drop(store);
        let (_, loaded) = Store::open(&dir.0, None).unwrap();
        assert!(loaded.is_empty() && loaded.crash.is_none());
    }

    #[test]
    fn documents_that_moved_to_another_folder_leave_their_tabs() {
        let dir = TempDir::new("moved");
        let (mut store, _) = Store::open(&dir.0, None).unwrap();
        store.write(&snapshot(&[((1, 1), "x")])).unwrap();
        store.moved_away().unwrap();
        let (_, loaded) = Store::open(&dir.0, None).unwrap();
        assert_eq!(loaded.unsaved(), 0);
        assert_eq!(loaded.session.unwrap().docs.len(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn only_the_user_can_read_the_copies() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("private");
        let (store, _) = Store::open(&dir.0.join("nuova"), None).unwrap();
        let mode = fs::metadata(&store.dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
}
