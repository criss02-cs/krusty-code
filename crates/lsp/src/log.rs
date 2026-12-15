//! Il log dei server: stderr, messaggi, avvii e chiusure. Il traffico JSON-RPC
//! (che contiene il testo dei file) solo se chiesto: dalla configurazione, o
//! con `EDITOR_LSP_LOG=<file>`, che vuol dire anche un altro file.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use editor_log::RotatingFile;

pub const ENV_VAR: &str = "EDITOR_LSP_LOG";

const MAX_BYTES: u64 = 10 * 1024 * 1024;
const KEEP: usize = 2;

#[derive(Clone, Debug)]
pub struct Log(Arc<Inner>);

#[derive(Debug)]
struct Inner {
    path: PathBuf,
    file: Mutex<RotatingFile>,
    traffic: AtomicBool,
}

impl Log {
    /// The log named by [`ENV_VAR`], if set and writable: never cut, with the
    /// traffic.
    pub fn from_env() -> Option<Self> {
        let path = std::env::var_os(ENV_VAR)?;
        Self::with(Path::new(&path), u64::MAX, true)
            .inspect_err(|e| tracing::warn!("log LSP non disponibile: {e}"))
            .ok()
    }

    pub fn open(path: &Path) -> std::io::Result<Self> {
        Self::with(path, MAX_BYTES, false)
    }

    fn with(path: &Path, max: u64, traffic: bool) -> std::io::Result<Self> {
        Ok(Self(Arc::new(Inner {
            path: path.to_owned(),
            file: Mutex::new(RotatingFile::open(path, max, KEEP)?),
            traffic: AtomicBool::new(traffic),
        })))
    }

    pub fn path(&self) -> &Path {
        &self.0.path
    }

    pub fn set_traffic(&self, on: bool) {
        self.0.traffic.store(on, Ordering::Relaxed);
    }

    /// One entry: time (UTC), server, kind (`err` its stderr, `log` what it
    /// wants logged, `!!` events of the client) and text.
    pub fn write(&self, server: &str, kind: &str, text: &str) {
        let Ok(mut file) = self.0.file.lock() else {
            return;
        };
        let entry = format!("{} {server} {kind} {text}\n", editor_log::now());
        // A log that cannot be written must not break the client.
        let _ = file.write(entry.as_bytes());
    }

    /// A message: `-->` to the server, `<--` from it.
    pub fn traffic(&self, server: &str, dir: &str, body: &[u8]) {
        if self.0.traffic.load(Ordering::Relaxed) {
            self.write(server, dir, &String::from_utf8_lossy(body));
        }
    }
}
