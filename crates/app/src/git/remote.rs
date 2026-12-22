//! Commit, push, pull, fetch e modifiche messe da parte, dalla vista GIT. Li
//! fa il programma `git` in un thread, uno alla volta; stato e commit si
//! rileggono quando arriva l'esito, e poi con il watcher.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use editor_core::DocId;
use editor_git::{CommitFiles, Stash, Status};
use iced::widget::{Id, column, container, row};
use iced::{Alignment, Element, Length, Task};

use super::{Choice, Git, Msg, background};
use crate::file_tree::{self, Mode};
use crate::modal::Modal;
use crate::omnibar::{Item, Target};
use crate::theme::{AppTheme, color};
use crate::ui::{self, GRID, Icon, Kind, PillTone};
use crate::{App, Message};

/// The field of the commit message.
pub const MESSAGE_ID: Id = Id::new("commit-message");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Commit,
    Push,
    Pull,
    Fetch,
    Stash,
    Unstash,
    DropStash,
    Switch,
    /// Renamed or deleted.
    Branch,
    /// A merge or a rebase stopped halfway.
    Continue,
    Abort,
}

impl Op {
    fn running(self) -> &'static str {
        match self {
            Op::Commit => "Commit in corso…",
            Op::Push => "Push in corso…",
            Op::Pull => "Pull in corso…",
            Op::Fetch => "Controllo…",
            Op::Stash | Op::Unstash | Op::DropStash => "Stash in corso…",
            Op::Branch => "Branch…",
            Op::Continue => "Continuo…",
            Op::Abort => "Interrompo…",
            Op::Switch => "Cambio…",
        }
    }

    fn failed(self) -> &'static str {
        match self {
            Op::Commit => "Commit non riuscito",
            Op::Push => "Push non riuscito",
            Op::Pull => "Pull non riuscito",
            Op::Fetch => "Remoto non raggiunto",
            Op::Stash => "Modifiche non messe da parte",
            Op::Unstash => "Modifiche non riprese",
            Op::DropStash => "Modifiche non eliminate",
            Op::Branch => "Branch non modificato",
            Op::Continue => "Impossibile continuare",
            Op::Abort => "Impossibile interrompere",
            Op::Switch => "Impossibile cambiare branch",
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
        let staged = self.staged().len();
        let can_commit = idle
            && !self.message.trim().is_empty()
            && (self.amend.is_some() || self.change_count() > 0);
        let commit = if self.amend.is_some() {
            "Correggi"
        } else {
            "Commit"
        };
        let commit = ui::action(commit, Kind::Primary, theme)
            .padding([GRID, 3.0 * GRID])
            .on_press_maybe(can_commit.then_some(Msg::Run(Op::Commit)));
        let muted = color(theme.ui.muted);
        let (to_push, to_pull) = self
            .snapshot
            .as_ref()
            .and_then(|s| s.away)
            .unwrap_or((0, 0));
        let remote = |icon, op, count: usize, words: String| {
            let button = ui::small_icon_button(icon, count > 0, theme)
                .on_press_maybe(idle.then_some(Msg::Run(op)));
            let count = (count > 0).then(|| ui::small(away(count)).color(muted));
            let content = row![count, button].align_y(Alignment::Center);
            ui::tip(
                content,
                words,
                iced::widget::tooltip::Position::Bottom,
                theme,
            )
        };
        let state = match (self.busy, staged) {
            (Some(op), _) => op.running().to_owned(),
            // What the button does.
            (None, 0) if self.amend.is_some() => "nessun file".to_owned(),
            (None, 0) => String::new(),
            (None, n) => format!("{n} in staging"),
        };
        let buttons = row![
            commit,
            container(ui::small(state).color(muted))
                .width(Length::Fill)
                .clip(true),
            remote(
                Icon::Refresh,
                Op::Fetch,
                0,
                "Fetch: controlla se il remoto ha commit nuovi".to_owned()
            ),
            remote(
                Icon::ArrowDown,
                Op::Pull,
                to_pull,
                match to_pull {
                    0 => "Pull: prende i commit del remoto".to_owned(),
                    n => format!("Pull: commit da prendere {}", away(n)),
                }
            ),
            remote(
                Icon::ArrowUp,
                Op::Push,
                to_push,
                match to_push {
                    0 => "Push: manda i commit al remoto".to_owned(),
                    n => format!("Push: commit da mandare {}", away(n)),
                }
            ),
        ]
        .spacing(1.5 * GRID)
        .align_y(Alignment::Center);
        let last = self.snapshot.as_ref().and_then(|s| s.last.as_ref());
        let amend = last.map(|_| {
            let tone = if self.amend.is_some() {
                PillTone::Accent
            } else {
                PillTone::Normal
            };
            let press = idle.then_some(Msg::ToggleAmend);
            let pill = ui::pill(ui::small("Correggi l'ultimo"), tone, press, theme);
            let words = "Il commit sostituisce l'ultimo: messaggio e file in staging";
            ui::tip(pill, words, iced::widget::tooltip::Position::Bottom, theme)
        });
        let stashes = self.snapshot.as_ref().map_or(0, |s| s.stashes);
        let stashes = (stashes > 0).then(|| {
            let words = ui::small(format!("Da parte: {stashes}"));
            let press = idle.then_some(Msg::Stashes);
            let pill = ui::pill(words, PillTone::Normal, press, theme);
            let words = "Le modifiche messe da parte: guardarle, riprenderle";
            ui::tip(pill, words, iced::widget::tooltip::Position::Bottom, theme)
        });
        let published = self.amend.is_some()
            && self
                .snapshot
                .as_ref()
                .is_some_and(|s| matches!(s.away, Some((0, _))));
        let warning = published.then(|| {
            let words = "L'ultimo commit è già sul remoto: dopo averlo corretto il push verrà \
                         rifiutato, a meno di forzarlo dal terminale.";
            ui::small(words)
                .wrapping(iced::widget::text::Wrapping::Word)
                .color(color(theme.diagnostics.warning))
        });
        let more = row![amend, stashes].spacing(1.5 * GRID);
        container(
            column![self.operation_box(theme), field, buttons, more, warning].spacing(2.0 * GRID),
        )
        .padding([2.0 * GRID, 0.5 * GRID])
        .into()
    }

    /// The next commit replaces the last, or not any more. Its message is
    /// there to be corrected, unless another one is being written.
    pub(super) fn toggle_amend(&mut self) {
        if let Some((_, message)) = self.amend.take() {
            if self.message == message {
                self.message.clear();
            }
            return;
        }
        let last = self.snapshot.as_ref().and_then(|s| s.last.clone());
        if let Some((_, message)) = &last
            && self.message.trim().is_empty()
        {
            self.message.clone_from(message);
        }
        self.amend = last;
    }

    /// The last commit is another one: not that to correct.
    pub(super) fn check_amend(&mut self) {
        let last = self.snapshot.as_ref().and_then(|s| s.last.as_ref());
        if self.amend.is_some() && self.amend.as_ref() != last {
            self.toggle_amend();
        }
    }
}

/// How many commits.
fn away(count: usize) -> String {
    if count < editor_git::MAX_AWAY {
        count.to_string()
    } else {
        format!("{}+", editor_git::MAX_AWAY - 1)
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

    /// "Correggi l'ultimo commit": the keyboard goes to its message.
    pub(crate) fn amend_command(&mut self) -> Task<Message> {
        if self.ws.root().is_none() {
            return self.no_folder();
        }
        if self.git.amend.is_none() {
            self.git.toggle_amend();
        }
        self.sidebar.visible = true;
        let shown = self.tree_message(file_tree::Msg::Mode(Mode::Git));
        Task::batch([shown, Task::done(Message::Git(Msg::FocusMessage))])
    }

    pub(super) fn git_run(&mut self, op: Op) -> Task<Message> {
        let message = self.git.message.clone();
        let amend = self.git.amend.is_some();
        self.git_task(
            op,
            move |root, path| match op {
                Op::Commit => {
                    let done = editor_git::commit(root, &message, amend, path)?;
                    let what = match (amend, done.all) {
                        (true, _) => "corretto l'ultimo",
                        (false, true) => "tutte le modifiche",
                        (false, false) => "i file in staging",
                    };
                    Ok(format!("Commit {}: {what}", done.id))
                }
                Op::Push => editor_git::push(root, path).map(|()| "Push fatto".to_owned()),
                Op::Pull => editor_git::pull(root, path).map(|()| "Pull fatto".to_owned()),
                Op::Fetch => {
                    editor_git::fetch(root, path).map(|()| "Remoto controllato".to_owned())
                }
                // What was being written says what they are.
                Op::Stash => editor_git::stash(root, if amend { "" } else { &message }, path)
                    .map(|()| "Modifiche messe da parte".to_owned()),
                // Not without saying which.
                Op::Unstash
                | Op::DropStash
                | Op::Switch
                | Op::Branch
                | Op::Continue
                | Op::Abort => Ok(String::new()),
            },
            move |result| Msg::Done(op, result),
        )
    }

    /// Runs `f` in a thread, with the folder and the PATH for git, unless
    /// another one is running.
    pub(super) fn git_task(
        &mut self,
        op: Op,
        f: impl FnOnce(&Path, Option<&OsStr>) -> Result<String, String> + Send + 'static,
        done: impl Fn(Option<Result<String, String>>) -> Msg + Send + 'static,
    ) -> Task<Message> {
        let Some(root) = self.ws.root().map(ToOwned::to_owned) else {
            return Task::none();
        };
        if let Some(op) = self.git.busy {
            self.notice = Some(op.running().to_owned());
            return Task::none();
        }
        self.git.busy = Some(op);
        let path = self.git_path();
        background(move || f(&root, path.as_deref()), done)
    }

    /// The PATH of the login shell, if known.
    pub(super) fn git_path(&self) -> Option<OsString> {
        let path = self.lsp.manager().and_then(|m| m.path());
        path.map(OsString::from)
    }

    /// Reads what was put aside; the list opens when it arrives.
    pub(crate) fn open_stashes(&mut self) -> Task<Message> {
        let Some(root) = self.ws.root().map(ToOwned::to_owned) else {
            return self.no_folder();
        };
        let path = self.git_path();
        background(
            move || editor_git::stashes(&root, path.as_deref()),
            Msg::StashList,
        )
    }

    pub(super) fn stashes_read(
        &mut self,
        result: Option<Result<Vec<Stash>, String>>,
    ) -> Task<Message> {
        let stashes = match result {
            Some(Ok(stashes)) if stashes.is_empty() => {
                self.notice = Some("Non ci sono modifiche messe da parte".to_owned());
                return Task::none();
            }
            Some(Ok(stashes)) => stashes,
            Some(Err(details)) => {
                self.show_modal(Modal::Error {
                    title: "Impossibile leggere le modifiche messe da parte".to_owned(),
                    details,
                });
                return Task::none();
            }
            None => return Task::none(),
        };
        let items = stashes.into_iter().map(|stash| Item {
            title: stash.message.clone(),
            detail: stash.date.clone(),
            target: Target::Git(Box::new(Choice::ShowStash(stash))),
        });
        self.open_locations("Modifiche messe da parte…".to_owned(), items.collect())
    }

    pub(super) fn show_stash(&mut self, stash: Stash) -> Task<Message> {
        let Some(root) = self.ws.root().map(ToOwned::to_owned) else {
            return Task::none();
        };
        let read = stash.clone();
        background(
            move || editor_git::stash_files(&root, &read),
            move |files| Msg::StashFiles(stash.clone(), files),
        )
    }

    /// What can be done with it, and its files: each opens its comparison.
    pub(super) fn stash_read(
        &mut self,
        stash: Stash,
        files: Option<Result<CommitFiles, String>>,
    ) -> Task<Message> {
        let files = match files {
            Some(Ok(files)) => files,
            Some(Err(details)) => {
                self.show_modal(Modal::Error {
                    title: "Impossibile leggere le modifiche messe da parte".to_owned(),
                    details,
                });
                return Task::none();
            }
            None => return Task::none(),
        };
        let item = |title: &str, detail: &str, choice| Item {
            title: title.to_owned(),
            detail: detail.to_owned(),
            target: Target::Git(Box::new(choice)),
        };
        let mut items = vec![
            item(
                "Riprendi le modifiche",
                "tornano nei file",
                Choice::Unstash(stash.clone()),
            ),
            item(
                "Elimina senza riprenderle",
                "",
                Choice::DropStash(stash.clone()),
            ),
        ];
        let root = self.ws.root().unwrap_or(Path::new(""));
        if let Some(commit) = stash.commit() {
            for (index, file) in files.files.into_iter().enumerate() {
                let shown = file.path.strip_prefix(root).unwrap_or(&file.path);
                let shown = shown.to_string_lossy().replace('\\', "/");
                let what = match file.status {
                    Status::New | Status::Untracked => "nuovo",
                    Status::Deleted => "eliminato",
                    Status::Modified | Status::Conflict => "modificato",
                };
                let parent = files.parent;
                let choice = Choice::StashFile((commit, index), parent, file);
                items.push(item(&shown, what, choice));
            }
        }
        self.open_locations(format!("{}: guarda o riprendi…", stash.message), items)
    }

    pub(crate) fn drop_stash(&mut self, stash: Stash) -> Task<Message> {
        self.git_task(
            Op::DropStash,
            move |root, path| {
                editor_git::drop_stash(root, &stash, path)
                    .map(|()| "Modifiche da parte eliminate".to_owned())
            },
            |result| Msg::Done(Op::DropStash, result),
        )
    }

    pub(super) fn unstash(&mut self, stash: Stash) -> Task<Message> {
        self.git_task(
            Op::Unstash,
            move |root, path| {
                editor_git::unstash(root, &stash, path).map(|()| "Modifiche riprese".to_owned())
            },
            |result| Msg::Done(Op::Unstash, result),
        )
    }

    pub(super) fn git_done(&mut self, op: Op, result: Option<Result<String, String>>) {
        self.git.busy = None;
        self.git.commits_changed();
        match result {
            Some(Ok(mut words)) => {
                let unsaved = self.unsaved_in_folder().len();
                if matches!(op, Op::Commit | Op::Continue) {
                    if op == Op::Commit {
                        self.git.message.clear();
                        self.git.amend = None;
                    }
                    if unsaved > 0 {
                        words.push_str(&format!(
                            " ({unsaved} file con modifiche non salvate: è entrato il testo sul disco)"
                        ));
                    }
                }
                if op == Op::Stash {
                    if self.git.amend.is_none() {
                        self.git.message.clear();
                    }
                    if unsaved > 0 {
                        words.push_str(&format!(" (non quelle di {unsaved} file non salvati)"));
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
    pub(crate) fn unsaved_in_folder(&self) -> Vec<DocId> {
        let Some(root) = self.ws.root() else {
            return Vec::new();
        };
        let mut ids = self.ws.modified();
        ids.retain(|id| {
            let path = self.ws.get(*id).and_then(|d| d.buffer().path());
            path.is_some_and(|p| p.starts_with(root))
        });
        ids
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::process::Command;

    use editor_core::Workspace;

    use super::*;
    use crate::commands::Cmd;
    use crate::ui_test::{TempDir, Ui};

    pub fn git(dir: &std::path::Path, args: &[&str]) -> String {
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
    pub fn repo(dir: &std::path::Path) {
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

    #[test]
    fn the_last_commit_is_corrected_and_changes_put_aside() {
        let dir = TempDir::new("git-amend");
        let root = dir.0.join("repo");
        std::fs::create_dir_all(&root).unwrap();
        repo(&root);
        std::fs::write(root.join("a.txt"), "uno\n").unwrap();
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-q", "-m", "primmo"]);
        let bare = dir.0.join("remoto.git");
        std::fs::create_dir_all(&bare).unwrap();
        git(&bare, &["init", "-q", "--bare", "-b", "main"]);
        git(&root, &["remote", "add", "origin", "../remoto.git"]);
        git(&root, &["push", "-q", "-u", "origin", "main"]);

        let mut ui = Ui::new(Workspace::new(&root));
        let away = |app: &App| app.git.snapshot.as_ref().and_then(|s| s.away);
        ui.wait("stato", |app| away(app) == Some((0, 0)));
        let run = |cmd| Message::Status(crate::status_bar::Msg::Run(cmd));
        ui.send(run(Cmd::GitAmend));
        ui.settle();
        // Its message, to correct.
        assert_eq!(ui.app.git.message, "primmo");
        ui.frame();
        ui.shot("amend");
        ui.send(Message::Git(Msg::Message("primo".to_owned())));
        // Not the changes that are not staged.
        std::fs::write(root.join("a.txt"), "due\n").unwrap();
        ui.click_on("Correggi");
        ui.wait("corretto", |app| {
            app.notice
                .as_deref()
                .is_some_and(|n| n.ends_with("corretto l'ultimo"))
        });
        assert_eq!(git(&root, &["log", "--format=%s"]), "primo");
        assert_eq!(git(&root, &["show", "HEAD:a.txt"]), "uno");
        assert!(ui.app.git.amend.is_none() && ui.app.git.message.is_empty());
        // One each way now.
        ui.wait("conteggi", |app| away(app) == Some((1, 1)));
        ui.wait("modifica", |app| app.git.change_count() == 1);
        ui.frame();
        ui.shot("counts");
        // Turned off: the message goes away with it, unless changed.
        ui.send(Message::Git(Msg::ToggleAmend));
        assert_eq!(ui.app.git.message, "primo");
        ui.send(Message::Git(Msg::ToggleAmend));
        assert_eq!(ui.app.git.message, "");

        ui.send(Message::Git(Msg::Message("a metà".to_owned())));
        ui.send(run(Cmd::GitStash));
        ui.wait("da parte", |app| app.git.busy.is_none());
        assert_eq!(ui.app.notice.as_deref(), Some("Modifiche messe da parte"));
        assert_eq!(git(&root, &["status", "--porcelain"]), "");
        ui.wait("pulito", |app| app.git.change_count() == 0);
        ui.click_on("Da parte: 1");
        ui.wait("elenco", |app| app.omnibar.is_some());
        ui.shot("stashes");
        let enter = |ui: &mut Ui| {
            ui.key(
                iced::keyboard::key::Named::Enter,
                iced::keyboard::Modifiers::empty(),
            );
        };
        // Its files, each with its comparison.
        enter(&mut ui);
        ui.wait("contenuto", |app| app.omnibar.is_some());
        ui.shot("stash");
        ui.type_text("a.txt");
        enter(&mut ui);
        ui.wait("confronto", |app| app.git.compared_hunks().len() == 1);
        ui.shot("stash-file");
        ui.click_on("Da parte: 1");
        ui.wait("elenco", |app| app.omnibar.is_some());
        enter(&mut ui);
        ui.wait("contenuto", |app| app.omnibar.is_some());
        enter(&mut ui);
        ui.wait("riprese", |app| {
            app.notice.as_deref() == Some("Modifiche riprese")
        });
        assert_eq!(git(&root, &["status", "--porcelain"]), "M a.txt");
        ui.send(run(Cmd::GitUnstash));
        ui.wait("niente", |app| {
            app.notice.as_deref() == Some("Non ci sono modifiche messe da parte")
        });

        // Put aside again, and forgotten.
        ui.send(run(Cmd::GitStash));
        ui.wait("da parte", |app| app.git.busy.is_none());
        ui.send(run(Cmd::GitUnstash));
        ui.wait("elenco", |app| app.omnibar.is_some());
        enter(&mut ui);
        ui.wait("contenuto", |app| app.omnibar.is_some());
        ui.type_text("elimina");
        enter(&mut ui);
        assert!(matches!(ui.app.modal, Some(Modal::ConfirmDropStash { .. })));
        enter(&mut ui);
        ui.wait("eliminate", |app| {
            app.notice.as_deref() == Some("Modifiche da parte eliminate")
        });
        assert_eq!(git(&root, &["stash", "list"]), "");
        assert_eq!(git(&root, &["status", "--porcelain"]), "");
    }
}
