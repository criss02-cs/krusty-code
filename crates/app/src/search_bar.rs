//! Barra di cerca/sostituisci: widget iced normali. Lo stato vive qui, la
//! ricerca nel core (`editor_core::search`); le modifiche passano da comandi.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use editor_core::search::Match;
use editor_core::{Command, Document, Range, SearchQuery, Searcher, Selection};
use iced::widget::{Id, column, container, row, tooltip};
use iced::{Alignment, Element, Length, Task};

use crate::background;
use crate::theme::{AppTheme, color};
use crate::ui::{self, GRID, Icon, Kind};

pub const QUERY_ID: Id = Id::new("search-query");
pub const REPLACE_ID: Id = Id::new("search-replace");

#[derive(Debug, Clone)]
pub enum Msg {
    Query(String),
    Replacement(String),
    ToggleCase,
    ToggleWord,
    ToggleRegex,
    Next,
    Prev,
    ReplaceOne,
    ReplaceAll,
    Close,
    /// Result of a background count; `None` if it was cancelled.
    Counted {
        generation: u64,
        revision: u64,
        matches: Option<Arc<Vec<Match>>>,
    },
}

#[derive(Debug)]
enum Count {
    Pending,
    /// Every match of the document at `revision` (sorted).
    Done {
        revision: u64,
        matches: Arc<Vec<Match>>,
    },
    /// The count panicked.
    Failed,
}

#[derive(Debug)]
pub struct SearchBar {
    query: SearchQuery,
    replacement: String,
    pub show_replace: bool,
    /// Err: the message of an invalid regex.
    searcher: Result<Searcher, String>,
    /// Where incremental search starts looking while typing.
    origin: usize,
    count: Count,
    generation: u64,
    /// Latest generation: background counts of older ones stop early.
    current: Arc<AtomicU64>,
}

/// What the app must do after a message of the bar.
pub struct Outcome {
    pub command: Option<Command>,
    pub task: Task<Msg>,
    pub close: bool,
}

impl Outcome {
    fn none() -> Self {
        Self {
            command: None,
            task: Task::none(),
            close: false,
        }
    }

    fn command(command: Option<Command>) -> Self {
        Self {
            command,
            ..Self::none()
        }
    }
}

impl SearchBar {
    /// Opens the bar; the query starts from the selected text (`primary`), if
    /// it is on one line.
    pub fn new(doc: &Document, primary: Range, show_replace: bool) -> Self {
        let selected = doc.rope().slice(primary.from()..primary.to()).to_string();
        let text = if selected.contains('\n') {
            String::new()
        } else {
            selected
        };
        let query = SearchQuery {
            text,
            ..SearchQuery::default()
        };
        let mut bar = Self {
            searcher: Err(String::new()),
            query,
            replacement: String::new(),
            show_replace,
            origin: primary.from(),
            count: Count::Pending,
            generation: 0,
            current: Arc::new(AtomicU64::new(0)),
        };
        bar.compile();
        bar
    }

    fn compile(&mut self) {
        // Syntax errors span several lines (pattern, caret): the last one says why.
        self.searcher = Searcher::new(self.query.clone()).map_err(|e| {
            let e = e.to_string();
            e.lines().last().unwrap_or_default().trim().to_owned()
        });
    }

    /// The searcher to highlight with, if the query is valid and not empty.
    /// Every match of `doc`, if counted for its current text.
    pub fn matches(&self, doc: &Document) -> &[Match] {
        match &self.count {
            Count::Done { revision, matches } if *revision == doc.revision() => matches,
            _ => &[],
        }
    }

    pub fn searcher(&self) -> Option<&Searcher> {
        self.searcher.as_ref().ok().filter(|s| !s.is_empty())
    }

    /// Starts counting the matches of the current document in the background.
    /// Older counts are cancelled.
    pub fn recount(&mut self, doc: &Document) -> Task<Msg> {
        self.generation += 1;
        let generation = self.generation;
        self.current.store(generation, Ordering::Relaxed);
        self.count = Count::Pending;
        let Some(searcher) = self.searcher().cloned() else {
            return Task::none();
        };
        // Cloning a rope is O(1): the thread reads a snapshot.
        let rope = doc.rope().clone();
        let revision = doc.revision();
        let current = Arc::clone(&self.current);
        let count = background::run("count", move || {
            searcher.find_all(&rope, || current.load(Ordering::Relaxed) != generation)
        });
        Task::perform(count, move |found| Msg::Counted {
            generation,
            revision,
            matches: found.flatten().map(Arc::new),
        })
    }

    pub fn update(&mut self, msg: Msg, doc: &Document, primary: Range) -> Outcome {
        match msg {
            Msg::Query(text) => {
                self.query.text = text;
                self.requery(doc)
            }
            Msg::ToggleCase => {
                self.query.case_sensitive = !self.query.case_sensitive;
                self.requery(doc)
            }
            Msg::ToggleWord => {
                self.query.whole_word = !self.query.whole_word;
                self.requery(doc)
            }
            Msg::ToggleRegex => {
                self.query.regex = !self.query.regex;
                self.requery(doc)
            }
            Msg::Replacement(text) => {
                self.replacement = text;
                Outcome::none()
            }
            Msg::Next => Outcome::command(self.step(doc, primary, true)),
            Msg::Prev => Outcome::command(self.step(doc, primary, false)),
            Msg::ReplaceOne => Outcome::command(self.replace_one(doc, primary)),
            Msg::ReplaceAll => {
                let command = self.searcher().map(|s| {
                    Command::ReplaceRanges(s.replace_all_edits(doc.rope(), &self.replacement))
                });
                Outcome::command(command)
            }
            Msg::Close => Outcome {
                close: true,
                ..Outcome::none()
            },
            Msg::Counted {
                generation,
                revision,
                matches,
            } => {
                if generation == self.generation {
                    // Not cancelled (it would be an older one): it failed.
                    self.count =
                        matches.map_or(Count::Failed, |matches| Count::Done { revision, matches });
                }
                Outcome::none()
            }
        }
    }

    /// The query changed: recompile, jump to the first match from the origin
    /// (incremental search) and recount.
    fn requery(&mut self, doc: &Document) -> Outcome {
        self.compile();
        let command = self
            .searcher()
            .and_then(|s| s.find_next(doc.rope(), self.origin, true))
            .map(select);
        Outcome {
            command,
            task: self.recount(doc),
            close: false,
        }
    }

    /// Enter / Shift+Enter: the next or previous match from the primary.
    fn step(&mut self, doc: &Document, primary: Range, forward: bool) -> Option<Command> {
        let searcher = self.searcher()?;
        let from = if forward {
            primary.to()
        } else {
            primary.from()
        };
        let m = searcher.find_next(doc.rope(), from, forward)?;
        self.origin = m.0;
        Some(select(m))
    }

    /// Replaces the primary if it is a match; otherwise just finds the next.
    fn replace_one(&mut self, doc: &Document, p: Range) -> Option<Command> {
        let searcher = self.searcher()?;
        if searcher.is_match(doc.rope(), p.from(), p.to()) {
            let edits =
                searcher.replace_edits(doc.rope(), &[(p.from(), p.to())], &self.replacement);
            return Some(Command::ReplaceRanges(edits));
        }
        self.step(doc, p, true)
    }

    /// After a single replacement the app selects the next match.
    pub fn after_replace(&mut self, doc: &Document, primary: Range) -> Option<Command> {
        self.step(doc, primary, true)
    }

    fn counter(&self, doc: &Document, p: Range) -> String {
        match &self.searcher {
            Err(e) => return tf!("invalid regex: {e}", e),
            Ok(s) if s.is_empty() => return String::new(),
            Ok(_) => {}
        }
        match &self.count {
            Count::Done { revision, matches } if *revision == doc.revision() => {
                match matches.binary_search(&(p.from(), p.to())) {
                    Ok(i) => tf!("{i} of {n}", i = i + 1, n = matches.len()),
                    Err(_) if matches.is_empty() => t!("no results").to_owned(),
                    Err(_) => tf!("{n} results", n = matches.len()),
                }
            }
            Count::Failed => t!("count failed").to_owned(),
            _ => "…".to_owned(),
        }
    }

    pub fn view<'a>(
        &'a self,
        doc: &Document,
        primary: Range,
        theme: &AppTheme,
    ) -> Element<'a, Msg> {
        let button = |icon, on, words: &'a str, msg| {
            let button = ui::small_icon_button(icon, on, theme).on_press(msg);
            ui::tip(button, words, tooltip::Position::Bottom, theme)
        };
        let q = &self.query;
        let find_row = row![
            ui::field(t!("Find"), &q.text, theme)
                .id(QUERY_ID)
                .on_input(Msg::Query)
                .width(FIELD),
            button(
                Icon::Case,
                q.case_sensitive,
                t!("Match case"),
                Msg::ToggleCase
            ),
            button(Icon::Word, q.whole_word, t!("Whole word"), Msg::ToggleWord),
            button(
                Icon::Regex,
                q.regex,
                t!("Regular expression"),
                Msg::ToggleRegex
            ),
            ui::small(self.counter(doc, primary))
                .color(color(theme.ui.muted))
                .width(Length::Fill),
            button(
                Icon::ArrowUp,
                false,
                t!("Previous (Shift+Enter)"),
                Msg::Prev
            ),
            button(Icon::ArrowDown, false, t!("Next (Enter)"), Msg::Next),
            button(Icon::Close, false, t!("Close (Esc)"), Msg::Close),
        ]
        .spacing(GRID)
        .align_y(Alignment::Center);
        let replace_row = self.show_replace.then(|| {
            row![
                ui::field(t!("Replace"), &self.replacement, theme)
                    .id(REPLACE_ID)
                    .on_input(Msg::Replacement)
                    .on_submit(Msg::ReplaceOne)
                    .width(FIELD),
                ui::action(t!("Replace"), Kind::Secondary, theme).on_press(Msg::ReplaceOne),
                ui::action(t!("Replace all"), Kind::Secondary, theme).on_press(Msg::ReplaceAll),
            ]
            .spacing(GRID)
            .align_y(Alignment::Center)
        });
        let bar = container(column![find_row, replace_row].spacing(1.5 * GRID))
            .padding([1.5 * GRID, 2.5 * GRID])
            .width(Length::Fill);
        column![bar, ui::divider(theme)].into()
    }
}

/// Width of the fields.
const FIELD: f32 = 300.0;

/// Selects a match (Enter, incremental search): the view scrolls to it.
fn select((from, to): Match) -> Command {
    Command::SetSelection(Selection::single(Range::new(from, to)))
}
