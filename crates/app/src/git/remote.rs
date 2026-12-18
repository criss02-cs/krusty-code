//! Commit, push e pull dalla vista GIT. Li fa il programma `git` in un thread
//! (`editor_git::commit`/`push`/`pull`); stato e commit si rileggono quando
//! arriva l'esito, e poi con il watcher.

use std::ffi::OsString;

use iced::widget::{Id, column, container, row, space};
use iced::{Alignment, Element, Length, Task};

use super::{Git, Msg, background};
use crate::file_tree::{self, Mode};
use crate::modal::Modal;
use crate::theme::{AppTheme, color};
use crate::ui::{self, GRID, Icon, Kind};
use crate::{App, Message};

/// The field of the commit message.
pub const MESSAGE_ID: Id = Id::new("commit-message");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Commit,
    Push,
    Pull,
}

impl Op {
    fn running(self) -> &'static str {
        match self {
            Op::Commit => "Commit in corso…",
            Op::Push => "Push in corso…",
            Op::Pull => "Pull in corso…",
        }
    }

    fn failed(self) -> &'static str {
        match self {
            Op::Commit => "Commit non riuscito",
            Op::Push => "Push non riuscito",
            Op::Pull => "Pull non riuscito",
        }
    }
}

impl Git {
    /// Above the changed files: the message, Commit, push and pull.
    pub(super) fn commit_box(&self, theme: &AppTheme) -> Element<'_, Msg> {
        let idle = self.busy.is_none();
        let mut field = ui::field("Messaggio del commit", &self.message, theme).id(MESSAGE_ID);
        if idle {
            field = field.on_input(Msg::Message).on_submit(Msg::Run(Op::Commit));
        }
        let can_commit = idle && !self.message.trim().is_empty() && !self.files().is_empty();
        let commit = ui::action("Commit", Kind::Primary, theme)
            .padding([GRID, 3.0 * GRID])
            .on_press_maybe(can_commit.then_some(Msg::Run(Op::Commit)));
        let remote = |icon, op, words| {
            ui::tip(
                ui::small_icon_button(icon, false, theme)
                    .on_press_maybe(idle.then_some(Msg::Run(op))),
                words,
                iced::widget::tooltip::Position::Bottom,
                theme,
            )
        };
        let state: Element<'_, Msg> = match self.busy {
            Some(op) => ui::small(op.running()).color(color(theme.ui.muted)).into(),
            None => space().into(),
        };
        let buttons = row![
            commit,
            state,
            space().width(Length::Fill),
            remote(
                Icon::ArrowDown,
                Op::Pull,
                "Pull: prende i commit del remoto"
            ),
            remote(Icon::ArrowUp, Op::Push, "Push: manda i commit al remoto"),
        ]
        .spacing(2.0 * GRID)
        .align_y(Alignment::Center);
        container(column![field, buttons].spacing(2.0 * GRID))
            .padding([2.0 * GRID, 0.5 * GRID])
            .into()
    }
}

impl App {
    /// The commands: the GIT view, and for a commit without message its field.
    pub(crate) fn git_command(&mut self, op: Op) -> Task<Message> {
        if self.ws.root().is_none() {
            return self.no_folder();
        }
        self.sidebar.visible = true;
        let shown = self.tree_message(file_tree::Msg::Mode(Mode::Git));
        if op == Op::Commit && self.git.message.trim().is_empty() {
            // As a message: the field exists only once the view is rebuilt.
            return Task::batch([shown, Task::done(Message::Git(Msg::FocusMessage))]);
        }
        Task::batch([shown, self.git_run(op)])
    }

    pub(super) fn git_run(&mut self, op: Op) -> Task<Message> {
        let Some(root) = self.ws.root().map(ToOwned::to_owned) else {
            return Task::none();
        };
        if self.git.busy.is_some() {
            return Task::none();
        }
        let path = self
            .lsp
            .manager()
            .and_then(|m| m.path())
            .map(OsString::from);
        let message = self.git.message.clone();
        self.git.busy = Some(op);
        background(
            move || {
                let path = path.as_deref();
                match op {
                    Op::Commit => editor_git::commit(&root, &message, path).map(|done| {
                        let what = if done.all {
                            "tutte le modifiche"
                        } else {
                            "i file in staging"
                        };
                        format!("Commit {}: {what}", done.id)
                    }),
                    Op::Push => editor_git::push(&root, path).map(|()| "Push fatto".to_owned()),
                    Op::Pull => editor_git::pull(&root, path).map(|()| "Pull fatto".to_owned()),
                }
            },
            move |result| Msg::Done(op, result),
        )
    }

    pub(super) fn git_done(&mut self, op: Op, result: Option<Result<String, String>>) {
        self.git.busy = None;
        self.git.commits_changed();
        match result {
            Some(Ok(mut words)) => {
                if op == Op::Commit {
                    self.git.message.clear();
                    let unsaved = self.unsaved_in_folder();
                    if unsaved > 0 {
                        words.push_str(&format!(
                            " ({unsaved} file con modifiche non salvate: è entrato il testo sul disco)"
                        ));
                    }
                }
                self.notice = Some(words);
            }
            Some(Err(details)) => self.show_modal(Modal::Error {
                title: op.failed().to_owned(),
                details,
            }),
            // The thread panicked: already reported.
            None => {}
        }
    }

    /// Open documents of the folder with changes not saved.
    fn unsaved_in_folder(&self) -> usize {
        let Some(root) = self.ws.root() else {
            return 0;
        };
        self.ws
            .modified()
            .into_iter()
            .filter_map(|id| self.ws.get(id))
            .filter(|d| d.buffer().path().is_some_and(|p| p.starts_with(root)))
            .count()
    }
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use editor_core::Workspace;

    use super::*;
    use crate::commands::Cmd;
    use crate::ui_test::{TempDir, Ui};

    fn git(dir: &std::path::Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    /// A repository with its own configuration, not the user's.
    fn repo(dir: &std::path::Path) {
        git(dir, &["init", "-q", "-b", "main"]);
        for (key, value) in [
            ("user.name", "t"),
            ("user.email", "t@example.com"),
            ("core.autocrlf", "false"),
            ("commit.gpgsign", "false"),
        ] {
            git(dir, &["config", key, value]);
        }
    }

    #[test]
    fn a_commit_is_written_and_pushed() {
        let dir = TempDir::new("git-commit");
        let root = dir.0.join("repo");
        std::fs::create_dir_all(&root).unwrap();
        repo(&root);
        std::fs::write(root.join("a.txt"), "uno\n").unwrap();
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-q", "-m", "primo"]);
        let bare = dir.0.join("remoto.git");
        std::fs::create_dir_all(&bare).unwrap();
        git(&bare, &["init", "-q", "--bare", "-b", "main"]);
        // Relative: the temporary folder may be a `\\?\` path, which git reads as a host.
        git(&root, &["remote", "add", "origin", "../remoto.git"]);
        std::fs::write(root.join("a.txt"), "due\n").unwrap();
        std::fs::write(root.join("b.txt"), "nuovo\n").unwrap();

        let mut ui = Ui::new(Workspace::new(&root));
        ui.wait("stato", |app| app.git.change_count() == 2);
        let run = |cmd| Message::Status(crate::status_bar::Msg::Run(cmd));
        // Without a message the command only brings the field, with the focus.
        ui.send(run(Cmd::GitCommit));
        ui.settle();
        assert_eq!(ui.app.sidebar.mode, Mode::Git);
        ui.type_text("secondo");
        assert_eq!(ui.app.git.message, "secondo");
        ui.shot("commit");
        ui.click_on("Commit");
        ui.wait("commit", |app| {
            app.notice
                .as_deref()
                .is_some_and(|n| n.ends_with("tutte le modifiche"))
        });
        assert_eq!(git(&root, &["log", "-1", "--format=%s"]), "secondo");
        assert_eq!(git(&root, &["status", "--porcelain"]), "");
        assert!(ui.app.git.message.is_empty());

        ui.send(run(Cmd::GitPush));
        ui.wait("push", |app| app.git.busy.is_none());
        assert_eq!(ui.app.modal, None);
        assert_eq!(ui.app.notice.as_deref(), Some("Push fatto"));
        assert_eq!(git(&bare, &["log", "-1", "--format=%s", "main"]), "secondo");
        // Nothing to pull from a remote that has no more: still fine.
        ui.send(run(Cmd::GitPull));
        ui.wait("pull", |app| app.notice.as_deref() == Some("Pull fatto"));
        // A failure: what git said, in a modal.
        git(&root, &["remote", "set-url", "origin", "non-esiste"]);
        ui.send(run(Cmd::GitPush));
        ui.wait("errore", |app| {
            matches!(app.modal, Some(Modal::Error { .. }))
        });
    }
}
