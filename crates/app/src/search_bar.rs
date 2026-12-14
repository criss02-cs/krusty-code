//! Barra di cerca/sostituisci: widget iced normali. Lo stato vive qui, la
//! ricerca nel core (`editor_core::search`); le modifiche passano da comandi.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use editor_core::search::Match;
use editor_core::{Command, Document, Range, SearchQuery, Searcher, Selection};
use iced::futures::channel::oneshot;
use iced::widget::{Id, button, column, container, row, text, text_input, tooltip};
use iced::{Alignment, Element, Length, Task, Theme};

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
    /// Opens the bar; the query starts from the selected text, if it is on one line.
    pub fn new(doc: &Document, show_replace: bool) -> Self {
        let primary = doc.selection().primary();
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
        let (tx, rx) = oneshot::channel();
        std::thread::spawn(move || {
            let found = searcher.find_all(&rope, || current.load(Ordering::Relaxed) != generation);
            // The receiver is gone if the bar was closed: nothing to do.
            let _ = tx.send(found);
        });
        Task::perform(rx, move |found| Msg::Counted {
            generation,
            revision,
            matches: found.ok().flatten().map(Arc::new),
        })
    }

    pub fn update(&mut self, msg: Msg, doc: &Document) -> Outcome {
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
            Msg::Next => Outcome::command(self.step(doc, true)),
            Msg::Prev => Outcome::command(self.step(doc, false)),
            Msg::ReplaceOne => Outcome::command(self.replace_one(doc)),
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
                if let Some(matches) = matches
                    && generation == self.generation
                {
                    self.count = Count::Done { revision, matches };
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
    fn step(&mut self, doc: &Document, forward: bool) -> Option<Command> {
        let searcher = self.searcher()?;
        let primary = doc.selection().primary();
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
    fn replace_one(&mut self, doc: &Document) -> Option<Command> {
        let searcher = self.searcher()?;
        let p = doc.selection().primary();
        if searcher.is_match(doc.rope(), p.from(), p.to()) {
            let edits =
                searcher.replace_edits(doc.rope(), &[(p.from(), p.to())], &self.replacement);
            return Some(Command::ReplaceRanges(edits));
        }
        self.step(doc, true)
    }

    /// After a single replacement the app selects the next match.
    pub fn after_replace(&mut self, doc: &Document) -> Option<Command> {
        self.step(doc, true)
    }

    fn counter(&self, doc: &Document) -> String {
        match &self.searcher {
            Err(e) => return format!("regex non valida: {e}"),
            Ok(s) if s.is_empty() => return String::new(),
            Ok(_) => {}
        }
        match &self.count {
            Count::Done { revision, matches } if *revision == doc.revision() => {
                let p = doc.selection().primary();
                match matches.binary_search(&(p.from(), p.to())) {
                    Ok(i) => format!("{} di {}", i + 1, matches.len()),
                    Err(_) if matches.is_empty() => "nessun risultato".to_owned(),
                    Err(_) => format!("{} risultati", matches.len()),
                }
            }
            _ => "…".to_owned(),
        }
    }

    pub fn view<'a>(&'a self, doc: &Document) -> Element<'a, Msg> {
        let query = text_input("Cerca", &self.query.text)
            .id(QUERY_ID)
            .on_input(Msg::Query)
            .padding([3, 6])
            .width(320);
        let find_row = row![
            query,
            text(self.counter(doc)).width(160),
            icon_button("↑", "Precedente (Maiusc+Invio)", Msg::Prev),
            icon_button("↓", "Successiva (Invio)", Msg::Next),
            toggle(
                "Aa",
                "Maiuscole/minuscole",
                self.query.case_sensitive,
                Msg::ToggleCase
            ),
            toggle(
                "ab",
                "Parola intera",
                self.query.whole_word,
                Msg::ToggleWord
            ),
            toggle(
                ".*",
                "Espressione regolare",
                self.query.regex,
                Msg::ToggleRegex
            ),
            icon_button("×", "Chiudi (Esc)", Msg::Close),
        ]
        .spacing(4)
        .align_y(Alignment::Center);

        let mut content = column![find_row].spacing(4);
        if self.show_replace {
            let replace = text_input("Sostituisci", &self.replacement)
                .id(REPLACE_ID)
                .on_input(Msg::Replacement)
                .on_submit(Msg::ReplaceOne)
                .padding([3, 6])
                .width(320);
            content = content.push(
                row![
                    replace,
                    button(text("Sostituisci").size(13))
                        .on_press(Msg::ReplaceOne)
                        .style(button::secondary),
                    button(text("Sostituisci tutto").size(13))
                        .on_press(Msg::ReplaceAll)
                        .style(button::secondary),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            );
        }
        container(content)
            .padding([4, 8])
            .width(Length::Fill)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.extended_palette().background.weak.color.into()),
                ..container::Style::default()
            })
            .into()
    }
}

/// Selects a match (Enter, incremental search): the view scrolls to it.
fn select((from, to): Match) -> Command {
    Command::SetSelection(Selection::single(Range::new(from, to)))
}

fn icon_button<'a>(label: &'a str, tip: &'a str, msg: Msg) -> Element<'a, Msg> {
    tooltip(
        button(text(label).size(13))
            .on_press(msg)
            .style(button::text),
        container(text(tip).size(12))
            .padding(4)
            .style(container::rounded_box),
        tooltip::Position::Bottom,
    )
    .into()
}

fn toggle<'a>(label: &'a str, tip: &'a str, active: bool, msg: Msg) -> Element<'a, Msg> {
    let style: fn(&Theme, button::Status) -> button::Style = if active {
        button::primary
    } else {
        button::text
    };
    tooltip(
        button(text(label).size(13)).on_press(msg).style(style),
        container(text(tip).size(12))
            .padding(4)
            .style(container::rounded_box),
        tooltip::Position::Bottom,
    )
    .into()
}
