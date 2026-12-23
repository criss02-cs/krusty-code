//! Ricerca nel progetto (Ctrl+Shift+F): vista "Cerca" della barra laterale.
//! La ricerca gira in un thread (`editor_project::search`) e i file trovati
//! arrivano a gruppi mentre procede; una nuova query annulla la precedente.
//! Sostituisci tutto: anteprima nell'elenco, conferma, poi una transazione per
//! file (i file non aperti si aprono in background e restano da salvare).
//! I risultati seguono i file: dopo una modifica si cerca di nuovo e l'elenco
//! cambia solo alla fine. Quelli esclusi (×, Canc) non si sostituiscono.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use editor_core::ropey::Rope;
use editor_core::search::{SearchQuery, Searcher};
use editor_core::{Command, Range, Selection};
use editor_project::search::{FileMatches, LineMatch, Outcome, Query, search};
use iced::futures::StreamExt;
use iced::futures::channel::mpsc::unbounded;
use iced::task::Handle;
use iced::widget::text::Span;
use iced::widget::{
    Column, Id, column, container, operation, rich_text, row, scrollable, space, text, tooltip,
};
use iced::{Alignment, Element, Font, Length, Padding, Task};

use crate::file_tree::TreeKey;
use crate::modal::Modal;
use crate::theme::{AppTheme, color};
use crate::ui::{self, GRID, Icon, Kind, RowState};
use crate::{App, Message, background, widget};

pub const QUERY_ID: Id = Id::new("project-search");
const LIST_ID: Id = Id::new("project-search-list");
/// No widget has it: the keyboard is on the list.
const KEYBOARD_ID: Id = Id::new("project-search-keyboard");
/// After the last change of a file, before searching again.
const DELAY: Duration = Duration::from_millis(500);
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
    /// Leaves out a line, or a whole file.
    Dismiss(PathBuf, Option<usize>),
    /// The excluded ones come back.
    Restore,
    ReplaceAll,
    /// The files were still after this change, `DELAY` ago.
    Refresh(u64),
    Scrolled {
        offset: f32,
        height: f32,
    },
}

/// What was left out of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Excluded {
    All,
    /// Lines, with their text: they are recognized when they move.
    Lines(Vec<(usize, String)>),
}

impl Excluded {
    fn apply(&mut self, file: &mut FileMatches) {
        match self {
            Self::All => file.lines.clear(),
            Self::Lines(lines) => {
                for (at, text) in lines {
                    let same = file
                        .lines
                        .iter()
                        .enumerate()
                        .filter(|(_, l)| l.text == *text);
                    if let Some((i, _)) = same.min_by_key(|(_, l)| l.line.abs_diff(*at)) {
                        *at = file.lines.remove(i).line;
                    }
                }
            }
        }
    }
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
    /// The results of a search made again, until it ends.
    incoming: Option<Vec<FileMatches>>,
    excluded: HashMap<PathBuf, Excluded>,
    collapsed: HashSet<PathBuf>,
    /// The row of the keyboard: a file or one of its lines.
    selected: Option<(PathBuf, Option<usize>)>,
    /// Offset and height of the list.
    scroll: (f32, f32),
    /// Counts the changes of the files, and the last one searched.
    changes: (u64, u64),
    /// Waiting for `DELAY`.
    waiting: bool,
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
            incoming: None,
            excluded: HashMap::new(),
            collapsed: HashSet::new(),
            selected: None,
            scroll: (0.0, 0.0),
            changes: (0, 0),
            waiting: false,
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

    /// The files may have other matches now.
    pub fn files_changed(&mut self) {
        self.changes.0 += 1;
    }

    /// The rows shown: a file, or one of its lines (indices in `results`).
    fn rows(&self) -> impl Iterator<Item = (&FileMatches, Option<&LineMatch>)> {
        let rows = self.results.iter().flat_map(|file| {
            let open = !self.collapsed.contains(&file.path);
            let lines = file.lines.iter().filter(move |_| open);
            std::iter::once((file, None)).chain(lines.map(move |l| (file, Some(l))))
        });
        rows.take(MAX_ROWS)
    }

    fn row_ids(&self) -> Vec<(PathBuf, Option<usize>)> {
        self.rows()
            .map(|(f, l)| (f.path.clone(), l.map(|l| l.line)))
            .collect()
    }

    /// Scrolls so that the selected row is visible.
    fn scroll_to_selected(&self) -> Task<Message> {
        let Some(selected) = &self.selected else {
            return Task::none();
        };
        let Some(i) = self.row_ids().iter().position(|r| r == selected) else {
            return Task::none();
        };
        let y = i as f32 * ui::ROW;
        let (offset, height) = self.scroll;
        let target = if y < offset {
            y
        } else if y + ui::ROW > offset + height && height > 0.0 {
            y + ui::ROW - height
        } else {
            return Task::none();
        };
        let y = Some(target);
        operation::scroll_to(LIST_ID, operation::AbsoluteOffset { x: None, y })
    }

    /// Removes the excluded lines of the results.
    fn exclude(&mut self) {
        for file in &mut self.results {
            if let Some(excluded) = self.excluded.get_mut(&file.path) {
                excluded.apply(file);
            }
        }
        self.results.retain(|f| !f.lines.is_empty());
    }

    /// Another search (the previous one is cancelled); `again`: the same one,
    /// whose results stay until it ends.
    fn start(&mut self, root: &Path, open: HashMap<PathBuf, Rope>, again: bool) -> Task<Message> {
        self.stop();
        self.generation += 1;
        self.changes.1 = self.changes.0;
        self.incoming = again.then(Vec::new);
        if !again {
            self.results.clear();
            self.excluded.clear();
            self.selected = None;
        }
        if self.query.text.is_empty() {
            self.state = State::Idle;
            return Task::none();
        }
        if !again {
            self.state = State::Running;
        }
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
            let failed = || Err(t!("search interrupted by an internal error").to_owned());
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
            (1, _) => t!("1 result").to_owned(),
            (n, 1) => tf!("{n} results in 1 file", n),
            (n, f) => tf!("{n} results in {f} files", n, f),
        };
        match &self.state {
            State::Idle => String::new(),
            State::Running => tf!("Searching… {found}", found),
            State::Done(o) => {
                let mut text = if o.truncated {
                    tf!("{found} (search stopped at the limit)", found)
                } else if n == 0 {
                    t!("No results").to_owned()
                } else {
                    found
                };
                match o.unreadable {
                    0 => {}
                    1 => text.push_str(t!(", 1 item cannot be read")),
                    n => text.push_str(&tf!(", {n} items cannot be read", n)),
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
                t!("Match case"),
                q.case_sensitive,
                Msg::ToggleCase,
            ),
            (Icon::Word, t!("Whole word"), q.whole_word, Msg::ToggleWord),
            (
                Icon::Regex,
                t!("Regular expression"),
                q.regex,
                Msg::ToggleRegex,
            ),
        ];
        let mut query_row = row![input(t!("Find"), &q.text, Msg::Query).id(QUERY_ID)]
            .spacing(0.5 * GRID)
            .align_y(Alignment::Center);
        for (icon, words, on, msg) in options {
            let button = ui::small_icon_button(icon, on, theme).on_press(msg);
            query_row = query_row.push(ui::tip(button, words, tooltip::Position::Bottom, theme));
        }
        let replace_all = ui::action(t!("All"), Kind::Secondary, theme).on_press_maybe(
            (!self.results.is_empty() && self.state != State::Running).then_some(Msg::ReplaceAll),
        );
        let replace_row = row![
            input(t!("Replace"), &self.replace, Msg::Replace),
            ui::tip(
                replace_all,
                t!("Replace in all files"),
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
                t!("Files to include (e.g. *.rs, src)"),
                &self.include,
                Msg::Include
            ),
            input(t!("Files to exclude"), &self.exclude, Msg::Exclude),
            row![
                text(self.status())
                    .size(ui::SMALL)
                    .color(muted)
                    .width(Length::Fill),
                (!self.excluded.is_empty()).then(|| {
                    let back = ui::action(t!("Show excluded"), Kind::Secondary, theme)
                        .padding([0.5 * GRID, 2.0 * GRID]);
                    back.on_press(Msg::Restore)
                }),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(1.5 * GRID)
        .padding(Padding::from([0.0, 2.5 * GRID]).bottom(1.5 * GRID));

        let accent = color(ui.accent_bright);
        let removed = color(theme.diagnostics.error);
        let searcher = (!self.replace.is_empty())
            .then(|| Searcher::new(self.query.clone()).ok())
            .flatten();
        let state_of = |path: &Path, line: Option<usize>| match &self.selected {
            Some((p, l)) if p == path && *l == line => RowState::Active,
            _ => RowState::Normal,
        };
        let exclude = |path: &Path, line| {
            let button = ui::small_icon_button(Icon::Close, false, theme)
                .on_press(Msg::Dismiss(path.to_path_buf(), line));
            ui::tip(button, t!("Exclude"), tooltip::Position::Bottom, theme)
        };
        let mut list = Column::new();
        for (file, line) in self.rows() {
            let Some(line) = line else {
                let rel = file.path.strip_prefix(root).unwrap_or(&file.path);
                let name = rel
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                let dir = rel
                    .parent()
                    .map(|d| d.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                let chevron = if self.collapsed.contains(&file.path) {
                    Icon::ChevronRight
                } else {
                    Icon::ChevronDown
                };
                let names = row![
                    ui::elided(name, ui::TEXT, Some(color(ui.foreground))),
                    ui::elided(dir, ui::SMALL, Some(muted))
                ]
                .spacing(1.5 * GRID)
                .align_y(Alignment::Center);
                let header = row![
                    ui::icon(chevron, 12.0, muted),
                    ui::file_mark(&file.path, theme),
                    container(names).width(Length::Fill),
                ]
                .spacing(1.5 * GRID)
                .align_y(Alignment::Center);
                let count = ui::small(file.count().to_string()).color(muted);
                let header = ui::row_tools(header, exclude(&file.path, None), count);
                list = list.push(
                    ui::list_row(header, state_of(&file.path, None), theme)
                        .on_press(Msg::ToggleFile(file.path.clone())),
                );
                continue;
            };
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
            let tool = exclude(&file.path, Some(line.line));
            let content = ui::row_tools(content, tool, space().width(0));
            let state = state_of(&file.path, Some(line.line));
            list = list.push(ui::list_row(content, state, theme).on_press(Msg::Open {
                path: file.path.clone(),
                line: line.line,
                from,
                to,
            }));
        }
        if self.rows().count() == MAX_ROWS {
            list = list.push(
                container(ui::small(t!("Other results not shown")).color(muted))
                    .padding([GRID, 2.0 * GRID]),
            );
        }
        let list = scrollable(container(list).padding([0.0, 1.5 * GRID]))
            .id(LIST_ID)
            .direction(ui::list_bar())
            .style(ui::scroll_style(ui))
            .on_scroll(|v| Msg::Scrolled {
                offset: v.absolute_offset().y,
                height: v.bounds().height,
            })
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

    fn restart_project_search(&mut self, again: bool) -> Task<Message> {
        let Some(root) = self.ws.root().map(Path::to_path_buf) else {
            return Task::none();
        };
        let open = self.open_texts();
        self.project_search.start(&root, open, again)
    }

    /// After every message: searches again when the files have been still for
    /// a while, if the results are on screen.
    pub(crate) fn sync_project_search(&mut self) -> Task<Message> {
        let shown = self.sidebar.visible && self.sidebar.mode == crate::file_tree::Mode::Search;
        let s = &mut self.project_search;
        let (now, searched) = s.changes;
        let idle = !s.waiting && s.cancel.is_none() && matches!(s.state, State::Done(_));
        if !shown || now == searched || !idle {
            return Task::none();
        }
        let Some(manager) = self.lsp.manager() else {
            return Task::none();
        };
        s.waiting = true;
        Task::perform(manager.sleep(DELAY), move |()| {
            Message::ProjectSearch(Msg::Refresh(now))
        })
    }

    /// F4, Shift+F4: the next (previous) line of the results, from the
    /// selected one.
    pub(crate) fn step_result(&mut self, forward: bool) -> Task<Message> {
        let s = &mut self.project_search;
        let lines = || s.rows().filter_map(|(f, l)| Some((f, l?)));
        let key = |(f, l): &(&FileMatches, &LineMatch)| (f.path.clone(), Some(l.line));
        let found = match &s.selected {
            None if forward => lines().next(),
            None => lines().last(),
            // By place: the selected one may be gone.
            Some(at) if forward => lines().find(|l| key(l) > *at).or_else(|| lines().next()),
            Some(at) => {
                let before = lines().take_while(|l| key(l) < *at).last();
                before.or_else(|| lines().last())
            }
        };
        let Some((file, line)) = found else {
            if s.query.text.is_empty() {
                return self.open_project_search();
            }
            self.notice = Some(t!("Search in project: no results").to_owned());
            return Task::none();
        };
        let (from, to) = line.ranges.first().copied().unwrap_or((0, 0));
        let (path, line) = (file.path.clone(), line.line);
        self.open_match(&path, line, from, to)
    }

    /// A key while the "Search" view has the keyboard. From its fields only
    /// the ones they do not use arrive.
    pub(crate) fn results_key(&mut self, key: TreeKey) -> Option<Task<Message>> {
        let sidebar = &self.sidebar;
        if !sidebar.visible || sidebar.mode != crate::file_tree::Mode::Search || !sidebar.focused {
            return None;
        }
        let s = &mut self.project_search;
        let rows = s.row_ids();
        let at = s.selected.as_ref();
        let at = at.and_then(|at| rows.iter().position(|r| r == at));
        let selected = at.map(|i| rows[i].clone());
        Some(match (key, selected) {
            (TreeKey::Step { down: false }, _) if at.is_none_or(|i| i == 0) => {
                s.selected = None;
                operation::focus(QUERY_ID)
            }
            (TreeKey::Step { down }, _) => {
                let next = match at {
                    Some(i) if down => (i + 1).min(rows.len().saturating_sub(1)),
                    Some(i) => i - 1,
                    None => 0,
                };
                s.selected = rows.into_iter().nth(next);
                if s.selected.is_none() {
                    return Some(Task::none());
                }
                Task::batch([operation::focus(KEYBOARD_ID), s.scroll_to_selected()])
            }
            // The first result, from the fields.
            (TreeKey::Enter, None) => self.step_result(true),
            (TreeKey::Enter, Some((path, None))) => {
                self.project_search_message(Msg::ToggleFile(path))
            }
            (TreeKey::Enter, Some((path, Some(line)))) => {
                let file = s.results.iter().find(|f| f.path == path);
                let found = file.and_then(|f| f.lines.iter().find(|l| l.line == line));
                let range = found.and_then(|l| l.ranges.first().copied());
                let (from, to) = range.unwrap_or((0, 0));
                self.open_match(&path, line, from, to)
            }
            (TreeKey::Side { right }, Some((path, line))) => {
                if right {
                    s.collapsed.remove(&path);
                } else if line.is_some() {
                    s.selected = Some((path, None));
                } else {
                    s.collapsed.insert(path);
                }
                s.scroll_to_selected()
            }
            (TreeKey::Delete, Some((path, line))) => {
                self.project_search_message(Msg::Dismiss(path, line))
            }
            (TreeKey::Escape, _) => {
                self.sidebar.focused = false;
                operation::focus(widget::EDITOR_ID)
            }
            _ => return None,
        })
    }

    /// Ctrl+Shift+F: the "Search" view, with the selected text (one line).
    pub(crate) fn open_project_search(&mut self) -> Task<Message> {
        self.sidebar.visible = true;
        self.sidebar.focused = true;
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
            task = self.restart_project_search(false);
        }
        Task::batch([
            task,
            operation::focus(QUERY_ID),
            operation::select_all(QUERY_ID),
        ])
    }

    pub(crate) fn project_search_message(&mut self, msg: Msg) -> Task<Message> {
        let s = &mut self.project_search;
        // A field or the list was used: the keyboard is here.
        let quiet = matches!(
            msg,
            Msg::Results(..) | Msg::Refresh(_) | Msg::Scrolled { .. } | Msg::Open { .. }
        );
        self.sidebar.focused |= !quiet;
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
                        Item::File(f) => s.incoming.as_mut().unwrap_or(&mut s.results).push(f),
                        Item::Done(Ok(outcome)) => {
                            s.state = State::Done(outcome);
                            s.cancel = None;
                            if let Some(new) = s.incoming.take() {
                                s.results = new;
                                s.exclude();
                            }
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
            Msg::Dismiss(path, line) => {
                let rows = s.row_ids();
                let at = rows.iter().position(|r| *r == (path.clone(), line));
                let file = s.results.iter().find(|f| f.path == path);
                let found = file.and_then(|f| f.lines.iter().find(|l| Some(l.line) == line));
                match (found, line) {
                    (Some(l), _) => {
                        let left_out = (l.line, l.text.clone());
                        let lines = Excluded::Lines(Vec::new());
                        let lines = s.excluded.entry(path.clone()).or_insert(lines);
                        if let Excluded::Lines(lines) = lines {
                            lines.push(left_out);
                        }
                    }
                    (None, None) => {
                        s.excluded.insert(path.clone(), Excluded::All);
                    }
                    (None, Some(_)) => return Task::none(),
                }
                for file in s.results.iter_mut().filter(|f| f.path == path) {
                    file.lines
                        .retain(|l| line.is_some_and(|line| l.line != line));
                }
                s.results.retain(|f| !f.lines.is_empty());
                // The one that takes its place, if it had the keyboard.
                if s.selected == Some((path, line)) {
                    let rows = s.row_ids();
                    let next = at.unwrap_or(0).min(rows.len().saturating_sub(1));
                    s.selected = rows.into_iter().nth(next);
                }
                return Task::batch([operation::focus(KEYBOARD_ID), s.scroll_to_selected()]);
            }
            Msg::Restore => {
                s.excluded.clear();
                return self.restart_project_search(true);
            }
            Msg::Refresh(change) => {
                s.waiting = false;
                // Changed again meanwhile: `sync_project_search` waits more.
                if s.changes.0 != change {
                    return Task::none();
                }
                return self.restart_project_search(true);
            }
            Msg::Scrolled { offset, height } => {
                s.scroll = (offset, height);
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
        self.restart_project_search(false)
    }

    /// A result was chosen: the file, the match selected and centered.
    pub(crate) fn open_match(
        &mut self,
        path: &Path,
        line: usize,
        from: usize,
        to: usize,
    ) -> Task<Message> {
        let place = self.place();
        let id = match self.ws.open(path) {
            Ok(id) => id,
            Err(e) => {
                self.show_modal(Modal::Error {
                    title: t!("Cannot open the file").to_owned(),
                    details: format!("{}\n{e}", path.display()),
                });
                return Task::none();
            }
        };
        self.ws.activate(id);
        self.nav.push(place);
        self.sidebar.focused = false;
        self.project_search.selected = Some((path.to_path_buf(), Some(line)));
        let scroll = self.project_search.scroll_to_selected();
        let rope = self.doc().rope();
        let line = line.min(rope.len_lines().saturating_sub(1));
        let start = rope.line_to_char(line);
        let len = rope.line(line).len_chars();
        let range = Range::new(start + from.min(len), start + to.min(len));
        self.execute(Command::SetSelection(Selection::single(range)));
        self.center += 1;
        Task::batch([scroll, operation::focus(widget::EDITOR_ID)])
    }

    /// The replace was confirmed: every file of the results, one
    /// transaction each.
    pub(crate) fn replace_in_files(&mut self) -> Task<Message> {
        let s = &self.project_search;
        let Ok(searcher) = Searcher::new(s.query.clone()) else {
            return Task::none();
        };
        let replacement = s.replace.clone();
        // Where something is excluded, only the lines still shown.
        let found = s.results.iter().map(|f| {
            let some = s.excluded.contains_key(&f.path);
            (f.path.clone(), some.then(|| f.lines.clone()))
        });
        let found: Vec<_> = found.collect();
        let (mut count, mut files, mut errors) = (0, 0, Vec::new());
        for (path, only) in found {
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
            let mut edits = searcher.replace_all_edits(doc.rope(), &replacement);
            if let Some(only) = only {
                let rope = doc.rope();
                edits.retain(|(from, ..)| {
                    let at = rope.char_to_line(*from);
                    let text = editor_core::grapheme::line_text(rope, at);
                    // The preview of a very long line is cut.
                    only.iter()
                        .any(|l| l.line == at && text.starts_with(l.text.as_str()))
                });
            }
            if edits.is_empty() {
                continue;
            }
            count += edits.len();
            files += 1;
            doc.replace(edits, Instant::now());
        }
        let mut details = tf!(
            "{count} occurrences replaced in {files} files. The files are changed but not saved (those that were not open are now in the tabs).",
            count,
            files
        );
        if !errors.is_empty() {
            details.push_str(t!("\n\nNot changed:\n"));
            details.push_str(&errors.join("\n"));
        }
        self.show_modal(Modal::Info {
            title: t!("Replace in files").to_owned(),
            details,
        });
        self.restart_project_search(true)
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
    fn results_are_walked_excluded_and_follow_the_files() {
        use editor_core::Workspace;
        use editor_project::watcher::FsEvent;
        use iced::keyboard::{Modifiers, key::Named};

        use crate::modal::Choice;
        use crate::ui_test::{MOD, TempDir, Ui};
        const NONE: Modifiers = Modifiers::empty();
        let dir = TempDir::new("cerca");
        let a = dir.write("a.txt", "uno foo\ndue\ntre foo\n");
        let b = dir.write("b.txt", "foo\nfoo\n");
        let mut ws = Workspace::new(&dir.0);
        ws.open(dir.write("z.txt", "niente\n")).unwrap();
        let mut ui = Ui::new(ws);
        let done = |app: &App| {
            let s = &app.project_search;
            matches!(s.state, State::Done(_)) && s.cancel.is_none() && s.changes.0 == s.changes.1
        };
        let total = |ui: &Ui| ui.app.project_search.total();
        let line = |ui: &Ui| {
            let doc = ui.app.doc();
            let head = doc.selection(ui.app.ws.pane()).primary().from();
            (doc.buffer().display_name(), doc.rope().char_to_line(head))
        };
        let at = |name: &str, line| (name.to_owned(), line);
        ui.chord("f", MOD | Modifiers::SHIFT);
        ui.type_text("foo");
        ui.wait("ricerca", done);
        assert_eq!(total(&ui), 4);

        // From the field to the list, and Enter.
        for _ in 0..3 {
            ui.key(Named::ArrowDown, NONE);
        }
        ui.key(Named::Enter, NONE);
        assert_eq!(line(&ui), at("a.txt", 2));
        // F4 goes on, across the files and around.
        for want in [at("b.txt", 0), at("b.txt", 1), at("a.txt", 0)] {
            ui.key(Named::F4, NONE);
            assert_eq!(line(&ui), want);
        }
        ui.key(Named::F4, Modifiers::SHIFT);
        assert_eq!(line(&ui), at("b.txt", 1));
        // Nothing typed in the documents so far.
        assert!(
            ui.app
                .ws
                .ids()
                .all(|id| !ui.app.ws.get(id).unwrap().is_modified())
        );

        // The second line of a.txt is left out, also when it moves.
        ui.send(Message::ProjectSearch(Msg::Dismiss(a.clone(), Some(2))));
        assert_eq!(total(&ui), 3);
        std::fs::write(&a, "foo nuovo\nuno foo\ndue\ntre foo\n").unwrap();
        ui.send(Message::Fs(vec![FsEvent::Changed(a.clone())]));
        ui.wait("aggiornata", done);
        assert_eq!(total(&ui), 4);
        ui.shot("project-search");

        // Canc on the list: a whole file.
        ui.send(Message::ProjectSearch(Msg::Dismiss(b.clone(), Some(0))));
        ui.app.project_search.selected = Some((b.clone(), None));
        ui.key(Named::Delete, NONE);
        assert_eq!(total(&ui), 2);
        assert!(b.exists());

        // The replacement leaves the excluded ones alone.
        ui.send(Message::ProjectSearch(Msg::Replace("bar".to_owned())));
        ui.send(Message::ProjectSearch(Msg::ReplaceAll));
        ui.send(Message::Modal(Choice::Save));
        let text = |ui: &Ui, path: &Path| {
            let app = &ui.app;
            let mut docs = app.ws.ids().filter_map(|id| app.ws.get(id));
            let doc = docs.find(|d| d.buffer().path() == Some(path)).unwrap();
            doc.rope().to_string()
        };
        assert_eq!(text(&ui, &a), "bar nuovo\nuno bar\ndue\ntre foo\n");
        assert_eq!(text(&ui, &b), "foo\nfoo\n");
        ui.send(Message::Modal(Choice::Dismiss));
        ui.wait("dopo la sostituzione", done);
        assert_eq!(total(&ui), 0);
        // They come back.
        ui.send(Message::ProjectSearch(Msg::Restore));
        ui.wait("tutti", done);
        assert_eq!(total(&ui), 3);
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
