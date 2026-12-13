//! Log del traffico JSON-RPC su file, attivato da `EDITOR_LSP_LOG=<file>`.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

pub const ENV_VAR: &str = "EDITOR_LSP_LOG";

#[derive(Clone, Debug)]
pub struct Log(Arc<Mutex<File>>);

impl Log {
    /// The log named by [`ENV_VAR`], if set and writable.
    pub fn from_env() -> Option<Self> {
        let path = std::env::var_os(ENV_VAR)?;
        Self::open(Path::new(&path))
            .inspect_err(|e| eprintln!("editor: log LSP non disponibile: {e}"))
            .ok()
    }

    pub fn open(path: &Path) -> std::io::Result<Self> {
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        Ok(Self(Arc::new(Mutex::new(file))))
    }

    /// One entry: time (UTC), server, direction (`-->` to the server, `<--`
    /// from it, `err` its stderr, `!!` events of the client) and text.
    pub fn write(&self, server: &str, dir: &str, text: &str) {
        let Ok(mut file) = self.0.lock() else { return };
        // A log that cannot be written must not break the client.
        let _ = writeln!(file, "{} {server} {dir} {text}", timestamp());
        let _ = file.flush();
    }
}

fn timestamp() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs();
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        secs / 3600 % 24,
        secs / 60 % 60,
        secs % 60,
        now.subsec_millis()
    )
}
