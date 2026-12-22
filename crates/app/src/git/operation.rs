//! Un merge o un rebase fermo a metà: in cima alla vista GIT dice cosa manca,
//! con i pulsanti per continuarlo o interromperlo.

use editor_git::{Operation, Proceeded, Status};
use iced::widget::{column, row};
use iced::{Element, Task};

use super::{Git, Msg, Op};
use crate::modal::Modal;
use crate::theme::{AppTheme, color};
use crate::ui::{self, GRID, Kind};
use crate::{App, Message};

impl Git {
    fn operation(&self) -> Option<Operation> {
        self.snapshot.as_ref()?.operation
    }

    /// Nothing when nothing is halfway.
    pub(super) fn operation_box(&self, theme: &AppTheme) -> Option<Element<'_, Msg>> {
        let name = self.operation()?.name();
        let conflicts = self.files().iter();
        let conflicts = conflicts.filter(|f| f.1 == Status::Conflict).count();
        let (words, tint) = match conflicts {
            0 => (format!("In corso: {name}"), theme.diagnostics.warning),
            n => (
                format!("In corso: {name}. File in conflitto: {n}"),
                theme.git.conflict,
            ),
        };
        let idle = self.busy.is_none();
        let button = |words, kind, on: bool, msg| {
            ui::action(words, kind, theme)
                .padding([GRID, 3.0 * GRID])
                .on_press_maybe((idle && on).then_some(msg))
        };
        let buttons = row![
            button("Continua", Kind::Primary, conflicts == 0, Msg::Continue),
            button("Interrompi", Kind::Secondary, true, Msg::Abort),
        ];
        let words = ui::small(words)
            .wrapping(iced::widget::text::Wrapping::Word)
            .color(color(tint));
        Some(
            column![words, buttons.spacing(1.5 * GRID)]
                .spacing(1.5 * GRID)
                .into(),
        )
    }
}

impl App {
    fn operation_or_notice(&mut self) -> Option<Operation> {
        let operation = self.git.operation();
        if operation.is_none() {
            self.notice = Some("Nessun merge o rebase in corso".to_owned());
        }
        operation
    }

    pub(crate) fn continue_operation(&mut self) -> Task<Message> {
        let Some(operation) = self.operation_or_notice() else {
            return Task::none();
        };
        self.git_task(
            Op::Continue,
            move |root, path| {
                let name = operation.name();
                Ok(match editor_git::proceed(root, operation, path)? {
                    Proceeded::Done => format!("Fine del {name}"),
                    Proceeded::Stopped => format!("Il {name} si è fermato di nuovo"),
                })
            },
            |result| Msg::Done(Op::Continue, result),
        )
    }

    /// First a question: the conflicts already resolved are lost.
    pub(crate) fn ask_abort(&mut self) -> Task<Message> {
        if let Some(operation) = self.operation_or_notice() {
            self.show_modal(Modal::ConfirmAbort { operation });
        }
        Task::none()
    }

    pub(crate) fn abort_operation(&mut self, operation: Operation) -> Task<Message> {
        self.git_task(
            Op::Abort,
            move |root, path| {
                editor_git::abort(root, operation, path)?;
                Ok(format!("Interrotto il {}", operation.name()))
            },
            |result| Msg::Done(Op::Abort, result),
        )
    }
}
