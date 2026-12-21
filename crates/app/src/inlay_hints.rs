//! Inlay hint (`textDocument/inlayHint`): tipi e nomi dei parametri che il
//! server mostra in mezzo al codice. Li disegna il widget (`widget/inlay.rs`).
//!
//! Si chiedono per tutto il documento, quelli dei pannelli visibili, quando il
//! testo è fermo da [`DELAY`] o il server dice che sono cambiati; intanto
//! quelli di prima seguono le modifiche.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use editor_core::transaction::{Assoc, Change, Transaction};
use editor_core::{AppliedTxn, DocId};
use editor_lsp::ServerId;
use editor_lsp::jsonrpc::{CONTENT_MODIFIED, SERVER_CANCELLED};
use editor_lsp::lsp_types::request::InlayHintRequest;
use editor_lsp::lsp_types::{
    InlayHint, InlayHintKind, InlayHintLabel, InlayHintParams, OneOf, Position, Range,
    TextDocumentIdentifier,
};
use editor_lsp::position::{from_lsp, to_lsp};
use iced::Task;

use crate::widget::Hint;
use crate::{App, Message};

const DELAY: Duration = Duration::from_millis(400);
/// Chars of a label, at most.
const MAX_LABEL: usize = 40;

/// What the hints depend on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    doc: DocId,
    revision: u64,
    /// The server and its process.
    server: (ServerId, u64),
    refresh: u64,
}

pub type HintsResult = Result<Option<Vec<InlayHint>>, editor_lsp::Error>;

#[derive(Debug, Clone)]
pub enum Msg {
    /// The text has been still for a while.
    Due(Key),
    Response(Key, Box<HintsResult>),
}

#[derive(Default)]
struct DocHints {
    hints: Arc<Vec<Hint>>,
    asked: Option<Key>,
    /// The request waiting for its answer.
    pending: Option<(ServerId, i64)>,
}

#[derive(Default)]
pub struct InlayHints {
    docs: HashMap<DocId, DocHints>,
    /// Grows when a server says that its hints changed.
    refresh: u64,
    /// Hidden by the command, until it is run again.
    pub hidden: bool,
}

impl InlayHints {
    pub fn of(&self, doc: DocId) -> Arc<Vec<Hint>> {
        let hints = self.docs.get(&doc).filter(|_| !self.hidden);
        hints.map(|d| d.hints.clone()).unwrap_or_default()
    }

    pub fn refresh(&mut self) {
        self.refresh += 1;
    }

    pub fn map(&mut self, doc: DocId, changes: &[AppliedTxn]) {
        let Some(doc) = self.docs.get_mut(&doc).filter(|d| !d.hints.is_empty()) else {
            return;
        };
        for change in changes {
            let moved = doc.hints.iter().filter_map(|h| {
                Some(Hint {
                    pos: moved(&change.txn, h)?,
                    ..h.clone()
                })
            });
            doc.hints = Arc::new(sorted(moved.collect()));
        }
    }
}

/// Where a hint goes with an edit; nowhere if the text around it is deleted.
fn moved(txn: &Transaction, hint: &Hint) -> Option<usize> {
    let changes = txn.changes();
    // The first change that ends at the hint or after it.
    let end = |c: &Change| c.at + c.deleted.chars().count();
    let near = &changes[changes.partition_point(|c| end(c) < hint.pos)..];
    let mut near = near.iter().take_while(|c| c.at <= hint.pos);
    if near.clone().any(|c| c.at < hint.pos && hint.pos < end(c)) {
        return None;
    }
    // It stays with its text; a new line is not part of it.
    let assoc = if hint.leads || near.any(|c| c.inserted.contains('\n')) {
        Assoc::Before
    } else {
        Assoc::After
    };
    Some(txn.map_pos(hint.pos, assoc))
}

/// In the order the widget wants.
fn sorted(mut hints: Vec<Hint>) -> Vec<Hint> {
    hints.sort_by_key(|h| (h.pos, h.leads));
    hints
}

/// The label with its spaces, on one line and not too long.
fn text(hint: &InlayHint) -> Arc<str> {
    let label = match &hint.label {
        InlayHintLabel::String(s) => s.clone(),
        InlayHintLabel::LabelParts(parts) => parts.iter().map(|p| p.value.as_str()).collect(),
    };
    let mut short: String = label
        .chars()
        .take(MAX_LABEL)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if label.chars().nth(MAX_LABEL).is_some() {
        short.push('…');
    }
    let space = |on: Option<bool>| if on == Some(true) { " " } else { "" };
    let (left, right) = (space(hint.padding_left), space(hint.padding_right));
    format!("{left}{short}{right}").into()
}

impl App {
    fn inlay_key(&self, doc: DocId) -> Option<Key> {
        let manager = self.lsp.manager()?;
        let server = manager.server_of(doc)?;
        match server.capabilities.as_ref()?.inlay_hint_provider.as_ref()? {
            OneOf::Left(false) => return None,
            OneOf::Left(true) | OneOf::Right(_) => {}
        }
        // Not before `didOpen`.
        manager.target(doc)?;
        Some(Key {
            doc,
            revision: self.ws.get(doc)?.revision(),
            server: (server.id, server.process),
            refresh: self.inlay_hints.refresh,
        })
    }

    /// After every message: asks for the hints of the documents on screen,
    /// if something changed.
    pub(crate) fn sync_inlay_hints(&mut self) -> Task<Message> {
        if !self.settings.config.editor.inlay_hints || self.inlay_hints.hidden {
            self.inlay_hints.docs.clear();
            return Task::none();
        }
        let ws = &self.ws;
        self.inlay_hints.docs.retain(|id, _| ws.get(*id).is_some());
        let mut tasks = Vec::new();
        for id in self.ws.visible() {
            let Some(key) = self.inlay_key(id) else {
                // Its server is gone.
                self.inlay_hints.docs.remove(&id);
                continue;
            };
            let doc = self.inlay_hints.docs.entry(id).or_default();
            if doc.asked == Some(key) {
                continue;
            }
            let edited = doc.asked.is_some_and(|a| a.revision != key.revision);
            doc.asked = Some(key);
            if let Some((server, request)) = doc.pending.take() {
                self.lsp.cancel(server, request);
            }
            tasks.push(if edited {
                self.ask_inlay_hints_later(key)
            } else {
                self.ask_inlay_hints(key)
            });
        }
        Task::batch(tasks)
    }

    fn ask_inlay_hints_later(&self, key: Key) -> Task<Message> {
        self.lsp.manager().map_or_else(Task::none, |manager| {
            Task::perform(manager.sleep(DELAY), move |()| {
                Message::InlayHints(Msg::Due(key))
            })
        })
    }

    fn ask_inlay_hints(&mut self, key: Key) -> Task<Message> {
        let Some(doc) = self.inlay_hints.docs.get_mut(&key.doc) else {
            return Task::none();
        };
        let manager = self.lsp.manager().filter(|_| doc.asked == Some(key));
        let request = manager.and_then(|m| {
            let target = m.target(key.doc)?;
            let text = m.versions(key.doc)?.0.text()?;
            let end = to_lsp(text, text.len_chars(), target.encoding);
            Some(target.client.request::<InlayHintRequest>(InlayHintParams {
                text_document: TextDocumentIdentifier { uri: target.uri },
                range: Range::new(Position::new(0, 0), end),
                work_done_progress_params: Default::default(),
            }))
        });
        let Some((id, result)) = request else {
            return Task::none();
        };
        doc.pending = Some((key.server.0, id));
        Task::perform(result, move |r| {
            Message::InlayHints(Msg::Response(key, Box::new(r)))
        })
    }

    pub(crate) fn inlay_hints_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Due(key) => self.ask_inlay_hints(key),
            Msg::Response(key, result) => {
                let doc = self.inlay_hints.docs.get_mut(&key.doc);
                // An answer about another text: the next is on its way.
                let Some(doc) = doc.filter(|d| d.asked == Some(key)) else {
                    return Task::none();
                };
                doc.pending = None;
                let (Some(text_now), Some((_, encoding))) = (
                    self.ws
                        .get(key.doc)
                        .filter(|d| d.revision() == key.revision),
                    self.lsp.manager().and_then(|m| m.versions(key.doc)),
                ) else {
                    return Task::none();
                };
                let hints = match *result {
                    Ok(hints) => hints.unwrap_or_default(),
                    Err(editor_lsp::Error::Response(e))
                        if matches!(e.code, CONTENT_MODIFIED | SERVER_CANCELLED) =>
                    {
                        return self.ask_inlay_hints_later(key);
                    }
                    Err(e) => {
                        tracing::warn!("inlay hint: {e}");
                        return Task::none();
                    }
                };
                let hints = hints.iter().map(|h| Hint {
                    pos: from_lsp(text_now.rope(), h.position, encoding),
                    leads: h.kind == Some(InlayHintKind::PARAMETER),
                    text: text(h),
                });
                doc.hints = Arc::new(sorted(hints.collect()));
                Task::none()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use editor_core::Command;
    use editor_core::ropey::Rope;

    use super::*;
    use crate::code_action::tests::{use_fake_server, wait};
    use crate::ui_test::{TempDir, Ui};

    #[test]
    fn hints_stay_with_their_text() {
        // "let a = f(b);" with a type after `a` and a name before `b`.
        let rope = Rope::from_str("let a = f(b);");
        let hint = |pos, leads| Hint {
            pos,
            leads,
            text: "x".into(),
        };
        let (ty, name) = (hint(5, false), hint(10, true));
        let edit = |from, to, text: &str| Transaction::replace(&rope, [(from, to, text.into())]);
        // Typed at the end of the name, and at the start of the argument.
        assert_eq!(moved(&edit(5, 5, "bc"), &ty), Some(7));
        assert_eq!(moved(&edit(10, 10, "bc"), &name), Some(10));
        // A new line after the name.
        assert_eq!(moved(&edit(5, 5, "\n"), &ty), Some(5));
        // Before, after, around.
        assert_eq!(moved(&edit(0, 4, ""), &ty), Some(1));
        assert_eq!(moved(&edit(8, 9, "g"), &ty), Some(5));
        assert_eq!(moved(&edit(4, 8, ""), &ty), None);
        assert_eq!(moved(&edit(4, 8, ""), &name), Some(6));
    }

    #[test]
    fn labels_fit_in_the_line() {
        let hint = |label: InlayHintLabel, padding| InlayHint {
            position: Position::default(),
            label,
            kind: None,
            text_edits: None,
            tooltip: None,
            padding_left: Some(padding),
            padding_right: None,
            data: None,
        };
        assert_eq!(&*text(&hint("a\nb".to_owned().into(), true)), " a b");
        let long = text(&hint("è".repeat(41).into(), false));
        assert_eq!(long.chars().count(), 41);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn hints_are_drawn_between_the_text_and_never_edited() {
        let dir = TempDir::new("inlay");
        let code = "let nome = esempio(uno);\nfine\n";
        let file = dir.write("a.toml", code);
        let mut ws = editor_core::Workspace::new(&dir.0);
        ws.open(&file).unwrap();
        let mut ui = Ui::new(ws);
        let doc = ui.app.ws.active_id();
        let events = &mut use_fake_server(&mut ui);
        let hints = |app: &App| -> Vec<(usize, String)> {
            let hints = app.inlay_hints.of(doc);
            hints.iter().map(|h| (h.pos, h.text.to_string())).collect()
        };
        wait(&mut ui, events, "hint", |app| !hints(app).is_empty());
        let both = [(8, ": tipo".to_owned()), (19, "primo: ".to_owned())];
        assert_eq!(hints(&ui.app), both);
        ui.frame();
        ui.shot("inlay");

        // A click on a hint goes beside it, one after it to the right char.
        let bounds = ui.bounds(crate::widget::EDITOR_ID);
        let (_, line_height) = crate::widget::gutter_size();
        let cell = {
            let mut fonts = crate::widget::lock_fonts();
            crate::widget::layout::TextStyle::new(fonts.raw(), &Default::default()).char_width
        };
        // The text starts half a cell after the gutter (7.5).
        let click = |ui: &mut Ui, column: f32| {
            let x = bounds.x + (8.0 + column) * cell;
            ui.click(x, bounds.y + line_height / 2.0);
            // Not a double click with the next one.
            std::thread::sleep(Duration::from_millis(350));
            ui.app.primary().head
        };
        assert_eq!(click(&mut ui, 4.0), 4);
        assert_eq!(click(&mut ui, 11.0), 8);
        assert_eq!(click(&mut ui, 11.0 + 6.0), 11);
        assert_eq!(click(&mut ui, 21.0 + 6.0 + 7.0), 21);

        // Typing: the hints follow at once, and the file has only the text.
        ui.app.execute(Command::SetCursor {
            pos: 8,
            extend: false,
        });
        ui.type_text("x");
        assert_eq!(hints(&ui.app)[0].0, 9);
        assert_eq!(ui.app.doc().rope(), "let nomex = esempio(uno);\nfine\n");
        // Asked again when the text is still.
        ui.app.execute(Command::SetCursor {
            pos: 26,
            extend: false,
        });
        ui.type_text("let b ");
        wait(&mut ui, events, "altri hint", |app| hints(app).len() == 3);

        // The command hides them, and shows them again.
        let toggle = Message::Menu(crate::menu::Msg::Pick(
            crate::commands::Cmd::ToggleInlayHints,
        ));
        ui.send(toggle.clone());
        assert!(hints(&ui.app).is_empty());
        ui.send(toggle);
        wait(&mut ui, events, "di nuovo", |app| hints(app).len() == 3);
        ui.app.settings.config.editor.inlay_hints = false;
        ui.send(Message::Fs(Vec::new()));
        assert!(hints(&ui.app).is_empty());
    }

    /// With the real rust-analyzer, on 12,000 lines.
    #[test]
    #[ignore = "vuole rust-analyzer e i sorgenti di std"]
    fn rust_analyzer_gives_types_and_parameters() {
        let dir = TempDir::new("inlay-rust");
        dir.write(
            "Cargo.toml",
            "[package]\nname = \"prova\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        let mut code = "fn main() {\n    let v = somma(1, 2);\n}\n\n\
                        fn somma(primo: u8, secondo: u8) -> u8 {\n    primo + secondo\n}\n"
            .to_owned();
        for i in 0..1500 {
            code += &format!(
                "\nfn f{i}() -> Vec<u8> {{\n    let a = somma(3, 4);\n    let b = vec![a, 2];\n    \
                 let c = b.iter().map(|x| x + 1);\n    c.collect()\n}}\n"
            );
        }
        let file = dir.write("src/main.rs", &code);
        let mut ws = editor_core::Workspace::new(&dir.0);
        ws.open(&file).unwrap();
        let mut ui = Ui::new(ws);
        let doc = ui.app.ws.active_id();
        let events = &mut ui.app.lsp.take_events().unwrap();
        let v = code.find('v').unwrap() + 1;
        // Until it has read std a type may be missing, or `{unknown}`.
        let start = std::time::Instant::now();
        let last = code.rfind("c = b").unwrap() + 1;
        wait(&mut ui, events, "hint", |app| {
            let hints = app.inlay_hints.of(doc);
            let at = |pos| hints.iter().find(|h| h.pos == pos).map(|h| &*h.text);
            at(v) == Some(": u8") && at(last).is_some_and(|t| t.contains("Iterator"))
        });
        let n = ui.app.inlay_hints.of(doc).len();
        eprintln!("{n} hint in {:?}", start.elapsed());
        assert!(n > 5000);
        ui.shot("inlay-rust");
        ui.app.execute(Command::SetCursor {
            pos: v,
            extend: false,
        });
        let asked = std::time::Instant::now();
        ui.type_text("w");
        eprintln!("un tasto: {:?}", asked.elapsed());
        // Moved with the text; then the ones of the new answer.
        let moved = ui.app.inlay_hints.of(doc);
        assert!(moved.iter().any(|h| h.pos == v + 1));
        wait(&mut ui, events, "di nuovo", |app| {
            let hints = app.inlay_hints.of(doc);
            !Arc::ptr_eq(&hints, &moved) && hints.iter().any(|h| h.pos == v + 1)
        });
        eprintln!("dopo il tasto: {:?}", asked.elapsed());
    }
}
