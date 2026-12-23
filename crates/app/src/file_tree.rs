//! Barra laterale con l'albero dei file (Ctrl+B): ridimensionabile, cartelle
//! lette quando si aprono, file ignorati in grigio o nascosti, file attivo
//! evidenziato, tastiera (↑/↓, ←/→, Invio, F2, Esc), menu contestuale (nuovo
//! file o cartella, rinomina, elimina nel cestino, copia percorso). Canc
//! elimina senza chiedere e Ctrl+Z ripristina (`undo.rs`).
//!
//! Più righe si scelgono con Ctrl+click, Shift+click e Shift+↑/↓; si spostano
//! trascinandole su una cartella. Prima di spostare o rinominare si chiede ai
//! server cosa cambia nel codice (`workspace/willRenameFiles`: gli import).

mod undo;

use std::path::{Path, PathBuf};
#[cfg(not(test))]
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

use editor_lsp::lsp_types::WorkspaceEdit;
use editor_project::tree::Tree;
use iced::keyboard::Modifiers;
use iced::widget::scrollable::AbsoluteOffset;
use iced::widget::{
    Column, Id, column, container, mouse_area, opaque, operation, row, scrollable, space, stack,
};
use iced::{Alignment, Element, Length, Padding, Point, Task, mouse};

use crate::git::Git;
use crate::modal::Modal;
use crate::theme::{AppTheme, color};
use crate::ui::{self, GRID, Icon, Kind, RowState};
use crate::widget::clip::Clip;
use crate::workspace_edit::Basis;
use crate::{App, Message, keymap, widget};

/// The field of a new name (new file, rename).
pub const INPUT_ID: Id = Id::new("tree-input");
const SCROLL_ID: Id = Id::new("tree-scroll");
/// No widget has it: focusing it takes the keyboard from the editor. A click
/// on the tree does not reach the editor, which would let it go (iced's
/// `stack` stops an event that a widget before it has captured).
pub const KEYBOARD_ID: Id = Id::new("tree-keyboard");
const MIN_WIDTH: f32 = 200.0;
const MAX_WIDTH: f32 = 600.0;
const INDENT: f32 = 12.0;
/// How long a move waits for the servers to say what changes in the code.
const MOVE_TIMEOUT: Duration = Duration::from_secs(10);

/// The last cursor position the subscription saw (x and y as `f32` bits):
/// the context menu opens there. A message per mouse move would rebuild
/// the whole view at every move.
#[cfg(not(test))]
static CURSOR: AtomicU64 = AtomicU64::new(0);
// The tests run at once in one process: each has its own mouse.
#[cfg(test)]
thread_local!(static CURSOR: std::cell::Cell<u64> = const { std::cell::Cell::new(0) });

pub fn set_cursor(p: Point) {
    let bits = (u64::from(p.x.to_bits()) << 32) | u64::from(p.y.to_bits());
    #[cfg(not(test))]
    CURSOR.store(bits, Ordering::Relaxed);
    #[cfg(test)]
    CURSOR.set(bits);
}

pub fn cursor() -> Point {
    #[cfg(not(test))]
    let bits = CURSOR.load(Ordering::Relaxed);
    #[cfg(test)]
    let bits = CURSOR.get();
    #[allow(clippy::cast_possible_truncation)]
    Point::new(
        f32::from_bits((bits >> 32) as u32),
        f32::from_bits(bits as u32),
    )
}

/// The keys held down, as the subscription saw them: a click does not say.
#[cfg(not(test))]
static MODIFIERS: AtomicU32 = AtomicU32::new(0);
#[cfg(test)]
thread_local!(static MODIFIERS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) });

pub fn set_modifiers(m: Modifiers) {
    #[cfg(not(test))]
    MODIFIERS.store(m.bits(), Ordering::Relaxed);
    #[cfg(test)]
    MODIFIERS.set(m.bits());
}

fn modifiers() -> Modifiers {
    #[cfg(not(test))]
    let bits = MODIFIERS.load(Ordering::Relaxed);
    #[cfg(test)]
    let bits = MODIFIERS.get();
    Modifiers::from_bits_truncate(bits)
}

/// Files being moved or renamed, from and to.
#[derive(Debug, Clone)]
pub struct Moving {
    moves: Vec<(PathBuf, PathBuf)>,
    /// By Ctrl+Z: not to be undone in turn.
    undoing: bool,
}

/// What a server wants to change for a move; `None`: no answer.
type Answer = (Basis, Option<Option<WorkspaceEdit>>);

/// The button is down on a row: a click, or a drag once it leaves the row.
#[derive(Debug)]
struct Drag {
    row: PathBuf,
    paths: Vec<PathBuf>,
    /// The row under the mouse; none on the title and on the empty part.
    over: Option<PathBuf>,
    moved: bool,
    inside: bool,
}

impl Drag {
    /// The folder where it would go.
    fn target(&self, tree: &Tree) -> PathBuf {
        match &self.over {
            Some(p) if p.is_dir() => p.clone(),
            Some(p) => p.parent().unwrap_or(tree.root()).to_path_buf(),
            None => tree.root().to_path_buf(),
        }
    }
}

/// More rows chosen (Ctrl or Shift). It is for one selected row: when
/// something else selects another, it counts no more.
#[derive(Debug)]
struct Marks {
    /// Where a range starts.
    anchor: PathBuf,
    lead: PathBuf,
    paths: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct ContextMenu {
    pub path: PathBuf,
    pub at: Point,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditKind {
    NewFile { dir: PathBuf },
    NewFolder { dir: PathBuf },
    Rename { path: PathBuf },
}

#[derive(Debug, Clone)]
pub struct Editing {
    pub kind: EditKind,
    pub value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuAction {
    NewFile,
    NewFolder,
    Rename,
    Delete,
    CopyPath,
    CopyRelativePath,
    /// A Markdown file: opened as its preview.
    OpenPreview,
}

/// The view of the side panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Files,
    Search,
    /// The files changed since the last commit.
    Git,
}

impl Mode {
    const ALL: [(Self, &'static str); 3] = [
        (Self::Files, "files"),
        (Self::Search, "search"),
        (Self::Git, "git"),
    ];

    /// Its name in the session.
    pub fn id(self) -> &'static str {
        Self::ALL.iter().find(|m| m.0 == self).map_or("", |m| m.1)
    }

    pub fn by_id(id: &str) -> Option<Self> {
        Self::ALL.iter().find(|m| m.1 == id).map(|m| m.0)
    }
}

pub fn clamp_width(width: f32) -> f32 {
    width.clamp(MIN_WIDTH, MAX_WIDTH)
}

#[derive(Debug, Clone)]
pub enum Msg {
    Mode(Mode),
    /// The arrow of a file with others under it.
    Unfold(PathBuf),
    /// The left button where there is no row: nothing is selected any more.
    Deselect,
    /// The left button on a row, and released anywhere on the tree.
    Press(PathBuf),
    Release,
    /// While the button is down: the mouse is on a row, or left it.
    Over(PathBuf),
    Leave(PathBuf),
    /// And it is on the tree, or not.
    Inside(bool),
    /// The servers' edits for a move.
    Moving(Box<(Moving, Vec<Answer>)>),
    /// On a row, or on the empty part of the panel (the root).
    RightClick(Option<PathBuf>),
    Menu(MenuAction),
    CloseMenu,
    Fold,
    Input(String),
    Submit,
    StartResize,
    Resize(f32),
    EndResize,
    Scrolled {
        offset: f32,
        height: f32,
    },
}

pub struct Sidebar {
    pub visible: bool,
    pub width: f32,
    pub tree: Tree,
    /// The tree has the keyboard (it was clicked last).
    pub focused: bool,
    pub resizing: bool,
    pub mode: Mode,
    pub menu: Option<ContextMenu>,
    pub editing: Option<Editing>,
    /// The folder's title hides its content.
    folded: bool,
    /// The list's scroll and height, to keep the selection in view.
    scroll: (f32, f32),
    marks: Option<Marks>,
    drag: Option<Drag>,
    /// Deletions and moves that Ctrl+Z undoes.
    trash: undo::Trash,
}

impl Sidebar {
    pub fn new(root: Option<&Path>) -> Self {
        Self {
            visible: true,
            width: 264.0,
            tree: root.map_or_else(Tree::empty, Tree::new),
            focused: false,
            resizing: false,
            mode: Mode::Files,
            menu: None,
            editing: None,
            folded: false,
            scroll: (0.0, 0.0),
            marks: None,
            drag: None,
            trash: undo::Trash::default(),
        }
    }

    pub fn cancel_drag(&mut self) {
        self.drag = None;
    }

    /// The rows chosen, in no order.
    fn chosen(&self) -> Vec<PathBuf> {
        let selected = &self.tree.selected;
        match &self.marks {
            Some(marks) if selected.as_ref() == Some(&marks.lead) => marks.paths.clone(),
            _ => selected.iter().cloned().collect(),
        }
    }

    /// What an action on `path` is for: all those chosen, if it is one.
    fn chosen_with(&self, path: PathBuf) -> Vec<PathBuf> {
        let chosen = self.chosen();
        if chosen.contains(&path) {
            outermost(chosen)
        } else {
            vec![path]
        }
    }

    /// Chooses `paths`, the last as the selected one.
    fn mark(&mut self, paths: Vec<PathBuf>) {
        self.tree.selected = paths.last().cloned();
        self.marks = paths.last().cloned().map(|lead| Marks {
            anchor: lead.clone(),
            lead,
            paths,
        });
    }

    /// Ctrl+click: one more, or one less.
    fn toggle_mark(&mut self, path: PathBuf) {
        let mut paths = self.chosen();
        paths.retain(|p| p != self.tree.root());
        match paths.iter().position(|p| *p == path) {
            Some(i) => {
                paths.remove(i);
            }
            None => paths.push(path),
        }
        self.mark(paths);
    }

    /// Shift+click, Shift+↑/↓: the rows from the anchor to `path`.
    fn extend_to(&mut self, path: PathBuf) {
        let selected = self.tree.selected.as_ref();
        let marks = self.marks.as_ref().filter(|m| selected == Some(&m.lead));
        let anchor = marks.map(|m| &m.anchor).or(selected).unwrap_or(&path);
        let rows = self.tree.rows();
        let index = |p: &Path| rows.iter().position(|r| r.entry.path == p);
        let Some(to) = index(&path) else {
            return;
        };
        // An anchor no longer visible: from here on.
        let (anchor, from) = index(anchor).map_or((path.clone(), to), |i| (anchor.clone(), i));
        let between = &rows[from.min(to)..=from.max(to)];
        let paths = between.iter().map(|r| r.entry.path.clone()).collect();
        self.tree.selected = Some(path.clone());
        self.marks = Some(Marks {
            anchor,
            lead: path,
            paths,
        });
    }

    /// Shows `path`, with the keyboard.
    pub fn reveal(&mut self, path: &Path) {
        self.visible = true;
        self.mode = Mode::Files;
        self.folded = false;
        self.focused = true;
        self.tree.reveal(path);
        self.tree.selected = Some(path.to_path_buf());
    }

    /// Scrolls so that the selected row is visible.
    pub fn scroll_to_selected(&self) -> Task<Message> {
        let rows = self.tree.rows();
        let Some(i) = self
            .tree
            .selected
            .as_deref()
            .and_then(|s| rows.iter().position(|r| r.entry.path == s))
        else {
            return Task::none();
        };
        let y = i as f32 * ui::ROW;
        let (offset, height) = self.scroll;
        let target = if y < offset {
            y
        } else if y + ui::ROW > offset + height && height > 0.0 {
            y + ui::ROW - height
        } else {
            return Task::none();
        };
        operation::scroll_to(
            SCROLL_ID,
            AbsoluteOffset {
                x: None,
                y: Some(target),
            },
        )
    }

    /// The panel, `active` being the active document's file.
    pub fn view<'a>(
        &'a self,
        active: Option<&Path>,
        git: &Git,
        theme: &AppTheme,
    ) -> Element<'a, Msg> {
        let ui = theme.ui;
        let mut rows = Column::new();
        let indent = |depth: usize| space().width(depth as f32 * INDENT);
        let input_row = |depth: usize| -> Element<'a, Msg> {
            let value = self.editing.as_ref().map_or("", |e| e.value.as_str());
            let field = ui::field("", value, theme)
                .id(INPUT_ID)
                .on_input(Msg::Input)
                .on_submit(Msg::Submit)
                .padding([0.5 * GRID, 1.5 * GRID]);
            row![indent(depth + 1), field]
                .padding([0.0, 2.0 * GRID])
                .height(ui::ROW)
                .align_y(Alignment::Center)
                .into()
        };
        let chevron = |open: bool| {
            let which = if open {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            };
            container(ui::icon(which, 12.0, color(ui.muted))).center(16)
        };
        let title = self.tree.root().file_name().map_or_else(
            || self.tree.root().display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let title = row![
            chevron(!self.folded),
            ui::label(title)
                .font(ui::SEMIBOLD)
                .color(color(ui.foreground)),
        ]
        .spacing(GRID)
        .align_y(Alignment::Center);
        let new_in = match self.editing.as_ref().map(|e| &e.kind) {
            Some(EditKind::NewFile { dir } | EditKind::NewFolder { dir }) => Some(dir.as_path()),
            _ => None,
        };
        if new_in == Some(self.tree.root()) {
            rows = rows.push(input_row(0));
        }
        let chosen = self.chosen();
        let dragging = self.drag.as_ref().filter(|d| d.moved && d.inside);
        let target = dragging.map(|d| d.target(&self.tree));
        let shown = if self.folded {
            Vec::new()
        } else {
            self.tree.rows()
        };
        for r in shown {
            let path = &r.entry.path;
            let renaming = matches!(
                self.editing.as_ref().map(|e| &e.kind),
                Some(EditKind::Rename { path: p }) if p == path
            );
            if renaming {
                rows = rows.push(input_row(r.depth));
                continue;
            }
            let is_active = active == Some(path.as_path());
            let is_selected = chosen.contains(path);
            let state = match (is_active, is_selected) {
                _ if target.as_ref() == Some(path) => RowState::Focused,
                // The ring is only on the target while dragging.
                (_, true) if self.focused && target.is_none() => RowState::Focused,
                (_, true) => RowState::Selected,
                _ => RowState::Normal,
            };
            let faint = match state {
                RowState::Normal => theme.git.ignored,
                _ => ui.muted,
            };
            let mark = if r.entry.ignored {
                ui::file_mark_in(path, color(faint))
            } else {
                ui::file_mark(path, theme)
            };
            let mark = (!r.entry.is_dir).then(|| container(mark).center(16));
            let arrow = (r.entry.is_dir || r.nests).then(|| chevron(r.expanded));
            let name = ui::label(r.entry.name.as_str());
            // The open file keeps its color when nothing is selected.
            let name = if is_active {
                name.color(color(ui.accent_bright))
            } else if r.entry.ignored {
                name.color(color(faint))
            } else {
                name
            };
            let status = (!r.entry.ignored)
                .then(|| git.letter(path, theme))
                .flatten()
                .filter(|_| !r.entry.is_dir);
            let content = row![
                indent(r.depth + 1),
                // Beyond the square of the file above, which is after its arrow.
                r.entry.under.is_some().then(|| space().width(2.0 * GRID)),
                arrow,
                mark,
                container(name).width(Length::Fill).clip(true),
                status.map(|(letter, tint)| ui::letter(letter, tint)),
            ]
            .spacing(GRID)
            .align_y(Alignment::Center);
            // The button only draws: the layer over it has the mouse, and
            // tells when it goes down.
            let shown = ui::list_row(content, state, theme).on_press(Msg::Release);
            let mut mouse = mouse_area(space().width(Length::Fill).height(ui::ROW))
                .on_press(Msg::Press(path.clone()))
                .on_right_press(Msg::RightClick(Some(path.clone())));
            if self.drag.is_some() {
                mouse = mouse
                    .on_enter(Msg::Over(path.clone()))
                    .on_exit(Msg::Leave(path.clone()));
            }
            let mut layers = stack![shown, mouse];
            if r.nests && self.drag.is_none() {
                // The arrow opens the group, the rest of the row the file.
                let before = 2.0 * GRID + (r.depth + 1) as f32 * INDENT + 0.5 * GRID;
                let arrow = mouse_area(space().width(16.0 + GRID).height(ui::ROW))
                    .on_press(Msg::Unfold(path.clone()));
                layers = layers.push(row![space().width(before), arrow]);
            }
            rows = rows.push(layers);
            if r.expanded && new_in == Some(path.as_path()) {
                rows = rows.push(input_row(r.depth + 1));
            }
        }
        let list = scrollable(rows)
            .id(SCROLL_ID)
            .direction(ui::list_bar())
            .style(ui::scroll_style(ui))
            .on_scroll(|v| Msg::Scrolled {
                offset: v.absolute_offset().y,
                height: v.bounds().height,
            })
            .height(Length::Fill);
        let state = if target.as_deref() == Some(self.tree.root()) {
            RowState::Focused
        } else {
            RowState::Normal
        };
        let title = ui::list_row(title, state, theme).on_press(Msg::Fold);
        let mut panel = mouse_area(
            container(column![title, list])
                .padding([0.0, 1.5 * GRID])
                .height(Length::Fill),
        )
        .on_right_press(Msg::RightClick(None))
        .on_press(Msg::Deselect)
        .on_release(Msg::Release);
        if self.drag.is_some() {
            panel = panel
                .on_enter(Msg::Inside(true))
                .on_exit(Msg::Inside(false));
        }
        if dragging.is_some() {
            panel = panel.interaction(mouse::Interaction::Grabbing);
        }
        let selection = self.tree.selected.is_some() || self.focused;
        Clip::new(panel)
            .on_press_outside(selection.then_some(Msg::Deselect))
            .into()
    }

    /// Both views when no folder is open.
    pub fn no_folder<'a>(theme: &AppTheme) -> Element<'a, Message> {
        let open = crate::menu::Msg::Pick(crate::commands::Cmd::FolderOpen);
        column![
            ui::label(t!("No folder open")).color(color(theme.ui.muted)),
            ui::action(t!("Open Folder"), Kind::Primary, theme).on_press(Message::Menu(open)),
        ]
        .spacing(3.0 * GRID)
        .padding(4.0 * GRID)
        .height(Length::Fill)
        .into()
    }

    /// The panel: the views (git's with the number of changed files) and the
    /// current one.
    pub fn frame<'a>(
        &self,
        content: Element<'a, Message>,
        changes: usize,
        theme: &AppTheme,
    ) -> Element<'a, Message> {
        let segment = |label, mode: Mode, count: usize| {
            let content = row![
                ui::label(label).font(ui::MEDIUM),
                (count > 0).then(|| ui::badge(count, theme.diagnostics.warning, theme)),
            ]
            .spacing(1.5 * GRID)
            .align_y(Alignment::Center);
            (
                content.into(),
                self.mode == mode,
                Message::Tree(Msg::Mode(mode)),
            )
        };
        let views = ui::segmented(
            [
                segment(t!("Files"), Mode::Files, 0),
                segment(t!("Find"), Mode::Search, 0),
                segment("Git", Mode::Git, changes),
            ],
            theme,
        );
        let content = container(content).padding(Padding::ZERO.bottom(1.5 * GRID));
        ui::pane(
            column![container(views).padding(2.5 * GRID), content],
            theme,
        )
        .width(self.width)
        .height(Length::Fill)
        .into()
    }

    /// The space between the panel and the editor resizes them.
    pub fn splitter<'a>() -> Element<'a, Msg> {
        mouse_area(space().width(ui::GAP).height(Length::Fill))
            .on_press(Msg::StartResize)
            .interaction(mouse::Interaction::ResizingHorizontally)
            .into()
    }

    /// While resizing: a layer over the window that follows the mouse.
    pub fn resize_layer<'a>() -> Element<'a, Msg> {
        opaque(
            mouse_area(space().width(Length::Fill).height(Length::Fill))
                .on_move(|p| Msg::Resize(p.x))
                .on_release(Msg::EndResize)
                .interaction(mouse::Interaction::ResizingHorizontally),
        )
    }

    /// The context menu, at the mouse.
    pub fn menu_layer<'a>(&self, theme: &AppTheme) -> Option<Element<'a, Msg>> {
        let menu = self.menu.as_ref()?;
        let is_root = menu.path == self.tree.root();
        let entry = |label: &'static str, action| {
            ui::list_row(ui::label(label), RowState::Normal, theme).on_press(Msg::Menu(action))
        };
        let separator = || container(ui::divider(theme)).padding([GRID, 0.0]);
        let markdown = editor_syntax::language::for_path(&menu.path)
            .is_some_and(|l| l.name == "Markdown")
            && !menu.path.is_dir();
        let mut items = Column::new();
        if markdown {
            items = items
                .push(entry(t!("Open Preview"), MenuAction::OpenPreview))
                .push(separator());
        }
        items = items
            .push(entry(t!("New File"), MenuAction::NewFile))
            .push(entry(t!("New Folder"), MenuAction::NewFolder));
        if !is_root {
            let one = self.chosen().len() < 2;
            items = items
                .push(separator())
                .push(one.then(|| entry(t!("Rename"), MenuAction::Rename)))
                .push(entry(t!("Delete"), MenuAction::Delete));
        }
        items = items
            .push(separator())
            .push(entry(t!("Copy Path"), MenuAction::CopyPath))
            .push(entry(
                t!("Copy Relative Path"),
                MenuAction::CopyRelativePath,
            ));
        let card = ui::popover(items.padding(GRID), theme).width(230);
        let placed = container(opaque(card))
            .padding(Padding::ZERO.top(menu.at.y).left(menu.at.x))
            .width(Length::Fill)
            .height(Length::Fill);
        Some(opaque(mouse_area(placed).on_press(Msg::CloseMenu)))
    }
}

/// `to` is `from` written with other capitals, on a file system that ignores
/// them: both lead to one file, and the folder has no entry called `to`.
fn is_same_entry(from: &Path, to: &Path) -> bool {
    let same = matches!(
        (from.canonicalize(), to.canonicalize()),
        (Ok(a), Ok(b)) if a == b
    );
    let listed = || {
        let mut entries = std::fs::read_dir(to.parent()?).ok()?;
        Some(entries.any(|e| e.is_ok_and(|e| Some(e.file_name().as_os_str()) == to.file_name())))
    };
    same && listed() == Some(false)
}

/// Error if `to` is taken by something else than `from`.
fn is_free(from: &Path, to: &Path) -> std::io::Result<()> {
    if to.exists() && !is_same_entry(from, to) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            tf!("{name} already exists", name = to.display()),
        ));
    }
    Ok(())
}

/// Everything is where it was and every place is free: a move is not left
/// halfway for something that could be known before.
fn can_move(moves: &[(PathBuf, PathBuf)]) -> std::io::Result<()> {
    for (i, (from, to)) in moves.iter().enumerate() {
        std::fs::symlink_metadata(from)
            .map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", from.display())))?;
        is_free(from, to)?;
        if moves[..i].iter().any(|(_, other)| other == to) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                tf!(
                    "More than one item would become {name}",
                    name = to.display()
                ),
            ));
        }
    }
    Ok(())
}

/// Without what is inside another of them.
fn outermost(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let all = paths.clone();
    paths.retain(|p| !all.iter().any(|other| other != p && p.starts_with(other)));
    paths
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// For a message.
fn names(paths: &[PathBuf]) -> String {
    match paths {
        [path] => format!("«{}»", file_name(path)),
        _ => tf!("{n} items", n = paths.len()),
    }
}

impl App {
    pub(crate) fn tree_message(&mut self, msg: Msg) -> Task<Message> {
        let sidebar = &mut self.sidebar;
        match msg {
            Msg::Mode(mode) => {
                sidebar.mode = mode;
                sidebar.menu = None;
                sidebar.editing = None;
                sidebar.focused = false;
                if mode == Mode::Search {
                    sidebar.focused = true;
                    return operation::focus(crate::project_search::QUERY_ID);
                }
                Task::none()
            }
            Msg::Unfold(path) => {
                sidebar.tree.toggle(&path);
                Task::none()
            }
            Msg::Deselect => {
                sidebar.tree.selected = None;
                sidebar.marks = None;
                sidebar.focused = false;
                Task::none()
            }
            Msg::Press(path) => {
                let mut paths = sidebar.chosen();
                if !paths.contains(&path) {
                    paths = vec![path.clone()];
                }
                sidebar.drag = Some(Drag {
                    paths: outermost(paths),
                    over: Some(path.clone()),
                    row: path,
                    moved: false,
                    inside: true,
                });
                Task::none()
            }
            Msg::Release => self.tree_released(),
            Msg::Over(path) => {
                if let Some(drag) = &mut sidebar.drag {
                    drag.over = Some(path);
                }
                Task::none()
            }
            Msg::Leave(path) => {
                if let Some(drag) = &mut sidebar.drag {
                    drag.moved = true;
                    // The next row may have come first.
                    drag.over.take_if(|over| *over == path);
                }
                Task::none()
            }
            Msg::Inside(inside) => {
                if let Some(drag) = &mut sidebar.drag {
                    drag.inside = inside;
                }
                Task::none()
            }
            Msg::Moving(answer) => {
                let (moving, edits) = *answer;
                self.finish_move(moving, edits)
            }
            Msg::RightClick(path) => {
                let path = path.unwrap_or_else(|| sidebar.tree.root().to_path_buf());
                sidebar.focused = true;
                sidebar.editing = None;
                // On one of those chosen the menu is for all of them.
                if !sidebar.chosen().contains(&path) {
                    sidebar.marks = None;
                    sidebar.tree.selected = Some(path.clone());
                }
                sidebar.menu = Some(ContextMenu { path, at: cursor() });
                operation::focus(KEYBOARD_ID)
            }
            Msg::Fold => {
                sidebar.folded = !sidebar.folded;
                Task::none()
            }
            Msg::CloseMenu => {
                sidebar.menu = None;
                Task::none()
            }
            Msg::Menu(action) => {
                let Some(menu) = sidebar.menu.take() else {
                    return Task::none();
                };
                self.tree_action(action, menu.path)
            }
            Msg::Input(value) => {
                if let Some(editing) = &mut sidebar.editing {
                    editing.value = value;
                }
                Task::none()
            }
            Msg::Submit => self.tree_submit(),
            Msg::StartResize => {
                sidebar.resizing = true;
                Task::none()
            }
            Msg::Resize(x) => {
                if sidebar.resizing {
                    sidebar.width = clamp_width(x - 1.5 * ui::GAP);
                }
                Task::none()
            }
            Msg::EndResize => {
                sidebar.resizing = false;
                Task::none()
            }
            Msg::Scrolled { offset, height } => {
                sidebar.scroll = (offset, height);
                Task::none()
            }
        }
    }

    pub(crate) fn tree_action(&mut self, action: MenuAction, path: PathBuf) -> Task<Message> {
        let sidebar = &mut self.sidebar;
        let dir = if path.is_dir() {
            path.clone()
        } else {
            path.parent()
                .map_or_else(|| sidebar.tree.root().to_path_buf(), Path::to_path_buf)
        };
        match action {
            MenuAction::NewFile | MenuAction::NewFolder => {
                sidebar.folded = false;
                if dir != sidebar.tree.root() {
                    sidebar.tree.expand(&dir);
                }
                let kind = if action == MenuAction::NewFile {
                    EditKind::NewFile { dir }
                } else {
                    EditKind::NewFolder { dir }
                };
                sidebar.editing = Some(Editing {
                    kind,
                    value: String::new(),
                });
                operation::focus(INPUT_ID)
            }
            MenuAction::Rename => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                sidebar.editing = Some(Editing {
                    kind: EditKind::Rename { path },
                    value: name,
                });
                Task::batch([operation::focus(INPUT_ID), operation::select_all(INPUT_ID)])
            }
            MenuAction::Delete => {
                let paths = sidebar.chosen_with(path);
                let name = match paths.as_slice() {
                    [path] => file_name(path),
                    paths => tf!("{n} items", n = paths.len()),
                };
                self.show_modal(Modal::ConfirmDelete { paths, name });
                Task::none()
            }
            MenuAction::OpenPreview => {
                let task = self.open(path);
                let pane = self.ws.pane();
                Task::batch([task, self.show_preview(pane, crate::preview::Show::Only)])
            }
            MenuAction::CopyPath | MenuAction::CopyRelativePath => {
                let texts = sidebar.chosen_with(path).into_iter().map(|path| {
                    if action == MenuAction::CopyPath {
                        path.display().to_string()
                    } else {
                        self.ws.relative(&path)
                    }
                });
                let text = texts.collect::<Vec<_>>().join("\n");
                if let Some(clipboard) = &mut self.clipboard
                    && let Err(e) = clipboard.set_text(text)
                {
                    self.notice = Some(tf!("Clipboard not available: {e}", e));
                }
                Task::none()
            }
        }
    }

    /// Enter in the name field: creates or renames.
    fn tree_submit(&mut self) -> Task<Message> {
        let Some(editing) = self.sidebar.editing.take() else {
            return Task::none();
        };
        let name = editing.value.trim();
        if name.is_empty() {
            return Task::none();
        }
        let result = match &editing.kind {
            EditKind::NewFile { dir } => {
                let path = dir.join(name);
                create_file(&path).map(|()| {
                    self.after_create(&path);
                    self.open(path)
                })
            }
            EditKind::NewFolder { dir } => {
                let path = dir.join(name);
                std::fs::create_dir_all(&path).map(|()| {
                    self.after_create(&path);
                    self.sidebar.tree.expand(&path);
                    Task::none()
                })
            }
            EditKind::Rename { path } => {
                let to = path.with_file_name(name);
                if to == *path {
                    return Task::none();
                }
                Ok(self.move_files(vec![(path.clone(), to)], false))
            }
        };
        result.unwrap_or_else(|e| {
            self.show_modal(Modal::Error {
                title: t!("Operation failed").to_owned(),
                details: e.to_string(),
            });
            Task::none()
        })
    }

    /// `path` was created: its folder is read again and it is selected.
    fn after_create(&mut self, path: &Path) {
        let tree = &mut self.sidebar.tree;
        // A name with folders ("a/b.rs") may have created several.
        let mut dir = path.parent();
        while let Some(d) = dir {
            tree.refresh(d);
            if d == tree.root() {
                break;
            }
            dir = d.parent();
        }
        tree.reveal(path);
    }

    /// Renames on disk; open documents, the tree and the language servers
    /// follow.
    pub(crate) fn rename_file(&mut self, from: &Path, to: &Path) -> std::io::Result<()> {
        is_free(from, to)?;
        std::fs::rename(from, to)?;
        let tree = &mut self.sidebar.tree;
        if to.is_dir() {
            tree.renamed(from, to);
        } else {
            for dir in [from.parent(), to.parent()].into_iter().flatten() {
                tree.refresh(dir);
            }
        }
        tree.reveal(to);
        // Reopened under the new path by `sync_lsp` (didClose + didOpen).
        self.ws.rename_path(from, to);
        self.debug.breakpoints.renamed(from, to);
        if let Some(manager) = self.lsp.manager() {
            manager.did_rename_files(&[(from.to_path_buf(), to.to_path_buf())]);
        }
        Ok(())
    }

    /// The delete was confirmed.
    pub(crate) fn delete_files(&mut self, paths: &[PathBuf]) -> Task<Message> {
        self.trash_paths(paths, undo::Deleted::read_all(paths))
    }

    /// Into the trash; with the copies Ctrl+Z (in the tree) brings them back.
    fn trash_paths(
        &mut self,
        paths: &[PathBuf],
        copies: Option<Vec<undo::Deleted>>,
    ) -> Task<Message> {
        let rows = self.sidebar.tree.rows();
        let index = rows.iter().position(|r| paths.contains(&r.entry.path));
        let mut gone: Vec<PathBuf> = Vec::new();
        for path in paths {
            if let Err(e) = undo::to_trash(path) {
                self.show_modal(Modal::Error {
                    title: t!("Cannot move to the trash").to_owned(),
                    details: format!("{}\n{e}", path.display()),
                });
                break;
            }
            gone.push(path.clone());
        }
        if gone.is_empty() {
            return Task::none();
        }
        let tree = &mut self.sidebar.tree;
        for parent in gone.iter().filter_map(|p| p.parent()) {
            tree.refresh(parent);
        }
        // The row that took its place, as in VS Code.
        let rows = tree.rows();
        tree.selected = index
            .and_then(|i| rows.get(i.min(rows.len().saturating_sub(1))))
            .map(|r| r.entry.path.clone());
        self.sidebar.marks = None;
        let what = names(&gone);
        self.notice = Some(match copies {
            Some(mut copies) => {
                copies.retain(|c| gone.contains(&c.path));
                self.sidebar.trash.push(undo::Step::Deleted(copies));
                tf!(
                    "{what} moved to the trash{hint}",
                    what,
                    hint = self.undo_hint()
                )
            }
            None => tf!("{what} moved to the trash", what),
        });
        self.sidebar.scroll_to_selected()
    }

    /// How to go back, for a message.
    fn undo_hint(&self) -> String {
        self.keymap
            .shortcut(crate::commands::Cmd::Undo)
            .map_or_else(String::new, |k| tf!(" ({k} in the tree to undo)", k))
    }

    /// Ctrl+Z in the tree: the last deletion comes back, what was moved or
    /// renamed returns to its place.
    fn undo_in_tree(&mut self) -> Task<Message> {
        let deleted = match self.sidebar.trash.pop() {
            Some(undo::Step::Deleted(deleted)) => deleted,
            Some(undo::Step::Moved(moves)) => {
                let back = moves.into_iter().rev().map(|(from, to)| (to, from));
                return self.move_files(back.collect(), true);
            }
            None => return Task::none(),
        };
        let mut restored = Vec::new();
        for deleted in deleted {
            if let Err(e) = deleted.restore() {
                self.show_modal(Modal::Error {
                    title: t!("Cannot restore").to_owned(),
                    details: e.to_string(),
                });
                break;
            }
            self.after_create(&deleted.path);
            restored.push(deleted.path);
        }
        if !restored.is_empty() {
            let what = names(&restored);
            self.notice = Some(if restored.len() == 1 {
                tf!("{what} restored", what)
            } else {
                tf!("{what} restored##many", what)
            });
            self.sidebar.mark(restored);
        }
        self.sidebar.scroll_to_selected()
    }

    /// Renames or moves files and folders. The servers are asked first what
    /// changes in the code (the imports): their edits are for the old paths.
    fn move_files(&mut self, moves: Vec<(PathBuf, PathBuf)>, undoing: bool) -> Task<Message> {
        if let Err(e) = can_move(&moves) {
            self.move_failed(&e);
            return Task::none();
        }
        let moving = Moving { moves, undoing };
        let asked = self.lsp.manager().map_or_else(Vec::new, |m| {
            m.will_rename_files(&moving.moves, MOVE_TIMEOUT)
        });
        if asked.is_empty() {
            return self.finish_move(moving, Vec::new());
        }
        self.notice = Some(t!("Updating imports…").to_owned());
        let asked: Vec<_> = asked
            .into_iter()
            .map(|(encoding, answer)| (self.edit_basis(encoding), answer))
            .collect();
        let answers = async move {
            let mut edits = Vec::new();
            for (basis, answer) in asked {
                edits.push((basis, answer.await));
            }
            edits
        };
        Task::perform(answers, move |edits| {
            Message::Tree(Msg::Moving(Box::new((moving.clone(), edits))))
        })
    }

    /// The servers have answered, or have not in time (`None`).
    fn finish_move(&mut self, moving: Moving, edits: Vec<Answer>) -> Task<Message> {
        // The disk may have changed meanwhile: before touching the code.
        if let Err(e) = can_move(&moving.moves) {
            self.move_failed(&e);
            return Task::none();
        }
        let (mut changed, mut problem) = (0, None);
        for (basis, edit) in edits {
            match edit {
                Some(Some(edit)) => match self.apply_workspace_edit(&basis, edit) {
                    Ok(summary) => changed += summary.files.len(),
                    Err(e) => problem = Some(e),
                },
                Some(None) => {}
                None => problem = Some(t!("the server did not answer").to_owned()),
            }
        }
        let mut done = Vec::new();
        for (from, to) in moving.moves {
            if let Err(e) = self.rename_file(&from, &to) {
                self.move_failed(&e);
                break;
            }
            done.push((from, to));
        }
        if done.is_empty() {
            return Task::none();
        }
        let renamed = done.iter().all(|(from, to)| from.parent() == to.parent());
        let to: Vec<PathBuf> = done.iter().map(|(_, to)| to.clone()).collect();
        let what = names(&to);
        let hint = if moving.undoing {
            String::new()
        } else {
            self.sidebar.trash.push(undo::Step::Moved(done));
            self.undo_hint()
        };
        let verb = match (renamed, to.len()) {
            (true, 1) => t!("renamed"),
            (true, _) => t!("renamed##many"),
            (false, 1) => t!("moved"),
            (false, _) => t!("moved##many"),
        };
        self.notice = Some(match (problem, changed) {
            (Some(e), _) => tf!(
                "{what} {verb}, but imports were not updated: {e}",
                what,
                verb,
                e
            ),
            (None, 0) => format!("{what} {verb}{hint}"),
            (None, n) => tf!(
                "{what} {verb}; imports updated in {n} files, to be saved",
                what,
                verb,
                n
            ),
        });
        self.sidebar.mark(to);
        self.sidebar.scroll_to_selected()
    }

    fn move_failed(&mut self, e: &std::io::Error) {
        self.show_modal(Modal::Error {
            title: t!("Operation failed").to_owned(),
            details: e.to_string(),
        });
    }

    /// The button went up on the tree: the end of a click or of a drag.
    fn tree_released(&mut self) -> Task<Message> {
        let sidebar = &mut self.sidebar;
        let Some(drag) = sidebar.drag.take() else {
            return Task::none();
        };
        if !drag.moved {
            return self.tree_clicked(drag.row);
        }
        let dir = drag.target(&sidebar.tree);
        let moves: Vec<(PathBuf, PathBuf)> = drag
            .paths
            .into_iter()
            // Already there, or a folder into itself.
            .filter(|p| p.parent() != Some(dir.as_path()) && !dir.starts_with(p))
            .filter_map(|p| Some((p.clone(), dir.join(p.file_name()?))))
            .collect();
        if moves.is_empty() {
            return Task::none();
        }
        sidebar.focused = true;
        let task = self.move_files(moves, false);
        Task::batch([operation::focus(KEYBOARD_ID), task])
    }

    fn tree_clicked(&mut self, path: PathBuf) -> Task<Message> {
        let sidebar = &mut self.sidebar;
        sidebar.focused = true;
        sidebar.menu = None;
        sidebar.editing = None;
        let m = modifiers();
        if m.shift() {
            sidebar.extend_to(path);
        } else if keymap::primary(m) {
            sidebar.toggle_mark(path);
        } else {
            sidebar.marks = None;
            sidebar.tree.selected = Some(path.clone());
            if path.is_dir() {
                sidebar.tree.toggle(&path);
            } else {
                // The tree keeps the keyboard.
                self.open_file(&path);
            }
        }
        operation::focus(KEYBOARD_ID)
    }

    /// Opens `path` in a tab without moving the keyboard to the editor.
    fn open_file(&mut self, path: &Path) {
        self.git.compare = None;
        if let Err(e) = self.ws.open(path) {
            self.show_modal(Modal::Error {
                title: t!("Cannot open the file").to_owned(),
                details: format!("{}\n{e}", path.display()),
            });
        }
    }

    /// Keys while the tree has the keyboard; None if the key is not its.
    pub(crate) fn tree_key(&mut self, key: TreeKey) -> Option<Task<Message>> {
        let sidebar = &mut self.sidebar;
        if !sidebar.visible
            || sidebar.mode != Mode::Files
            || !sidebar.focused
            || sidebar.editing.is_some()
        {
            return None;
        }
        Some(match key {
            TreeKey::Step { down } => {
                sidebar.marks = None;
                sidebar.tree.step(down);
                sidebar.scroll_to_selected()
            }
            TreeKey::Extend { down } => {
                let before = sidebar.tree.selected.clone();
                sidebar.tree.step(down);
                let to = std::mem::replace(&mut sidebar.tree.selected, before)?;
                sidebar.extend_to(to);
                sidebar.scroll_to_selected()
            }
            TreeKey::Side { right } => {
                if right {
                    sidebar.tree.right();
                } else {
                    sidebar.tree.left();
                }
                sidebar.scroll_to_selected()
            }
            TreeKey::Enter => {
                let selected = sidebar.tree.selected.clone()?;
                if selected.is_dir() {
                    sidebar.tree.toggle(&selected);
                    Task::none()
                } else {
                    sidebar.focused = false;
                    self.open(selected)
                }
            }
            TreeKey::Rename => {
                let selected = sidebar.tree.selected.clone()?;
                self.tree_action(MenuAction::Rename, selected)
            }
            TreeKey::Delete => {
                let selected = sidebar.tree.selected.clone()?;
                if selected == sidebar.tree.root() {
                    return Some(Task::none());
                }
                let paths = outermost(sidebar.chosen());
                match undo::Deleted::read_all(&paths) {
                    Some(copies) => self.trash_paths(&paths, Some(copies)),
                    // Too large to undo: as from the menu, it asks.
                    None => self.tree_action(MenuAction::Delete, selected),
                }
            }
            TreeKey::Undo => self.undo_in_tree(),
            TreeKey::Escape if sidebar.chosen().len() > 1 => {
                sidebar.marks = None;
                Task::none()
            }
            TreeKey::Escape => {
                sidebar.focused = false;
                operation::focus(widget::EDITOR_ID)
            }
        })
    }

    /// Ctrl+B.
    pub(crate) fn toggle_sidebar(&mut self) -> Task<Message> {
        let sidebar = &mut self.sidebar;
        sidebar.visible = !sidebar.visible;
        sidebar.menu = None;
        sidebar.editing = None;
        if sidebar.visible {
            if let Some(path) = self.ws.active_doc().buffer().path() {
                sidebar.tree.reveal(path);
            }
            sidebar.scroll_to_selected()
        } else {
            sidebar.focused = false;
            operation::focus(widget::EDITOR_ID)
        }
    }
}

/// A key for the tree.
#[derive(Debug, Clone, Copy)]
pub enum TreeKey {
    Step { down: bool },
    Extend { down: bool },
    Side { right: bool },
    Enter,
    Rename,
    Delete,
    Undo,
    Escape,
}

/// A new empty file (with its folders); an existing one is an error.
fn create_file(path: &Path) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map(drop)
}

#[cfg(test)]
mod tests {
    use editor_core::Workspace;
    use iced::keyboard::Modifiers;
    use iced::keyboard::key::Named;

    use crate::ui_test::{MOD, TempDir, Ui};

    fn drag(ui: &mut Ui, what: &str, to: &str) {
        let from = ui.find(what).center();
        ui.move_to(from.x, from.y);
        ui.press();
        let to = ui.find(to).center();
        ui.move_to(to.x, to.y);
        ui.shot("tree-drag");
        ui.release();
    }

    fn click_with(ui: &mut Ui, what: &str, m: Modifiers) {
        super::set_modifiers(m);
        ui.click_on(what);
        super::set_modifiers(Modifiers::empty());
    }

    #[test]
    fn several_files_are_moved_deleted_and_restored() {
        let dir = TempDir::new("tree-many");
        for name in ["uno.txt", "due.txt", "tre.txt", "cartella/quattro.txt"] {
            dir.write(name, name);
        }
        let there = |name: &str| dir.0.join(name).exists();
        let mut ui = Ui::new(Workspace::new(&dir.0));
        ui.click_on("uno.txt");
        click_with(&mut ui, "tre.txt", MOD);
        // The open document follows its file.
        drag(&mut ui, "tre.txt", "cartella");
        assert!(there("cartella/uno.txt") && there("cartella/tre.txt"));
        assert!(!there("uno.txt") && !there("tre.txt") && there("due.txt"));
        let path = ui
            .app
            .doc()
            .buffer()
            .path()
            .map(std::path::Path::to_path_buf);
        assert_eq!(path, Some(dir.0.join("cartella/uno.txt")));
        assert_eq!(ui.app.sidebar.chosen().len(), 2);
        ui.chord("z", MOD);
        assert!(there("uno.txt") && there("tre.txt") && !there("cartella/uno.txt"));
        // A folder into itself, or a file where it is: nothing.
        drag(&mut ui, "cartella", "quattro.txt");
        drag(&mut ui, "due.txt", "uno.txt");
        assert!(there("cartella/quattro.txt") && there("due.txt"));
        assert!(ui.app.modal.is_none());
        // Nothing is replaced, and nothing is left halfway.
        dir.write("cartella/uno.txt", "altro");
        ui.click_on("due.txt");
        click_with(&mut ui, "uno.txt", Modifiers::SHIFT);
        assert_eq!(ui.app.sidebar.chosen().len(), 3);
        drag(&mut ui, "due.txt", "cartella");
        assert!(ui.app.modal.take().is_some());
        assert!(there("due.txt") && there("tre.txt") && there("uno.txt"));
        // Shift and the arrows, then Canc.
        ui.click_on("due.txt");
        ui.key(Named::ArrowDown, Modifiers::SHIFT);
        ui.key(Named::Delete, Modifiers::empty());
        assert!(!there("due.txt") && !there("tre.txt") && there("uno.txt"));
        ui.chord("z", MOD);
        assert!(there("due.txt") && there("tre.txt"));
    }

    #[test]
    fn a_click_elsewhere_deselects_and_keeps_the_file() {
        let dir = TempDir::new("tree-deselect");
        dir.write("uno.txt", "testo");
        dir.write("due.txt", "");
        let mut ui = Ui::new(Workspace::new(&dir.0));
        let outside = |ui: &Ui| {
            let sidebar = &ui.app.sidebar;
            assert!(sidebar.chosen().is_empty() && !sidebar.focused);
            assert_eq!(ui.app.doc().rope().to_string(), "testo");
        };
        // In the editor, on the empty part of the tree, on the status bar.
        for (x, y) in [(600.0, 400.0), (100.0, 400.0), (500.0, 683.0)] {
            ui.click_on("uno.txt");
            assert_eq!(ui.app.sidebar.chosen().len(), 1);
            ui.click(x, y);
            outside(&ui);
        }
        // Several files too; and on another tab its file is shown.
        ui.click_on("uno.txt");
        click_with(&mut ui, "due.txt", MOD);
        ui.click(600.0, 400.0);
        outside(&ui);
        ui.shot("tree-deselected");
    }

    #[test]
    fn grouped_and_ignored_files() {
        let dir = TempDir::new("tree-nest");
        dir.write(".gitignore", "bin/\n*.log\n");
        for name in [
            "appsettings.json",
            "appsettings.Development.json",
            "package.json",
            "package-lock.json",
            "bin/Debug/app.dll",
            "note.log",
            "Program.txt",
        ] {
            dir.write(name, name);
        }
        let mut ui = Ui::new(Workspace::new(&dir.0));
        assert!(ui.find_all("package-lock.json").is_empty());
        ui.click_on("bin");
        // The name opens the file, the arrow the group.
        ui.click_on("package.json");
        assert!(ui.find_all("package-lock.json").is_empty());
        assert_eq!(ui.app.doc().rope().to_string(), "package.json");
        let row = ui.find("appsettings.json");
        ui.click(row.x - 30.0, row.center_y());
        assert_eq!(ui.app.doc().rope().to_string(), "package.json");
        ui.shot("tree-nest");
        ui.click_on("appsettings.Development.json");
        let text = ui.app.doc().rope().to_string();
        assert_eq!(text, "appsettings.Development.json");
        ui.click(600.0, 400.0);
        ui.shot("tree-nest-open");
        let row = ui.find("appsettings.json");
        ui.click(row.x - 30.0, row.center_y());
        assert!(ui.find_all("appsettings.Development.json").len() < 3);
    }

    #[test]
    fn a_move_updates_the_code() {
        use crate::code_action::tests::{use_fake_server, wait};
        let dir = TempDir::new("tree-imports");
        dir.write("cartella/x.txt", "");
        let other = dir.write("altro.toml", "percorso = 1\n");
        dir.write("mosso.toml", "a = 1\n");
        let mut ws = Workspace::new(&dir.0);
        ws.open(&other).unwrap();
        let mut ui = Ui::new(ws);
        let mut events = use_fake_server(&mut ui);
        let doc = ui.app.ws.active_id();
        wait(&mut ui, &mut events, "il server", |app| {
            app.lsp
                .manager()
                .unwrap()
                .server_of(doc)
                .is_some_and(|s| s.client().is_some())
        });
        drag(&mut ui, "mosso.toml", "cartella");
        let moved = dir.0.join("cartella/mosso.toml");
        ui.wait("lo spostamento", |_| moved.exists());
        ui.frame();
        assert_eq!(ui.app.doc().rope().to_string(), "cartella/mosso.toml = 1\n");
        // Back: the server is asked again (this one has nothing to change).
        ui.chord("z", MOD);
        ui.wait("il ritorno", |_| dir.0.join("mosso.toml").exists());
        // What the server does not ask for goes at once.
        drag(&mut ui, "x.txt", "altro.toml");
        assert!(dir.0.join("x.txt").exists());
    }

    #[test]
    fn delete_and_undo_in_the_tree() {
        let dir = TempDir::new("tree-delete");
        dir.write("cartella/dentro.txt", "uno");
        dir.write("nota.txt", "due");
        let aperto = dir.write("aperto.md", "tre");
        let mut ws = Workspace::new(&dir.0);
        ws.open(aperto).unwrap();
        let mut ui = Ui::new(ws);
        ui.click_on("nota.txt");
        assert!(ui.app.sidebar.focused);
        ui.key(Named::Delete, Modifiers::empty());
        assert!(!dir.0.join("nota.txt").exists());
        // The editor kept its text.
        assert_eq!(ui.app.doc().rope().to_string(), "due");
        // Ctrl+Z with the editor would undo text: the tree has the keyboard.
        ui.click_on("cartella");
        ui.key(Named::Delete, Modifiers::empty());
        assert!(!dir.0.join("cartella").exists());
        ui.chord("z", MOD);
        assert_eq!(
            std::fs::read_to_string(dir.0.join("cartella/dentro.txt")).unwrap(),
            "uno"
        );
        assert_eq!(
            ui.app.sidebar.tree.selected.as_deref(),
            Some(dir.0.join("cartella").as_path())
        );
        ui.chord("z", MOD);
        assert_eq!(
            std::fs::read_to_string(dir.0.join("nota.txt")).unwrap(),
            "due"
        );
        // Nothing left: nothing happens.
        ui.chord("z", MOD);
        assert!(ui.app.modal.is_none());
    }
}
