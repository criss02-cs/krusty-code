//! Git nell'app: stato del repository della cartella aperta (branch, colori
//! di albero e tab) e differenze dei documenti visibili rispetto all'indice,
//! calcolate in un thread; il popup di una modifica con "Ripristina"; il
//! confronto affiancato con l'ultimo commit, aperto dall'elenco dei file.

mod log;
mod past;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use editor_core::ropey::Rope;
use editor_core::{Command, DocId, Document, PaneId, Range};
use editor_git::{Against, CommitFiles, Head, Hunk, Oid, Snapshot, Status};
use editor_syntax::{Syntax, language};
use iced::futures::channel::oneshot;
use iced::widget::{
    Column, button, column, container, mouse_area, opaque, row, rule, scrollable, space, text,
};
use iced::{Alignment, Color, Element, Font, Length, Task, Theme, mouse};
use past::{Past, PastDiff};

use crate::theme::{AppTheme, color};
use crate::widget::diff::{DiffEvent, DiffView, Side};
use crate::{App, Message, widget};

const SIZE: u32 = 13;
/// Lines shown in the popup, at most, of each side.
const MAX_LINES: usize = 300;
/// Files shown in the list, at most.
const MAX_FILES: usize = 1000;
/// Height of the list of the files, at most, above the commits.
const FILES_HEIGHT: f32 = 280.0;

#[derive(Debug, Clone)]
pub enum Msg {
    /// The repository was read, for this generation of the folder (None: the
    /// reading failed).
    Status(u64, Option<Box<Option<Snapshot>>>),
    Diff(DocId, Against, Diff),
    /// The highlighting of the last commit's text, for a comparison.
    Parsed(DocId, u64, Highlighted),
    /// A click in the list of the changed files.
    Open(PathBuf),
    /// "Ripristina" in the popup.
    Revert,
    Close,
    Compare(PaneId, DiffEvent),
    /// The next or previous change of the comparison.
    Step {
        forward: bool,
    },
    /// From the comparison to the editor.
    Leave,
    /// The commits were read (None: the reading failed).
    Log(log::Key, Option<editor_git::Log>),
    /// "Mostra altri", below the commits.
    MoreCommits,
    /// The title of the commits: hides or shows them.
    ToggleCommits,
    /// A click on a commit: hides or shows its files.
    ToggleCommit(Oid),
    /// The files of a commit (None: the reading failed).
    CommitFiles(Oid, Option<CommitFiles>),
    /// A click on a file of a commit, by position.
    OpenPast(Oid, usize),
    /// Its texts (None: nothing to show).
    Past(Oid, usize, Option<PastDiff>),
    /// From the comparison of a commit to the file of today.
    OpenFile(PathBuf),
}

/// None: no highlighting for this language.
#[derive(Clone)]
pub struct Highlighted(Option<Arc<Syntax>>);

impl std::fmt::Debug for Highlighted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Highlighted")
    }
}

/// The reference text, whole and by lines.
#[derive(Debug)]
struct Base {
    text: String,
    rope: Rope,
}

/// A document shown next to what it was in the last commit, in place of the
/// editor.
pub struct Compare {
    pane: PaneId,
    doc: DocId,
    /// The change the view is on.
    at: usize,
    /// Revision and cursor last seen: a cursor that moves by itself is a
    /// jump, for the editor.
    seen: (u64, Range),
    /// Highlighting of the old text, with the `commits` it is for.
    syntax: Option<(u64, Option<Arc<Syntax>>)>,
    parsing: bool,
    /// A file of a commit, in place of the document (which stays below).
    past: Option<Past>,
}

/// The changes of a document, for the text at `revision`.
#[derive(Debug, Clone, Default)]
pub struct Diff {
    path: PathBuf,
    revision: u64,
    /// The generation of the reference text (see `Git::commits`).
    commits: u64,
    /// None: not tracked (or not a text, or no repository).
    base: Option<Arc<Base>>,
    /// The text compared.
    text: Rope,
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
    docs: HashMap<(DocId, Against), DocGit>,
    pub popup: Option<Popup>,
    pub compare: Option<Compare>,
    /// Bumped to bring the comparison on its change.
    centered: u64,
    history: log::History,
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
            compare: None,
            centered: 0,
            history: log::History::default(),
        }
    }
}

impl Git {
    pub fn folder_changed(&mut self) {
        self.snapshot = None;
        self.history.clear();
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
        match snapshot.status(path) {
            Some(status) => Some(status_color(status, theme)),
            None => snapshot.is_ignored(path).then(|| color(theme.ui.muted)),
        }
    }

    /// The files that differ from the last commit.
    pub fn files(&self) -> &[(PathBuf, Status)] {
        self.snapshot.as_ref().map_or(&[], Snapshot::changes)
    }

    /// The sidebar: the changed files and, below, the commits. `active` is
    /// the file in the editor.
    pub fn view<'a>(
        &'a self,
        root: &Path,
        active: Option<&Path>,
        theme: &AppTheme,
    ) -> Element<'a, Msg> {
        let files = self.files_view(root, active, theme);
        let all = |content| scrollable(content).height(Length::Fill).width(Length::Fill);
        if self.history.is_empty() {
            return all(files).into();
        }
        let title = self.history.title(theme);
        if self.history.collapsed {
            return column![all(files), rule::horizontal(1), title].into();
        }
        let past = self.compare.as_ref().and_then(|c| c.past.as_ref());
        let commits = scrollable(self.history.view(root, past.map(Past::key), theme))
            .height(Length::Fill)
            .width(Length::Fill);
        column![
            container(scrollable(files).width(Length::Fill)).max_height(FILES_HEIGHT),
            rule::horizontal(1),
            title,
            commits,
        ]
        .into()
    }

    fn files_view<'a>(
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
        let mut rows = Column::new().push(title("MODIFICHE", theme));
        for (path, status) in files.iter().take(MAX_FILES) {
            let cell = file_cell(
                (path, *status, None),
                root,
                active == Some(path.as_path()),
                theme,
            );
            rows = rows.push(
                mouse_area(cell)
                    .on_press(Msg::Open(path.clone()))
                    .interaction(mouse::Interaction::Pointer),
            );
        }
        if files.len() > MAX_FILES {
            rows = rows.push(note(format!("… altri {} file", files.len() - MAX_FILES)));
        }
        rows.into()
    }

    fn diff(&self, id: DocId, against: Against) -> Option<&Diff> {
        self.docs.get(&(id, against))?.last.as_ref()
    }

    /// The changes of the comparison open, if they are known.
    fn compared_hunks(&self) -> &[Hunk] {
        let Some(compare) = &self.compare else {
            return &[];
        };
        match &compare.past {
            Some(past) => past.hunks(),
            None => self
                .diff(compare.doc, Against::Head)
                .map_or(&[], |d| &d.hunks),
        }
    }

    /// The marks of a document. While a new diff is computed, the last one
    /// moved with the text.
    pub fn changes(&self, id: DocId, doc: &Document) -> Vec<widget::Change> {
        let Some(diff) = self.diff(id, Against::Index) else {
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

fn status_color(status: Status, theme: &AppTheme) -> Color {
    let git = &theme.git;
    color(match status {
        Status::New => git.added,
        Status::Modified => git.modified,
        Status::Deleted => git.removed,
        Status::Conflict => git.conflict,
    })
}

/// A changed file: name, folder and the letter of its status; with its old
/// path, if it was renamed.
fn file_cell<'a>(
    (path, status, from): (&Path, Status, Option<&Path>),
    root: &Path,
    selected: bool,
    theme: &AppTheme,
) -> Element<'a, Msg> {
    let muted = color(theme.ui.muted);
    let tint = status_color(status, theme);
    let letter = match status {
        _ if from.is_some() => "R",
        Status::New => "N",
        Status::Modified => "M",
        Status::Deleted => "E",
        Status::Conflict => "!",
    };
    let shown = |p: &Path| {
        let p = p.strip_prefix(root).unwrap_or(p);
        p.to_string_lossy().replace('\\', "/")
    };
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut folder = shown(path.parent().unwrap_or(path));
    if let Some(from) = from {
        folder = format!("{folder} ← {}", shown(from));
    }
    let one_line = |s: String| text(s).size(SIZE).wrapping(text::Wrapping::None);
    let label = row![
        one_line(name.into_owned()).color(tint),
        one_line(folder).size(SIZE - 1).color(muted),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    let bg = selected.then(|| color(theme.ui.current_line).into());
    container(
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
    })
    .into()
}

fn title<'a>(label: &'a str, theme: &AppTheme) -> Element<'a, Msg> {
    container(text(label).size(11).color(color(theme.ui.muted)))
        .padding([6, 10])
        .into()
}

fn tool<'a>(label: &'a str, msg: Msg) -> button::Button<'a, Message> {
    button(text(label).size(SIZE - 1).wrapping(text::Wrapping::None))
        .padding([2, 8])
        .style(button::text)
        .on_press(Message::Git(msg))
}

/// A comparison of `count` changes below its header.
fn compare_frame<'a>(
    title: String,
    count: usize,
    tools: Element<'a, Message>,
    body: Element<'a, Message>,
    theme: &AppTheme,
) -> Element<'a, Message> {
    let ui = theme.ui;
    let title = text(title).size(SIZE - 1).wrapping(text::Wrapping::None);
    let steps = (count > 1).then(|| {
        row![
            tool("↑", Msg::Step { forward: false }),
            tool("↓", Msg::Step { forward: true })
        ]
    });
    let header = row![
        container(title.color(color(ui.muted)))
            .width(Length::Fill)
            .clip(true),
        steps,
        tools,
    ]
    .spacing(4)
    .align_y(Alignment::Center);
    let header = container(header)
        .padding([2, 10])
        .width(Length::Fill)
        .style(move |_| container::background(color(ui.panel)));
    let view = container(column![header, body])
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| container::background(color(ui.background)));
    // Nothing for the editor below.
    opaque(view)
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
        let mut tasks = vec![
            self.sync_git_status(),
            self.sync_git_log(),
            self.sync_compare(),
        ];
        let compare = self.git.compare.as_ref();
        let compared = compare.filter(|c| c.past.is_none()).map(|c| c.doc);
        self.git.docs.retain(|(id, against), _| {
            self.ws.get(*id).is_some() && (*against == Against::Index || compared == Some(*id))
        });
        for id in self.ws.visible() {
            tasks.push(self.sync_git_diff(id, Against::Index));
            if compared == Some(id) {
                tasks.push(self.sync_git_diff(id, Against::Head));
            }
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

    fn sync_git_diff(&mut self, id: DocId, against: Against) -> Task<Message> {
        let Some(doc) = self.ws.get(id) else {
            return Task::none();
        };
        let Some(path) = doc.buffer().path() else {
            return Task::none();
        };
        let (revision, commits) = (doc.revision(), self.git.commits);
        let entry = self.git.docs.entry((id, against)).or_default();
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
            text: rope.clone(),
            ..Diff::default()
        };
        let failed = diff.clone();
        background(
            move || {
                let base = known.unwrap_or_else(|| {
                    let text = editor_git::base(&diff.path, against)?;
                    let rope = Rope::from_str(&text);
                    Some(Arc::new(Base { text, rope }))
                });
                let hunks = base
                    .as_deref()
                    .map(|base| editor_git::hunks(&base.text, &rope.to_string()));
                Diff {
                    base,
                    hunks: hunks.unwrap_or_default(),
                    ..diff
                }
            },
            move |diff| Msg::Diff(id, against, diff.unwrap_or_else(|| failed.clone())),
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
            Msg::Diff(id, against, diff) => {
                if let Some(entry) = self.git.docs.get_mut(&(id, against)) {
                    entry.running = false;
                    entry.last = Some(diff);
                }
            }
            Msg::Parsed(id, commits, Highlighted(syntax)) => {
                if let Some(compare) = self.git.compare.as_mut().filter(|c| c.doc == id) {
                    compare.parsing = false;
                    compare.syntax = Some((commits, syntax));
                }
            }
            Msg::Compare(pane, event) => return self.compare_event(pane, event),
            Msg::Step { forward } => {
                let n = self.git.compared_hunks().len();
                if let Some(compare) = &mut self.git.compare
                    && n > 0
                {
                    let at = compare.at.min(n - 1);
                    compare.at = if forward { at + 1 } else { at + n - 1 } % n;
                    self.git.centered += 1;
                }
            }
            Msg::Leave => self.leave_compare(None),
            Msg::Close => self.git.popup = None,
            Msg::Revert => self.revert_change(),
            Msg::Open(path) => return self.open_change(&path),
            Msg::Log(key, log) => self.log_read(key, log),
            Msg::MoreCommits => self.more_commits(),
            Msg::ToggleCommits => self.git.history.toggle(),
            Msg::ToggleCommit(oid) => return self.toggle_commit(oid),
            Msg::CommitFiles(oid, files) => self.git.history.files_read(oid, files),
            Msg::OpenPast(oid, index) => return self.open_past(oid, index),
            Msg::Past(oid, index, diff) => self.past_read((oid, index), diff),
            Msg::OpenFile(path) => return self.open_from_past(path),
        }
        Task::none()
    }

    /// A file of the list: compared with the last commit, from its first
    /// change. A new file has nothing to be compared with.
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
        let doc = self.ws.active_id();
        if doc != before {
            self.nav.push(from);
        }
        let snapshot = self.git.snapshot.as_ref();
        if snapshot.and_then(|s| s.status(path)) != Some(Status::New) {
            self.git.centered += 1;
            self.git.compare = Some(Compare {
                pane: self.ws.pane(),
                doc,
                at: 0,
                seen: (self.doc().revision(), self.primary()),
                syntax: None,
                parsing: false,
                past: None,
            });
        }
        task
    }

    /// The document compared in `pane`, if it is the one shown there.
    pub(crate) fn comparing(&self, pane: PaneId) -> Option<DocId> {
        let compare = self.git.compare.as_ref().filter(|c| c.pane == pane)?;
        (self.ws.active_in(pane) == Some(compare.doc)).then_some(compare.doc)
    }

    /// Leaves the comparison if its tab was closed, or if something moved
    /// the cursor (a jump): the editor must show it. Otherwise prepares the
    /// highlighting of the text on the left.
    fn sync_compare(&mut self) -> Task<Message> {
        let Some(compare) = &mut self.git.compare else {
            return Task::none();
        };
        let doc = self.ws.get(compare.doc);
        let Some(doc) = doc.filter(|_| self.ws.tabs(compare.pane).contains(&compare.doc)) else {
            self.git.compare = None;
            return Task::none();
        };
        let now = (doc.revision(), doc.selection(compare.pane).primary());
        if now.0 == compare.seen.0 && now.1 != compare.seen.1 {
            self.git.compare = None;
            return Task::none();
        }
        if compare.past.is_some() {
            // The document is hidden: what changes it must show it.
            if now != compare.seen {
                self.git.compare = None;
            }
            return Task::none();
        }
        compare.seen = now;
        let id = compare.doc;
        let diff = self.git.docs.get(&(id, Against::Head));
        let Some(Diff {
            path,
            commits,
            base: Some(base),
            ..
        }) = diff.and_then(|d| d.last.as_ref())
        else {
            return Task::none();
        };
        let done = compare.syntax.as_ref().is_some_and(|(c, _)| c == commits);
        let Some(language) = language::for_path(path).filter(|_| !done && !compare.parsing) else {
            return Task::none();
        };
        compare.parsing = true;
        let (base, commits) = (base.rope.clone(), *commits);
        background(
            move || {
                let mut syntax = Syntax::new(language)?;
                syntax.parse(&base, None);
                Some(Arc::new(syntax))
            },
            move |syntax| Msg::Parsed(id, commits, Highlighted(syntax.flatten())),
        )
    }

    /// Puts the cursor on a line of the text compared, in the editor.
    fn leave_compare(&mut self, line: Option<usize>) {
        let Some(compare) = self.git.compare.take() else {
            return;
        };
        if compare.past.is_some() {
            self.focus_pane(compare.pane);
            return;
        }
        let diff = self.git.docs.get(&(compare.doc, Against::Head));
        let Some(diff) = diff.and_then(|d| d.last.as_ref()) else {
            return;
        };
        let line = line.or_else(|| diff.hunks.get(compare.at).map(|h| h.new.start));
        let revision = diff.revision;
        self.focus_pane(compare.pane);
        let Some(line) = line else { return };
        let doc = self.doc();
        let line = doc.map_line(revision, line);
        let pos = doc.rope().line_to_char(line);
        self.execute(Command::SetCursor { pos, extend: false });
        self.center += 1;
    }

    fn compare_event(&mut self, pane: PaneId, event: DiffEvent) -> Task<Message> {
        self.focus_pane(pane);
        self.sidebar.focused = false;
        let past = self.git.compare.as_ref().is_some_and(|c| c.past.is_some());
        match event {
            DiffEvent::Focus => {}
            // Nothing to write on: the document below is another one.
            _ if past => {}
            DiffEvent::Run(cmd) => return self.run(cmd),
            DiffEvent::Edit { line } => self.leave_compare(Some(line)),
            DiffEvent::Revert { hunk } => self.revert_hunk(Against::Head, hunk),
        }
        Task::none()
    }

    /// The comparison that covers the editor of `pane`, or nothing.
    pub(crate) fn compare_view(&self, pane: PaneId) -> Element<'_, Message> {
        let (Some(id), Some(compare)) = (self.comparing(pane), &self.git.compare) else {
            return space().into();
        };
        if let Some(past) = &compare.past {
            return self.past_view(pane, compare, past);
        }
        let diff = self.git.docs.get(&(id, Against::Head));
        let diff = diff.and_then(|d| d.last.as_ref());
        let count = diff.map_or(0, |d| d.hunks.len());
        let title = match diff {
            None => "Confronto in corso…".to_owned(),
            Some(d) if d.base.is_none() => "Niente da confrontare nell'ultimo commit".to_owned(),
            Some(_) => match count {
                0 => "Nessuna differenza dall'ultimo commit".to_owned(),
                n => format!(
                    "Ultimo commit → testo attuale    {} di {n}",
                    compare.at.min(n - 1) + 1
                ),
            },
        };
        let body: Element<'_, Message> = match diff {
            Some(Diff {
                base: Some(base),
                text,
                hunks,
                revision,
                commits,
                ..
            }) => {
                let old = Side {
                    text: &base.rope,
                    syntax: compare
                        .syntax
                        .as_ref()
                        .filter(|(c, _)| c == commits)
                        .and_then(|(_, s)| s.as_deref()),
                };
                // The tree is the one of the current text.
                let current = self.ws.get(id).is_some_and(|d| d.revision() == *revision);
                let syntax = self.syntaxes.get(&id).filter(|_| current);
                let new = Side {
                    text,
                    syntax: syntax.and_then(|s| s.syntax.as_ref()),
                };
                DiffView::new(
                    old,
                    new,
                    hunks,
                    &self.theme,
                    &self.settings.font,
                    move |e| Message::Git(Msg::Compare(pane, e)),
                    (&self.keymap, self.chord.is_some()),
                )
                .active(pane == self.ws.pane())
                .center(self.git.centered, compare.at)
                .into()
            }
            _ => space().height(Length::Fill).into(),
        };
        let leave = tool("Apri nell'editor", Msg::Leave);
        compare_frame(title, count, leave.into(), body, &self.theme)
    }

    /// The diff of the active document, if it is for its current text.
    fn current_diff(&self, against: Against) -> Option<(&str, &[Hunk])> {
        let diff = self.git.diff(self.ws.active_id(), against)?;
        let base = diff.base.as_ref()?.text.as_str();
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
            .current_diff(Against::Index)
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
        if popup.doc == self.ws.active_id() {
            self.revert_hunk(Against::Index, popup.index);
        }
    }

    fn revert_hunk(&mut self, against: Against, index: usize) {
        let edit = self.current_diff(against).and_then(|(base, hunks)| {
            let revert = editor_git::revert(base, hunks.get(index)?);
            let rope = self.doc().rope();
            Some((
                rope.line_to_char(revert.lines.start),
                rope.line_to_char(revert.lines.end),
                revert.text,
            ))
        });
        if let Some(edit) = edit {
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
        let ready = app.current_diff(Against::Index).is_some();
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
                app.current_diff(Against::Index).is_some() && kinds(app).len() == left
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
        let hunks = |app: &App| app.current_diff(Against::Head).map(|(_, h)| h.len());
        let pane = ui.app.ws.pane();
        ui.click(60.0, row(0.0));
        ui.wait("confronto", |app| hunks(app) == Some(2));
        let id = ui.app.ws.active_id();
        assert_eq!(ui.app.doc().buffer().path(), Some(a.as_path()));
        assert_eq!(ui.app.comparing(pane), Some(id));
        ui.shot("git-compare");
        // Read-only: the keyboard is not the editor's.
        ui.type_text("x");
        assert!(!ui.app.doc().is_modified());
        // The arrow of the first change, then undo.
        let before = ui.app.doc().rope().to_string();
        ui.app.git.centered += 1;
        ui.frame();
        ui.send(Message::Git(Msg::Compare(
            pane,
            DiffEvent::Revert { hunk: 0 },
        )));
        ui.wait("ripristinata", |app| hunks(app) == Some(1));
        assert!(ui.app.doc().rope().to_string().contains("riga 20\n"));
        ui.chord("z", MOD);
        ui.wait("annullato", |app| hunks(app) == Some(2));
        assert_eq!(ui.app.doc().rope().to_string(), before);
        assert_eq!(ui.app.comparing(pane), Some(id));
        // The second change, opened in the editor, which has the keyboard.
        ui.send(Message::Git(Msg::Step { forward: true }));
        ui.send(Message::Git(Msg::Leave));
        ui.settle();
        assert_eq!(ui.app.comparing(pane), None);
        assert_eq!(ui.app.doc().rope().char_to_line(ui.app.primary().head), 27);
        ui.type_text("x");
        assert!(ui.app.doc().rope().to_string().contains("xriga 29"));
        ui.chord("z", MOD);
        // Esc, and another tab.
        ui.click(60.0, row(0.0));
        ui.wait("di nuovo", |app| hunks(app) == Some(2));
        ui.key(Named::Escape, Modifiers::empty());
        assert_eq!(ui.app.comparing(pane), None);
        ui.type_text("y");
        assert!(ui.app.doc().is_modified());
        ui.chord("z", MOD);
        // A double click on a line edits it.
        ui.click(60.0, row(0.0));
        ui.wait("ancora", |app| hunks(app) == Some(2));
        ui.click(800.0, 100.0);
        ui.press();
        ui.release();
        assert_eq!(ui.app.comparing(pane), None);
        // Deleted: what it contained.
        ui.click(60.0, row(1.0));
        ui.wait("eliminato", |app| hunks(app) == Some(1));
        assert_eq!(ui.app.doc().rope().len_chars(), 0);
        ui.shot("git-deleted");
        // New: just open.
        ui.click(60.0, row(2.0));
        ui.wait("nuovo", |app| app.doc().rope() == "c\n");
        assert_eq!(ui.app.comparing(pane), None);
    }

    #[test]
    fn the_comparison_is_colored_and_aligned() {
        let (dir, mut ui) = repo("git-compare");
        let old = "# Prova\n[a]\nnome = \"uno\"\nvecchia = 1\n\n[b]\nfine = true";
        let path = dir.write("c.toml", old);
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", "c"]);
        let new = "# Prova\n[a]\nnome = \"due\"\n\n[b]\nfine = true\n\naltro = 2";
        dir.write("c.toml", new);
        // Also staged: the comparison is with the commit.
        git(&dir, &["add", "-A"]);
        ui.send(Message::Fs(vec![FsEvent::Git]));
        ui.wait("elenco", |app| app.git.files().len() == 1);
        ui.send(Message::Git(Msg::Open(path)));
        let colored = |app: &App| {
            let syntax = app.git.compare.as_ref().and_then(|c| c.syntax.as_ref());
            syntax.is_some_and(|(_, s)| s.is_some())
        };
        ui.wait("colori", colored);
        assert_eq!(ui.app.current_diff(Against::Head).unwrap().1.len(), 2);
        ui.shot("git-toml");
        ui.chord("\\", MOD);
        ui.frame();
        ui.shot("git-compare-split");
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
            app.current_diff(Against::Index).is_some() && kinds(app).is_empty()
        });
        assert_eq!(colors(&ui.app), expected);

        git(&dir, &["commit", "-q", "-m", "y"]);
        git(&dir, &["switch", "-q", "-c", "altro"]);
        ui.send(Message::Fs(vec![FsEvent::Git]));
        ui.wait("branch", |app| app.git.branch().as_deref() == Some("altro"));
        assert_eq!(colors(&ui.app), [None, None, None, some(theme.ui.muted)]);
    }
}
