//! Il menu di un file modificato nella vista GIT (click destro), con le voci
//! di VS Code: aprire le modifiche, il file o com'era nell'ultimo commit,
//! annullare le modifiche, metterlo in staging, ignorarlo, mostrarlo nel
//! sistema o nell'albero.

use std::ffi::OsStr;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use editor_core::{Buffer, Document, Encoding};
use editor_git::{Against, Hunk, Status};
use iced::widget::{Column, container, mouse_area, opaque};
use iced::{Element, Length, Padding, Point, Task};

use super::{Msg, background};
use crate::modal::Modal;
use crate::theme::AppTheme;
use crate::ui::{self, GRID, RowState};
use crate::{App, Message};

/// The menu of a file, at the mouse.
#[derive(Debug, Clone)]
pub struct FileMenu {
    path: PathBuf,
    status: Status,
    /// The row was among what is staged.
    staged: bool,
    at: Point,
}

/// What git does to a file (or to some of its lines).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileOp {
    Stage,
    StageLines,
    Unstage,
    Discard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    OpenChanges,
    OpenFile,
    OpenHead,
    Discard,
    Stage,
    Unstage,
    Ignore,
    RevealInSystem,
    RevealInTree,
}

impl Action {
    fn label(self) -> &'static str {
        match self {
            Self::OpenChanges => t!("Open Changes"),
            Self::OpenFile => t!("Open File"),
            Self::OpenHead => t!("Open File (HEAD)"),
            Self::Discard => t!("Discard Changes"),
            Self::Stage => t!("Stage"),
            Self::Unstage => t!("Unstage"),
            Self::Ignore => t!("Add to .gitignore"),
            Self::RevealInSystem if cfg!(target_os = "macos") => t!("Reveal in Finder"),
            Self::RevealInSystem if cfg!(windows) => t!("Show in File Explorer"),
            Self::RevealInSystem => t!("Open Containing Folder"),
            Self::RevealInTree => t!("Show in the Tree"),
        }
    }

    /// The groups of the menu for a file in `status`.
    fn groups(status: Status, staged: bool) -> Vec<Vec<Self>> {
        let deleted = status == Status::Deleted;
        // Not in the last commit: nothing to compare or to open from there.
        let new = matches!(status, Status::New | Status::Untracked);
        let mut open = Vec::new();
        if !new {
            open.push(Self::OpenChanges);
        }
        if !deleted {
            open.push(Self::OpenFile);
        }
        if !new {
            open.push(Self::OpenHead);
        }
        let mut git = vec![
            Self::Discard,
            if staged { Self::Unstage } else { Self::Stage },
        ];
        if status == Status::Untracked {
            git.push(Self::Ignore);
        }
        let mut groups = vec![open, git];
        if !deleted {
            groups.push(vec![Self::RevealInSystem, Self::RevealInTree]);
        }
        groups
    }
}

impl super::Git {
    /// The menu, over everything (nothing when closed).
    pub fn menu_layer<'a>(&self, theme: &AppTheme) -> Option<Element<'a, Msg>> {
        let menu = self.menu.as_ref()?;
        let mut items = Column::new();
        for (i, group) in Action::groups(menu.status, menu.staged)
            .into_iter()
            .enumerate()
        {
            if i > 0 {
                items = items.push(container(ui::divider(theme)).padding([GRID, 0.0]));
            }
            for action in group {
                let row = ui::list_row(ui::label(action.label()), RowState::Normal, theme);
                items = items.push(row.on_press(Msg::Menu(action)));
            }
        }
        let card = ui::popover(items.padding(GRID), theme).width(240);
        let placed = container(opaque(card))
            .padding(Padding::ZERO.top(menu.at.y).left(menu.at.x))
            .width(Length::Fill)
            .height(Length::Fill);
        Some(opaque(mouse_area(placed).on_press(Msg::CloseMenu)))
    }
}

impl App {
    pub(super) fn git_menu(&mut self, path: PathBuf, status: Status, staged: bool) {
        self.git.menu = Some(FileMenu {
            path,
            status,
            staged,
            at: crate::file_tree::cursor(),
        });
    }

    pub(super) fn git_menu_action(&mut self, action: Action) -> Task<Message> {
        let Some(FileMenu { path, status, .. }) = self.git.menu.take() else {
            return Task::none();
        };
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        match action {
            Action::OpenChanges => self.update(Message::Git(Msg::Open(path))),
            Action::OpenFile => self.open_from_past(path),
            Action::OpenHead => background(
                move || editor_git::base(&path, Against::Head).map(|text| (path, text)),
                |read| Msg::Head(read.flatten()),
            ),
            Action::Discard => {
                self.show_modal(Modal::ConfirmDiscard {
                    path,
                    name,
                    untracked: status == Status::Untracked,
                });
                Task::none()
            }
            Action::Stage => self.git_file_op(path, FileOp::Stage),
            Action::Unstage => self.git_file_op(path, FileOp::Unstage),
            Action::Ignore => {
                self.ignore(&path);
                Task::none()
            }
            Action::RevealInSystem => {
                if let Err(e) = reveal(&path) {
                    self.notice = Some(tf!("Cannot show the file: {e}", e));
                }
                Task::none()
            }
            Action::RevealInTree => {
                self.sidebar.reveal(&path);
                self.sidebar.scroll_to_selected()
            }
        }
    }

    /// The text of the last commit, in a tab of its own.
    pub(super) fn head_read(&mut self, read: Option<(PathBuf, String)>) {
        let Some((path, text)) = read else {
            self.notice = Some(t!("The file is not in the last commit, or is not text").to_owned());
            return;
        };
        let doc = Document::from_buffer(Buffer::version(&text, path, "HEAD"));
        self.git.compare = None;
        self.ws.add_tab(doc);
    }

    /// The discard was confirmed: back to the last commit, or (a file it
    /// does not have) to the trash, from where Ctrl+Z in the tree restores it.
    pub(crate) fn discard_confirmed(&mut self, path: PathBuf, untracked: bool) -> Task<Message> {
        if untracked {
            return self.delete_files(&[path]);
        }
        self.git_file_op(path, FileOp::Discard)
    }

    pub(super) fn git_file_op(&mut self, path: PathBuf, op: FileOp) -> Task<Message> {
        let file = path.clone();
        self.git_file_task(path, op, move |root, git_path| match op {
            FileOp::Discard => editor_git::discard(root, &file, git_path),
            FileOp::Unstage => editor_git::unstage(root, &file, git_path).map(|()| true),
            FileOp::Stage | FileOp::StageLines => {
                editor_git::stage(root, &file, git_path).map(|()| true)
            }
        })
    }

    /// Runs `f` in a thread: more files may be asked for in a row.
    fn git_file_task(
        &mut self,
        path: PathBuf,
        op: FileOp,
        f: impl FnOnce(&Path, Option<&OsStr>) -> Result<bool, String> + Send + 'static,
    ) -> Task<Message> {
        let Some(root) = self.ws.root().map(Path::to_path_buf) else {
            return Task::none();
        };
        let git_path = self.git_path();
        background(
            move || f(&root, git_path.as_deref()),
            move |result| Msg::FileDone(path.clone(), op, result),
        )
    }

    /// Everything in the index, or out of it.
    pub(super) fn stage_everything(&mut self, stage: bool) -> Task<Message> {
        let Some(root) = self.ws.root().map(Path::to_path_buf) else {
            return Task::none();
        };
        let op = if stage {
            FileOp::Stage
        } else {
            FileOp::Unstage
        };
        self.git_file_task(root, op, move |root, git_path| {
            if stage {
                editor_git::stage_all(root, git_path)?;
            } else {
                editor_git::unstage_all(root, git_path)?;
            }
            Ok(true)
        })
    }

    /// The changes on the selected lines, or on that of the cursor.
    pub(crate) fn stage_lines(&mut self) -> Task<Message> {
        let (rope, range) = (self.doc().rope(), self.primary());
        let first = rope.char_to_line(range.from());
        let mut last = rope.char_to_line(range.to());
        // Up to the start of a line: that one is not selected.
        if last > first && rope.line_to_char(last) == range.to() {
            last -= 1;
        }
        self.stage_changes(|hunk| editor_git::part(hunk, &(first..last + 1)))
    }

    /// Into the index what `pick` takes of each change of the document, as
    /// it is in memory.
    pub(super) fn stage_changes(&mut self, pick: impl Fn(&Hunk) -> Option<Hunk>) -> Task<Message> {
        // The index takes the bytes of the file, and these are of the text.
        if self.doc().buffer().encoding() != Encoding::Utf8 {
            self.notice = Some(t!("The file is not UTF-8: it can only be staged whole").into());
            return Task::none();
        }
        let Some((path, base, text, hunks)) = self
            .git
            .diff(self.ws.active_id(), Against::Index)
            .filter(|d| d.revision == self.doc().revision())
            .and_then(|d| Some((d.path.clone(), d.base.clone()?, d.text.clone(), &d.hunks)))
        else {
            self.notice =
                Some(t!("git does not know the file yet: it can only be staged whole").into());
            return Task::none();
        };
        let hunks: Vec<Hunk> = hunks.iter().filter_map(pick).collect();
        if hunks.is_empty() {
            self.notice = Some(t!("No changes to stage on these lines").into());
            return Task::none();
        }
        let file = path.clone();
        self.git_file_task(path, FileOp::StageLines, move |_, git_path| {
            let text = text.to_string();
            editor_git::stage_hunks(&file, &base.text, &text, &hunks, git_path).map(|()| true)
        })
    }

    pub(super) fn git_file_done(
        &mut self,
        path: PathBuf,
        op: FileOp,
        result: Option<Result<bool, String>>,
    ) -> Task<Message> {
        self.git.commits_changed();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        match result {
            // Out of the index; on disk it stays a file nobody tracks.
            Some(Ok(false)) if op == FileOp::Discard => return self.delete_files(&[path]),
            // The list says the rest.
            Some(Ok(_)) => match op {
                FileOp::Discard => {
                    self.notice = Some(tf!("“{name}” is back to the last commit", name))
                }
                FileOp::StageLines => self.notice = Some(tf!("“{name}”: lines staged", name)),
                FileOp::Stage | FileOp::Unstage => {}
            },
            Some(Err(details)) => {
                let title = match op {
                    FileOp::Discard => t!("Changes not discarded"),
                    FileOp::Unstage => t!("Not unstaged"),
                    FileOp::Stage | FileOp::StageLines => t!("Staging failed"),
                };
                self.show_modal(Modal::Error {
                    title: title.to_owned(),
                    details,
                });
            }
            None => {}
        }
        Task::none()
    }

    /// A line for `path` at the end of the `.gitignore` of the folder.
    fn ignore(&mut self, path: &Path) {
        let Some(root) = self.ws.root().map(Path::to_path_buf) else {
            return;
        };
        let rel = path.strip_prefix(&root).unwrap_or(path);
        let line = format!("/{}", rel.to_string_lossy().replace('\\', "/"));
        match append_line(&root.join(".gitignore"), &line) {
            Ok(()) => {
                self.git.commits_changed();
                self.notice = Some(tf!("{line} added to .gitignore", line));
            }
            Err(e) => self.show_modal(Modal::Error {
                title: t!("Cannot write .gitignore").to_owned(),
                details: e.to_string(),
            }),
        }
    }
}

/// `line` at the end of `file` (created if missing), on a line of its own.
fn append_line(file: &Path, line: &str) -> std::io::Result<()> {
    let before = match std::fs::read(file) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    let mut out = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)?;
    if !before.is_empty() && !before.ends_with(b"\n") {
        out.write_all(b"\n")?;
    }
    writeln!(out, "{line}")
}

/// The file selected in the system's file manager.
fn reveal(path: &Path) -> std::io::Result<()> {
    use std::process::Command;
    if cfg!(target_os = "macos") {
        return Command::new("open").arg("-R").arg(path).spawn().map(drop);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // Explorer wants the quotes after the comma, as it is.
        let arg = format!("/select,\"{}\"", path.display());
        Command::new("explorer").raw_arg(arg).spawn().map(drop)
    }
    #[cfg(not(windows))]
    {
        let dir = path.parent().unwrap_or(path);
        Command::new("xdg-open").arg(dir).spawn().map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_test::TempDir;

    #[test]
    fn a_line_on_its_own() {
        let dir = TempDir::new("gitignore");
        let file = dir.0.join(".gitignore");
        append_line(&file, "/a.txt").unwrap();
        std::fs::write(&file, "/a.txt\n/b").unwrap();
        append_line(&file, "/c d.txt").unwrap();
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "/a.txt\n/b\n/c d.txt\n"
        );
    }

    #[test]
    fn the_menu_has_what_the_file_allows() {
        let labels = |status| {
            Action::groups(status, false)
                .concat()
                .into_iter()
                .map(Action::label)
                .collect::<Vec<_>>()
        };
        let untracked = labels(Status::Untracked);
        assert!(!untracked.contains(&"Apri le modifiche"));
        assert!(!untracked.contains(&"Apri il file (HEAD)"));
        assert!(untracked.contains(&"Aggiungi a .gitignore"));
        let deleted = labels(Status::Deleted);
        assert!(!deleted.contains(&"Apri il file"));
        assert!(deleted.contains(&"Apri il file (HEAD)"));
        assert!(!deleted.contains(&"Mostra nell'albero"));
        assert_eq!(labels(Status::Modified).len(), 7);
    }
}
