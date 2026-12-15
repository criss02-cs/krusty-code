//! Cosa succede dopo un panic. Su un altro thread l'editor continua: il
//! messaggio va nella barra di stato. Su quello della UI no: prima di finire
//! si scrivono il resoconto e le copie dei documenti, e il prossimo avvio
//! chiede se riaprirli.

use std::backtrace::Backtrace;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{fs, io, thread};

use editor_session::Saver;

use crate::background;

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
        if current.id() != ui {
            let name = current.name().unwrap_or("senza nome");
            background::report(format!("Errore interno ({name}): {}", message(info)));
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
        write_report(dir, message, &Backtrace::force_capture())
            .inspect_err(|e| eprintln!("krustycode: resoconto non scritto: {e}"))
            .ok()
    });
    // Whoever holds the lock is this thread, and it will not go on.
    let Some(saver) = SAVER.try_lock().ok().and_then(|s| s.clone()) else {
        return;
    };
    // Without a report the marker is there all the same.
    if let Err(e) = saver.crashed(&report.unwrap_or_default()) {
        eprintln!("krustycode: copie di sicurezza non scritte: {e}");
    }
}

fn write_report(dir: &Path, message: &str, backtrace: &Backtrace) -> io::Result<PathBuf> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = date_time(now.unwrap_or_default().as_secs());
    fs::create_dir_all(dir)?;
    let path = dir.join(format!("{}.txt", now.replace(':', "-").replace(' ', "_")));
    let text = format!(
        "KrustyCode {} ({} {})\n{now} UTC\n\n{message}\n\n{backtrace}\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
    );
    fs::write(&path, text)?;
    Ok(path)
}

/// `2026-12-15 09:30:00`, from the seconds since 1970 (UTC).
fn date_time(secs: u64) -> String {
    let (days, time) = (secs / 86400, secs % 86400);
    // Years from March, so that the leap day is the last one; eras of 400.
    let z = days + 719_468;
    let day_of_era = z % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let m = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * m + 2) / 5 + 1;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let year = z / 146_097 * 400 + year_of_era + u64::from(month <= 2);
    let (h, min, s) = (time / 3600, time / 60 % 60, time % 60);
    format!("{year}-{month:02}-{day:02} {h:02}:{min:02}:{s:02}")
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
    fn dates() {
        assert_eq!(date_time(0), "1970-01-01 00:00:00");
        assert_eq!(date_time(951_782_400), "2000-02-29 00:00:00");
        assert_eq!(date_time(1_735_689_599), "2024-12-31 23:59:59");
        assert_eq!(date_time(1_735_689_600), "2025-01-01 00:00:00");
    }

    #[test]
    fn a_report_says_what_and_where() {
        let dir = TempDir::new("report");
        let here = Backtrace::force_capture();
        let path = write_report(&dir.0.join("crashes"), "prova [a.rs:1]", &here).unwrap();
        let text = fs::read_to_string(path).unwrap();
        assert!(text.contains("prova [a.rs:1]"));
        assert!(text.contains("a_report_says_what_and_where"));
    }
}
