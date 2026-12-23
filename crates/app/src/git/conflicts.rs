//! Un file in conflitto dopo un merge, un rebase o uno stash: una barra sopra
//! l'editor per scegliere quale versione tenere, conflitto per conflitto, e
//! alla fine segnarlo come risolto (salvato e messo in staging).

use editor_core::conflict::{self, Conflict, Keep};
use editor_core::{Command, DocId, PaneId};
use editor_git::Status;
use iced::widget::{column, container, row, space};
use iced::{Alignment, Element, Length, Task};

use super::Msg;
use super::menu::FileOp;
use crate::theme::color;
use crate::ui::{self, GRID, Icon, Kind};
use crate::{App, Message};

/// The conflicts of a document that git says is in conflict.
#[derive(Debug)]
pub struct DocConflicts {
    revision: u64,
    all: Vec<Conflict>,
}

/// The longest name in a button.
const MAX_NAME: usize = 24;

fn button_words(name: &str, otherwise: &str) -> String {
    if name.is_empty() {
        return tf!("Keep {name}", name = otherwise);
    }
    let mut short: String = name.chars().take(MAX_NAME).collect();
    if short.len() < name.len() {
        short.push('…');
    }
    tf!("Keep {name}", name = short)
}

impl App {
    pub(super) fn sync_conflicts(&mut self) {
        let visible = self.ws.visible();
        let in_conflict = |id: DocId| {
            let path = self.ws.get(id)?.buffer().path()?;
            let status = self.git.snapshot.as_ref()?.status(path)?;
            (status == Status::Conflict).then_some(id)
        };
        let ids: Vec<DocId> = visible.into_iter().filter_map(in_conflict).collect();
        self.git.conflicts.retain(|id, _| ids.contains(id));
        for id in ids {
            let Some(doc) = self.ws.get(id) else { continue };
            let revision = doc.revision();
            let known = self.git.conflicts.get(&id);
            if known.is_none_or(|k| k.revision != revision) {
                let all = conflict::conflicts(doc.rope());
                let found = DocConflicts { revision, all };
                self.git.conflicts.insert(id, found);
            }
        }
    }

    pub(crate) fn conflicts_of(&self, id: DocId) -> &[Conflict] {
        self.git.conflicts.get(&id).map_or(&[], |c| &c.all)
    }

    /// The one with the cursor, or the first after it (or of all).
    fn current_conflict(&self) -> Option<usize> {
        let all = self.conflicts_of(self.ws.active_id());
        let line = self.doc().rope().char_to_line(self.primary().head);
        let at = all.partition_point(|c| c.lines.end <= line);
        (!all.is_empty()).then_some(if at < all.len() { at } else { 0 })
    }

    fn go_to_conflict(&mut self, i: usize) -> Task<Message> {
        let all = self.conflicts_of(self.ws.active_id());
        let Some(line) = all.get(i).map(|c| c.lines.start) else {
            return Task::none();
        };
        self.go_to(self.doc().rope().line_to_char(line))
    }

    pub(crate) fn step_conflict(&mut self, forward: bool) -> Task<Message> {
        let n = self.conflicts_of(self.ws.active_id()).len();
        let Some(at) = self.current_conflict() else {
            return self.no_conflict();
        };
        let line = self.doc().rope().char_to_line(self.primary().head);
        let inside = self.conflicts_of(self.ws.active_id())[at]
            .lines
            .contains(&line);
        // From outside, the current one is already the next.
        self.go_to_conflict(match (forward, inside) {
            (true, false) => at,
            (true, true) => (at + 1) % n,
            (false, _) => (at + n - 1) % n,
        })
    }

    fn no_conflict(&mut self) -> Task<Message> {
        self.notice = Some(t!("No conflicts in this file").to_owned());
        Task::none()
    }

    /// One change, one undo; then the next conflict.
    pub(crate) fn keep_side(&mut self, keep: Keep) -> Task<Message> {
        let Some(at) = self.current_conflict() else {
            return self.no_conflict();
        };
        let conflict = &self.conflicts_of(self.ws.active_id())[at];
        let edit = conflict::keep(self.doc().rope(), conflict, keep);
        let from = edit.0;
        self.execute(Command::ReplaceRanges(vec![edit]));
        self.sync_conflicts();
        match self.conflicts_of(self.ws.active_id()).len() {
            0 => self.go_to(from),
            n => self.go_to_conflict(if at < n { at } else { 0 }),
        }
    }

    /// Saved and staged: for git the file is no longer in conflict.
    pub(super) fn conflicts_resolved(&mut self) -> Task<Message> {
        let id = self.ws.active_id();
        let Some(path) = self.doc().buffer().path().map(ToOwned::to_owned) else {
            return Task::none();
        };
        let save = if self.doc().needs_saving() {
            self.save_now(id, false)
        } else {
            Task::none()
        };
        // Not saved: a window already says why.
        if self.doc().needs_saving() {
            return save;
        }
        Task::batch([save, self.git_file_op(path, FileOp::Stage)])
    }

    /// Over the editor of the active pane; nothing without conflicts.
    pub(crate) fn conflict_bar(&self, pane: PaneId) -> Element<'_, Message> {
        let id = self.ws.active_id();
        let Some(found) = self
            .git
            .conflicts
            .get(&id)
            .filter(|_| pane == self.ws.pane())
        else {
            return space().height(0).into();
        };
        let theme = &self.theme;
        let action = |words: String, kind, msg| {
            ui::action(words, kind, theme).on_press(Message::Git(Msg::Conflict(msg)))
        };
        let content: Element<'_, Message> = match self.current_conflict() {
            Some(at) => {
                let (first, second) = &found.all[at].names;
                let step = |icon, forward| {
                    ui::small_icon_button(icon, false, theme)
                        .on_press(Message::Git(Msg::Conflict(ConflictMsg::Step { forward })))
                };
                let keep = |words, keep| action(words, Kind::Secondary, ConflictMsg::Keep(keep));
                row![
                    ui::small(tf!("Conflict {i} of {n}", i = at + 1, n = found.all.len()))
                        .color(color(theme.git.conflict)),
                    step(Icon::ArrowUp, false),
                    step(Icon::ArrowDown, true),
                    keep(button_words(first, t!("the first")), Keep::First),
                    keep(button_words(second, t!("the second")), Keep::Second),
                    keep(t!("Keep both").to_owned(), Keep::Both),
                ]
                .spacing(GRID)
                .align_y(Alignment::Center)
                .wrap()
                .into()
            }
            None => row![
                ui::small(t!("No conflicts left in the text"))
                    .color(color(theme.ui.muted))
                    .width(Length::Fill),
                action(
                    t!("Mark as resolved").to_owned(),
                    Kind::Primary,
                    ConflictMsg::Resolved
                ),
            ]
            .spacing(GRID)
            .align_y(Alignment::Center)
            .into(),
        };
        let bar = container(content)
            .padding([1.5 * GRID, 2.5 * GRID])
            .width(Length::Fill);
        column![bar, ui::divider(theme)].into()
    }

    pub(super) fn conflict_message(&mut self, msg: ConflictMsg) -> Task<Message> {
        match msg {
            ConflictMsg::Step { forward } => self.step_conflict(forward),
            ConflictMsg::Keep(keep) => self.keep_side(keep),
            ConflictMsg::Resolved => self.conflicts_resolved(),
        }
    }

    /// A file in conflict, from the list: at its first conflict.
    pub(super) fn open_conflict(&mut self, path: std::path::PathBuf) -> Task<Message> {
        let open = self.open_from_past(path);
        self.git.compare = None;
        self.sync_conflicts();
        Task::batch([open, self.go_to_conflict(0)])
    }
}

#[derive(Debug, Clone, Copy)]
pub enum ConflictMsg {
    Step { forward: bool },
    Keep(Keep),
    Resolved,
}

#[cfg(test)]
mod tests {
    use crate::commands::Cmd;
    use crate::git::remote::tests::{git, repo};
    use crate::ui_test::{MOD, TempDir, Ui};
    use crate::{App, Message};
    use editor_core::Workspace;

    #[test]
    fn a_merge_is_resolved_side_by_side() {
        let dir = TempDir::new("conflicts");
        let file = dir.0.join("a.txt");
        repo(&dir.0);
        let write = |first: &str, last: &str| {
            let middle = "in mezzo\n".repeat(5);
            std::fs::write(&file, format!("{first}\n{middle}{last}\n")).unwrap();
        };
        write("uno", "due");
        git(&dir.0, &["add", "-A"]);
        git(&dir.0, &["commit", "-q", "-m", "x"]);
        git(&dir.0, &["checkout", "-q", "-b", "altro"]);
        write("uno loro", "due loro");
        git(&dir.0, &["commit", "-q", "-am", "loro"]);
        git(&dir.0, &["checkout", "-q", "main"]);
        write("uno mio", "due mio");
        git(&dir.0, &["commit", "-q", "-am", "mio"]);
        // It fails, with the conflicts in the file.
        let merged = merge(&dir.0);
        assert!(!merged);

        let mut ui = Ui::new(Workspace::new(&dir.0));
        ui.wait("stato", |app| app.git.change_count() == 1);
        let run = |cmd| Message::Status(crate::status_bar::Msg::Run(cmd));
        let count = |app: &App| app.conflicts_of(app.ws.active_id()).len();
        // From the list: the file, not a comparison.
        ui.chord("g", MOD | iced::keyboard::Modifiers::SHIFT);
        ui.settle();
        ui.click_on("a.txt");
        ui.wait("conflitti", |app| count(app) == 2);
        assert!(ui.app.git.compare.is_none());
        ui.frame();
        ui.shot("conflicts");
        // Committed as it is, it would have the markers inside.
        assert!(editor_git::commit(&dir.0, "no", false, None).is_err());

        ui.click_on("Tieni altro");
        assert_eq!(count(&ui.app), 1);
        assert!(ui.app.doc().rope().to_string().starts_with("uno loro\nin"));
        ui.chord("z", MOD);
        assert_eq!(count(&ui.app), 2);
        ui.send(run(Cmd::ConflictKeepFirst));
        ui.send(run(Cmd::ConflictKeepBoth));
        let expected = format!("uno mio\n{}due mio\ndue loro\n", "in mezzo\n".repeat(5));
        assert_eq!(ui.app.doc().rope().to_string(), expected);
        ui.frame();
        ui.shot("conflicts-end");
        ui.click_on("Segna come risolto");
        ui.wait("risolto", |app| app.git.conflicts.is_empty());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), expected);
        assert_eq!(git(&dir.0, &["status", "--porcelain"]), "M  a.txt");
        ui.send(run(Cmd::ConflictNext));
        assert!(ui.app.notice.is_some());

        // Nothing left in conflict: the merge can end, or go back.
        ui.frame();
        ui.shot("merge-continue");
        ui.click_on("Continua");
        ui.wait("fine", |app| {
            app.notice.as_deref() == Some("Fine del merge")
        });
        git(&dir.0, &["rev-parse", "--verify", "-q", "HEAD^2"]);
        ui.wait("niente in corso", |app| {
            app.git
                .snapshot
                .as_ref()
                .is_some_and(|s| s.operation.is_none())
        });

        git(&dir.0, &["reset", "-q", "--hard", "HEAD^1"]);
        assert!(!merge(&dir.0));
        ui.send(Message::Fs(vec![editor_project::watcher::FsEvent::Git]));
        ui.wait("in corso", |app| {
            app.git
                .snapshot
                .as_ref()
                .is_some_and(|s| s.operation.is_some())
        });
        ui.click_on("Interrompi");
        ui.key(
            iced::keyboard::key::Named::Enter,
            iced::keyboard::Modifiers::empty(),
        );
        ui.wait("interrotto", |app| {
            app.notice.as_deref() == Some("Interrotto il merge")
        });
        assert_eq!(git(&dir.0, &["status", "--porcelain"]), "");
    }

    /// Whether it went well.
    fn merge(dir: &std::path::Path) -> bool {
        let merge = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["merge", "-q", "altro"])
            .output();
        merge.unwrap().status.success()
    }
}
