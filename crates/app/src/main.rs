// In release, no console window on Windows. Debug builds keep it for stderr.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod keymap;
mod widget;

use std::cell::Cell;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use editor_core::{Command, Ctx, Document};
use iced::Element;
use keymap::Action;
use widget::Edit;

struct App {
    doc: Document,
    /// None if the system clipboard is unavailable (copy/paste become no-ops).
    clipboard: Option<arboard::Clipboard>,
}

#[derive(Debug, Clone)]
enum Message {
    Edit(widget::Edit),
}

impl App {
    fn update(&mut self, message: Message) {
        match message {
            Message::Edit(Edit { action, page_lines }) => match action {
                Action::Edit(command) => self.execute(command, page_lines),
                Action::Save => self.save(),
                Action::Copy => {
                    self.copy();
                }
                Action::Cut => {
                    if self.copy() {
                        self.execute(Command::DeleteSelection, page_lines);
                    }
                }
                Action::Paste => {
                    let text = self.clipboard.as_mut().and_then(|c| c.get_text().ok());
                    if let Some(text) = text.filter(|t| !t.is_empty()) {
                        self.execute(Command::InsertText(text), page_lines);
                    }
                }
            },
        }
    }

    fn execute(&mut self, command: Command, page_lines: usize) {
        let ctx = Ctx {
            page_lines,
            now: Instant::now(),
        };
        self.doc.execute(command, &ctx);
    }

    /// Copies the selection; returns false if there was nothing to copy.
    fn copy(&mut self) -> bool {
        let text = self.doc.selected_text();
        if text.is_empty() {
            return false;
        }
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
        widget::editor_view(&self.doc, Message::Edit).into()
    }

    fn title(&self) -> String {
        let dirty = if self.doc.is_modified() { " ●" } else { "" };
        format!("{}{dirty} — editor", self.doc.buffer().display_name())
    }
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
        },
        App::update,
        App::view,
    )
    .title(App::title)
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
