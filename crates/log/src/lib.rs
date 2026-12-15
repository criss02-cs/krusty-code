//! I log su file: il file che gira ([`RotatingFile`]) e quello dell'app,
//! riempito dagli eventi di `tracing` di tutti i crate.

#![cfg_attr(test, allow(clippy::unwrap_used))]

mod date;
mod file;

use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use tracing::level_filters::LevelFilter;
use tracing_subscriber::filter::Targets;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{Layer, Registry, fmt, reload};

pub use date::{date_time, now};
pub use file::RotatingFile;

/// The app's log, in the folder given to [`init`].
pub const APP_LOG: &str = "krustycode.log";
/// The log of the language servers.
pub const LSP_LOG: &str = "lsp.log";

/// Old files kept beside the current one.
const KEEP: usize = 2;
const APP_MAX: u64 = 2 * 1024 * 1024;
/// The last lines of a log, at most this much.
const TAIL_BYTES: u64 = 64 * 1024;

static PATH: OnceLock<PathBuf> = OnceLock::new();
static FILTER: OnceLock<reload::Handle<Targets, Registry>> = OnceLock::new();

/// From now on the events go to the log in `dir`, warnings and errors to
/// stderr too. Nothing is written before this (the tests never call it).
pub fn init(dir: &Path) -> io::Result<()> {
    let path = dir.join(APP_LOG);
    let file = AppFile(Mutex::new(RotatingFile::open(&path, APP_MAX, KEEP)?));
    let (filter, handle) = reload::Layer::new(targets(LevelFilter::INFO));
    // An error while writing the log has nowhere to go.
    let to_file = fmt::layer()
        .with_ansi(false)
        .log_internal_errors(false)
        .with_writer(file);
    let to_stderr = fmt::layer()
        .with_ansi(false)
        .log_internal_errors(false)
        .without_time()
        .with_writer(io::stderr)
        .with_filter(LevelFilter::WARN);
    tracing_subscriber::registry()
        .with(filter)
        .with(to_file)
        .with(to_stderr)
        .try_init()
        .map_err(io::Error::other)?;
    let _ = FILTER.set(handle);
    let _ = PATH.set(path);
    Ok(())
}

/// Of our crates; the others never say more than their warnings.
pub fn set_level(level: LevelFilter) {
    if let Some(filter) = FILTER.get() {
        let _ = filter.modify(|f| *f = targets(level));
    }
}

fn targets(level: LevelFilter) -> Targets {
    Targets::new()
        .with_default(level.min(LevelFilter::WARN))
        .with_target("krustycode", level)
        .with_target("editor_", level)
}

/// The last `lines` lines of the app's log, for the crash reports.
pub fn recent(lines: usize) -> String {
    PATH.get()
        .and_then(|path| tail(path, lines).ok())
        .unwrap_or_default()
}

fn tail(path: &Path, lines: usize) -> io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let from = len.saturating_sub(TAIL_BYTES);
    file.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    // Cut in the middle of a line: from the next.
    let text = match text.split_once('\n') {
        Some((_, rest)) if from > 0 => rest,
        _ => &text,
    };
    let start = text.lines().count().saturating_sub(lines);
    Ok(text.lines().skip(start).collect::<Vec<_>>().join("\n"))
}

struct AppFile(Mutex<RotatingFile>);

/// Each event is one `write_all`: what came before a crash is in the file.
struct Guard<'a>(MutexGuard<'a, RotatingFile>);

impl Write for Guard<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write(bytes).map(|()| bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for AppFile {
    type Writer = Guard<'a>;

    fn make_writer(&'a self) -> Guard<'a> {
        Guard(self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_reach_the_file_at_the_level_asked_for() {
        let dir = std::env::temp_dir().join(format!("krusty-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        init(&dir).unwrap();
        tracing::info!(target: "krustycode::prova", "uno");
        tracing::debug!(target: "krustycode::prova", "due");
        tracing::info!(target: "wgpu", "tre");
        tracing::warn!(target: "wgpu", "quattro");
        set_level(LevelFilter::DEBUG);
        tracing::debug!(target: "editor_lsp::client", "cinque");
        set_level(LevelFilter::OFF);
        tracing::error!(target: "krustycode", "sei");
        tracing::error!(target: "wgpu", "sette");
        let text = recent(100);
        let last: Vec<_> = text.lines().filter_map(|l| l.rsplit(' ').next()).collect();
        assert_eq!(last, ["uno", "quattro", "cinque"]);
        assert_eq!(recent(1).lines().count(), 1);
        assert!(recent(1).ends_with("cinque"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_tail_starts_at_a_whole_line() {
        let path = std::env::temp_dir().join(format!("krusty-tail-{}", std::process::id()));
        let text: String = (0..20_000).map(|i| format!("riga {i}\n")).collect();
        std::fs::write(&path, text).unwrap();
        let end = tail(&path, usize::MAX).unwrap();
        assert!(end.len() as u64 <= TAIL_BYTES && end.starts_with("riga "));
        assert_eq!(tail(&path, 2).unwrap(), "riga 19998\nriga 19999");
        std::fs::remove_file(&path).unwrap();
    }
}
