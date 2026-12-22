//! Barra laterale con l'albero dei file (Ctrl+B): ridimensionabile, cartelle
//! lette quando si aprono, file ignorati in grigio o nascosti, file attivo
//! evidenziato, tastiera (↑/↓, ←/→, Invio, F2, Esc), menu contestuale (nuovo
//! file o cartella, rinomina, elimina nel cestino, copia percorso). Canc
//! elimina senza chiedere e Ctrl+Z ripristina (`undo.rs`).

mod undo;

use std::path::{Path, PathBuf};
#[cfg(not(test))]
use std::sync::atomic::{AtomicU64, Ordering};

use editor_project::tree::Tree;
use iced::widget::scrollable::AbsoluteOffset;
use iced::widget::{
    Column, Id, column, container, mouse_area, opaque, operation, row, scrollable, space,
};
use iced::{Alignment, Element, Length, Padding, Point, Task, mouse};

use crate::git::Git;
use crate::modal::Modal;
use crate::theme::{AppTheme, color};
use crate::ui::{self, GRID, Icon, Kind, RowState};
use crate::{App, Message, widget};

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
    Click(PathBuf),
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
    /// Deletions that Ctrl+Z undoes.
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
            trash: undo::Trash::default(),
        }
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
            let is_selected = self.tree.selected.as_deref() == Some(path.as_path());
            let state = match (is_active, is_selected) {
                (_, true) if self.focused => RowState::Focused,
                (true, _) => RowState::Active,
                (false, true) => RowState::Selected,
                (false, false) => RowState::Normal,
            };
            let mark: Element<'a, Msg> = if r.entry.is_dir {
                chevron(r.expanded).into()
            } else {
                container(ui::file_mark(path, theme)).center(16).into()
            };
            let name = ui::label(r.entry.name.as_str());
            let name = if r.entry.ignored && state == RowState::Normal {
                name.color(color(ui.muted))
            } else {
                name
            };
            let status = (!r.entry.ignored)
                .then(|| git.letter(path, theme))
                .flatten()
                .filter(|_| !r.entry.is_dir);
            let content = row![
                indent(r.depth + 1),
                mark,
                container(name).width(Length::Fill).clip(true),
                status.map(|(letter, tint)| ui::letter(letter, tint)),
            ]
            .spacing(GRID)
            .align_y(Alignment::Center);
            rows = rows.push(
                mouse_area(ui::list_row(content, state, theme).on_press(Msg::Click(path.clone())))
                    .on_right_press(Msg::RightClick(Some(path.clone()))),
            );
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
        let title = ui::list_row(title, RowState::Normal, theme).on_press(Msg::Fold);
        mouse_area(
            container(column![title, list])
                .padding([0.0, 1.5 * GRID])
                .height(Length::Fill),
        )
        .on_right_press(Msg::RightClick(None))
        .into()
    }

    /// Both views when no folder is open.
    pub fn no_folder<'a>(theme: &AppTheme) -> Element<'a, Message> {
        let open = crate::menu::Msg::Pick(crate::commands::Cmd::FolderOpen);
        column![
            ui::label("Nessuna cartella aperta").color(color(theme.ui.muted)),
            ui::action("Apri cartella", Kind::Primary, theme).on_press(Message::Menu(open)),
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
                segment("File", Mode::Files, 0),
                segment("Cerca", Mode::Search, 0),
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
                .push(entry("Apri l'anteprima", MenuAction::OpenPreview))
                .push(separator());
        }
        items = items
            .push(entry("Nuovo file", MenuAction::NewFile))
            .push(entry("Nuova cartella", MenuAction::NewFolder));
        if !is_root {
            items = items
                .push(separator())
                .push(entry("Rinomina", MenuAction::Rename))
                .push(entry("Elimina", MenuAction::Delete));
        }
        items = items
            .push(separator())
            .push(entry("Copia percorso", MenuAction::CopyPath))
            .push(entry(
                "Copia percorso relativo",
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
            Msg::Click(path) => {
                sidebar.focused = true;
                sidebar.menu = None;
                sidebar.editing = None;
                sidebar.tree.selected = Some(path.clone());
                if path.is_dir() {
                    sidebar.tree.toggle(&path);
                } else {
                    // The tree keeps the keyboard.
                    self.open_file(&path);
                }
                operation::focus(KEYBOARD_ID)
            }
            Msg::RightClick(path) => {
                let path = path.unwrap_or_else(|| sidebar.tree.root().to_path_buf());
                sidebar.focused = true;
                sidebar.editing = None;
                sidebar.tree.selected = Some(path.clone());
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
                let name = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                );
                self.show_modal(Modal::ConfirmDelete { path, name });
                Task::none()
            }
            MenuAction::OpenPreview => {
                let task = self.open(path);
                let pane = self.ws.pane();
                Task::batch([task, self.show_preview(pane, crate::preview::Show::Only)])
            }
            MenuAction::CopyPath | MenuAction::CopyRelativePath => {
                let text = if action == MenuAction::CopyPath {
                    path.display().to_string()
                } else {
                    self.ws.relative(&path)
                };
                if let Some(clipboard) = &mut self.clipboard
                    && let Err(e) = clipboard.set_text(text)
                {
                    self.notice = Some(format!("Appunti non disponibili: {e}"));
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
                self.rename_file(path, &to).map(|()| Task::none())
            }
        };
        result.unwrap_or_else(|e| {
            self.show_modal(Modal::Error {
                title: "Operazione non riuscita".to_owned(),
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
        if to.exists() && !is_same_entry(from, to) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!("{} esiste già", to.display()),
            ));
        }
        std::fs::rename(from, to)?;
        let tree = &mut self.sidebar.tree;
        if to.is_dir() {
            tree.renamed(from, to);
        } else if let Some(parent) = to.parent() {
            tree.refresh(parent);
        }
        tree.selected = Some(to.to_path_buf());
        // Reopened under the new path by `sync_lsp` (didClose + didOpen).
        self.ws.rename_path(from, to);
        if let Some(manager) = self.lsp.manager() {
            manager.did_rename_files(&[(from.to_path_buf(), to.to_path_buf())]);
        }
        Ok(())
    }

    /// The delete was confirmed.
    pub(crate) fn delete_file(&mut self, path: &Path) -> Task<Message> {
        self.trash_path(path, undo::Deleted::read(path))
    }

    /// Into the trash; with a copy Ctrl+Z (in the tree) brings it back.
    fn trash_path(&mut self, path: &Path, copy: Option<undo::Deleted>) -> Task<Message> {
        let rows = self.sidebar.tree.rows();
        let index = rows.iter().position(|r| r.entry.path == path);
        if let Err(e) = undo::to_trash(path) {
            self.show_modal(Modal::Error {
                title: "Impossibile spostare nel cestino".to_owned(),
                details: format!("{}\n{e}", path.display()),
            });
            return Task::none();
        }
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let tree = &mut self.sidebar.tree;
        if let Some(parent) = path.parent() {
            tree.refresh(parent);
        }
        // The row that took its place, as in VS Code.
        let rows = tree.rows();
        tree.selected = index
            .and_then(|i| rows.get(i.min(rows.len().saturating_sub(1))))
            .map(|r| r.entry.path.clone());
        self.notice = Some(match copy {
            Some(copy) => {
                self.sidebar.trash.push(copy);
                let undo = self
                    .keymap
                    .shortcut(crate::commands::Cmd::Undo)
                    .map_or_else(String::new, |k| format!(" ({k} per ripristinarlo)"));
                format!("«{name}» nel cestino{undo}")
            }
            None => format!("«{name}» nel cestino"),
        });
        self.sidebar.scroll_to_selected()
    }

    /// Ctrl+Z in the tree: the last deletion comes back.
    fn undo_delete(&mut self) -> Task<Message> {
        let Some(deleted) = self.sidebar.trash.pop() else {
            return Task::none();
        };
        if let Err(e) = deleted.restore() {
            self.show_modal(Modal::Error {
                title: "Impossibile ripristinare".to_owned(),
                details: e.to_string(),
            });
            return Task::none();
        }
        self.after_create(&deleted.path);
        self.sidebar.tree.selected = Some(deleted.path.clone());
        let name = deleted.path.file_name().map_or_else(
            || deleted.path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        self.notice = Some(format!("«{name}» ripristinato"));
        self.sidebar.scroll_to_selected()
    }

    /// Opens `path` in a tab without moving the keyboard to the editor.
    fn open_file(&mut self, path: &Path) {
        self.git.compare = None;
        if let Err(e) = self.ws.open(path) {
            self.show_modal(Modal::Error {
                title: "Impossibile aprire il file".to_owned(),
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
                sidebar.tree.step(down);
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
                match undo::Deleted::read(&selected) {
                    Some(copy) => self.trash_path(&selected, Some(copy)),
                    // Too large to undo: as from the menu, it asks.
                    None => self.tree_action(MenuAction::Delete, selected),
                }
            }
            TreeKey::Undo => self.undo_delete(),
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
