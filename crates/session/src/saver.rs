//! Il thread che scrive la sessione. La UI gli manda un'istantanea quando
//! cambia qualcosa, senza aspettare; lui scrive l'ultima dopo [`IDLE`] senza
//! novità, o comunque ogni [`MAX_WAIT`]. Chi sta per uscire (o è andato in
//! panic) chiede di scrivere subito e aspetta.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use crate::{Snapshot, Store, Undo};

/// Writes after this time without changes.
const IDLE: Duration = Duration::from_secs(2);
/// While changes keep coming, writes this often.
const MAX_WAIT: Duration = Duration::from_secs(10);
/// How long who is leaving waits for the last write.
const FLUSH_TIMEOUT: Duration = Duration::from_secs(10);

enum Msg {
    Save(Box<Snapshot>),
    /// From now on in this store, where the documents have moved.
    Switch(Box<Store>),
    Flush {
        crash: Option<PathBuf>,
        undo: Option<Vec<Undo>>,
        reply: Sender<Result<(), String>>,
    },
}

/// A handle to the thread; clones share it. It ends with the last one.
#[derive(Debug, Clone)]
pub struct Saver {
    tx: Sender<Msg>,
}

impl Saver {
    /// `on_error` is called in the thread when writing starts to fail.
    pub fn start(store: Store, on_error: impl Fn(String) + Send + 'static) -> io::Result<Self> {
        Self::with_times(store, on_error, IDLE, MAX_WAIT)
    }

    fn with_times(
        store: Store,
        on_error: impl Fn(String) + Send + 'static,
        idle: Duration,
        max_wait: Duration,
    ) -> io::Result<Self> {
        let (tx, rx) = channel();
        let writer = Writer {
            store,
            latest: None,
            waiting: None,
            failing: false,
        };
        thread::Builder::new()
            .name("session".to_owned())
            .spawn(move || run(writer, &rx, &on_error, idle, max_wait))?;
        Ok(Self { tx })
    }

    pub fn save(&self, snapshot: Snapshot) {
        // Gone only if it panicked: `flush` says so.
        let _ = self.tx.send(Msg::Save(Box::new(snapshot)));
    }

    /// Another folder was opened. The next snapshot must hold the same
    /// documents: once it is written the old store forgets their texts.
    pub fn switch(&self, store: Store) {
        let _ = self.tx.send(Msg::Switch(Box::new(store)));
    }

    /// Writes the last snapshot now, and waits for it.
    pub fn flush(&self) -> Result<(), String> {
        self.flush_with(None, None)
    }

    /// The same, with the undo of the documents: the editor is ending.
    pub fn finish(&self, undo: Vec<Undo>) -> Result<(), String> {
        self.flush_with(None, Some(undo))
    }

    /// The same, and the next start will ask before restoring.
    pub fn crashed(&self, report: &Path) -> Result<(), String> {
        self.flush_with(Some(report.to_path_buf()), None)
    }

    fn flush_with(&self, crash: Option<PathBuf>, undo: Option<Vec<Undo>>) -> Result<(), String> {
        let (reply, rx) = channel();
        let _ = self.tx.send(Msg::Flush { crash, undo, reply });
        rx.recv_timeout(FLUSH_TIMEOUT).unwrap_or_else(|e| {
            Err(match e {
                RecvTimeoutError::Timeout => t!("the disk does not respond").to_owned(),
                RecvTimeoutError::Disconnected => t!("internal error").to_owned(),
            })
        })
    }
}

struct Writer {
    store: Store,
    /// The last snapshot; on disk if `waiting` is none.
    latest: Option<Snapshot>,
    /// When the first and the last change not written yet arrived.
    waiting: Option<(Instant, Instant)>,
    /// The last write failed: said once.
    failing: bool,
}

fn run(
    mut w: Writer,
    rx: &Receiver<Msg>,
    on_error: &dyn Fn(String),
    idle: Duration,
    max_wait: Duration,
) {
    // The stores left, until the new one has been written.
    let mut left: Vec<Store> = Vec::new();
    loop {
        let msg = match w.waiting {
            Some((first, last)) => {
                let end = (last + idle).min(first + max_wait);
                rx.recv_timeout(end.saturating_duration_since(Instant::now()))
            }
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let reply = match msg {
            Ok(Msg::Save(snapshot)) => {
                if w.latest.as_ref() != Some(&*snapshot) {
                    let now = Instant::now();
                    w.waiting = Some((w.waiting.map_or(now, |(first, _)| first), now));
                }
                w.latest = Some(*snapshot);
                continue;
            }
            Ok(Msg::Switch(store)) => {
                // What the old store still lacks stays with it.
                let _ = w.write();
                left.push(std::mem::replace(&mut w.store, *store));
                let now = Instant::now();
                w.waiting = Some((now, now));
                // The snapshot of the old folder is not for the new one.
                w.latest = None;
                continue;
            }
            Ok(Msg::Flush { crash, undo, reply }) => Some((crash, undo, reply)),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => {
                let _ = w.write();
                return;
            }
        };
        let result = w.write();
        if result.is_ok() && w.latest.is_some() {
            for store in left.drain(..) {
                let _ = store.moved_away();
            }
        }
        match &result {
            Err(e) if !w.failing => on_error(e.clone()),
            _ => {}
        }
        w.failing = result.is_err();
        if let Some((crash, undo, reply)) = reply {
            // Not worth a question before closing.
            if let Some(undo) = undo {
                let _ = w.store.write_undo(&undo);
            }
            if let Some(report) = crash {
                let _ = w.store.crashed(&report);
            }
            let _ = reply.send(result);
        }
    }
}

impl Writer {
    fn write(&mut self) -> Result<(), String> {
        if self.waiting.is_none() {
            return Ok(());
        }
        let Some(snapshot) = &self.latest else {
            self.waiting = None;
            return Ok(());
        };
        let now = Instant::now();
        let result = self.store.write(snapshot).map_err(|e| e.to_string());
        // After an error, again in a while.
        self.waiting = result.is_err().then_some((now, now));
        result
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;
    use crate::store::tests::{TempDir, snapshot, texts};

    const LONG: Duration = Duration::from_secs(60);

    fn saver(dir: &TempDir, idle: Duration, max: Duration) -> (Saver, Receiver<String>) {
        let (store, _) = Store::open(&dir.0, None).unwrap();
        let (tx, errors) = mpsc::channel();
        let on_error = move |e| drop(tx.send(e));
        let saver = Saver::with_times(store, on_error, idle, max).unwrap();
        (saver, errors)
    }

    /// What is on disk now (the store is in use: its folder is read).
    fn on_disk(dir: &TempDir) -> Vec<String> {
        let mut out: Vec<String> = std::fs::read_dir(dir.0.join("senza-cartella"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "txt"))
            .map(|p| std::fs::read_to_string(p).unwrap())
            .collect();
        out.sort();
        out
    }

    fn wait(what: &str, mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(10), "mai: {what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn writes_when_idle_or_after_a_while() {
        let dir = TempDir::new("idle");
        let (s, _errors) = saver(&dir, Duration::from_millis(50), LONG);
        s.save(snapshot(&[((1, 1), "a")]));
        s.save(snapshot(&[((1, 2), "ab")]));
        wait("inattivo", || on_disk(&dir) == ["ab"]);
        drop(s);
        // Never idle.
        let dir = TempDir::new("busy");
        let (s, _errors) = saver(&dir, LONG, Duration::from_millis(50));
        s.save(snapshot(&[((1, 1), "a")]));
        wait("mentre si scrive", || on_disk(&dir) == ["a"]);
    }

    #[test]
    fn flush_waits_for_the_last_snapshot() {
        let dir = TempDir::new("flush");
        let (s, _errors) = saver(&dir, LONG, LONG);
        assert_eq!(s.flush(), Ok(()));
        s.save(snapshot(&[((1, 1), "a")]));
        assert_eq!(s.flush(), Ok(()));
        assert_eq!(on_disk(&dir), ["a"]);
        s.save(snapshot(&[((1, 2), "b")]));
        s.crashed(Path::new("/non/esiste")).unwrap();
        assert_eq!(on_disk(&dir), ["b"]);
        assert!(dir.0.join("senza-cartella/crash").exists());
    }

    #[test]
    fn errors_are_said_once_and_tried_again() {
        let dir = TempDir::new("errors");
        let (s, errors) = saver(&dir, Duration::from_millis(20), LONG);
        let obstacle = dir.0.join("senza-cartella/session.json");
        std::fs::create_dir(&obstacle).unwrap();
        s.save(snapshot(&[((1, 1), "a")]));
        errors.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(s.flush().is_err());
        std::fs::remove_dir(&obstacle).unwrap();
        wait("riprova", || obstacle.is_file());
        assert!(errors.try_recv().is_err());
    }

    #[test]
    fn the_documents_follow_the_folder() {
        let dir = TempDir::new("switch");
        let root = dir.0.join("progetto");
        std::fs::create_dir(&root).unwrap();
        let (s, _errors) = saver(&dir, LONG, LONG);
        s.save(snapshot(&[((1, 1), "a")]));
        let (store, _) = Store::open(&dir.0, Some(&root)).unwrap();
        s.switch(store);
        // Until the new session is written the old one keeps the text.
        assert_eq!(s.flush(), Ok(()));
        assert_eq!(on_disk(&dir), ["a"]);
        s.save(snapshot(&[((1, 1), "a")]));
        assert_eq!(s.flush(), Ok(()));
        assert!(on_disk(&dir).is_empty());
        drop(s);
        wait("chiuso", || {
            let (_, loaded) = Store::open(&dir.0, Some(&root)).unwrap();
            texts(&loaded) == ["a"]
        });
    }
}
