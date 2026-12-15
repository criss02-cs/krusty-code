//! Git nell'app: stato del repository della cartella aperta (branch, colori
//! di albero e tab) e differenze dei documenti visibili rispetto all'indice,
//! calcolate in un thread; il popup di una modifica con "Ripristina".

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use editor_core::{Command, DocId, Document};
use editor_git::{Head, Hunk, Snapshot, Status};
use iced::futures::channel::oneshot;
use iced::widget::{Column, button, column, container, mouse_area, row, scrollable, space, text};
use iced::{Alignment, Color, Element, Font, Length, Task, Theme, mouse};

use crate::theme::{AppTheme, color};
use crate::{App, Message, widget};

const SIZE: u32 = 13;
/// Lines shown in the popup, at most, of each side.
const MAX_LINES: usize = 300;
/// Files shown in the list, at most.
const MAX_FILES: usize = 1000;

#[derive(Debug, Clone)]
pub enum Msg {
    /// The repository was read, for this generation of the folder (None: the
    /// reading failed).
    Status(u64, Option<Box<Option<Snapshot>>>),
    Diff(DocId, Diff),
    /// A click in the list of the changed files.
    Open(PathBuf),
    /// "Ripristina" in the popup.
    Revert,
    Close,
}

/// The changes of a document, for the text at `revision`.
#[derive(Debug, Clone, Default)]
pub struct Diff {
    path: PathBuf,
    revision: u64,
    /// The generation of the reference text (see `Git::commits`).
    commits: u64,
    /// None: not tracked (or not a text, or no repository).
    base: Option<Arc<str>>,
    hunks: Vec<Hunk>,
}

#[derive(Debug, Default)]
struct DocGit {
    running: bool,
    last: Option<Diff>,
}

/// A change, shown over the text it belongs to.
pub struct Popup {
    doc: DocId,
    revision: u64,
    index: usize,
    /// The char it is anchored at.
    anchor: usize,
    old: Vec<String>,
    new: Vec<String>,
}

pub struct Git {
    snapshot: Option<Snapshot>,
    /// Bumped with the folder: older readings are dropped.
    folder: u64,
    /// The repository must be read again.
    stale: bool,
    running: bool,
    /// The open files at the last reading.
    open: Vec<PathBuf>,
    /// Bumped when index or commits change: the reference texts too.
    commits: u64,
    docs: HashMap<DocId, DocGit>,
    pub popup: Option<Popup>,
    /// Opened from the list: its first change is shown once it is known.
    pub going_to: Option<DocId>,
}

impl Default for Git {
    fn default() -> Self {
        Self {
            snapshot: None,
            folder: 0,
            stale: true,
            running: false,
            open: Vec::new(),
            commits: 0,
            docs: HashMap::new(),
            popup: None,
            going_to: None,
        }
    }
}

impl Git {
    pub fn folder_changed(&mut self) {
        self.snapshot = None;
        self.folder += 1;
        self.stale = true;
    }

    pub fn files_changed(&mut self) {
        self.stale = true;
    }

    pub fn commits_changed(&mut self) {
        self.stale = true;
        self.commits += 1;
    }

    pub fn branch(&self) -> Option<String> {
        Some(match self.snapshot.as_ref()?.head.as_ref()? {
            Head::Branch(name) | Head::Commit(name) => name.clone(),
        })
    }

    /// The color of a file or folder, if it is not the usual one.
    pub fn color(&self, path: &Path, theme: &AppTheme) -> Option<Color> {
        let snapshot = self.snapshot.as_ref()?;
        let git = &theme.git;
        Some(color(match snapshot.status(path) {
            Some(Status::New) => git.added,
            Some(Status::Modified) => git.modified,
            Some(Status::Deleted) => git.removed,
            Some(Status::Conflict) => git.conflict,
            None if snapshot.is_ignored(path) => theme.ui.muted,
            None => return None,
        }))
    }

    /// The files that differ from the last commit.
    pub fn files(&self) -> &[(PathBuf, Status)] {
        self.snapshot.as_ref().map_or(&[], Snapshot::changes)
    }

    /// The sidebar's list of the changed files; `active` is the one in the
    /// editor.
    pub fn view<'a>(
        &'a self,
        root: &Path,
        active: Option<&Path>,
        theme: &AppTheme,
    ) -> Element<'a, Msg> {
        let ui = theme.ui;
        let muted = color(ui.muted);
        let note = |s: String| container(text(s).size(SIZE).color(muted)).padding([8, 10]);
        let files = self.files();
        if files.is_empty() {
            let label = match &self.snapshot {
                Some(_) => "Nessuna modifica dall'ultimo commit",
                None if self.running => "Lettura del repository…",
                None => "La cartella non è in un repository git",
            };
            return note(label.to_owned()).into();
        }
        let mut rows =
            Column::new().push(container(text("MODIFICHE").size(11).color(muted)).padding([6, 10]));
        for (path, status) in files.iter().take(MAX_FILES) {
            let letter = match status {
                Status::New => "N",
                Status::Modified => "M",
                Status::Deleted => "E",
                Status::Conflict => "!",
            };
            let tint = self.color(path, theme).unwrap_or(muted);
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let folder = path.parent().unwrap_or(path);
            let folder = folder.strip_prefix(root).unwrap_or(folder);
            let one_line = |s: String| text(s).size(SIZE).wrapping(text::Wrapping::None);
            let label = row![
                one_line(name.into_owned()).color(tint),
                one_line(folder.to_string_lossy().replace('\\', "/"))
                    .size(SIZE - 1)
                    .color(muted),
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            let is_active = active == Some(path.as_path());
            let bg = is_active.then(|| color(ui.current_line).into());
            let cell = container(
                row![
                    container(label).width(Length::Fill).clip(true),
                    one_line(letter.to_owned()).color(tint),
                ]
                .spacing(8),
            )
            .padding([3, 10])
            .style(move |_| container::Style {
                background: bg,
                ..container::Style::default()
            });
            rows = rows.push(
                mouse_area(cell)
                    .on_press(Msg::Open(path.clone()))
                    .interaction(mouse::Interaction::Pointer),
            );
        }
        if files.len() > MAX_FILES {
            rows = rows.push(note(format!("… altri {} file", files.len() - MAX_FILES)));
        }
        scrollable(rows)
            .height(Length::Fill)
            .width(Length::Fill)
            .into()
    }

    /// The marks of a document. While a new diff is computed, the last one
    /// moved with the text.
    pub fn changes(&self, id: DocId, doc: &Document) -> Vec<widget::Change> {
        let Some(diff) = self.docs.get(&id).and_then(|d| d.last.as_ref()) else {
            return Vec::new();
        };
        let current = diff.revision == doc.revision();
        let map = |line| {
            if current {
                line
            } else {
                doc.map_line(diff.revision, line)
            }
        };
        diff.hunks
            .iter()
            .map(|h| {
                let start = map(h.new.start);
                let end = map(h.new.end).max(start + usize::from(!h.new.is_empty()));
                widget::Change {
                    lines: start..end,
                    kind: h.kind(),
                }
            })
            .collect()
    }
}

/// Runs `f` in a thread; `None` if it panics.
fn background<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
    on_result: impl Fn(Option<T>) -> Msg + Send + 'static,
) -> Task<Message> {
    let (tx, rx) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    Task::perform(rx, move |result| Message::Git(on_result(result.ok())))
}

impl App {
    /// After every message: reads the repository again if something changed,
    /// and compares the documents on screen with their reference text. One
    /// reading and one comparison per document at a time: what changes
    /// meanwhile starts another one when they end.
    pub(crate) fn sync_git(&mut self) -> Task<Message> {
        let doc = self.ws.active_doc();
        if self
            .git
            .popup
            .as_ref()
            .is_some_and(|p| p.doc != self.ws.active_id() || p.revision != doc.revision())
        {
            self.git.popup = None;
        }
        let mut tasks = vec![self.sync_git_status()];
        self.git.docs.retain(|id, _| self.ws.get(*id).is_some());
        for id in self.ws.visible() {
            tasks.push(self.sync_git_diff(id));
        }
        Task::batch(tasks)
    }

    fn sync_git_status(&mut self) -> Task<Message> {
        let Some(root) = self.ws.root() else {
            return Task::none();
        };
        let paths = self.ws.ids().filter_map(|id| self.ws.get(id));
        let open: Vec<PathBuf> = paths
            .filter_map(|d| d.buffer().path().map(Path::to_path_buf))
            .collect();
        let git = &mut self.git;
        if git.running || !(git.stale || git.open != open) {
            return Task::none();
        }
        git.stale = false;
        git.running = true;
        git.open.clone_from(&open);
        let (root, folder) = (root.to_path_buf(), git.folder);
        background(
            move || Snapshot::read(&root, &open),
            move |result| {
                let snapshot = match result {
                    Some(Ok(snapshot)) => Some(Box::new(snapshot)),
                    Some(Err(e)) => {
                        eprintln!("krustycode: stato di git non leggibile: {e}");
                        None
                    }
                    None => None,
                };
                Msg::Status(folder, snapshot)
            },
        )
    }

    fn sync_git_diff(&mut self, id: DocId) -> Task<Message> {
        let Some(doc) = self.ws.get(id) else {
            return Task::none();
        };
        let Some(path) = doc.buffer().path() else {
            return Task::none();
        };
        let (revision, commits) = (doc.revision(), self.git.commits);
        let entry = self.git.docs.entry(id).or_default();
        if entry.last.as_ref().is_some_and(|d| d.path != path) {
            entry.last = None;
        }
        // The reference text, if it is still the right one.
        let known = entry.last.as_ref().filter(|d| d.commits == commits);
        let done = known.is_some_and(|d| d.base.is_none() || d.revision == revision);
        if entry.running || done {
            return Task::none();
        }
        entry.running = true;
        let known = known.map(|d| d.base.clone());
        let rope = doc.rope().clone();
        let diff = Diff {
            path: path.to_path_buf(),
            revision,
            commits,
            ..Diff::default()
        };
        let failed = diff.clone();
        background(
            move || {
                let base = known.unwrap_or_else(|| editor_git::base(&diff.path).map(Into::into));
                let hunks = base
                    .as_deref()
                    .map(|base| editor_git::hunks(base, &rope.to_string()));
                Diff {
                    base,
                    hunks: hunks.unwrap_or_default(),
                    ..diff
                }
            },
            move |diff| Msg::Diff(id, diff.unwrap_or_else(|| failed.clone())),
        )
    }

    pub(crate) fn git_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Status(folder, snapshot) => {
                self.git.running = false;
                // Unreadable: it stays as it was.
                if let Some(snapshot) = snapshot
                    && folder == self.git.folder
                {
                    self.git.snapshot = *snapshot;
                }
            }
            Msg::Diff(id, diff) => {
                if let Some(entry) = self.git.docs.get_mut(&id) {
                    entry.running = false;
                    entry.last = Some(diff);
                }
                self.arrive_at_change();
            }
            Msg::Close => self.git.popup = None,
            Msg::Revert => self.revert_change(),
            Msg::Open(path) => return self.open_change(&path),
        }
        Task::none()
    }

    /// A file of the list, on its first change; again, on the next one. A
    /// deleted file opens empty, with what it contained in the popup.
    fn open_change(&mut self, path: &Path) -> Task<Message> {
        if path.is_dir() {
            return Task::none();
        }
        let from = self.place();
        let before = self.ws.active_id();
        let task = self.open(path.to_path_buf());
        if self.modal.is_some() {
            return task;
        }
        let id = self.ws.active_id();
        if id != before {
            self.nav.push(from);
            self.git.popup = None;
        }
        self.git.going_to = Some(id);
        self.arrive_at_change();
        task
    }

    fn arrive_at_change(&mut self) {
        if self.git.going_to != Some(self.ws.active_id()) {
            return;
        }
        let Some((_, hunks)) = self.current_diff() else {
            return;
        };
        let next = self.git.popup.as_ref().map_or(0, |p| p.index + 1);
        let index = if next < hunks.len() { next } else { 0 };
        let start = hunks.get(index).map(|h| h.new.start);
        self.git.going_to = None;
        // Nothing to show: the changes are all staged.
        let Some(start) = start else {
            return;
        };
        let rope = self.doc().rope();
        let line = start.min(rope.len_lines() - 1);
        let pos = rope.line_to_char(line);
        self.execute(Command::SetCursor { pos, extend: false });
        self.center += 1;
        self.git.popup = None;
        self.show_change(index, line);
    }

    /// The diff of the active document, if it is for its current text.
    fn current_diff(&self) -> Option<(&Arc<str>, &[Hunk])> {
        let diff = self.git.docs.get(&self.ws.active_id())?.last.as_ref()?;
        let base = diff.base.as_ref()?;
        (diff.revision == self.doc().revision()).then_some((base, &diff.hunks))
    }

    /// A click on a mark of the gutter; again on the same one closes.
    pub(crate) fn show_change(&mut self, index: usize, line: usize) {
        let previous = self.git.popup.take();
        if previous.is_some_and(|p| p.index == index) {
            return;
        }
        let doc = self.doc();
        let rope = doc.rope();
        let Some((base, hunk)) = self
            .current_diff()
            .and_then(|(base, hunks)| Some((base, hunks.get(index)?)))
        else {
            return;
        };
        let tidy = |line: &str| line.trim_end_matches('\n').replace('\t', "    ");
        let old = base.split_inclusive('\n').skip(hunk.old.start);
        let new = rope.lines_at(hunk.new.start.min(rope.len_lines()));
        let popup = Popup {
            doc: self.ws.active_id(),
            revision: doc.revision(),
            index,
            anchor: rope.line_to_char(line.min(rope.len_lines() - 1)),
            old: old.take(hunk.old.len()).map(tidy).collect(),
            new: new
                .take(hunk.new.len())
                .map(|l| tidy(&l.to_string()))
                .collect(),
        };
        self.git.popup = Some(popup);
    }

    /// The lines of the change go back to the reference text: one undo.
    fn revert_change(&mut self) {
        let Some(popup) = self.git.popup.take() else {
            return;
        };
        let edit = self.current_diff().and_then(|(base, hunks)| {
            let revert = editor_git::revert(base, hunks.get(popup.index)?);
            let rope = self.doc().rope();
            Some((
                rope.line_to_char(revert.lines.start),
                rope.line_to_char(revert.lines.end),
                revert.text,
            ))
        });
        if let Some(edit) = edit
            && popup.doc == self.ws.active_id()
        {
            self.execute(Command::ReplaceRanges(vec![edit]));
        }
    }

    pub(crate) fn change_popup(&self) -> Option<widget::Popup<'_, Message>> {
        let popup = self.git.popup.as_ref()?;
        (popup.doc == self.ws.active_id()).then(|| widget::Popup {
            anchor: popup.anchor,
            below: true,
            content: popup.view(&self.theme).map(Message::Git),
        })
    }
}

impl Popup {
    fn view(&self, theme: &AppTheme) -> Element<'_, Msg> {
        let git = theme.git;
        let mut lines = Column::new();
        for (side, sign, tint) in [(&self.old, "-", git.removed), (&self.new, "+", git.added)] {
            let tint = color(tint);
            let line = |sign: &'static str, s: String| {
                let mono = |s| {
                    text(s)
                        .size(SIZE)
                        .font(Font::MONOSPACE)
                        .wrapping(text::Wrapping::None)
                };
                row![mono(sign.to_owned()).color(tint), mono(s)]
                    .spacing(8)
                    .into()
            };
            let shown = side.iter().take(MAX_LINES);
            let mut rows: Vec<Element<'_, Msg>> = shown.map(|s| line(sign, s.clone())).collect();
            if side.len() > MAX_LINES {
                let more = format!("… altre {} righe", side.len() - MAX_LINES);
                rows.push(line(" ", more));
            }
            if !rows.is_empty() {
                let block = container(Column::with_children(rows)).padding([2, 6]);
                lines = lines
                    .push(block.style(move |_| container::background(Color { a: 0.13, ..tint })));
            }
        }
        let title = match (self.old.len(), self.new.len()) {
            (0, n) => format!("Righe aggiunte: {n}"),
            (n, 0) => format!("Righe rimosse: {n}"),
            (old, new) => format!("Righe modificate: {old} → {new}"),
        };
        let small = |label| text(label).size(SIZE - 1);
        let header = row![
            small(title).color(color(theme.ui.muted)),
            space().width(Length::Fixed(24.0)),
            button(small("Ripristina".to_owned()))
                .padding([2, 8])
                .on_press(Msg::Revert),
            button(small("×".to_owned()))
                .padding([2, 6])
                .style(button::text)
                .on_press(Msg::Close),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        let bar = scrollable::Scrollbar::new().width(6).scroller_width(6);
        let diff = scrollable(lines).direction(scrollable::Direction::Both {
            vertical: bar,
            horizontal: bar,
        });
        container(column![header, container(diff).max_height(280)].spacing(6))
            .padding(8)
            .clip(true)
            .style(|theme: &Theme| {
                let palette = theme.extended_palette();
                container::Style {
                    background: Some(palette.background.weak.color.into()),
                    text_color: Some(palette.background.weak.text),
                    border: iced::Border {
                        color: palette.background.strong.color,
                        width: 1.0,
                        radius: 4.0.into(),
                    },
                    ..container::Style::default()
                }
            })
            .into()
    }
}

#[cfg(test)]
mod tests {
    use editor_core::Workspace;
    use editor_git::Kind;
    use editor_project::watcher::FsEvent;
    use iced::keyboard::{Modifiers, key::Named};

    use super::*;
    use crate::ui_test::{MOD, TempDir, Ui};

    fn git(dir: &TempDir, args: &[&str]) {
        let status = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(&dir.0)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap()
            .status;
        assert!(status.success(), "git {args:?}");
    }

    /// `a.txt` with 30 lines, committed on `main` and open.
    fn repo(name: &str) -> (TempDir, Ui) {
        let dir = TempDir::new(name);
        let lines: String = (1..=30).map(|i| format!("riga {i}\n")).collect();
        let a = dir.write("a.txt", &lines);
        dir.write("sub/b.txt", "b\n");
        dir.write(".gitignore", "*.log\n");
        git(&dir, &["init", "-q", "-b", "main"]);
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", "x"]);
        let mut ws = Workspace::new(&dir.0);
        ws.open(a).unwrap();
        let mut ui = Ui::new(ws);
        ui.wait("branch", |app| app.git.branch().is_some());
        (dir, ui)
    }

    fn kinds(app: &App) -> Vec<(std::ops::Range<usize>, Kind)> {
        let id = app.ws.active_id();
        let ready = app.current_diff().is_some();
        let changes = app.git.changes(id, app.doc());
        let all = changes.into_iter().map(|c| (c.lines, c.kind));
        all.filter(|_| ready).collect()
    }

    /// `line` from the top of the text, in lines.
    fn click_mark(ui: &mut Ui, line: f32) {
        let (x, top, height) = ui.mark_position();
        ui.click(x, top + line * height);
    }

    #[test]
    fn the_gutter_follows_the_text_and_a_change_is_undone() {
        let (_dir, mut ui) = repo("git-gutter");
        assert_eq!(kinds(&ui.app), []);
        // Lines 3..5 removed, line 10 changed, two lines after the 15th.
        let edits = {
            let rope = ui.app.doc().rope();
            let at = |line| rope.line_to_char(line);
            vec![
                (at(2), at(5), String::new()),
                (at(9), at(9) + 4, "RIGA".to_owned()),
                (at(15), at(15), "nuova\nnuova\n".to_owned()),
            ]
        };
        let original = ui.app.doc().rope().to_string();
        ui.app.execute(Command::ReplaceRanges(edits));
        ui.send(Message::Fs(Vec::new()));
        let edited = ui.app.doc().rope().to_string();
        let expected = [
            (2..2, Kind::Removed),
            (6..7, Kind::Modified),
            (12..14, Kind::Added),
        ];
        ui.wait("tre modifiche", |app| kinds(app) == expected);
        ui.shot("git-gutter");

        // The popup of the modified line, closed by Esc and by its mark.
        click_mark(&mut ui, 6.5);
        let popup = ui.app.git.popup.as_ref().unwrap();
        assert_eq!(
            (&popup.old[0], &popup.new[0]),
            (&"riga 10".into(), &"RIGA 10".into())
        );
        ui.frame();
        ui.shot("git-popup");
        ui.key(Named::Escape, Modifiers::empty());
        assert!(ui.app.git.popup.is_none());
        click_mark(&mut ui, 6.5);
        click_mark(&mut ui, 6.5);
        assert!(ui.app.git.popup.is_none());
        // Typing closes it; the other marks keep their place meanwhile.
        click_mark(&mut ui, 2.0);
        assert_eq!(ui.app.git.popup.as_ref().unwrap().old.len(), 3);
        ui.type_text("x");
        assert!(ui.app.git.popup.is_none());
        ui.chord("z", MOD);
        ui.wait("di nuovo tre", |app| kinds(app) == expected);

        // "Ripristina" on each, from the last.
        for (line, left) in [(12.5, 2), (6.5, 1), (2.0, 0)] {
            click_mark(&mut ui, line);
            assert!(ui.app.git.popup.is_some(), "{line}");
            ui.frame();
            if line == 6.5 {
                // The button, below the line of the change.
                let (_, top, height) = ui.mark_position();
                ui.click(493.0, top + 7.0 * height + 20.0);
            } else {
                ui.send(Message::Git(Msg::Revert));
            }
            ui.wait("ripristinata", |app| {
                app.current_diff().is_some() && kinds(app).len() == left
            });
        }
        assert_eq!(ui.app.doc().rope().to_string(), original);
        for _ in 0..3 {
            ui.chord("z", MOD);
        }
        assert_eq!(ui.app.doc().rope().to_string(), edited);
    }

    #[test]
    fn the_list_opens_files_on_their_changes() {
        let (dir, mut ui) = repo("git-list");
        let a = dir.0.join("a.txt");
        let text = std::fs::read_to_string(&a).unwrap();
        let text = text.replace("riga 20\n", "venti\n");
        dir.write("a.txt", &text.replace("riga 28\n", ""));
        std::fs::remove_file(dir.0.join("sub/b.txt")).unwrap();
        dir.write("sub/nuovo/c.txt", "c\n");
        ui.send(Message::Fs(vec![FsEvent::Changed(a.clone())]));
        ui.chord("g", MOD | Modifiers::SHIFT);
        ui.wait("elenco", |app| app.git.files().len() == 3);
        ui.chord("n", MOD);
        // Below the tabs and the title: a.txt, sub/b.txt, sub/nuovo/c.txt.
        let row = |i: f32| 62.0 + i * 23.0;
        let index = |app: &App| app.git.popup.as_ref().map(|p| p.index);
        ui.click(60.0, row(0.0));
        ui.wait("prima modifica", |app| index(app) == Some(0));
        assert_eq!(ui.app.doc().buffer().path(), Some(a.as_path()));
        assert_eq!(ui.app.doc().rope().char_to_line(ui.app.primary().head), 19);
        ui.shot("git-list");
        // Again: the next one, then back to the first.
        ui.click(60.0, row(0.0));
        assert_eq!(index(&ui.app), Some(1));
        ui.click(60.0, row(0.0));
        assert_eq!(index(&ui.app), Some(0));
        // Deleted: what it contained.
        ui.click(60.0, row(1.0));
        ui.wait("eliminato", |app| {
            let popup = app.git.popup.as_ref();
            popup.is_some_and(|p| p.old == ["b"] && p.new.is_empty())
        });
        ui.shot("git-deleted");
        // New: just open.
        ui.click(60.0, row(2.0));
        ui.wait("nuovo", |app| app.doc().rope() == "c\n");
        assert!(ui.app.git.popup.is_none());
    }

    #[test]
    fn colors_and_branch_follow_the_repository() {
        let (dir, mut ui) = repo("git-colors");
        let a = dir.write("a.txt", "cambiato\n");
        let b = dir.0.join("sub/b.txt");
        let new = dir.write("nuovo.txt", "x\n");
        let log = dir.write("x.log", "x\n");
        ui.app.ws.open(&log).unwrap();
        ui.app.ws.open(&a).unwrap();
        let created = [&new, &log].map(|p| FsEvent::Created(p.clone()));
        ui.send(Message::Fs(created.to_vec()));
        ui.send(Message::Fs(vec![FsEvent::Changed(a.clone())]));
        let colors = |app: &App| [&a, &b, &new, &log].map(|p| app.git.color(p, &app.theme));
        let theme = ui.app.theme.clone();
        let some = |c| Some(color(c));
        let expected = [
            some(theme.git.modified),
            None,
            some(theme.git.added),
            some(theme.ui.muted),
        ];
        ui.wait("colori", |app| colors(app) == expected);
        ui.shot("git-colors");

        // Staged: the gutter compares with the index, the files with HEAD.
        ui.wait("diff", |app| !kinds(app).is_empty());
        git(&dir, &["add", "-A"]);
        ui.send(Message::Fs(vec![FsEvent::Git]));
        ui.wait("indice", |app| {
            app.current_diff().is_some() && kinds(app).is_empty()
        });
        assert_eq!(colors(&ui.app), expected);

        git(&dir, &["commit", "-q", "-m", "y"]);
        git(&dir, &["switch", "-q", "-c", "altro"]);
        ui.send(Message::Fs(vec![FsEvent::Git]));
        ui.wait("branch", |app| app.git.branch().as_deref() == Some("altro"));
        assert_eq!(colors(&ui.app), [None, None, None, some(theme.ui.muted)]);
    }
}
