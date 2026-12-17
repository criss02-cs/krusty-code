//! Ricerca nel progetto (Ctrl+Shift+F): vista "Cerca" della barra laterale.
//! La ricerca gira in un thread (`editor_project::search`) e i file trovati
//! arrivano a gruppi mentre procede; una nuova query annulla la precedente.
//! Sostituisci tutto: anteprima nell'elenco, conferma, poi una transazione per
//! file (i file non aperti si aprono in background e restano da salvare).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use editor_core::ropey::Rope;
use editor_core::search::{SearchQuery, Searcher};
use editor_core::{Command, Range, Selection};
use editor_project::search::{FileMatches, LineMatch, Outcome, Query, search};
use iced::futures::StreamExt;
use iced::futures::channel::mpsc::unbounded;
use iced::task::Handle;
use iced::widget::text::Span;
use iced::widget::{
    Column, Id, column, container, operation, rich_text, row, scrollable, text, tooltip,
};
use iced::{Alignment, Element, Font, Length, Padding, Task};

use crate::modal::Modal;
use crate::theme::{AppTheme, color};
use crate::ui::{self, GRID, Icon, Kind, RowState};
use crate::{App, Message, background, widget};

pub const QUERY_ID: Id = Id::new("project-search");
/// Lines shown at most (the search itself stops at `MAX_MATCHES`).
const MAX_ROWS: usize = 1000;

#[derive(Debug, Clone)]
pub enum Item {
    File(FileMatches),
    Done(Result<Outcome, String>),
}

#[derive(Debug, Clone)]
pub enum Msg {
    Query(String),
    Replace(String),
    Include(String),
    Exclude(String),
    ToggleCase,
    ToggleWord,
    ToggleRegex,
    /// Results of search `generation`, as they come.
    Results(u64, Vec<Item>),
    Open {
        path: PathBuf,
        line: usize,
        from: usize,
        to: usize,
    },
    ToggleFile(PathBuf),
    ReplaceAll,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum State {
    Idle,
    Running,
    Done(Outcome),
    Error(String),
}

pub struct ProjectSearch {
    query: SearchQuery,
    replace: String,
    include: String,
    exclude: String,
    results: Vec<FileMatches>,
    collapsed: HashSet<PathBuf>,
    state: State,
    generation: u64,
    cancel: Option<(Arc<AtomicBool>, Handle)>,
}

impl Default for ProjectSearch {
    fn default() -> Self {
        Self {
            query: SearchQuery::default(),
            replace: String::new(),
            include: String::new(),
            exclude: String::new(),
            results: Vec::new(),
            collapsed: HashSet::new(),
            state: State::Idle,
            generation: 0,
            cancel: None,
        }
    }
}

impl ProjectSearch {
    fn stop(&mut self) {
        if let Some((cancel, handle)) = self.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
            handle.abort();
        }
    }

    /// Starts the search again (the previous one is cancelled).
    fn start(&mut self, root: &Path, open: HashMap<PathBuf, Rope>) -> Task<Message> {
        self.stop();
        self.generation += 1;
        self.results.clear();
        if self.query.text.is_empty() {
            self.state = State::Idle;
            return Task::none();
        }
        self.state = State::Running;
        let query = Query {
            search: self.query.clone(),
            include: self.include.clone(),
            exclude: self.exclude.clone(),
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = unbounded();
        let root = root.to_path_buf();
        let flag = Arc::clone(&cancel);
        background::start("search", move || {
            let files = tx.clone();
            let result = background::guard(|| {
                search(&root, &query, &open, &flag, &move |f| {
                    let _ = files.unbounded_send(Item::File(f));
                })
            });
            let failed = || Err("ricerca interrotta da un errore interno".to_owned());
            let _ = tx.unbounded_send(Item::Done(result.unwrap_or_else(failed)));
        });
        let generation = self.generation;
        // What is ready arrives together: one message (and view) per batch.
        let (task, handle) = Task::run(rx.ready_chunks(256), move |items| {
            Message::ProjectSearch(Msg::Results(generation, items))
        })
        .abortable();
        self.cancel = Some((cancel, handle));
        task
    }

    fn total(&self) -> usize {
        self.results.iter().map(FileMatches::count).sum()
    }

    fn status(&self) -> String {
        let (n, files) = (self.total(), self.results.len());
        let found = match (n, files) {
            (1, _) => "1 risultato".to_owned(),
            (n, 1) => format!("{n} risultati in 1 file"),
            (n, f) => format!("{n} risultati in {f} file"),
        };
        match &self.state {
            State::Idle => String::new(),
            State::Running => format!("Ricerca… {found}"),
            State::Done(o) => {
                let mut text = if o.truncated {
                    format!("{found} (ricerca fermata al limite)")
                } else if n == 0 {
                    "Nessun risultato".to_owned()
                } else {
                    found
                };
                match o.unreadable {
                    0 => {}
                    1 => text.push_str(", 1 elemento non leggibile"),
                    n => text.push_str(&format!(", {n} elementi non leggibili")),
                }
                text
            }
            State::Error(e) => e.clone(),
        }
    }

    pub fn view<'a>(&'a self, root: &'a Path, theme: &AppTheme) -> Element<'a, Msg> {
        let ui = theme.ui;
        let input = |placeholder: &'a str, value: &'a str, on: fn(String) -> Msg| {
            ui::field(placeholder, value, theme).on_input(on)
        };
        let q = &self.query;
        let options = [
            (
                Icon::Case,
                "Maiuscole/minuscole",
                q.case_sensitive,
                Msg::ToggleCase,
            ),
            (Icon::Word, "Parola intera", q.whole_word, Msg::ToggleWord),
            (
                Icon::Regex,
                "Espressione regolare",
                q.regex,
                Msg::ToggleRegex,
            ),
        ];
        let mut query_row = row![input("Cerca", &q.text, Msg::Query).id(QUERY_ID)]
            .spacing(0.5 * GRID)
            .align_y(Alignment::Center);
        for (icon, words, on, msg) in options {
            let button = ui::small_icon_button(icon, on, theme).on_press(msg);
            query_row = query_row.push(ui::tip(button, words, tooltip::Position::Bottom, theme));
        }
        let replace_all = ui::action("Tutto", Kind::Secondary, theme).on_press_maybe(
            (!self.results.is_empty() && self.state != State::Running).then_some(Msg::ReplaceAll),
        );
        let replace_row = row![
            input("Sostituisci", &self.replace, Msg::Replace),
            ui::tip(
                replace_all,
                "Sostituisci in tutti i file",
                tooltip::Position::Bottom,
                theme
            ),
        ]
        .spacing(GRID)
        .align_y(Alignment::Center);
        let muted = color(ui.muted);
        let form = column![
            query_row,
            replace_row,
            input(
                "File da includere (es. *.rs, src)",
                &self.include,
                Msg::Include
            ),
            input("File da escludere", &self.exclude, Msg::Exclude),
            text(self.status()).size(ui::SMALL).color(muted),
        ]
        .spacing(1.5 * GRID)
        .padding(Padding::from([0.0, 2.5 * GRID]).bottom(1.5 * GRID));

        let accent = color(ui.accent_bright);
        let removed = color(theme.diagnostics.error);
        let searcher = (!self.replace.is_empty())
            .then(|| Searcher::new(self.query.clone()).ok())
            .flatten();
        let mut list = Column::new();
        let mut rows = 0;
        for file in &self.results {
            if rows >= MAX_ROWS {
                list = list.push(
                    container(ui::small("Altri risultati non mostrati").color(muted))
                        .padding([GRID, 2.0 * GRID]),
                );
                break;
            }
            let collapsed = self.collapsed.contains(&file.path);
            let rel = file.path.strip_prefix(root).unwrap_or(&file.path);
            let name = rel
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            let dir = rel
                .parent()
                .map(|d| d.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            let chevron = if collapsed {
                Icon::ChevronRight
            } else {
                Icon::ChevronDown
            };
            let names = row![
                ui::label(name).color(color(ui.foreground)),
                ui::small(dir).color(muted)
            ]
            .spacing(1.5 * GRID)
            .align_y(Alignment::Center);
            let header = row![
                ui::icon(chevron, 12.0, muted),
                ui::file_mark(&file.path, theme),
                container(names).width(Length::Fill).clip(true),
                ui::small(file.count().to_string()).color(muted),
            ]
            .spacing(1.5 * GRID)
            .align_y(Alignment::Center);
            list = list.push(
                ui::list_row(header, RowState::Normal, theme)
                    .on_press(Msg::ToggleFile(file.path.clone())),
            );
            rows += 1;
            if collapsed {
                continue;
            }
            for line in &file.lines {
                if rows >= MAX_ROWS {
                    break;
                }
                rows += 1;
                let spans = preview(line, searcher.as_ref(), &self.replace, accent, removed);
                let (from, to) = line.ranges.first().copied().unwrap_or((0, 0));
                let content = row![
                    ui::small((line.line + 1).to_string())
                        .font(ui::MONO)
                        .color(muted)
                        .width(9.0 * GRID)
                        .align_x(Alignment::End),
                    ui::clipped(
                        rich_text(spans)
                            .size(ui::SMALL)
                            .font(ui::MONO)
                            .wrapping(text::Wrapping::None)
                    ),
                ]
                .spacing(2.0 * GRID)
                .align_y(Alignment::Center);
                list = list.push(ui::list_row(content, RowState::Normal, theme).on_press(
                    Msg::Open {
                        path: file.path.clone(),
                        line: line.line,
                        from,
                        to,
                    },
                ));
            }
        }
        let list = scrollable(container(list).padding([0.0, 1.5 * GRID]))
            .direction(ui::list_bar())
            .style(ui::scroll_style(ui))
            .height(Length::Fill);
        column![form, list].into()
    }
}

/// Characters shown before the first match of a line.
const CONTEXT: usize = 10;

/// The line from a little before the first match, the matches colored;
/// with a replacement, the old text struck through and the new one after.
fn preview(
    line: &LineMatch,
    searcher: Option<&Searcher>,
    replacement: &str,
    accent: iced::Color,
    removed: iced::Color,
) -> Vec<Span<'static, Msg, Font>> {
    let chars: Vec<char> = line.text.chars().collect();
    // Keep the first match in view in a narrow panel.
    let first = line.ranges.first().map_or(0, |r| r.0);
    // A few characters before it, from the start of a word if one is near:
    // going back to the space before a long word pushed the match out.
    let mut start = first.saturating_sub(CONTEXT);
    if start > 0 {
        let near = first.saturating_sub(2 * CONTEXT);
        start = chars[near..start]
            .iter()
            .rposition(|c| c.is_whitespace())
            .map_or(start, |p| near + p + 1);
    }
    while start < first && chars[start].is_whitespace() {
        start += 1;
    }
    let replaced: Vec<String> = searcher.map_or_else(Vec::new, |s| {
        let rope = Rope::from_str(&line.text);
        s.replace_all_edits(&rope, replacement)
            .into_iter()
            .map(|(_, _, new)| new)
            .collect()
    });
    let text_of = |a: usize, b: usize| {
        chars[a.min(chars.len())..b.min(chars.len())]
            .iter()
            .collect::<String>()
    };
    let mut spans = Vec::new();
    if start > 0 {
        spans.push(Span::new("…"));
    }
    let mut at = start;
    for (i, &(from, to)) in line.ranges.iter().enumerate() {
        if to <= at {
            continue;
        }
        let from = from.max(at);
        spans.push(Span::new(text_of(at, from)));
        if let Some(new) = replaced.get(i) {
            spans.push(
                Span::new(text_of(from, to))
                    .color(removed)
                    .strikethrough(true),
            );
            spans.push(Span::new(new.clone()).color(accent));
        } else {
            spans.push(Span::new(text_of(from, to)).color(accent).underline(true));
        }
        at = to;
    }
    spans.push(Span::new(text_of(at, chars.len())));
    spans
}

impl App {
    /// The open documents with a file: the search reads them, not the disk.
    fn open_texts(&self) -> HashMap<PathBuf, Rope> {
        self.ws
            .ids()
            .filter_map(|id| {
                let doc = self.ws.get(id)?;
                Some((doc.buffer().path()?.to_path_buf(), doc.rope().clone()))
            })
            .collect()
    }

    fn restart_project_search(&mut self) -> Task<Message> {
        let Some(root) = self.ws.root().map(Path::to_path_buf) else {
            return Task::none();
        };
        let open = self.open_texts();
        self.project_search.start(&root, open)
    }

    /// Ctrl+Shift+F: the "Search" view, with the selected text (one line).
    pub(crate) fn open_project_search(&mut self) -> Task<Message> {
        self.sidebar.visible = true;
        self.sidebar.focused = false;
        self.sidebar.mode = crate::file_tree::Mode::Search;
        let doc = self.doc();
        let primary = self.primary();
        let selected: String = doc.rope().slice(primary.from()..primary.to()).into();
        let mut task = Task::none();
        if !selected.is_empty()
            && !selected.contains('\n')
            && selected != self.project_search.query.text
        {
            self.project_search.query.text = selected;
            task = self.restart_project_search();
        }
        Task::batch([
            task,
            operation::focus(QUERY_ID),
            operation::select_all(QUERY_ID),
        ])
    }

    pub(crate) fn project_search_message(&mut self, msg: Msg) -> Task<Message> {
        let s = &mut self.project_search;
        match msg {
            Msg::Query(q) => s.query.text = q,
            Msg::Include(g) => s.include = g,
            Msg::Exclude(g) => s.exclude = g,
            Msg::ToggleCase => s.query.case_sensitive = !s.query.case_sensitive,
            Msg::ToggleWord => s.query.whole_word = !s.query.whole_word,
            Msg::ToggleRegex => s.query.regex = !s.query.regex,
            Msg::Replace(r) => {
                s.replace = r;
                return Task::none();
            }
            Msg::Results(generation, items) => {
                if generation != s.generation {
                    return Task::none();
                }
                for item in items {
                    match item {
                        Item::File(f) => s.results.push(f),
                        Item::Done(Ok(outcome)) => {
                            s.state = State::Done(outcome);
                            s.cancel = None;
                        }
                        Item::Done(Err(e)) => {
                            s.state = State::Error(e);
                            s.cancel = None;
                        }
                    }
                }
                // Files in a stable order while they arrive from threads.
                s.results.sort_by(|a, b| a.path.cmp(&b.path));
                return Task::none();
            }
            Msg::ToggleFile(path) => {
                if !s.collapsed.remove(&path) {
                    s.collapsed.insert(path);
                }
                return Task::none();
            }
            Msg::Open {
                path,
                line,
                from,
                to,
            } => return self.open_match(&path, line, from, to),
            Msg::ReplaceAll => {
                let files = s.results.len();
                let count = s.total();
                let replacement = s.replace.clone();
                self.show_modal(Modal::ConfirmReplace {
                    count,
                    files,
                    replacement,
                });
                return Task::none();
            }
        }
        self.restart_project_search()
    }

    /// A result was clicked: the file, the match selected and centered.
    fn open_match(&mut self, path: &Path, line: usize, from: usize, to: usize) -> Task<Message> {
        let place = self.place();
        let id = match self.ws.open(path) {
            Ok(id) => id,
            Err(e) => {
                self.show_modal(Modal::Error {
                    title: "Impossibile aprire il file".to_owned(),
                    details: format!("{}\n{e}", path.display()),
                });
                return Task::none();
            }
        };
        self.ws.activate(id);
        self.nav.push(place);
        let rope = self.doc().rope();
        let line = line.min(rope.len_lines().saturating_sub(1));
        let start = rope.line_to_char(line);
        let len = rope.line(line).len_chars();
        let range = Range::new(start + from.min(len), start + to.min(len));
        self.execute(Command::SetSelection(Selection::single(range)));
        self.center += 1;
        operation::focus(widget::EDITOR_ID)
    }

    /// The replace was confirmed: every file of the results, one
    /// transaction each.
    pub(crate) fn replace_in_files(&mut self) -> Task<Message> {
        let s = &self.project_search;
        let Ok(searcher) = Searcher::new(s.query.clone()) else {
            return Task::none();
        };
        let replacement = s.replace.clone();
        let paths: Vec<PathBuf> = s.results.iter().map(|f| f.path.clone()).collect();
        let (mut count, mut files, mut errors) = (0, 0, Vec::new());
        for path in paths {
            let id = match self.ws.open_background(&path) {
                Ok(id) => id,
                Err(e) => {
                    errors.push(format!("{}: {e}", path.display()));
                    continue;
                }
            };
            let Some(doc) = self.ws.get_mut(id) else {
                continue;
            };
            let edits = searcher.replace_all_edits(doc.rope(), &replacement);
            if edits.is_empty() {
                continue;
            }
            count += edits.len();
            files += 1;
            doc.replace(edits, Instant::now());
        }
        let mut details = format!(
            "{count} occorrenze sostituite in {files} file. I file restano modificati e non \
             salvati (quelli che non erano aperti sono ora nelle tab)."
        );
        if !errors.is_empty() {
            details.push_str("\n\nNon modificati:\n");
            details.push_str(&errors.join("\n"));
        }
        self.show_modal(Modal::Info {
            title: "Sostituisci nei file".to_owned(),
            details,
        });
        self.restart_project_search()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(text: &str, needle: &str) -> String {
        let first = text.chars().count() - text[text.find(needle).unwrap()..].chars().count();
        let line = LineMatch {
            line: 0,
            text: text.to_owned(),
            ranges: vec![(first, first + needle.chars().count())],
        };
        let any = iced::Color::default();
        preview(&line, None, "", any, any)
            .iter()
            .map(|s| s.text.as_ref())
            .collect()
    }

    #[test]
    fn the_match_is_near_the_start_of_the_preview() {
        let text =
            "- **Ctrl+K è anche l'inizio di Ctrl+K Ctrl+O/T/I/\\\\**: `Resolved::RunPending` apre";
        let preview = shown(text, "Pending");
        assert!(preview.starts_with('…'));
        assert!(
            preview.find("Pending").unwrap() <= 2 * CONTEXT + 4,
            "{preview}"
        );
        // A short word before it starts whole.
        assert_eq!(
            shown("una riga con la parola cercata qui", "cercata"),
            "…la parola cercata qui"
        );
        assert_eq!(shown("cercata subito", "cercata"), "cercata subito");
    }
}
