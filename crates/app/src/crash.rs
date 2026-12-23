//! Cosa succede dopo un panic. Su un altro thread l'editor continua: il
//! messaggio va nella barra di stato. Su quello della UI no: prima di finire
//! si scrivono il resoconto e le copie dei documenti, e il prossimo avvio
//! chiede se riaprirli.

use std::backtrace::Backtrace;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::{fs, io, thread};

use editor_session::Saver;

use crate::background;

/// Of the log, in a report.
const RECENT_LINES: usize = 200;

/// Before the last lines of the log, in a report.
pub const LOG_TITLE: &str = "\nUltime righe del log:\n";

/// Where the reports go; not set in the tests, which install no hook.
static REPORTS: OnceLock<Option<PathBuf>> = OnceLock::new();
static SAVER: Mutex<Option<Saver>> = Mutex::new(None);
/// The end of the process may panic again.
static CRASHED: AtomicBool = AtomicBool::new(false);

/// From now on every panic is also reported. To be called on the UI thread.
pub fn install() {
    let dir = editor_config::backup_dir().map(|d| d.join("crashes"));
    let _ = REPORTS.set(dir);
    let default = std::panic::take_hook();
    let ui = thread::current().id();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        let current = thread::current();
        let name = current.name().unwrap_or(t!("Unnamed"));
        tracing::error!("panic ({name}): {}", message(info));
        if current.id() != ui {
            background::report(tf!("Internal error ({name}): {e}", name, e = message(info)));
        } else if !CRASHED.swap(true, Ordering::Relaxed) {
            crashed(&message(info));
        }
    }));
}

/// The session to save if the UI panics.
pub fn protect(saver: &Saver) {
    if REPORTS.get().is_some()
        && let Ok(mut slot) = SAVER.lock()
    {
        *slot = Some(saver.clone());
    }
}

fn crashed(message: &str) {
    let report = REPORTS.get().and_then(Option::as_deref).and_then(|dir| {
        let recent = editor_log::recent(RECENT_LINES);
        write_report(dir, message, &Backtrace::force_capture(), &recent)
            .inspect_err(|e| tracing::error!("resoconto non scritto: {e}"))
            .ok()
    });
    // Whoever holds the lock is this thread, and it will not go on.
    let Some(saver) = SAVER.try_lock().ok().and_then(|s| s.clone()) else {
        return;
    };
    // Without a report the marker is there all the same.
    if let Err(e) = saver.crashed(&report.unwrap_or_default()) {
        tracing::error!("copie di sicurezza non scritte: {e}");
    }
}

fn write_report(
    dir: &Path,
    message: &str,
    backtrace: &Backtrace,
    recent: &str,
) -> io::Result<PathBuf> {
    let now = editor_log::now();
    fs::create_dir_all(dir)?;
    let path = dir.join(format!("{}.txt", now.replace(':', "-").replace(' ', "_")));
    let text = format!(
        "KrustyCode {} ({} {})\n{now} UTC\n\n{message}\n\n{backtrace}{LOG_TITLE}{recent}\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
    );
    fs::write(&path, text)?;
    Ok(path)
}

fn message(info: &PanicHookInfo<'_>) -> String {
    let text = info.payload_as_str().unwrap_or("panic");
    match info.location() {
        Some(at) => format!("{text} [{}:{}]", at.file(), at.line()),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_test::TempDir;

    #[test]
    fn a_report_says_what_and_where() {
        let dir = TempDir::new("report");
        let here = Backtrace::force_capture();
        let path = write_report(
            &dir.0.join("crashes"),
            "prova [a.rs:1]",
            &here,
            "ultima riga",
        )
        .unwrap();
        let text = fs::read_to_string(path).unwrap();
        assert!(text.contains("prova [a.rs:1]"));
        assert!(text.ends_with("ultima riga\n"));
        assert!(text.contains("a_report_says_what_and_where"));
    }
}
