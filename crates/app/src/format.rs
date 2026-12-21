//! Formattazione del documento (Shift+Alt+F), delle righe selezionate (Ctrl+K
//! Ctrl+F) e quello che si fa prima di salvare: correzioni sicure
//! (`source.fixAll`), import (`source.organizeImports`), formattazione, una
//! richiesta alla volta perché ognuna lavora sul testo lasciato dalla
//! precedente.
//!
//! Le modifiche del server diventano una sola transazione, ridotta al minimo
//! con un diff (`editor_core::diff`): così i cursori e le selezioni restano
//! dove erano quando il testo intorno non cambia. Una risposta arrivata
//! dopo un'altra modifica del documento viene scartata.

use std::collections::HashMap;
use std::time::Duration;

use editor_core::indent::Indent;
use editor_core::{DocId, diff};
use editor_lsp::lsp_types::request::{
    CodeActionRequest, CodeActionResolveRequest, Formatting, RangeFormatting,
};
use editor_lsp::lsp_types::{
    self as lsp, CodeActionContext, CodeActionKind, CodeActionOrCommand, CodeActionParams,
    CodeActionProviderCapability, CodeActionTriggerKind, DocumentFormattingParams,
    DocumentRangeFormattingParams, FormattingOptions, OneOf, ServerCapabilities,
    TextDocumentIdentifier, TextEdit, WorkspaceEdit,
};
use editor_lsp::position::to_lsp;
use iced::Task;

use crate::diagnostics::Severity;
use crate::workspace_edit::{Basis, only_changes};
use crate::{App, Message};

/// Every step before a save waits at most this long, then the document is
/// saved as it is.
const SAVE_TIMEOUT: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    Fix,
    /// typescript-language-server only sorts when it organizes: this is what
    /// removes, there.
    UnusedImports,
    Imports,
    Format,
    /// Only these lines (the last one included).
    Lines(usize, usize),
}

/// What comes before a save, in order: the fixes may need imports or leave
/// some unused, and what they write is then formatted.
const BEFORE_SAVE: [What; 4] = [What::Fix, What::UnusedImports, What::Imports, What::Format];

impl What {
    /// The kind of code action to ask for.
    fn kind(self) -> Option<CodeActionKind> {
        match self {
            Self::Fix => Some(CodeActionKind::SOURCE_FIX_ALL),
            Self::UnusedImports => Some(CodeActionKind::new("source.removeUnusedImports")),
            Self::Imports => Some(CodeActionKind::SOURCE_ORGANIZE_IMPORTS),
            Self::Format | Self::Lines(..) => None,
        }
    }

    fn words(self) -> &'static str {
        match self {
            Self::Fix => "Correzioni al salvataggio",
            Self::UnusedImports | Self::Imports => "Import al salvataggio",
            Self::Format | Self::Lines(..) => "Formattazione",
        }
    }
}

/// A formatting request waiting for its answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pending {
    generation: u64,
    doc: DocId,
    what: What,
    /// The answer applies only to this text.
    revision: u64,
    /// The version the server formats.
    version: i32,
    /// Save once the edits are applied (or the request failed).
    save: bool,
}

/// The requests waiting, at most one per document: a save that waits for one
/// must not be lost because another document is saved meanwhile.
#[derive(Debug, Default)]
pub struct Waiting(HashMap<DocId, Pending>);

impl Waiting {
    /// `pending` replaces an older request of its document, whose save (if
    /// any) passes to it.
    fn add(&mut self, mut pending: Pending) -> Pending {
        pending.save |= self.0.get(&pending.doc).is_some_and(|old| old.save);
        self.0.insert(pending.doc, pending);
        pending
    }

    /// Whether `pending` is still the one awaited; from now on it is not.
    fn take(&mut self, pending: Pending) -> bool {
        let current = self.0.get(&pending.doc) == Some(&pending);
        if current {
            self.0.remove(&pending.doc);
        }
        current
    }
}

/// What the server answered.
#[derive(Debug, Clone)]
pub enum Answer {
    Text(Vec<TextEdit>),
    /// The edit of a code action; `None`: nothing to do.
    Action(Option<WorkspaceEdit>),
}

/// `None`: no answer within [`SAVE_TIMEOUT`].
pub type FormatResult = Option<Result<Answer, editor_lsp::Error>>;

/// `kind`, or one inside it (`source.fixAll.ts`).
fn is_kind(kind: &CodeActionKind, wanted: &CodeActionKind) -> bool {
    let rest = kind.as_str().strip_prefix(wanted.as_str());
    rest.is_some_and(|r| r.is_empty() || r.starts_with('.'))
}

/// Whether the server may have actions of `kind`, and whether they come
/// without their edit.
fn gives_actions(c: &ServerCapabilities, kind: &CodeActionKind) -> Option<bool> {
    match c.code_action_provider.as_ref()? {
        CodeActionProviderCapability::Simple(yes) => yes.then_some(false),
        CodeActionProviderCapability::Options(o) => {
            let kinds = o.code_action_kinds.as_ref();
            // `source` alone may be any of them.
            let has = kinds.is_none_or(|k| k.iter().any(|k| is_kind(k, kind) || is_kind(kind, k)));
            has.then_some(o.resolve_provider == Some(true))
        }
    }
}

fn can<T>(provider: Option<&OneOf<bool, T>>) -> bool {
    provider.is_some_and(|p| !matches!(p, OneOf::Left(false)))
}

impl App {
    /// Shift+Alt+F on the active document.
    pub(crate) fn format(&mut self) -> Task<Message> {
        self.format_what(What::Format)
    }

    /// Ctrl+K Ctrl+F: the lines of the selection, or that of the cursor.
    pub(crate) fn format_selection(&mut self) -> Task<Message> {
        let (rope, range) = (self.doc().rope(), self.primary());
        let first = rope.char_to_line(range.from());
        let mut last = rope.char_to_line(range.to());
        // Up to the start of a line: that one is not selected.
        if last > first && rope.line_to_char(last) == range.to() {
            last -= 1;
        }
        self.format_what(What::Lines(first, last))
    }

    fn format_what(&mut self, what: What) -> Task<Message> {
        let doc = self.ws.active_id();
        if !self.can_do(doc, what) {
            self.notice = Some("Formattazione non disponibile per questo file".into());
            return Task::none();
        }
        self.request_format(doc, what, false)
    }

    /// Ctrl+S: first what the configuration wants and the server can do,
    /// then the save. `None`: save at once.
    pub(crate) fn before_save(&mut self, doc: DocId) -> Option<Task<Message>> {
        self.next_before_save(doc, &BEFORE_SAVE)
    }

    fn next_before_save(&mut self, doc: DocId, steps: &[What]) -> Option<Task<Message>> {
        let name = crate::doc_language(self.ws.get(doc)?)?.name;
        let config = &self.settings.config;
        let what = steps.iter().copied().find(|what| {
            let wanted = match what {
                What::Fix => config.fix_on_save(name),
                What::UnusedImports | What::Imports => config.organize_imports_on_save(name),
                What::Format | What::Lines(..) => config.format_on_save(name),
            };
            wanted && self.can_do(doc, *what)
        })?;
        Some(self.request_format(doc, what, true))
    }

    fn can_do(&self, doc: DocId, what: What) -> bool {
        let Some(manager) = self.lsp.manager() else {
            return false;
        };
        let server = manager.target(doc).and(manager.server_of(doc));
        let Some(c) = server.and_then(|s| s.capabilities.as_ref()) else {
            return false;
        };
        match what.kind() {
            // Not a kind of the protocol: only if the server names it. And in
            // a text with errors an import may only seem unused.
            Some(kind) if what == What::UnusedImports => {
                let named = match c.code_action_provider.as_ref() {
                    Some(CodeActionProviderCapability::Options(o)) => o.code_action_kinds.as_ref(),
                    _ => None,
                };
                let mut diagnostics = self.diagnostics.of(doc).iter();
                named.is_some_and(|k| k.iter().any(|k| is_kind(k, &kind)))
                    && !diagnostics.any(|d| d.severity == Severity::Error)
            }
            Some(kind) => gives_actions(c, &kind).is_some(),
            None => {
                can(c.document_formatting_provider.as_ref())
                    || (matches!(what, What::Lines(..))
                        && can(c.document_range_formatting_provider.as_ref()))
            }
        }
    }

    fn request_format(&mut self, doc: DocId, what: What, save: bool) -> Task<Message> {
        // The server must have the latest text.
        let flush = self.sync_docs();
        let Some((revision, options)) = self.ws.get(doc).map(|d| {
            // The document's indentation (`.editorconfig` or its text).
            let settings = d.settings();
            let (tab_size, insert_spaces) = match settings.indent {
                Indent::Spaces(n) => (n, true),
                Indent::Tabs => (settings.tab_width, false),
            };
            let options = FormattingOptions {
                tab_size,
                insert_spaces,
                trim_trailing_whitespace: settings.trim_trailing_whitespace,
                insert_final_newline: settings.insert_final_newline,
                ..Default::default()
            };
            (d.revision(), options)
        }) else {
            return flush;
        };
        let Some(manager) = self.lsp.manager() else {
            return flush;
        };
        let Some((target, server)) = manager.target(doc).zip(manager.server_of(doc)) else {
            return flush;
        };
        let text = manager.versions(doc).and_then(|(v, _)| v.text());
        let Some((text, capabilities)) = text.zip(server.capabilities.as_ref()) else {
            return flush;
        };
        let text_document = TextDocumentIdentifier {
            uri: target.uri.clone(),
        };
        let range = |from, to| {
            lsp::Range::new(
                to_lsp(text, from, target.encoding),
                to_lsp(text, to, target.encoding),
            )
        };
        let answer = match what {
            What::Fix | What::UnusedImports | What::Imports => {
                let kind = what.kind().unwrap_or(CodeActionKind::EMPTY);
                let resolves = gives_actions(capabilities, &kind) == Some(true);
                let diagnostics = self.diagnostics.of(doc).iter();
                let diagnostics = diagnostics
                    .filter(|d| d.server == server.id)
                    .map(|d| lsp::Diagnostic {
                        range: range(d.start, d.end),
                        ..d.raw.clone()
                    })
                    .collect();
                let (_, actions) = target
                    .client
                    .request::<CodeActionRequest>(CodeActionParams {
                        text_document,
                        range: range(0, text.len_chars()),
                        context: CodeActionContext {
                            diagnostics,
                            only: Some(vec![kind.clone()]),
                            trigger_kind: Some(CodeActionTriggerKind::AUTOMATIC),
                        },
                        work_done_progress_params: Default::default(),
                        partial_result_params: Default::default(),
                    });
                let client = target.client.clone();
                boxed(async move {
                    let actions = actions.await?.unwrap_or_default().into_iter();
                    let action = actions.into_iter().find_map(|a| match a {
                        CodeActionOrCommand::CodeAction(a) if a.disabled.is_none() => a
                            .kind
                            .as_ref()
                            .is_some_and(|k| is_kind(k, &kind))
                            .then_some(a),
                        _ => None,
                    });
                    let edit = match action {
                        Some(a) if a.edit.is_none() && resolves => {
                            client.request::<CodeActionResolveRequest>(a).1.await?.edit
                        }
                        action => action.and_then(|a| a.edit),
                    };
                    Ok(Answer::Action(edit))
                })
            }
            What::Lines(first, last)
                if can(capabilities.document_range_formatting_provider.as_ref()) =>
            {
                let end = match last + 1 {
                    next if next < text.len_lines() => text.line_to_char(next) - 1,
                    _ => text.len_chars(),
                };
                let (_, edits) =
                    target
                        .client
                        .request::<RangeFormatting>(DocumentRangeFormattingParams {
                            text_document,
                            range: range(text.line_to_char(first), end),
                            options,
                            work_done_progress_params: Default::default(),
                        });
                boxed(async move { Ok(Answer::Text(edits.await?.unwrap_or_default())) })
            }
            What::Format | What::Lines(..) => {
                let (_, edits) = target
                    .client
                    .request::<Formatting>(DocumentFormattingParams {
                        text_document,
                        options,
                        work_done_progress_params: Default::default(),
                    });
                boxed(async move { Ok(Answer::Text(edits.await?.unwrap_or_default())) })
            }
        };
        let version = target.version;
        let result = if save {
            boxed(manager.timeout(SAVE_TIMEOUT, answer))
        } else {
            boxed(async move { Some(answer.await) })
        };
        self.generation += 1;
        let pending = self.formatting.add(Pending {
            generation: self.generation,
            doc,
            what,
            revision,
            version,
            save,
        });
        let request = Task::perform(result, move |r| Message::Formatted(pending, Box::new(r)));
        Task::batch([flush, request])
    }

    pub(crate) fn formatted(&mut self, pending: Pending, result: FormatResult) -> Task<Message> {
        if !self.formatting.take(pending) {
            return Task::none();
        }
        let words = pending.what.words();
        let answered = result.is_some();
        match result {
            Some(Ok(Answer::Text(edits))) => self.apply_format(pending, edits),
            Some(Ok(Answer::Action(edit))) => {
                if let Some(Err(e)) = edit.map(|e| self.apply_before_save(pending, e)) {
                    self.notice = Some(format!("{words}: {e}"));
                }
            }
            Some(Err(e)) => self.notice = Some(format!("{words}: {e}")),
            None => self.notice = Some(format!("{words}: il server non ha risposto")),
        }
        if !pending.save {
            return Task::none();
        }
        // A server that does not answer is not asked again.
        let done = BEFORE_SAVE.iter().position(|w| *w == pending.what);
        let left = done.filter(|_| answered).map(|i| &BEFORE_SAVE[i + 1..]);
        match self.next_before_save(pending.doc, left.unwrap_or_default()) {
            Some(next) => next,
            None => self.save_now(pending.doc, false),
        }
    }

    /// The edit of a code action: of this document only, the one being saved.
    fn apply_before_save(&mut self, pending: Pending, edit: WorkspaceEdit) -> Result<(), String> {
        let Some(doc) = self.ws.get(pending.doc) else {
            return Ok(());
        };
        if doc.revision() != pending.revision {
            return Ok(());
        }
        if !doc.buffer().path().is_some_and(|p| only_changes(&edit, p)) {
            return Err("il server vuole cambiare altri file".into());
        }
        let encoding = self.lsp.manager().and_then(|m| m.server_of(pending.doc));
        let basis = Basis {
            encoding: encoding.map(|s| s.encoding).unwrap_or_default(),
            versions: [(pending.doc, pending.version)].into(),
        };
        self.apply_workspace_edit(&basis, edit).map(|_| ())
    }

    fn apply_format(&mut self, pending: Pending, edits: Vec<TextEdit>) {
        let Some(doc) = self.ws.get(pending.doc) else {
            return;
        };
        if doc.revision() != pending.revision {
            return;
        }
        let Some((versions, encoding)) = self.lsp.manager().and_then(|m| m.versions(pending.doc))
        else {
            return;
        };
        let mut ranges = Vec::with_capacity(edits.len());
        for edit in edits {
            let Some((from, to)) = versions.map_range(Some(pending.version), edit.range, encoding)
            else {
                return;
            };
            ranges.push((from, to, edit.new_text.replace("\r\n", "\n")));
        }
        ranges.sort_by_key(|&(from, to, _)| (from, to));
        let ranges = match pending.what {
            // The server may have formatted all of it.
            What::Lines(first, last) => diff::minimize_lines(doc.rope(), ranges, first, last),
            _ => diff::minimize(doc.rope(), ranges),
        };
        if ranges.is_empty() {
            return;
        }
        if let Some(doc) = self.ws.get_mut(pending.doc) {
            doc.replace(ranges, std::time::Instant::now());
        }
    }
}

/// Boxes a future so both branches have one type.
fn boxed<T>(
    future: impl Future<Output = T> + Send + 'static,
) -> std::pin::Pin<Box<dyn Future<Output = T> + Send>> {
    Box::pin(future)
}

#[cfg(test)]
mod tests {
    use editor_core::Workspace;

    use editor_core::Command;
    use iced::keyboard::{Modifiers, key::Named};

    use super::*;
    use crate::code_action::tests::{Events, use_fake_server, wait};
    use crate::ui_test::{TempDir, Ui};

    fn pending(generation: u64, doc: DocId, save: bool) -> Pending {
        Pending {
            generation,
            doc,
            what: What::Format,
            revision: 0,
            version: 0,
            save,
        }
    }

    #[test]
    fn every_document_waiting_is_saved() {
        let dir = TempDir::new("format-two");
        let paths = [dir.write("a.txt", "a\n"), dir.write("b.txt", "b\n")];
        let mut ws = Workspace::new(&dir.0);
        let ids = [&paths[0], &paths[1]].map(|p| ws.open(p).unwrap());
        let mut ui = Ui::new(ws);
        for id in ids {
            ui.app.ws.activate(id);
            ui.type_text("x");
        }
        // Saved one after the other, before the server answers.
        let a = ui.app.formatting.add(pending(1, ids[0], true));
        let b = ui.app.formatting.add(pending(2, ids[1], true));
        // Formatted again by hand: the save passes to the new request.
        let again = ui.app.formatting.add(pending(3, ids[0], false));
        ui.send(Message::Formatted(a, Box::new(None)));
        assert_eq!(std::fs::read_to_string(&paths[0]).unwrap(), "a\n");
        ui.send(Message::Formatted(b, Box::new(None)));
        ui.send(Message::Formatted(again, Box::new(None)));
        for (path, text) in paths.iter().zip(["xa\n", "xb\n"]) {
            assert_eq!(std::fs::read_to_string(path).unwrap(), text);
        }
    }

    /// A TOML file with the fake server, already started.
    fn with_server(name: &str, text: &str) -> (TempDir, Ui, Events) {
        let dir = TempDir::new(name);
        let mut ws = Workspace::new(&dir.0);
        ws.open(dir.write("a.toml", text)).unwrap();
        let mut ui = Ui::new(ws);
        let doc = ui.app.ws.active_id();
        let mut events = use_fake_server(&mut ui);
        wait(&mut ui, &mut events, "server", |app| {
            app.can_do(doc, What::Format)
        });
        (dir, ui, events)
    }

    #[test]
    fn only_the_selected_lines_are_formatted() {
        let (_dir, mut ui, mut events) = with_server("format-lines", "\ta\n\tb  \n\tc\n");
        // From the second line to the start of the third.
        let (first, last) = (3, 8);
        for (pos, extend) in [(first, false), (last, true)] {
            ui.app.execute(Command::SetCursor { pos, extend });
        }
        ui.chord("k", Modifiers::COMMAND);
        ui.chord("f", Modifiers::COMMAND);
        wait(&mut ui, &mut events, "formattato", |app| {
            app.doc().rope() == "\ta\n    b\n\tc\n"
        });
        ui.app.execute(Command::Undo);
        assert_eq!(ui.app.doc().rope(), "\ta\n\tb  \n\tc\n");
    }

    #[test]
    fn a_save_fixes_sorts_the_imports_and_formats() {
        let text = "import b\nimport a\n\tteh\n";
        let (dir, mut ui, mut events) = with_server("before-save", text);
        let file = dir.0.join("a.toml");
        let read = || std::fs::read_to_string(&file).unwrap();
        ui.app.execute(Command::Paste("import c\n".into()));
        // Only what is asked for.
        ui.app.settings.config.editor.organize_imports_on_save = true;
        ui.chord("s", Modifiers::COMMAND);
        wait(&mut ui, &mut events, "import", |app| {
            !app.doc().is_modified()
        });
        assert_eq!(read(), "import a\nimport b\nimport c\n\tteh\n");
        ui.app.settings.config.editor.fix_on_save = true;
        ui.app.settings.config.editor.format_on_save = Some(true);
        ui.type_text(" ");
        ui.key(Named::Backspace, Modifiers::empty());
        ui.chord("s", Modifiers::COMMAND);
        wait(&mut ui, &mut events, "tutto", |app| {
            !app.doc().is_modified() && app.doc().rope() != "import a\nimport b\nimport c\n\tteh\n"
        });
        assert_eq!(read(), "import a\nimport b\nimport c\n    the\n");
        assert!(ui.app.notice.is_none(), "{:?}", ui.app.notice);
    }

    /// The imports of a real project, with the server the editor installs.
    #[test]
    #[ignore = "vuole typescript-language-server, e un typescript con tsserver in KRUSTY_TYPESCRIPT"]
    #[cfg(unix)]
    fn typescript_organizes_imports_on_save() {
        let dir = TempDir::new("ts-imports");
        let typescript = std::env::var("KRUSTY_TYPESCRIPT").unwrap();
        std::fs::create_dir_all(dir.0.join("node_modules")).unwrap();
        std::os::unix::fs::symlink(typescript, dir.0.join("node_modules/typescript")).unwrap();
        dir.write("tsconfig.json", "{}\n");
        dir.write(
            ".krustycode/config.toml",
            "[editor]\norganize_imports_on_save = true\n",
        );
        dir.write("b.ts", "export const uno = 1, due = 2, tre = 3;\n");
        let code = "import { uno, tre, due } from './b';\n\nconsole.log(due, uno);\n";
        let file = dir.write("a.ts", code);
        let mut ws = Workspace::new(&dir.0);
        ws.open(&file).unwrap();
        let mut ui = Ui::new(ws);
        let doc = ui.app.ws.active_id();
        let events = &mut ui.app.lsp.take_events().unwrap();
        ui.app.load_settings();
        ui.send(Message::Fs(Vec::new()));
        wait(&mut ui, events, "server", |app| {
            app.can_do(doc, What::Imports)
        });
        // The first question waits for the project: saves until it is done.
        for _ in 0..10 {
            ui.type_text(" ");
            ui.key(Named::Backspace, Modifiers::empty());
            ui.chord("s", Modifiers::COMMAND);
            wait(&mut ui, events, "salvato", |app| {
                app.formatting.0.is_empty()
            });
            if ui.app.doc().rope() != code {
                break;
            }
        }
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(
            text,
            "import { due, uno } from './b';\n\nconsole.log(due, uno);\n"
        );
    }
}
