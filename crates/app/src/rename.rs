//! Rename (F2): campo in linea sopra il simbolo, precompilato (con
//! `prepareRename` se il server lo supporta), poi `textDocument/rename`.
//!
//! Il `WorkspaceEdit` della risposta si applica come dice `workspace_edit.rs`.

use editor_core::movement::word_at;
use editor_lsp::First;
use editor_lsp::lsp_types::request::{PrepareRenameRequest, Rename as RenameRequest};
use editor_lsp::lsp_types::{
    OneOf, PrepareRenameResponse, RenameParams, ServerCapabilities, WorkspaceEdit,
};
use iced::widget::Id;
use iced::{Element, Task};

use crate::goto::Ticket;
use crate::modal::Modal;
use crate::ui::{self, GRID};
use crate::workspace_edit::{Basis, Summary};
use crate::{App, Message, widget};

pub const INPUT_ID: Id = Id::new("rename");

#[derive(Debug, Clone)]
pub enum Msg {
    Prepared(
        Ticket,
        Box<Result<Option<PrepareRenameResponse>, editor_lsp::Error>>,
    ),
    Input(String),
    Submit,
    Renamed(
        Ticket,
        Box<Result<Option<WorkspaceEdit>, editor_lsp::Error>>,
    ),
}

/// The inline field.
pub struct Field {
    ticket: Ticket,
    /// Where the field is drawn: the start of the symbol.
    anchor: usize,
    /// The position sent with the request.
    pos: usize,
    old: String,
    text: String,
}

/// A rename request waiting for its answer.
pub struct Pending {
    ticket: Ticket,
    basis: Basis,
}

fn renames(c: &ServerCapabilities) -> bool {
    matches!(&c.rename_provider, Some(p) if *p != OneOf::Left(false))
}

fn prepares(c: &ServerCapabilities) -> bool {
    matches!(&c.rename_provider, Some(OneOf::Right(o)) if o.prepare_provider == Some(true))
}

impl App {
    /// F2 on the symbol at the cursor.
    pub(crate) fn start_rename(&mut self) -> Task<Message> {
        let doc = self.ws.active_id();
        let head = self.ws.selection().primary().head;
        self.rename = None;
        let Some(manager) = self.lsp.manager() else {
            return Task::none();
        };
        let able = manager.able(doc, head, renames);
        if able.is_empty() {
            self.notice = Some(t!("Rename is not available for this file").into());
            return Task::none();
        }
        let prepare = able
            .iter()
            .all(|(s, _, _)| s.capabilities.as_ref().is_some_and(prepares));
        let asked = manager.ask::<PrepareRenameRequest>(
            doc,
            head,
            First::Beside,
            prepares,
            &|position| position,
            Option::is_some,
        );
        let Some(asked) = asked.filter(|_| prepare) else {
            let ticket = self.ticket();
            return self.open_rename_field(ticket, head, None);
        };
        let ticket = self.ticket();
        self.rename_prepare = Some(ticket);
        Task::perform(asked.answer, move |r| {
            Message::Rename(Msg::Prepared(ticket, Box::new(r)))
        })
    }

    /// Opens the field on the symbol `range` (chars of the current text),
    /// or on the word at `pos`.
    fn open_rename_field(
        &mut self,
        ticket: Ticket,
        pos: usize,
        symbol: Option<((usize, usize), Option<String>)>,
    ) -> Task<Message> {
        let rope = self.doc().rope();
        let Some(((start, end), placeholder)) =
            symbol.or_else(|| word_at(rope, pos).map(|r| (r, None)))
        else {
            self.notice = Some(t!("Nothing to rename here").into());
            return Task::none();
        };
        let old = placeholder.unwrap_or_else(|| rope.slice(start..end).to_string());
        self.rename = Some(Field {
            ticket,
            anchor: start,
            pos,
            text: old.clone(),
            old,
        });
        Task::batch([
            iced::widget::operation::focus(INPUT_ID),
            iced::widget::operation::select_all(INPUT_ID),
        ])
    }

    /// Closes the field (Esc, click in the editor, another document).
    pub(crate) fn close_rename(&mut self) -> Task<Message> {
        self.rename_prepare = None;
        if self.rename.take().is_some() {
            return iced::widget::operation::focus(widget::EDITOR_ID);
        }
        Task::none()
    }

    pub(crate) fn rename_open(&self) -> bool {
        self.rename.is_some()
    }

    pub(crate) fn rename_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Prepared(ticket, result) => {
                if self.rename_prepare != Some(ticket) {
                    return Task::none();
                }
                self.rename_prepare = None;
                if !self.is_current(ticket) {
                    return Task::none();
                }
                let pos = self.ws.selection().primary().head;
                let response = match *result {
                    Ok(Some(response)) => response,
                    Ok(None) => {
                        self.notice = Some(t!("This item cannot be renamed").into());
                        return Task::none();
                    }
                    Err(e) => {
                        self.notice = Some(tf!("Rename: {e}", e));
                        return Task::none();
                    }
                };
                let doc = ticket.doc;
                let to_chars = |range| {
                    let manager = self.lsp.manager()?;
                    let (versions, encoding) = manager.versions(doc)?;
                    versions.map_range(None, range, encoding)
                };
                let symbol = match response {
                    PrepareRenameResponse::Range(range) => to_chars(range).map(|r| (r, None)),
                    PrepareRenameResponse::RangeWithPlaceholder { range, placeholder } => {
                        to_chars(range).map(|r| (r, Some(placeholder)))
                    }
                    PrepareRenameResponse::DefaultBehavior { .. } => None,
                };
                self.open_rename_field(ticket, pos, symbol)
            }
            Msg::Input(text) => {
                if let Some(field) = &mut self.rename {
                    field.text = text;
                }
                Task::none()
            }
            Msg::Submit => self.submit_rename(),
            Msg::Renamed(ticket, result) => {
                let Some(pending) = self.rename_request.take_if(|p| p.ticket == ticket) else {
                    return Task::none();
                };
                match *result {
                    Ok(Some(edit)) => self.apply_rename(&pending, edit),
                    Ok(None) => self.notice = Some(t!("Rename: no changes").into()),
                    Err(e) => self.notice = Some(tf!("Rename: {e}", e)),
                }
                Task::none()
            }
        }
    }

    fn submit_rename(&mut self) -> Task<Message> {
        let Some(field) = self.rename.take() else {
            return Task::none();
        };
        let focus = iced::widget::operation::focus(widget::EDITOR_ID);
        let new_name = field.text.trim().to_owned();
        if new_name.is_empty() || new_name == field.old || !self.is_current(field.ticket) {
            return focus;
        }
        let Some(manager) = self.lsp.manager() else {
            return focus;
        };
        let asked = manager.ask::<RenameRequest>(
            field.ticket.doc,
            field.pos,
            First::Beside,
            renames,
            &|position| RenameParams {
                text_document_position: position,
                new_name: new_name.clone(),
                work_done_progress_params: Default::default(),
            },
            |edit| {
                edit.as_ref().is_some_and(|e| {
                    e.document_changes.is_some()
                        || e.changes.as_ref().is_some_and(|c| !c.is_empty())
                })
            },
        );
        let Some(asked) = asked else {
            return focus;
        };
        let basis = self.edit_basis(asked.encoding);
        let ticket = self.ticket();
        self.rename_request = Some(Pending { ticket, basis });
        let request = Task::perform(asked.answer, move |r| {
            Message::Rename(Msg::Renamed(ticket, Box::new(r)))
        });
        Task::batch([focus, request])
    }

    fn apply_rename(&mut self, pending: &Pending, edit: WorkspaceEdit) {
        match self.apply_workspace_edit(&pending.basis, edit) {
            Ok(summary) => self.report_rename(&summary),
            Err(e) => {
                self.show_modal(Modal::Error {
                    title: t!("Rename not applied").into(),
                    details: e,
                });
            }
        }
    }

    /// A status message for one open file, otherwise a modal with the list.
    fn report_rename(&mut self, summary: &Summary) {
        match summary.files.as_slice() {
            [] => self.notice = Some(t!("Rename: no changes").into()),
            [file] if !file.opened => {
                self.notice = Some(tf!(
                    "Renamed {n} places in {name}",
                    n = file.edits,
                    name = file.label
                ));
            }
            files => {
                let edits: usize = files.iter().map(|f| f.edits).sum();
                let list: Vec<String> = files
                    .iter()
                    .map(|f| {
                        let note = if f.opened { t!(" (now open)") } else { "" };
                        format!("{}: {}{note}", f.label, f.edits)
                    })
                    .collect();
                self.show_modal(Modal::Info {
                    title: tf!(
                        "Renamed {edits} places in {n} files",
                        edits,
                        n = files.len()
                    ),
                    details: tf!(
                        "{text}\n\nThe changed files are not saved.",
                        text = list.join("\n")
                    ),
                });
            }
        }
    }

    /// The field, anchored at the symbol.
    pub(crate) fn rename_popup(&self) -> Option<widget::Popup<'_, Message>> {
        let field = self
            .rename
            .as_ref()
            .filter(|f| f.ticket.doc == self.ws.active_id())?;
        let input = ui::field(t!("New name"), &field.text, &self.theme)
            .id(INPUT_ID)
            .on_input(|t| Message::Rename(Msg::Input(t)))
            .on_submit(Message::Rename(Msg::Submit))
            .font(ui::MONO);
        let content: Element<'_, Message> = ui::popover(input, &self.theme)
            .width(65.0 * GRID)
            .padding(1.5 * GRID)
            .into();
        Some(widget::Popup {
            anchor: field.anchor,
            reachable: false,
            below: true,
            content,
        })
    }
}

#[cfg(test)]
impl App {
    /// The field, for the screenshots.
    pub(crate) fn rename_for_tests(&mut self, anchor: usize) {
        self.rename = Some(Field {
            ticket: self.ticket(),
            anchor,
            pos: anchor,
            old: "changes".into(),
            text: "changes".into(),
        });
    }
}
