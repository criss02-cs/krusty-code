//! Fuzzy file picker (Ctrl+P): i file del workspace, scansionati in un thread
//! con `ignore` (rispetta `.gitignore`, esclude sempre `.git/` e `target/`) e
//! filtrati con `nucleo`, che lavora nei suoi thread: la UI legge solo i primi
//! risultati di uno snapshot, quindi resta istantanea anche con 50.000 file.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use iced::futures::channel::mpsc;
use iced::task::Handle;
use iced::widget::text::Span;
use iced::widget::{Id, button, column, container, rich_text, text, text_input};
use iced::{Color, Element, Font, Length, Task, Theme};

use crate::background;
use crate::theme::{AppTheme, color};
use ignore::{WalkBuilder, WalkState};
use nucleo::pattern::{CaseMatching, Normalization};
use nucleo::{Config, Matcher, Nucleo, Utf32String};

/// Campo di ricerca del picker (per dargli il focus).
pub const INPUT_ID: Id = Id::new("picker");

/// Righe mostrate: per vederne altre si restringe la query.
const ROWS: usize = 15;

#[derive(Debug, Clone)]
pub enum Msg {
    Query(String),
    /// Nucleo has news (new files or new matches).
    Tick,
    /// Open the selected row (Enter) or row `i` (click).
    Open(Option<usize>),
}

pub struct Picker {
    root: PathBuf,
    nucleo: Nucleo<Arc<str>>,
    /// For the matched char indices of the visible rows.
    matcher: Matcher,
    query: String,
    selected: usize,
    /// Recent files (relative paths), first in the list with an empty query.
    recent: Vec<Arc<str>>,
    scan_done: Arc<AtomicBool>,
    /// Stops the scan when the picker closes.
    cancel: Arc<AtomicBool>,
    /// A tick is already queued: nucleo calls notify once per file.
    tick_pending: Arc<AtomicBool>,
    ticks: Handle,
}

impl Drop for Picker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.ticks.abort();
    }
}

impl Picker {
    /// Opens the picker on `root` and starts scanning it. `recent` are
    /// absolute paths, most recent first.
    pub fn open(root: &Path, recent: &[PathBuf]) -> (Self, Task<Msg>) {
        let (tx, rx) = mpsc::unbounded();
        let tick_pending = Arc::new(AtomicBool::new(false));
        let notify = {
            let pending = Arc::clone(&tick_pending);
            Arc::new(move || {
                if !pending.swap(true, Ordering::AcqRel) {
                    let _ = tx.unbounded_send(());
                }
            })
        };
        let mut config = Config::DEFAULT;
        config.set_match_paths();
        let nucleo = Nucleo::new(config.clone(), notify.clone(), None, 1);

        let cancel = Arc::new(AtomicBool::new(false));
        let scan_done = Arc::new(AtomicBool::new(false));
        {
            let injector = nucleo.injector();
            let (root, cancel, done) = (root.to_path_buf(), cancel.clone(), scan_done.clone());
            background::start("picker", move || {
                // Even after a panic the scan is over.
                background::guard(|| {
                    scan(&root, &cancel, |rel| {
                        injector.push(rel, |rel, cols| cols[0] = Utf32String::from(&**rel));
                    })
                });
                done.store(true, Ordering::Release);
                // One more tick, for the "scanning" label.
                notify();
            });
        }

        let recent = recent
            .iter()
            .filter(|p| p.is_file())
            .filter_map(|p| p.strip_prefix(root).ok())
            .map(|rel| Arc::from(relative(rel)))
            .collect();
        let (task, ticks) = Task::run(rx, |()| Msg::Tick).abortable();
        let picker = Self {
            root: root.to_path_buf(),
            nucleo,
            matcher: Matcher::new(config),
            query: String::new(),
            selected: 0,
            recent,
            scan_done,
            cancel,
            tick_pending,
            ticks,
        };
        (picker, task)
    }

    /// Moves the selection up or down.
    pub fn step(&mut self, down: bool) {
        let n = self.rows().len();
        if n == 0 {
            return;
        }
        self.selected = if down {
            (self.selected + 1).min(n - 1)
        } else {
            self.selected.saturating_sub(1)
        };
    }

    /// Handles a message; returns the file to open, if one was chosen.
    pub fn update(&mut self, msg: Msg) -> Option<PathBuf> {
        match msg {
            Msg::Query(query) => {
                let append = query.starts_with(&self.query);
                self.nucleo.pattern.reparse(
                    0,
                    &query,
                    CaseMatching::Smart,
                    Normalization::Smart,
                    append,
                );
                self.query = query;
                self.selected = 0;
                self.nucleo.tick(10);
                None
            }
            Msg::Tick => {
                self.tick_pending.store(false, Ordering::Release);
                self.nucleo.tick(10);
                self.selected = self.selected.min(self.rows().len().saturating_sub(1));
                None
            }
            Msg::Open(row) => {
                let rows = self.rows();
                let rel = rows.get(row.unwrap_or(self.selected))?;
                Some(self.root.join(&**rel))
            }
        }
    }

    /// The rows to show: with an empty query the recent files first, then
    /// the matches by score.
    fn rows(&self) -> Vec<Arc<str>> {
        let snapshot = self.nucleo.snapshot();
        let count = snapshot.matched_item_count();
        let matches = snapshot
            .matched_items(..count.min(ROWS as u32 * 2))
            .map(|item| item.data.clone());
        if self.query.is_empty() {
            ordered_rows(&self.recent, matches)
        } else {
            matches.take(ROWS).collect()
        }
    }

    pub fn view(&self, theme: &AppTheme) -> Element<'_, Msg> {
        let input = text_input("Cerca un file…", &self.query)
            .id(INPUT_ID)
            .on_input(Msg::Query)
            .on_submit(Msg::Open(None))
            .padding(8);
        let snapshot = self.nucleo.snapshot();
        let mut status = format!("{} file", snapshot.item_count());
        if !self.scan_done.load(Ordering::Acquire) {
            status.push_str(" · scansione…");
        }
        let pattern = snapshot.pattern().column_pattern(0);
        let mut matcher = self.matcher.clone();
        let mut indices = Vec::new();
        let rows = self.rows().into_iter().enumerate().map(|(i, rel)| {
            indices.clear();
            let haystack = Utf32String::from(&*rel);
            pattern.indices(haystack.slice(..), &mut matcher, &mut indices);
            indices.sort_unstable();
            indices.dedup();
            let selected = i == self.selected;
            button(rich_text(highlighted(&rel, &indices, color(theme.ui.accent))).size(14))
                .width(Length::Fill)
                .padding([3, 8])
                .style(move |theme: &Theme, status| row_style(theme, status, selected))
                .on_press(Msg::Open(Some(i)))
                .into()
        });
        let list = column(rows).spacing(1);
        let content = column![input, text(status).size(12), list]
            .spacing(6)
            .padding(8);
        container(content).width(640).style(overlay_style).into()
    }
}

/// Recent files first (those that exist in the workspace), then the other
/// matches, without duplicates, at most [`ROWS`].
fn ordered_rows(recent: &[Arc<str>], matches: impl Iterator<Item = Arc<str>>) -> Vec<Arc<str>> {
    let mut rows: Vec<Arc<str>> = recent.iter().take(ROWS).cloned().collect();
    for rel in matches {
        if rows.len() >= ROWS {
            break;
        }
        if !rows.contains(&rel) {
            rows.push(rel);
        }
    }
    rows
}

/// `text` with the chars at `indices` (sorted) colored. Only the color: in
/// cosmic-text 0.15 the font (and so the weight) is chosen per word, so a
/// bold piece inside a word would make the whole word bold.
pub fn highlighted(text: &str, indices: &[u32], accent: Color) -> Vec<Span<'static, (), Font>> {
    let mut spans = Vec::new();
    let mut piece = String::new();
    let mut piece_matched = false;
    let mut next = indices.iter().peekable();
    for (i, c) in text.chars().enumerate() {
        let matched = next.next_if(|&&m| m as usize == i).is_some();
        if matched != piece_matched && !piece.is_empty() {
            spans.push(styled(std::mem::take(&mut piece), piece_matched, accent));
        }
        piece_matched = matched;
        piece.push(c);
    }
    if !piece.is_empty() {
        spans.push(styled(piece, piece_matched, accent));
    }
    spans
}

fn styled(piece: String, matched: bool, accent: Color) -> Span<'static, (), Font> {
    let span = Span::new(piece);
    if matched { span.color(accent) } else { span }
}

/// The box of the picker (and of the other lists in its overlay).
pub fn overlay_style(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::rounded_box(theme)
        .background(palette.background.weak.color)
        .border(iced::Border {
            color: palette.background.strong.color,
            width: 1.0,
            radius: 6.0.into(),
        })
}

pub fn row_style(theme: &Theme, status: button::Status, selected: bool) -> button::Style {
    let palette = theme.extended_palette();
    let background = if selected {
        Some(palette.primary.weak.color.into())
    } else if status == button::Status::Hovered {
        Some(palette.background.strong.color.into())
    } else {
        None
    };
    button::Style {
        background,
        text_color: palette.background.base.text,
        border: iced::Border::default().rounded(3),
        ..button::Style::default()
    }
}

/// Calls `found` with the path (relative to `root`, `/` separators) of every
/// file under `root`, skipping what `.gitignore` & co. exclude, `.git/` and
/// `target/`. Parallel; stops early if `cancel` is set.
pub fn scan(root: &Path, cancel: &AtomicBool, found: impl Fn(Arc<str>) + Sync) {
    WalkBuilder::new(root)
        // Dotfiles (.gitignore, .github/...) are wanted; .git is not.
        .hidden(false)
        // .gitignore applies even outside a git repository.
        .require_git(false)
        .filter_entry(|entry| {
            let is_dir = entry.file_type().is_some_and(|t| t.is_dir());
            !(is_dir && matches!(entry.file_name().to_str(), Some(".git" | "target")))
        })
        .build_parallel()
        .run(|| {
            Box::new(|entry| {
                if cancel.load(Ordering::Relaxed) {
                    return WalkState::Quit;
                }
                if let Ok(entry) = entry
                    && entry.file_type().is_some_and(|t| t.is_file())
                    && let Ok(rel) = entry.path().strip_prefix(root)
                {
                    found(Arc::from(relative(rel)));
                }
                WalkState::Continue
            })
        });
}

/// A relative path with `/` separators.
fn relative(rel: &Path) -> String {
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::Mutex;

    #[test]
    fn scan_respects_gitignore_and_skips_git_and_target() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("editor-picker-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for d in [
            "src/nested",
            ".git/objects",
            "target/debug",
            "sub/target",
            "logs",
            ".github",
        ] {
            fs::create_dir_all(dir.join(d))?;
        }
        for f in [
            "src/main.rs",
            "src/nested/è.rs",
            ".git/HEAD",
            ".git/objects/x",
            "target/debug/editor.exe",
            "sub/target/out",
            "logs/a.log",
            "notes.tmp",
            ".gitignore",
            ".github/ci.yml",
        ] {
            fs::write(dir.join(f), "")?;
        }
        fs::write(dir.join(".gitignore"), "logs/\n*.tmp\n")?;

        let found = Mutex::new(Vec::new());
        scan(&dir, &AtomicBool::new(false), |rel| {
            found.lock().expect("lock").push(rel.to_string());
        });
        let mut found = found.into_inner().expect("lock");
        found.sort();
        assert_eq!(
            found,
            vec![
                ".github/ci.yml",
                ".gitignore",
                "src/main.rs",
                "src/nested/è.rs"
            ]
        );
        fs::remove_dir_all(&dir)
    }

    #[test]
    fn recent_files_come_first_without_duplicates() {
        let a: Arc<str> = Arc::from("src/a.rs");
        let b: Arc<str> = Arc::from("src/b.rs");
        let c: Arc<str> = Arc::from("c.rs");
        let rows = ordered_rows(
            std::slice::from_ref(&b),
            [a.clone(), b.clone(), c.clone()].into_iter(),
        );
        assert_eq!(rows, vec![b, a, c]);
    }

    #[test]
    fn matched_chars_are_split_into_spans() {
        let spans = highlighted("src/main.rs", &[4, 5, 9], Color::WHITE);
        let texts: Vec<&str> = spans.iter().map(|s| &*s.text).collect();
        assert_eq!(texts, vec!["src/", "ma", "in.", "r", "s"]);
    }
}
