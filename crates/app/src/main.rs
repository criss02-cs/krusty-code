mod keymap;
mod widget;

use std::cell::Cell;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use editor_core::{Ctx, Document};
use iced::Element;

struct App {
    doc: Document,
}

#[derive(Debug, Clone)]
enum Message {
    Edit(widget::Edit),
}

impl App {
    fn update(&mut self, message: Message) {
        match message {
            Message::Edit(edit) => self.doc.execute(
                edit.command,
                &Ctx {
                    page_lines: edit.page_lines,
                    now: Instant::now(),
                },
            ),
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
