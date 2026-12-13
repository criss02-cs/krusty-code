// In release, no console window on Windows. Debug builds keep it for stderr.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod keymap;
mod search_bar;
mod widget;

use std::cell::Cell;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use editor_core::{Command, Ctx, Document};
use iced::widget::{column, operation, space};
use iced::{Element, Event, Subscription, Task, event, keyboard, window};
use keymap::{Action, Global};
use search_bar::SearchBar;

struct App {
    doc: Document,
    /// None if the system clipboard is unavailable (copy/paste become no-ops).
    clipboard: Option<arboard::Clipboard>,
    /// The find/replace bar, when open.
    search: Option<SearchBar>,
    /// Lines per page as last reported by the editor (for commands from the bar).
    page_lines: usize,
}

#[derive(Debug, Clone)]
enum Message {
    Edit(widget::Edit),
    Search(search_bar::Msg),
    /// A key handled by the app wherever the focus is; the status says
    /// whether a widget (the search field, for Esc) already used it.
    Global(Global, event::Status),
}

impl App {
    fn update(&mut self, message: Message) -> Task<Message> {
        let revision = self.doc.revision();
        let task = match message {
            Message::Edit(edit) => {
                self.page_lines = edit.page_lines;
                self.edit(edit.action);
                Task::none()
            }
            Message::Search(msg) => self.search_message(msg),
            Message::Global(key, status) => self.global(key, status),
        };
        // The text changed: the match count must be redone.
        let recount = match &mut self.search {
            Some(bar) if self.doc.revision() != revision => {
                bar.recount(&self.doc).map(Message::Search)
            }
            _ => Task::none(),
        };
        Task::batch([task, recount])
    }

    fn global(&mut self, key: Global, status: event::Status) -> Task<Message> {
        match key {
            Global::Find | Global::FindReplace => {
                let replace = key == Global::FindReplace;
                let task = match &mut self.search {
                    Some(bar) => {
                        bar.show_replace = replace;
                        Task::none()
                    }
                    None => {
                        let mut bar = SearchBar::new(&self.doc, replace);
                        let task = bar.recount(&self.doc).map(Message::Search);
                        self.search = Some(bar);
                        task
                    }
                };
                Task::batch([
                    task,
                    operation::focus(search_bar::QUERY_ID),
                    operation::select_all(search_bar::QUERY_ID),
                ])
            }
            // Captured: the search field had the focus (it handles Esc).
            Global::Escape if status == event::Status::Captured => self.close_search(),
            Global::Escape if self.doc.selection().ranges().len() > 1 => {
                self.execute(Command::CollapseToPrimary);
                Task::none()
            }
            Global::Escape => self.close_search(),
            // Ignored: neither the editor (newline) nor the replace field used it.
            Global::Enter { shift } if status == event::Status::Ignored => {
                if self.search.is_some() {
                    let msg = if shift {
                        search_bar::Msg::Prev
                    } else {
                        search_bar::Msg::Next
                    };
                    self.search_message(msg)
                } else {
                    Task::none()
                }
            }
            Global::Enter { .. } => Task::none(),
        }
    }

    fn close_search(&mut self) -> Task<Message> {
        if self.search.take().is_none() {
            return Task::none();
        }
        operation::focus(widget::EDITOR_ID)
    }

    fn search_message(&mut self, msg: search_bar::Msg) -> Task<Message> {
        let Some(bar) = &mut self.search else {
            return Task::none();
        };
        let is_replace_one = matches!(msg, search_bar::Msg::ReplaceOne);
        let outcome = bar.update(msg, &self.doc);
        let replaced = matches!(outcome.command, Some(Command::ReplaceRanges(_)));
        if let Some(command) = outcome.command {
            self.execute(command);
        }
        // "Sostituisci": go on to the next match.
        if is_replace_one
            && replaced
            && let Some(bar) = &mut self.search
            && let Some(command) = bar.after_replace(&self.doc)
        {
            self.execute(command);
        }
        if outcome.close {
            return self.close_search();
        }
        outcome.task.map(Message::Search)
    }

    fn edit(&mut self, action: Action) {
        match action {
            Action::Edit(command) => self.execute(command),
            Action::Save => self.save(),
            Action::Copy => {
                self.copy();
            }
            Action::Cut => {
                if self.copy() {
                    self.execute(Command::DeleteSelection);
                }
            }
            Action::Paste => {
                let text = self.clipboard.as_mut().and_then(|c| c.get_text().ok());
                if let Some(text) = text.filter(|t| !t.is_empty()) {
                    self.execute(Command::Paste(text));
                }
            }
        }
    }

    fn execute(&mut self, command: Command) {
        let ctx = Ctx {
            page_lines: self.page_lines,
            now: Instant::now(),
        };
        self.doc.execute(command, &ctx);
    }

    /// Copies the selection; returns false if there was nothing to copy.
    fn copy(&mut self) -> bool {
        let Some(text) = self.doc.copy_text() else {
            return false;
        };
        let Some(clipboard) = self.clipboard.as_mut() else {
            return false;
        };
        match clipboard.set_text(text) {
            Ok(()) => true,
            Err(e) => {
                eprintln!("editor: appunti non disponibili: {e}");
                false
            }
        }
    }

    fn save(&mut self) {
        // Errors only go to stderr for now: M1 has no status bar or dialogs.
        if let Err(e) = self.doc.save() {
            let name = self.doc.buffer().display_name();
            eprintln!("editor: impossibile salvare {name}: {e}");
        }
    }

    fn view(&self) -> Element<'_, Message> {
        let searcher = self.search.as_ref().and_then(SearchBar::searcher);
        let editor = widget::editor_view(&self.doc, Message::Edit).search(searcher);
        // Always two children: the editor keeps its state (scroll) when the
        // bar opens or closes.
        let bar: Element<'_, Message> = match &self.search {
            Some(bar) => bar.view(&self.doc).map(Message::Search),
            None => space().height(0).into(),
        };
        column![bar, editor].into()
    }

    fn subscription(&self) -> Subscription<Message> {
        event::listen_with(global_key)
    }

    fn title(&self) -> String {
        let dirty = if self.doc.is_modified() { " ●" } else { "" };
        format!("{}{dirty} — editor", self.doc.buffer().display_name())
    }
}

fn global_key(event: Event, status: event::Status, _window: window::Id) -> Option<Message> {
    let Event::Keyboard(keyboard::Event::KeyPressed {
        key,
        physical_key,
        modifiers,
        ..
    }) = event
    else {
        return None;
    };
    keymap::global(&key, physical_key, modifiers).map(|g| Message::Global(g, status))
}

fn main() -> ExitCode {
    let doc = match std::env::args_os().nth(1).map(PathBuf::from) {
        Some(path) => match Document::open(&path) {
            Ok(doc) => doc,
            Err(e) => {
                eprintln!("editor: impossibile aprire {}: {e}", path.display());
                return ExitCode::FAILURE;
            }
        },
        None => Document::default(),
    };

    // `boot` must be `Fn`: hand the already-loaded document over once.
    let doc = Cell::new(Some(doc));
    let result = iced::application(
        move || App {
            doc: doc.take().unwrap_or_default(),
            clipboard: arboard::Clipboard::new()
                .inspect_err(|e| eprintln!("editor: appunti non disponibili: {e}"))
                .ok(),
            search: None,
            page_lines: 1,
        },
        App::update,
        App::view,
    )
    .title(App::title)
    .subscription(App::subscription)
    .window_size((1000.0, 720.0))
    .run();

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("editor: {e}");
            ExitCode::FAILURE
        }
    }
}
