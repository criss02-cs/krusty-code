//! Git nell'app: stato del repository della cartella aperta (branch, colori
//! di albero e tab) e differenze dei documenti visibili rispetto all'indice,
//! calcolate in un thread; il popup di una modifica con "Ripristina"; il
//! confronto affiancato con l'ultimo commit, aperto dall'elenco dei file.

mod auto_fetch;
mod blame;
mod branch;
mod conflicts;
mod log;
mod menu;
mod operation;
mod past;
mod remote;

pub use branch::Purpose;
pub use remote::Op;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use editor_core::ropey::Rope;
use editor_core::{Command, DocId, Document, PaneId, Range};
use editor_git::{Against, CommitFiles, Head, Hunk, Oid, Snapshot, Status};
use editor_syntax::{Syntax, language};
use iced::widget::tooltip::Position;
use iced::widget::{
    Column, button, column, container, mouse_area, opaque, row, scrollable, space, text,
};
use iced::{Alignment, Color, Element, Length, Padding, Task};
use past::{Past, PastDiff};

use crate::theme::{AppTheme, color};
use crate::ui::{self, GRID, Icon, Kind, RowState};
use crate::widget::diff::{DiffEvent, DiffView, Side};
use crate::widget::fold::Fold;
use crate::{App, Message, widget};

const SIZE: u32 = 13;
/// Lines shown in the popup, at most, of each side.
const MAX_LINES: usize = 300;
/// Files shown in the list, at most.
const MAX_FILES: usize = 1000;
/// Height of the list of the files, at most, above the commits, until
/// another is chosen with the mouse.
const FILES_HEIGHT: f32 = 280.0;

/// A row chosen in a list of the omnibar.
#[derive(Debug, Clone, PartialEq)]
pub enum Choice {
    ShowStash(editor_git::Stash),
    Unstash(editor_git::Stash),
    DropStash(editor_git::Stash),
    /// A file of a stash, with the commit it was put aside on.
    StashFile(past::Key, Option<Oid>, editor_git::CommitFile),
    DeleteBranch(String),
    RenameBranch {
        from: String,
        to: String,
    },
}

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
    /// The edge above the commits was dragged: the height of the files
    /// (None: as many as they are).
    ResizeFiles(Option<f32>),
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
    /// The branches, for the list (None: the reading failed).
    Branches(
        Purpose,
        Option<Box<Result<Option<editor_git::Branches>, String>>>,
    ),
    /// Whether it was forced, and what git said.
    BranchDeleted(String, bool, Option<Result<String, String>>),
    /// `git switch` ended: the name of the branch, or what git said.
    Switched(editor_git::Switch, bool, Option<Result<String, String>>),
    /// The commit message was edited.
    Message(String),
    FocusMessage,
    Run(remote::Op),
    /// A commit, push or pull ended: what to say, or what git said.
    Done(remote::Op, Option<Result<String, String>>),
    /// "Correggi l'ultimo": on or off.
    ToggleAmend,
    /// Asks for the changes put aside, and shows them.
    Stashes,
    StashList(Option<Result<Vec<editor_git::Stash>, String>>),
    Conflict(conflicts::ConflictMsg),
    /// The merge or rebase stopped halfway.
    Continue,
    Abort,
    /// Time for another (the generation of its timer).
    AutoFetch(u64),
    AutoFetched(u64, Option<Result<(), String>>),
    StashFiles(editor_git::Stash, Option<Result<CommitFiles, String>>),
    /// The blame of a document at a commit (None: not readable).
    Blame(DocId, Oid, Option<editor_git::Blame>),
    /// The files of the commit of a line, with file and line there.
    LineCommit(Oid, PathBuf, usize, Option<CommitFiles>),
    /// A file into the index (true) or out of it.
    Stage(PathBuf, bool),
    StageAll(bool),
    /// "Metti in staging" in the popup of a change.
    StageChange,
    /// The menu of a changed file, or (true) of a staged one.
    RightClick(PathBuf, Status, bool),
    Menu(menu::Action),
    CloseMenu,
    /// The text of a file in the last commit (None: it has none).
    Head(Option<(PathBuf, String)>),
    /// For a discard, whether the file is in the last commit.
    FileDone(PathBuf, menu::FileOp, Option<Result<bool, String>>),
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
    /// The height of the changed files chosen with the mouse.
    pub files_height: Option<f32>,
    docs: HashMap<(DocId, Against), DocGit>,
    pub popup: Option<Popup>,
    pub compare: Option<Compare>,
    /// Bumped to bring the comparison on its change.
    centered: u64,
    history: log::History,
    /// The commit message being written.
    message: String,
    /// The commit the next one replaces, with its message.
    amend: Option<(Oid, String)>,
    /// A commit, push or pull running.
    busy: Option<remote::Op>,
    blames: HashMap<DocId, blame::DocBlame>,
    /// One is being read.
    blaming: bool,
    /// The menu of a changed file (right click).
    menu: Option<menu::FileMenu>,
    auto_fetch: auto_fetch::AutoFetch,
    /// The visible documents in conflict.
    conflicts: HashMap<DocId, conflicts::DocConflicts>,
}

impl Default for Git {
    fn default() -> Self {
        Self {
            snapshot: None,
            files_height: None,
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
            message: String::new(),
            amend: None,
            busy: None,
            blames: HashMap::new(),
            blaming: false,
            menu: None,
            auto_fetch: auto_fetch::AutoFetch::default(),
            conflicts: HashMap::new(),
        }
    }
}

impl Git {
    pub fn folder_changed(&mut self) {
        self.snapshot = None;
        self.amend = None;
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

    /// The letter of a changed file.
    pub fn letter(&self, path: &Path, theme: &AppTheme) -> Option<(&'static str, Color)> {
        let status = self.snapshot.as_ref()?.status(path)?;
        Some((status_letter(status), status_color(status, theme)))
    }

    pub fn change_count(&self) -> usize {
        self.files().len()
    }

    /// The files that differ from the last commit.
    pub fn files(&self) -> &[(PathBuf, Status)] {
        self.snapshot.as_ref().map_or(&[], Snapshot::changes)
    }

    /// Those of them the next commit has.
    fn staged(&self) -> &[(PathBuf, Status)] {
        self.snapshot.as_ref().map_or(&[], Snapshot::staged)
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
        let inset = Padding::from([0.0, 1.5 * GRID]);
        let list = |content: Element<'a, Msg>| {
            scrollable(container(content).padding(inset))
                .direction(ui::list_bar())
                .style(ui::scroll_style(theme.ui))
                .width(Length::Fill)
        };
        let all = |content: Element<'a, Msg>| list(content).height(Length::Fill);
        let below: Element<'a, Msg> = if self.history.is_empty() {
            all(files).into()
        } else {
            let past = self.compare.as_ref().and_then(|c| c.past.as_ref());
            let commits = self.history.view(root, past.map(Past::key), theme);
            Fold::new(
                list(files),
                column![
                    ui::divider(theme),
                    container(self.history.title(theme)).padding([GRID, 1.5 * GRID])
                ],
                all(commits),
                !self.history.collapsed,
                FILES_HEIGHT,
            )
            .resizable(self.files_height, Msg::ResizeFiles)
            .into()
        };
        // Above, outside what changes when the commits arrive: the field
        // keeps its focus. Outside a repository there is nothing to commit.
        let commit: Element<'a, Msg> = match &self.snapshot {
            Some(_) => container(self.commit_box(theme)).padding(inset).into(),
            None => space().into(),
        };
        column![commit, below].into()
    }

    fn files_view<'a>(
        &'a self,
        root: &Path,
        active: Option<&Path>,
        theme: &AppTheme,
    ) -> Element<'a, Msg> {
        let muted = color(theme.ui.muted);
        let note =
            |s: String| container(text(s).size(ui::TEXT).color(muted)).padding([GRID, 2.0 * GRID]);
        let snapshot = self.snapshot.as_ref();
        let Some(snapshot) = snapshot.filter(|s| !s.changes().is_empty()) else {
            let label = match &self.snapshot {
                Some(_) => t!("No changes since the last commit"),
                None if self.running => t!("Reading the repository…"),
                None => t!("The folder is not in a git repository"),
            };
            return note(label.to_owned()).into();
        };
        let icon = |icon, message, words| {
            let button = ui::small_icon_button(icon, false, theme).on_press(message);
            ui::tip(button, words, Position::Bottom, theme)
        };
        let mut rows = Column::new();
        for (files, staged) in [(snapshot.staged(), true), (snapshot.unstaged(), false)] {
            if files.is_empty() {
                continue;
            }
            let (words, tools) = if staged {
                let all = icon(Icon::Minimize, Msg::StageAll(false), t!("Unstage all"));
                (t!("Staged"), row![all])
            } else {
                let aside = Msg::Run(Op::Stash);
                let tools = row![
                    icon(Icon::Archive, aside, t!("Stash everything")),
                    icon(Icon::Plus, Msg::StageAll(true), t!("Stage all")),
                ];
                (t!("Changes"), tools)
            };
            let words = title(&format!("{words} ({})", files.len()), theme);
            rows = rows
                .push(row![container(words).width(Length::Fill), tools].align_y(Alignment::Center));
            for (path, status) in files.iter().take(MAX_FILES) {
                let (which, words) = if staged {
                    (Icon::Minimize, t!("Unstage"))
                } else {
                    (Icon::Plus, t!("Stage"))
                };
                let button = icon(which, Msg::Stage(path.clone(), !staged), words);
                let row = file_row(
                    (path, *status, None),
                    root,
                    active == Some(path.as_path()),
                    Msg::Open(path.clone()),
                    Some(button),
                    theme,
                );
                let menu = Msg::RightClick(path.clone(), *status, staged);
                rows = rows.push(mouse_area(row).on_right_press(menu));
            }
            if files.len() > MAX_FILES {
                rows = rows.push(note(tf!("… {n} more files", n = files.len() - MAX_FILES)));
            }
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
        Status::New | Status::Untracked => git.added,
        Status::Modified => git.modified,
        Status::Deleted => git.removed,
        Status::Conflict => git.conflict,
    })
}

fn status_letter(status: Status) -> &'static str {
    match status {
        Status::New => "A",
        Status::Untracked => "U",
        Status::Modified => "M",
        Status::Deleted => "D",
        Status::Conflict => "!",
    }
}

/// A changed file: name, folder and the letter of its status; with its old
/// path, if it was renamed. The `tools` are there under the mouse.
fn file_row<'a>(
    (path, status, from): (&Path, Status, Option<&Path>),
    root: &Path,
    selected: bool,
    message: Msg,
    tools: Option<Element<'a, Msg>>,
    theme: &AppTheme,
) -> Element<'a, Msg> {
    let letter = if from.is_some() {
        "R"
    } else {
        status_letter(status)
    };
    let shown = |p: &Path| {
        let p = p.strip_prefix(root).unwrap_or(p);
        p.to_string_lossy().replace('\\', "/")
    };
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut folder = shown(path.parent().unwrap_or(path));
    if let Some(from) = from {
        folder = tf!("{folder} (was {old})", folder, old = shown(from));
    }
    let label = row![
        ui::elided(name.into_owned(), ui::TEXT, None),
        ui::elided(folder, ui::SMALL, Some(color(theme.ui.muted))),
    ]
    .spacing(2.0 * GRID)
    .align_y(Alignment::Center);
    let state = if selected {
        RowState::Active
    } else {
        RowState::Normal
    };
    let content = row![
        ui::file_mark(path, theme),
        container(label).width(Length::Fill),
    ]
    .spacing(2.0 * GRID)
    .align_y(Alignment::Center);
    let letter = ui::letter(letter, status_color(status, theme));
    let content: Element<'a, Msg> = match tools {
        Some(tools) => ui::row_tools(content, tools, letter),
        None => row![content, letter]
            .spacing(2.0 * GRID)
            .align_y(Alignment::Center)
            .into(),
    };
    ui::list_row(content, state, theme).on_press(message).into()
}

fn title<'a>(label: &str, theme: &AppTheme) -> Element<'a, Msg> {
    container(ui::caption(label, theme))
        .padding([1.5 * GRID, 2.0 * GRID])
        .into()
}

fn tool<'a>(label: &'a str, msg: Msg, theme: &AppTheme) -> button::Button<'a, Message> {
    ui::action(label, Kind::Secondary, theme)
        .padding([0.5 * GRID, 2.0 * GRID])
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
    let title = ui::small(title);
    let step = |icon, forward| {
        ui::small_icon_button(icon, false, theme).on_press(Message::Git(Msg::Step { forward }))
    };
    let steps = (count > 1).then(|| row![step(Icon::ArrowUp, false), step(Icon::ArrowDown, true)]);
    let header = row![
        container(title.color(color(ui.muted)))
            .width(Length::Fill)
            .clip(true),
        steps,
        tools,
    ]
    .spacing(GRID)
    .align_y(Alignment::Center);
    let header = container(header)
        .padding([GRID, 3.0 * GRID])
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
    Task::perform(crate::background::run("git", f), move |result| {
        Message::Git(on_result(result))
    })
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
        self.sync_conflicts();
        let mut tasks = vec![
            self.sync_git_status(),
            self.sync_git_log(),
            self.sync_compare(),
            self.sync_blame(),
            self.sync_auto_fetch(),
        ];
        let compare = self.git.compare.as_ref();
        let compared = compare.filter(|c| c.past.is_none()).map(|c| c.doc);
        let blamed = self.blamed();
        let with_head = |id| compared == Some(id) || blamed == Some(id);
        self.git.docs.retain(|(id, against), _| {
            self.ws.get(*id).is_some() && (*against == Against::Index || with_head(*id))
        });
        for id in self.ws.visible() {
            tasks.push(self.sync_git_diff(id, Against::Index));
            if with_head(id) {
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
                        tracing::warn!("stato di git non leggibile: {e}");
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
                    self.git.check_amend();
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
            Msg::ResizeFiles(height) => self.git.files_height = height,
            Msg::ToggleCommit(oid) => return self.toggle_commit(oid),
            Msg::CommitFiles(oid, files) => self.git.history.files_read(oid, files),
            Msg::OpenPast(oid, index) => return self.open_past(oid, index),
            Msg::Past(oid, index, diff) => self.past_read((oid, index), diff),
            Msg::OpenFile(path) => return self.open_from_past(path),
            Msg::Branches(purpose, result) => return self.branches_read(purpose, result),
            Msg::BranchDeleted(name, force, result) => self.branch_deleted(name, force, result),
            Msg::Switched(to, aside, result) => self.switched(to, aside, result),
            Msg::Message(message) => self.git.message = message,
            Msg::FocusMessage => return iced::widget::operation::focus(remote::MESSAGE_ID),
            Msg::Run(op) => return self.git_run(op),
            Msg::Done(op, result) => self.git_done(op, result),
            Msg::ToggleAmend => {
                self.git.toggle_amend();
                return iced::widget::operation::focus(remote::MESSAGE_ID);
            }
            Msg::Stashes => return self.open_stashes(),
            Msg::StashList(result) => return self.stashes_read(result),
            Msg::Continue => return self.continue_operation(),
            Msg::Abort => return self.ask_abort(),
            Msg::Conflict(msg) => return self.conflict_message(msg),
            Msg::AutoFetch(generation) => return self.auto_fetch(generation),
            Msg::AutoFetched(generation, result) => return self.auto_fetched(generation, result),
            Msg::StashFiles(stash, files) => return self.stash_read(stash, files),
            Msg::Blame(id, commit, blame) => self.blame_read(id, commit, blame),
            Msg::LineCommit(oid, path, line, files) => {
                return self.line_commit_read(oid, &path, line, files);
            }
            Msg::Stage(path, stage) => {
                let op = if stage {
                    menu::FileOp::Stage
                } else {
                    menu::FileOp::Unstage
                };
                return self.git_file_op(path, op);
            }
            Msg::StageAll(stage) => return self.stage_everything(stage),
            Msg::StageChange => return self.stage_change(),
            Msg::RightClick(path, status, staged) => self.git_menu(path, status, staged),
            Msg::Menu(action) => return self.git_menu_action(action),
            Msg::CloseMenu => self.git.menu = None,
            Msg::Head(read) => self.head_read(read),
            Msg::FileDone(path, op, result) => {
                return self.git_file_done(path, op, result);
            }
        }
        Task::none()
    }

    pub(crate) fn git_choice(&mut self, choice: Choice) -> Task<Message> {
        match choice {
            Choice::ShowStash(stash) => self.show_stash(stash),
            Choice::Unstash(stash) => self.unstash(stash),
            Choice::DropStash(stash) => {
                self.show_modal(crate::modal::Modal::ConfirmDropStash { stash });
                Task::none()
            }
            Choice::StashFile(key, parent, file) => self.show_past(key, parent, file, None),
            Choice::DeleteBranch(name) => self.delete_branch(name, false),
            Choice::RenameBranch { from, to } => self.rename_branch(from, to),
        }
    }

    /// A file of the list: compared with the last commit, from its first
    /// change. A new file has nothing to be compared with.
    fn open_change(&mut self, path: &Path) -> Task<Message> {
        if path.is_dir() {
            return Task::none();
        }
        let known = self.git.snapshot.as_ref();
        if known.and_then(|s| s.status(path)) == Some(Status::Conflict) {
            return self.open_conflict(path.to_path_buf());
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
        if !matches!(
            snapshot.and_then(|s| s.status(path)),
            Some(Status::New | Status::Untracked)
        ) {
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
        let Some(language) = language::detect(Some(path), &base.rope)
            .filter(|_| !done && !compare.parsing && !crate::huge::is_huge(&base.rope))
        else {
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
            None => t!("Comparing…").to_owned(),
            Some(d) if d.base.is_none() => t!("Nothing to compare in the last commit").to_owned(),
            Some(_) => match count {
                0 => t!("No differences from the last commit").to_owned(),
                n => tf!(
                    "Last commit → current text    {i} of {n}",
                    i = compare.at.min(n - 1) + 1,
                    n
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
        let leave = tool(t!("Open in the editor"), Msg::Leave, &self.theme);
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

    /// The change goes into the index as it is.
    fn stage_change(&mut self) -> Task<Message> {
        let Some(popup) = self.git.popup.take() else {
            return Task::none();
        };
        let hunks = self.current_diff(Against::Index).map(|(_, h)| h);
        let Some(chosen) = hunks.and_then(|h| h.get(popup.index)).cloned() else {
            return Task::none();
        };
        self.stage_changes(|hunk| (*hunk == chosen).then(|| hunk.clone()))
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
            reachable: false,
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
                        .font(crate::ui::MONO)
                        .wrapping(text::Wrapping::None)
                };
                row![mono(sign.to_owned()).color(tint), mono(s)]
                    .spacing(8)
                    .into()
            };
            let shown = side.iter().take(MAX_LINES);
            let mut rows: Vec<Element<'_, Msg>> = shown.map(|s| line(sign, s.clone())).collect();
            if side.len() > MAX_LINES {
                let more = tf!("… {more} more lines", more = side.len() - MAX_LINES);
                rows.push(line(" ", more));
            }
            if !rows.is_empty() {
                let block = container(Column::with_children(rows)).padding([2, 6]);
                lines = lines
                    .push(block.style(move |_| container::background(Color { a: 0.13, ..tint })));
            }
        }
        let title = match (self.old.len(), self.new.len()) {
            (0, n) => tf!("Lines added: {n}", n),
            (n, 0) => tf!("Lines removed: {n}", n),
            (old, new) => tf!("Lines changed: {old} → {new}", old, new),
        };
        let header = row![
            ui::small(title).color(color(theme.ui.muted)),
            space().width(6.0 * GRID),
            ui::action(t!("Stage"), Kind::Secondary, theme)
                .padding([0.5 * GRID, 2.0 * GRID])
                .on_press(Msg::StageChange),
            ui::action(t!("Revert"), Kind::Secondary, theme)
                .padding([0.5 * GRID, 2.0 * GRID])
                .on_press(Msg::Revert),
            ui::small_icon_button(Icon::Close, false, theme).on_press(Msg::Close),
        ]
        .spacing(1.5 * GRID)
        .align_y(Alignment::Center);
        let bar = scrollable::Scrollbar::new().width(6).scroller_width(6);
        let diff = scrollable(lines).direction(scrollable::Direction::Both {
            vertical: bar,
            horizontal: bar,
        });
        let diff = container(diff.style(ui::scroll_style(theme.ui))).max_height(FILES_HEIGHT);
        ui::popover(column![header, diff].spacing(2.0 * GRID), theme)
            .padding(2.5 * GRID)
            .clip(true)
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
    use crate::modal::Modal;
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
    fn the_branch_list_switches_and_creates() {
        let dir = TempDir::new("git-switch");
        let a = dir.write("a.txt", "main\n");
        git(&dir, &["init", "-q", "-b", "main"]);
        // The app runs git with the configuration of the user: on Windows it
        // often writes CRLF.
        git(&dir, &["config", "core.autocrlf", "false"]);
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", "x"]);
        git(&dir, &["checkout", "-q", "-b", "altro"]);
        dir.write("a.txt", "altro\n");
        git(&dir, &["commit", "-q", "-am", "y"]);
        git(&dir, &["checkout", "-q", "main"]);
        let mut ws = Workspace::new(&dir.0);
        ws.open(&a).unwrap();
        let mut ui = Ui::new(ws);
        ui.wait("branch", |app| app.git.branch().is_some());

        let run = |cmd| Message::Status(crate::status_bar::Msg::Run(cmd));
        let notice = |what: &'static str| move |app: &App| app.notice.as_deref() == Some(what);
        ui.send(run(crate::commands::Cmd::SwitchBranch));
        ui.wait("elenco", |app| app.omnibar.is_some());
        // `altro` is selected, after the current one.
        ui.key(Named::Enter, Modifiers::empty());
        ui.wait("cambio", notice("Branch: altro"));
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "altro\n");
        // The watcher (not running in tests) reloads the tab.
        ui.send(Message::Fs(vec![FsEvent::Changed(a.clone()), FsEvent::Git]));
        assert_eq!(ui.app.doc().rope().to_string(), "altro\n");

        ui.send(run(crate::commands::Cmd::SwitchBranch));
        ui.wait("elenco", |app| app.omnibar.is_some());
        ui.type_text("nuovo");
        ui.key(Named::Enter, Modifiers::empty());
        ui.wait("nuovo", notice("Branch: nuovo"));

        // Git refuses: its words in a modal.
        dir.write("a.txt", "non salvato su disco\n");
        ui.send(Message::Fs(vec![FsEvent::Changed(a.clone())]));
        ui.wait("modificato", |app| app.git.change_count() == 1);
        ui.send(run(crate::commands::Cmd::SwitchBranch));
        ui.wait("elenco", |app| app.omnibar.is_some());
        ui.type_text("main");
        ui.key(Named::Enter, Modifiers::empty());
        ui.wait("rifiuto", |app| {
            matches!(app.modal, Some(Modal::SwitchBlocked { .. }))
        });
        ui.shot("git-switch-blocked");
        // Put aside, then taken back in the other branch.
        ui.key(Named::Enter, Modifiers::empty());
        ui.wait(
            "da parte",
            notice("Branch: main (le modifiche sono da parte)"),
        );
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "main\n");
        ui.wait("contate", |app| {
            app.git.snapshot.as_ref().is_some_and(|s| s.stashes == 1)
        });

        // With something not saved, first a question.
        ui.send(Message::Fs(vec![FsEvent::Changed(a.clone()), FsEvent::Git]));
        ui.type_text("mio ");
        ui.send(run(crate::commands::Cmd::SwitchBranch));
        ui.wait("elenco", |app| app.omnibar.is_some());
        ui.type_text("altro");
        ui.key(Named::Enter, Modifiers::empty());
        let asked = Some(Modal::SwitchUnsaved {
            to: editor_git::Switch::To("altro".into()),
            count: 1,
        });
        assert_eq!(ui.app.modal, asked);
        ui.key(Named::Escape, Modifiers::empty());
        assert_eq!(ui.app.git.branch().as_deref(), Some("main"));
        assert!(ui.app.doc().is_modified());

        // The one in use gets another name.
        ui.send(run(crate::commands::Cmd::RenameBranch));
        // The field has the keyboard.
        ui.frame();
        ui.type_text("2");
        ui.shot("git-rename-branch");
        ui.key(Named::Enter, Modifiers::empty());
        ui.wait("nome", notice("Branch «main» rinominato in «main2»"));
        // `altro` has a commit of its own: git refuses, then it is forced.
        ui.send(run(crate::commands::Cmd::DeleteBranch));
        ui.wait("elenco", |app| app.omnibar.is_some());
        ui.type_text("altro");
        ui.key(Named::Enter, Modifiers::empty());
        ui.wait("rifiuto", |app| {
            matches!(app.modal, Some(Modal::ForceDeleteBranch { .. }))
        });
        ui.key(Named::Enter, Modifiers::empty());
        ui.wait("eliminato", |app| {
            app.notice
                .as_deref()
                .is_some_and(|n| n.contains("«altro» eliminato"))
        });
        let branches = editor_git::Branches::read(&dir.0).unwrap().unwrap();
        assert!(!branches.local.contains(&"altro".to_owned()));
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
                ui.click_on("Ripristina");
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

    /// The lines cut by the top and by the bottom of the editor: what marks
    /// them ends with it.
    #[test]
    fn marks_stay_inside_the_editor() {
        let (_dir, mut ui) = repo("git-clip");
        let all = {
            let rope = ui.app.doc().rope();
            (0..30)
                .map(|line| (rope.line_to_char(line), rope.line_to_char(line) + 4, "RIGA"))
                .map(|(from, to, text)| (from, to, text.to_owned()))
                .collect()
        };
        ui.app.execute(Command::ReplaceRanges(all));
        ui.send(Message::Fs(Vec::new()));
        ui.wait("modifiche", |app| kinds(app) == [(0..30, Kind::Modified)]);
        let editor = ui.bounds(widget::EDITOR_ID);
        let (x, _, height) = ui.mark_position();
        // The pixels around the mark, in a strip as high as a line.
        let strip = |shot: &[u8], top: f32| -> Vec<[u8; 4]> {
            let rows = (top * 2.0) as usize..((top + height) * 2.0) as usize;
            let columns = ((x - 6.0) * 2.0) as usize..((x + 6.0) * 2.0) as usize;
            rows.flat_map(|y| columns.clone().map(move |x| (y * 2000 + x) * 4))
                .map(|at| [shot[at], shot[at + 1], shot[at + 2], shot[at + 3]])
                .collect()
        };
        let mark = crate::theme::color(ui.app.theme.git.modified).into_rgba8();
        let above = editor.y - height;
        let below = (editor.y + editor.height).ceil();
        ui.move_to(editor.center_x(), editor.center_y());
        let whole = ui.shot("git-clip-whole");
        assert!(strip(&whole, editor.y).contains(&mark));
        // A third of a line: the first one is also that of the cursor.
        ui.wheel(-0.1);
        ui.frame();
        let cut = ui.shot("git-clip-cut");
        assert!(cut != whole, "scrolled");
        assert!(strip(&cut, above) == strip(&whole, above));
        for shot in [&whole, &cut] {
            assert!(!strip(shot, below).contains(&mark));
        }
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
        let hunks = |app: &App| app.current_diff(Against::Head).map(|(_, h)| h.len());
        let pane = ui.app.ws.pane();
        ui.click_on("a.txt");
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
        ui.click_on("a.txt");
        ui.wait("di nuovo", |app| hunks(app) == Some(2));
        ui.key(Named::Escape, Modifiers::empty());
        assert_eq!(ui.app.comparing(pane), None);
        ui.type_text("y");
        assert!(ui.app.doc().is_modified());
        ui.chord("z", MOD);
        // A double click on a line edits it.
        ui.click_on("a.txt");
        ui.wait("ancora", |app| hunks(app) == Some(2));
        let text = ui.bounds(crate::widget::EDITOR_ID);
        ui.click(text.x + text.width * 0.75, text.y + 40.0);
        ui.press();
        ui.release();
        assert_eq!(ui.app.comparing(pane), None);
        // Deleted: what it contained.
        ui.click_on("b.txt");
        ui.wait("eliminato", |app| hunks(app) == Some(1));
        assert_eq!(ui.app.doc().rope().len_chars(), 0);
        ui.shot("git-deleted");
        // New: just open.
        ui.click_on("c.txt");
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
        ui.app.ws.open(&a).unwrap();
        let created = [&new, &log].map(|p| FsEvent::Created(p.clone()));
        ui.send(Message::Fs(created.to_vec()));
        ui.send(Message::Fs(vec![FsEvent::Changed(a.clone())]));
        let letters =
            |app: &App| [&a, &b, &new, &log].map(|p| app.git.letter(p, &app.theme).map(|l| l.0));
        ui.wait("lettere", |app| {
            letters(app) == [Some("M"), None, Some("U"), None]
        });
        ui.shot("git-colors");

        // Staged: the gutter compares with the index, the files with HEAD.
        ui.wait("diff", |app| !kinds(app).is_empty());
        git(&dir, &["add", "-A"]);
        ui.send(Message::Fs(vec![FsEvent::Git]));
        ui.wait("indice", |app| {
            app.current_diff(Against::Index).is_some() && kinds(app).is_empty()
        });
        // Another reading: it may arrive later.
        ui.wait("lettere dell'indice", |app| {
            letters(app) == [Some("M"), None, Some("A"), None]
        });

        git(&dir, &["commit", "-q", "-m", "y"]);
        git(&dir, &["switch", "-q", "-c", "altro"]);
        ui.send(Message::Fs(vec![FsEvent::Git]));
        ui.wait("branch", |app| app.git.branch().as_deref() == Some("altro"));
        assert_eq!(letters(&ui.app), [None; 4]);
    }

    #[test]
    fn the_menu_of_a_changed_file() {
        let (dir, mut ui) = repo("git-menu");
        let b = dir.0.join("sub/b.txt");
        dir.write("sub/b.txt", "cambiato\n");
        let new = dir.write("nuovo.txt", "n\n");
        ui.send(Message::Fs(vec![FsEvent::Changed(b.clone())]));
        ui.chord("g", MOD | Modifiers::SHIFT);
        ui.wait("elenco", |app| app.git.files().len() == 2);
        let right_click = |ui: &mut Ui, path: &PathBuf| {
            let status = ui.app.git.snapshot.as_ref().unwrap().status(path).unwrap();
            ui.send(Message::Git(Msg::RightClick(path.clone(), status, false)));
        };
        // The text of the last commit, in a tab named after it.
        right_click(&mut ui, &b);
        ui.shot("git-menu");
        ui.click_on("Apri il file (HEAD)");
        ui.wait("HEAD", |app| app.doc().buffer().version_of().is_some());
        assert_eq!(ui.app.doc().rope().to_string().trim_end(), "b");
        let labels = ui.app.ws.labels(ui.app.ws.pane());
        assert!(
            labels.iter().any(|(_, l)| l == "b.txt (HEAD)"),
            "{labels:?}"
        );
        // Discard: back to the commit.
        right_click(&mut ui, &b);
        ui.click_on("Scarta le modifiche");
        assert!(matches!(ui.app.modal, Some(Modal::ConfirmDiscard { .. })));
        ui.key(Named::Enter, Modifiers::empty());
        ui.wait("scartato", |app| {
            app.notice
                .as_deref()
                .is_some_and(|n| n.contains("ultimo commit"))
        });
        assert_eq!(std::fs::read_to_string(&b).unwrap().trim_end(), "b");
        // An untracked file: ignored, or staged.
        right_click(&mut ui, &new);
        ui.click_on("Aggiungi a .gitignore");
        let ignore = std::fs::read_to_string(dir.0.join(".gitignore")).unwrap();
        assert!(ignore.ends_with("/nuovo.txt\n"), "{ignore}");
        let other = dir.write("altro.txt", "o\n");
        ui.send(Message::Fs(vec![FsEvent::Created(other.clone())]));
        ui.wait("altro", |app| {
            app.git
                .snapshot
                .as_ref()
                .is_some_and(|s| s.status(&other).is_some())
        });
        right_click(&mut ui, &other);
        ui.click_on("Metti in staging");
        ui.wait("aggiunto", |app| {
            app.git.snapshot.as_ref().and_then(|s| s.status(&other)) == Some(Status::New)
        });
        // In the tree.
        right_click(&mut ui, &other);
        ui.click_on("Mostra nell'albero");
        assert_eq!(ui.app.sidebar.mode, crate::file_tree::Mode::Files);
        assert_eq!(
            ui.app.sidebar.tree.selected.as_deref(),
            Some(other.as_path())
        );
    }

    /// The button of a row does not cover its text, which gets shorter.
    #[test]
    fn a_long_path_makes_room_for_the_button() {
        let (dir, mut ui) = repo("git-long-path");
        let long = "sub/una/cartella/molto/profonda/dentro/il/progetto";
        let file = dir.write(&format!("{long}/documento.txt"), "x\n");
        let name = "un-nome-di-file-che-da-solo-non-ci-sta-nella-barra.txt";
        dir.write(&format!("{long}/{name}"), "x\n");
        ui.send(Message::Fs(vec![FsEvent::Created(file)]));
        ui.chord("g", MOD | Modifiers::SHIFT);
        ui.wait("elenco", |app| app.git.files().len() == 2);
        // Where the text of a row ends: the name, and the folder beside it.
        let ends = |ui: &mut Ui, name: &str| {
            let row = ui.find(name);
            let folders = ui.find_all(long).into_iter();
            let folder = folders.filter(|f| (f.center_y() - row.center_y()).abs() < 5.0);
            let end = |b: iced::Rectangle| b.x + b.width;
            (end(row), folder.map(end).fold(0.0, f32::max))
        };
        // 24 wide, before the letter.
        let button = 8.0 + ui.app.sidebar.width - 54.0;
        for what in ["documento.txt", name] {
            ui.move_to(600.0, 500.0);
            ui.frame();
            let (_, folder) = ends(&mut ui, what);
            assert!(folder > button, "{what}: all the room, without the mouse");
            let row = ui.find(what);
            ui.move_to(row.x + 5.0, row.center_y());
            ui.frame();
            let (name, folder) = ends(&mut ui, what);
            assert!(
                name <= button && folder <= button,
                "{what}: {name} {folder}"
            );
            ui.shot(&format!("git-row-{}", what.len()));
        }
    }

    #[test]
    fn files_and_lines_are_staged() {
        let (dir, mut ui) = repo("git-staging");
        let a = dir.0.join("a.txt");
        let b = dir.write("sub/b.txt", "cambiato\n");
        ui.send(Message::Fs(vec![FsEvent::Changed(b.clone())]));
        ui.chord("g", MOD | Modifiers::SHIFT);
        ui.wait("elenco", |app| app.git.files().len() == 1);
        let sides = |app: &App| {
            let s = app.git.snapshot.as_ref().unwrap();
            (s.staged().to_vec(), s.unstaged().to_vec())
        };
        let changed = |path: &PathBuf| vec![(path.clone(), Status::Modified)];
        // The button over the row, before the letter.
        let row = ui.find("b.txt");
        let bounds = ui.app.sidebar.width;
        ui.click(8.0 + bounds - 40.0, row.center_y());
        ui.wait("in staging", |app| sides(app) == (changed(&b), vec![]));
        ui.shot("git-staged");
        ui.send(Message::Git(Msg::Stage(b.clone(), false)));
        ui.wait("tolto", |app| sides(app) == (vec![], changed(&b)));
        ui.send(Message::Git(Msg::StageAll(true)));
        ui.wait("tutto", |app| sides(app) == (changed(&b), vec![]));
        ui.send(Message::Git(Msg::StageAll(false)));
        ui.wait("niente", |app| sides(app) == (vec![], changed(&b)));

        // Three lines changed, saved: only the second goes.
        let text = std::fs::read_to_string(&a).unwrap();
        let edited = (4..7).fold(text.clone(), |t, i| {
            t.replace(&format!("riga {i}\n"), &format!("RIGA {i}\n"))
        });
        let at = |line| ui.app.doc().rope().line_to_char(line);
        let lines = (3..6).map(|l| (at(l), at(l) + 4, "RIGA".to_owned()));
        let lines = lines.collect();
        ui.app.execute(Command::ReplaceRanges(lines));
        ui.chord("s", MOD);
        ui.wait("salvato", |app| !app.doc().is_modified());
        ui.wait("diff", |app| kinds(app) == [(3..6, Kind::Modified)]);
        let at = ui.app.doc().rope().line_to_char(4);
        ui.app.execute(Command::SetCursor {
            pos: at,
            extend: false,
        });
        ui.send(Message::Status(crate::status_bar::Msg::Run(
            crate::commands::Cmd::GitStageLines,
        )));
        let index = || editor_git::base(&a, Against::Index).unwrap();
        ui.wait("una riga", |app| {
            kinds(app) == [(3..4, Kind::Modified), (5..6, Kind::Modified)]
        });
        assert_eq!(index(), text.replace("riga 5\n", "RIGA 5\n"));
        ui.shot("git-staged-line");
        // The rest from the popup of its mark; what is not saved goes too.
        ui.type_text("mio ");
        ui.wait("digitato", |app| kinds(app) == [(3..6, Kind::Modified)]);
        click_mark(&mut ui, 3.5);
        ui.frame();
        ui.shot("git-popup-staging");
        ui.click_on("Metti in staging");
        ui.wait("tutte", |app| {
            app.current_diff(Against::Index).is_some() && kinds(app).is_empty()
        });
        assert_eq!(index(), edited.replace("RIGA 5", "mio RIGA 5"));
        assert_eq!(std::fs::read_to_string(&a).unwrap(), edited);
        assert_eq!(ui.app.modal, None);
    }

    #[test]
    fn the_status_bar_says_who_wrote_the_line() {
        let (dir, mut ui) = repo("git-blame");
        let a = dir.0.join("a.txt");
        let text = std::fs::read_to_string(&a).unwrap();
        dir.write("a.txt", &text.replace("riga 9\n", "nove\n"));
        git(&dir, &["commit", "-q", "-am", "nove in lettere"]);
        ui.send(Message::Fs(vec![FsEvent::Changed(a), FsEvent::Git]));
        let words = |app: &App, line: usize| app.blame_words(line).map(|(short, _)| short);
        let said = |app: &App, line, what: &str| words(app, line).is_some_and(|w| w.contains(what));
        ui.wait("autore", |app| said(app, 8, "nove in lettere"));
        assert!(said(&ui.app, 0, "t, "), "{:?}", words(&ui.app, 0));
        // Two lines above: the others keep their commit.
        ui.app.execute(Command::Paste("mia\nmia\n".to_owned()));
        ui.send(Message::Fs(Vec::new()));
        ui.wait("spostate", |app| {
            said(app, 10, "nove in lettere") && said(app, 0, "Non ancora")
        });
        let at = ui.app.doc().rope().line_to_char(10);
        ui.app.execute(Command::SetCursor {
            pos: at,
            extend: false,
        });
        ui.frame();
        ui.shot("git-blame");
        // Its commit, on that change.
        ui.send(Message::Status(crate::status_bar::Msg::Run(
            crate::commands::Cmd::GitLineCommit,
        )));
        ui.wait("confronto", |app| {
            let past = app.git.compare.as_ref().and_then(|c| c.past.as_ref());
            past.is_some_and(|p| p.hunks().len() == 1)
        });
        ui.shot("git-line-commit");
    }
}
