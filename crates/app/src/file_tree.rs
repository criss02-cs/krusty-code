//! Barra laterale con l'albero dei file (Ctrl+B): ridimensionabile, cartelle
//! lette quando si aprono, file ignorati in grigio o nascosti, file attivo
//! evidenziato, tastiera (↑/↓, ←/→, Invio, F2, Esc), menu contestuale (nuovo
//! file o cartella, rinomina, elimina nel cestino, copia percorso).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use editor_project::tree::Tree;
use iced::widget::scrollable::AbsoluteOffset;
use iced::widget::{
    Column, Id, button, column, container, mouse_area, opaque, operation, row, rule, scrollable,
    space, text, text_input,
};
use iced::{Border, Color, Element, Length, Padding, Point, Shadow, Task, Theme, Vector, mouse};

use crate::git::Git;
use crate::modal::Modal;
use crate::theme::{AppTheme, color};
use crate::{App, Message, widget};

/// The field of a new name (new file, rename).
pub const INPUT_ID: Id = Id::new("tree-input");
const SCROLL_ID: Id = Id::new("tree-scroll");
const MIN_WIDTH: f32 = 150.0;
const MAX_WIDTH: f32 = 600.0;
const ROW_HEIGHT: f32 = 22.0;
const INDENT: f32 = 12.0;
const SIZE: u32 = 13;
const SPLITTER: f32 = 3.0;

/// The last cursor position the subscription saw (x and y as `f32` bits):
/// the context menu opens there. A message per mouse move would rebuild
/// the whole view at every move.
static CURSOR: AtomicU64 = AtomicU64::new(0);

pub fn set_cursor(p: Point) {
    let bits = (u64::from(p.x.to_bits()) << 32) | u64::from(p.y.to_bits());
    CURSOR.store(bits, Ordering::Relaxed);
}

pub fn cursor() -> Point {
    let bits = CURSOR.load(Ordering::Relaxed);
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
    /// The list's scroll and height, to keep the selection in view.
    scroll: (f32, f32),
}

impl Sidebar {
    pub fn new(root: Option<&Path>) -> Self {
        Self {
            visible: true,
            width: 240.0,
            tree: root.map_or_else(Tree::empty, Tree::new),
            focused: false,
            resizing: false,
            mode: Mode::Files,
            menu: None,
            editing: None,
            scroll: (0.0, 0.0),
        }
    }

    /// Where the editor column starts: the panel and its splitter.
    pub fn offset(&self) -> f32 {
        if self.visible {
            self.width + SPLITTER
        } else {
            0.0
        }
    }

    /// Scrolls so that the selected row is visible.
    fn scroll_to_selected(&self) -> Task<Message> {
        let rows = self.tree.rows();
        let Some(i) = self
            .tree
            .selected
            .as_deref()
            .and_then(|s| rows.iter().position(|r| r.entry.path == s))
        else {
            return Task::none();
        };
        let y = i as f32 * ROW_HEIGHT;
        let (offset, height) = self.scroll;
        let target = if y < offset {
            y
        } else if y + ROW_HEIGHT > offset + height && height > 0.0 {
            y + ROW_HEIGHT - height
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
        let input_row = |depth: usize| -> Element<'a, Msg> {
            let value = self.editing.as_ref().map_or("", |e| e.value.as_str());
            container(
                text_input("", value)
                    .id(INPUT_ID)
                    .on_input(Msg::Input)
                    .on_submit(Msg::Submit)
                    .size(SIZE)
                    .padding([1, 4]),
            )
            .padding(Padding::ZERO.left(depth as f32 * INDENT + 18.0).right(4))
            .height(ROW_HEIGHT)
            .into()
        };
        let new_in = match self.editing.as_ref().map(|e| &e.kind) {
            Some(EditKind::NewFile { dir } | EditKind::NewFolder { dir }) => Some(dir.as_path()),
            _ => None,
        };
        if new_in == Some(self.tree.root()) {
            rows = rows.push(input_row(0));
        }
        for r in self.tree.rows() {
            let path = &r.entry.path;
            let renaming = matches!(
                self.editing.as_ref().map(|e| &e.kind),
                Some(EditKind::Rename { path: p }) if p == path
            );
            if renaming {
                rows = rows.push(input_row(r.depth));
                continue;
            }
            let icon = match (r.entry.is_dir, r.expanded) {
                (true, true) => "▾",
                (true, false) => "▸",
                (false, _) => "",
            };
            let fg = if r.entry.ignored {
                color(ui.muted)
            } else {
                git.color(path, theme)
                    .unwrap_or_else(|| color(ui.foreground))
            };
            let is_active = active == Some(path.as_path());
            let is_selected = self.tree.selected.as_deref() == Some(path.as_path());
            let bg = if is_selected && self.focused {
                Some(Color {
                    a: 0.35,
                    ..color(ui.accent)
                })
            } else if is_active || is_selected {
                Some(color(ui.current_line))
            } else {
                None
            };
            let content = row![
                text(icon).size(SIZE).width(14).color(color(ui.muted)),
                text(r.entry.name.as_str()).size(SIZE).color(fg),
            ]
            .spacing(4);
            let cell = container(content)
                .padding(Padding::ZERO.left(r.depth as f32 * INDENT + 4.0).top(3))
                .width(Length::Fill)
                .height(ROW_HEIGHT)
                .clip(true)
                .style(move |_| container::Style {
                    background: bg.map(Into::into),
                    ..container::Style::default()
                });
            rows = rows.push(
                mouse_area(cell)
                    .on_press(Msg::Click(path.clone()))
                    .on_right_press(Msg::RightClick(Some(path.clone())))
                    .interaction(mouse::Interaction::Pointer),
            );
            if r.expanded && new_in == Some(path.as_path()) {
                rows = rows.push(input_row(r.depth + 1));
            }
        }
        let title = self.tree.root().file_name().map_or_else(
            || self.tree.root().display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let header =
            container(text(title.to_uppercase()).size(11).color(color(ui.muted))).padding([6, 10]);
        let list = scrollable(rows)
            .id(SCROLL_ID)
            .on_scroll(|v| Msg::Scrolled {
                offset: v.absolute_offset().y,
                height: v.bounds().height,
            })
            .height(Length::Fill);
        mouse_area(container(column![header, list]).height(Length::Fill))
            .on_right_press(Msg::RightClick(None))
            .into()
    }

    /// Both views when no folder is open.
    pub fn no_folder<'a>(theme: &AppTheme) -> Element<'a, Message> {
        let open = crate::menu::Msg::Pick(crate::commands::Cmd::FolderOpen);
        column![
            text("Nessuna cartella aperta")
                .size(SIZE)
                .color(color(theme.ui.muted)),
            button(
                text("Apri cartella")
                    .size(SIZE)
                    .center()
                    .width(Length::Fill)
            )
            .width(Length::Fill)
            .on_press(Message::Menu(open)),
        ]
        .spacing(10)
        .padding(10)
        .height(Length::Fill)
        .into()
    }

    /// The panel: the views' tabs (git's with the number of changed files)
    /// and the current view.
    pub fn frame<'a>(
        &self,
        content: Element<'a, Message>,
        changes: usize,
        theme: &AppTheme,
    ) -> Element<'a, Message> {
        let ui = theme.ui;
        let tab = |label: String, mode: Mode| -> Element<'a, Message> {
            let active = self.mode == mode;
            let fg = color(if active { ui.foreground } else { ui.muted });
            button(text(label).size(11).color(fg))
                .padding([6, 10])
                .style(|_: &Theme, _| button::Style::default())
                .on_press(Message::Tree(Msg::Mode(mode)))
                .into()
        };
        let tabs = row![
            tab("ESPLORA".to_owned(), Mode::Files),
            tab("CERCA".to_owned(), Mode::Search),
            tab(
                match changes {
                    0 => "GIT".to_owned(),
                    n => format!("GIT ({n})"),
                },
                Mode::Git
            ),
        ];
        container(column![tabs, rule::horizontal(1), content])
            .width(self.width)
            .height(Length::Fill)
            .style(move |_| container::background(color(ui.panel)).color(color(ui.foreground)))
            .into()
    }

    /// The handle between the panel and the editor.
    pub fn splitter<'a>(&self, theme: &AppTheme) -> Element<'a, Msg> {
        let border = color(theme.ui.border);
        mouse_area(
            container(space())
                .width(SPLITTER)
                .height(Length::Fill)
                .style(move |_| container::background(border)),
        )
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
        let entry = |label: &'static str, action| -> Element<'a, Msg> {
            button(text(label).size(SIZE))
                .width(Length::Fill)
                .padding([4, 10])
                .style(|theme: &Theme, status| {
                    let palette = theme.extended_palette();
                    button::Style {
                        background: matches!(status, button::Status::Hovered)
                            .then(|| palette.primary.weak.color.into()),
                        text_color: palette.background.base.text,
                        ..button::Style::default()
                    }
                })
                .on_press(Msg::Menu(action))
                .into()
        };
        let mut items = column![
            entry("Nuovo file", MenuAction::NewFile),
            entry("Nuova cartella", MenuAction::NewFolder),
        ];
        if !is_root {
            items = items
                .push(rule::horizontal(1))
                .push(entry("Rinomina", MenuAction::Rename))
                .push(entry("Elimina", MenuAction::Delete));
        }
        items = items
            .push(rule::horizontal(1))
            .push(entry("Copia percorso", MenuAction::CopyPath))
            .push(entry(
                "Copia percorso relativo",
                MenuAction::CopyRelativePath,
            ));
        let border = color(theme.ui.border);
        let card = container(items.padding(4))
            .width(220)
            .style(move |theme: &Theme| container::Style {
                background: Some(theme.extended_palette().background.weak.color.into()),
                border: Border {
                    color: border,
                    width: 1.0,
                    radius: 6.0.into(),
                },
                shadow: Shadow {
                    color: Color::BLACK.scale_alpha(0.4),
                    offset: Vector::new(0.0, 3.0),
                    blur_radius: 10.0,
                },
                ..container::Style::default()
            });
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
                    Task::none()
                } else {
                    // The tree keeps the keyboard.
                    self.open_file(&path);
                    Task::none()
                }
            }
            Msg::RightClick(path) => {
                let path = path.unwrap_or_else(|| sidebar.tree.root().to_path_buf());
                sidebar.focused = true;
                sidebar.editing = None;
                sidebar.tree.selected = Some(path.clone());
                sidebar.menu = Some(ContextMenu { path, at: cursor() });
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
                    sidebar.width = clamp_width(x);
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
        match trash::delete(path) {
            Ok(()) => {
                if let Some(parent) = path.parent() {
                    self.sidebar.tree.refresh(parent);
                }
            }
            Err(e) => {
                self.show_modal(Modal::Error {
                    title: "Impossibile spostare nel cestino".to_owned(),
                    details: format!("{}\n{e}", path.display()),
                });
            }
        }
        Task::none()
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
