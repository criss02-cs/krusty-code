//! Il pannello dei terminali, sotto gli editor: le tab, la shell di ognuna,
//! il focus, la copia. Gli avvisi dei thread del terminale arrivano come
//! messaggi; un `Redraw` aggiorna solo l'istantanea disegnata, senza passare
//! dalla sincronizzazione dei documenti.

use std::path::{Path, PathBuf};

use editor_terminal::{Frame, Link, Mouse, Notice, Options, Palette, Rgb, Size, Target, Terminal};
use iced::futures::channel::mpsc::unbounded;
use iced::widget::{
    Id, column, container, hover, mouse_area, opaque, operation, row, space, stack,
};
use iced::{Alignment, Element, Length, Task, mouse};

use crate::commands::{Cmd, by_id};
use crate::modal::Modal;
use crate::theme::{AppTheme, color};
use crate::ui::{self, GRID, Icon};
use crate::widget::terminal::{TERMINAL_ID, TermEvent, TerminalView};
use crate::{App, Message, file_tree, problems, widget};

const MIN_HEIGHT: f32 = 80.0;
/// Left to the editors while dragging the separator.
const MIN_ABOVE: f32 = 120.0;
const MAX_TITLE: usize = 30;

#[derive(Debug, Clone)]
pub enum Msg {
    /// From the threads of the terminal with this id.
    Notice(u64, Notice),
    /// From the widget, for the active terminal.
    Event(TermEvent),
    Activate(u64),
    Close(u64),
    New,
    Hide,
    StartResize,
    Resize(f32),
    EndResize,
    /// The field that searches in the history.
    FindInput(String),
    Find {
        up: bool,
    },
    FindClose,
}

/// What closes terminals, waiting for the user if a program is running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Closing {
    Tab(u64),
    /// Another folder.
    Folder(PathBuf),
    Quit,
}

pub const FIND_ID: Id = Id::new("terminal-find");

struct Find {
    text: String,
    missing: bool,
    /// The field has the keyboard, for what we know.
    focused: bool,
}

struct Tab {
    id: u64,
    terminal: Terminal,
    /// Set by the programs.
    title: Option<String>,
    /// What is drawn.
    frame: Frame,
    /// A program is running, not just the shell.
    busy: bool,
    /// The pressed button selects text: the program does not want it.
    selecting: bool,
    /// Under the mouse, with Ctrl.
    link: Option<Link>,
}

impl Tab {
    fn refresh(&mut self) {
        self.frame = self.terminal.frame();
        self.busy = self.terminal.busy();
    }
}

/// The tabs of the panel that are not terminals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cover {
    Problems,
    Debug,
}

pub struct Terminals {
    tabs: Vec<Tab>,
    /// Index in `tabs`.
    active: usize,
    pub visible: bool,
    /// What the panel shows instead of a terminal.
    pub cover: Option<Cover>,
    /// The widget has the keyboard.
    focused: bool,
    /// The picker was opened from the terminal: closing it goes back there.
    give_back: bool,
    height: f32,
    /// While dragging the separator: where it started (y, height).
    resizing: Option<(f32, f32)>,
    /// The cells that fit in the panel, once drawn.
    size: Option<Size>,
    /// A shell to start as soon as the size is known.
    starting: bool,
    next_id: u64,
    palette: Palette,
    app_keys: Vec<Cmd>,
    find: Option<Find>,
}

impl Default for Terminals {
    fn default() -> Self {
        Self {
            tabs: Vec::new(),
            active: 0,
            visible: false,
            cover: None,
            focused: false,
            give_back: false,
            height: 260.0,
            resizing: None,
            size: None,
            starting: false,
            next_id: 0,
            palette: palette(&AppTheme::dark()),
            app_keys: Vec::new(),
            find: None,
        }
    }
}

fn tab_link(t: &Terminals) -> &[editor_terminal::Span] {
    let link = t.tabs.get(t.active).and_then(|tab| tab.link.as_ref());
    link.map_or(&[], |l| &l.spans)
}

fn palette(theme: &AppTheme) -> Palette {
    let rgb = |c: editor_config::theme::Rgba| {
        let [r, g, b, _] = c.0;
        Rgb { r, g, b }
    };
    let t = &theme.terminal;
    Palette {
        foreground: rgb(t.foreground),
        background: rgb(t.background),
        cursor: rgb(t.cursor),
        ansi: t.ansi().map(rgb),
    }
}

impl Terminals {
    /// The commands that work in the terminal too; returns the errors.
    pub fn set_app_keys(&mut self, config: &editor_config::Terminal) -> Vec<String> {
        let mut errors = Vec::new();
        self.app_keys.clear();
        for id in &config.app_keys {
            match by_id(id) {
                Some(info) => self.app_keys.push(info.cmd),
                None => errors.push(tf!("terminal.app_keys: unknown command \"{id}\"", id)),
            }
        }
        errors
    }

    pub fn set_theme(&mut self, theme: &AppTheme) {
        self.palette = palette(theme);
        for tab in &mut self.tabs {
            tab.terminal.set_palette(self.palette);
        }
        if let Some(tab) = self.current() {
            tab.refresh();
        }
    }

    /// For the session: the panel, not the shells.
    pub fn session(&self) -> editor_session::Terminal {
        editor_session::Terminal {
            visible: self.visible,
            height: self.height,
        }
    }

    /// A panel that was open gets a new shell; the keyboard stays where it is.
    pub fn restore(&mut self, saved: &editor_session::Terminal) {
        self.height = saved.height.max(MIN_HEIGHT);
        if saved.visible && !self.visible {
            self.visible = true;
            self.starting = self.tabs.is_empty();
        }
    }

    pub fn focused(&self) -> bool {
        self.focused
    }

    /// The picker takes the keyboard: from whom?
    pub fn lend_focus(&mut self) {
        self.give_back |= self.focused;
    }

    /// The keyboard stays where it is now.
    pub fn keep_focus(&mut self) {
        self.give_back = false;
    }

    /// Who gets the keyboard back when the picker closes.
    pub fn take_back(&mut self) -> Task<Message> {
        let to_terminal = std::mem::take(&mut self.give_back) && self.visible;
        operation::focus(if to_terminal {
            TERMINAL_ID
        } else {
            widget::EDITOR_ID
        })
    }

    /// The field of the search has the keyboard.
    pub fn finding(&self) -> bool {
        self.find.as_ref().is_some_and(|f| f.focused)
    }

    /// The keyboard has gone elsewhere.
    pub fn leave_find(&mut self) {
        if let Some(find) = &mut self.find {
            find.focused = false;
        }
    }

    fn current(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active)
    }

    fn hide(&mut self) -> Task<Message> {
        self.visible = false;
        self.find = None;
        self.focused = false;
        operation::focus(widget::EDITOR_ID)
    }

    /// Removes a tab; the panel closes with the last one.
    fn close(&mut self, id: u64) -> Task<Message> {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else {
            return Task::none();
        };
        self.tabs.remove(i);
        if self.active > i || self.active == self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        let Some(tab) = self.current() else {
            return if self.visible && self.cover.is_none() {
                self.hide()
            } else {
                Task::none()
            };
        };
        tab.refresh();
        Task::none()
    }
}

impl App {
    /// Ctrl+`: shows the panel, goes to it, or hides it if it already has
    /// the keyboard.
    pub(crate) fn toggle_terminal(&mut self) -> Task<Message> {
        let t = &mut self.terminals;
        if t.visible && t.focused && t.cover.is_none() {
            return t.hide();
        }
        t.visible = true;
        t.cover = None;
        if t.tabs.is_empty() {
            return self.new_terminal();
        }
        if let Some(tab) = t.current() {
            tab.refresh();
        }
        operation::focus(TERMINAL_ID)
    }

    /// Another folder: the shells of the old one close (their programs get
    /// the hangup) and, if the panel is shown, one starts in the new folder.
    pub(crate) fn terminals_folder_changed(&mut self) -> Task<Message> {
        let t = &mut self.terminals;
        if t.tabs.is_empty() {
            return Task::none();
        }
        t.tabs.clear();
        t.active = 0;
        if !t.visible || t.cover.is_some() {
            return Task::none();
        }
        t.starting = true;
        self.start_terminal()
    }

    pub(crate) fn new_terminal(&mut self) -> Task<Message> {
        self.terminals.visible = true;
        self.terminals.cover = None;
        self.terminals.starting = true;
        let start = self.start_terminal();
        Task::batch([start, operation::focus(TERMINAL_ID)])
    }

    /// Starts the shell that is waiting, if the size is known: a shell
    /// resized right after its start would draw its prompt twice.
    fn start_terminal(&mut self) -> Task<Message> {
        let t = &mut self.terminals;
        let Some(size) = t.size.filter(|_| t.starting) else {
            return Task::none();
        };
        t.starting = false;
        let config = &self.settings.config.terminal;
        let options = Options {
            shell: config.shell.clone(),
            args: config.args.clone(),
            cwd: self.ws.root().map(Path::to_path_buf),
            scrollback: config.scrollback,
            palette: t.palette,
        };
        let (tx, rx) = unbounded();
        let notify = move |notice| {
            // The receiver is gone with the app.
            let _ = tx.unbounded_send(notice);
        };
        let terminal = match Terminal::spawn(options, size, notify) {
            Ok(terminal) => terminal,
            Err(e) => {
                self.show_modal(Modal::Error {
                    title: t!("Cannot start the shell").to_owned(),
                    details: e.to_string(),
                });
                return if self.terminals.tabs.is_empty() {
                    self.terminals.hide()
                } else {
                    Task::none()
                };
            }
        };
        let id = t.next_id;
        t.next_id += 1;
        t.tabs.push(Tab {
            id,
            frame: terminal.frame(),
            terminal,
            title: None,
            busy: false,
            selecting: false,
            link: None,
        });
        t.active = t.tabs.len() - 1;
        Task::run(rx, move |notice| Message::Term(Msg::Notice(id, notice)))
    }

    pub(crate) fn terminal_message(&mut self, msg: Msg) -> Task<Message> {
        let t = &mut self.terminals;
        match msg {
            Msg::Notice(id, notice) => return self.terminal_notice(id, notice),
            Msg::Event(event) => return self.terminal_event(event),
            Msg::Activate(id) => {
                t.cover = None;
                if let Some(i) = t.tabs.iter().position(|tab| tab.id == id) {
                    t.active = i;
                    t.tabs[i].refresh();
                }
                return operation::focus(TERMINAL_ID);
            }
            Msg::Close(id) => return self.close_terminals(Closing::Tab(id)),
            Msg::FindInput(text) => {
                if let Some(find) = &mut t.find {
                    find.text = text;
                    find.focused = true;
                }
                self.find_in_terminal(true, false);
            }
            Msg::Find { up } => self.find_in_terminal(up, true),
            Msg::FindClose => {
                t.find = None;
                return operation::focus(TERMINAL_ID);
            }
            Msg::New => return self.new_terminal(),
            Msg::Hide => return t.hide(),
            Msg::StartResize => t.resizing = Some((file_tree::cursor().y, t.height)),
            Msg::Resize(y) => {
                if let Some((from, height)) = t.resizing {
                    t.height = (height + from - y.max(MIN_ABOVE)).max(MIN_HEIGHT);
                }
            }
            Msg::EndResize => t.resizing = None,
        }
        Task::none()
    }

    fn terminal_notice(&mut self, id: u64, notice: Notice) -> Task<Message> {
        let t = &mut self.terminals;
        let on_screen = t.visible && t.tabs.get(t.active).is_some_and(|tab| tab.id == id);
        let Some(tab) = t.tabs.iter_mut().find(|tab| tab.id == id) else {
            return Task::none();
        };
        match notice {
            // A hidden one is not asked for its frame: no more redraws come
            // from it until it is shown again.
            Notice::Redraw if on_screen => {
                // It may be elsewhere now.
                tab.link = None;
                tab.refresh();
            }
            Notice::Redraw => tab.busy = tab.terminal.busy(),
            Notice::Title(title) => tab.title = title,
            Notice::Copy(text) => self.copy_text(text),
            Notice::Failed => return self.terminals.close(id),
            Notice::Exit(code) => {
                if code != 0 {
                    let name = self.terminal_title(id);
                    self.notice = Some(tf!("Terminal “{name}” ended with code {code}", name, code));
                }
                return self.terminals.close(id);
            }
        }
        Task::none()
    }

    fn terminal_event(&mut self, event: TermEvent) -> Task<Message> {
        let t = &mut self.terminals;
        match event {
            TermEvent::Resize(size) => {
                t.size = Some(size);
                for tab in &t.tabs {
                    tab.terminal.resize(size);
                }
                if let Some(tab) = t.current() {
                    tab.refresh();
                }
                return self.start_terminal();
            }
            TermEvent::Focus(focused) => {
                t.focused = focused;
                if let Some(tab) = t.current() {
                    tab.terminal.focus(focused);
                }
                if focused {
                    t.leave_find();
                    self.sidebar.focused = false;
                    self.chord = None;
                }
                return Task::none();
            }
            TermEvent::Run(cmd) => return self.run(cmd),
            TermEvent::Hover(cell) => {
                let link = cell.and_then(|cell| self.terminal_link(cell));
                if let Some(tab) = self.terminals.current() {
                    tab.link = link;
                }
                return Task::none();
            }
            TermEvent::Press {
                button: 0,
                cell,
                open: true,
                ..
            } => {
                if let Some(link) = self.terminal_link(cell) {
                    return self.open_terminal_link(link.target);
                }
            }
            _ => {}
        }
        let t = &mut self.terminals;
        let Some(tab) = t.current() else {
            return Task::none();
        };
        match event {
            TermEvent::Resize(_)
            | TermEvent::Focus(_)
            | TermEvent::Run(_)
            | TermEvent::Hover(_) => {}
            TermEvent::Key(key, mods) => {
                tab.terminal.key(key, mods);
            }
            TermEvent::Text(text) => tab.terminal.input(text),
            TermEvent::Press {
                button,
                cell,
                right,
                clicks,
                mods,
                open: _,
            } => {
                // Shift selects even where the program uses the mouse.
                let used = !mods.shift && tab.terminal.mouse(Mouse::Press(button), cell, mods);
                tab.selecting = !used && button == 0;
                if tab.selecting {
                    tab.terminal.select(cell, right, clicks);
                }
            }
            TermEvent::Move {
                button,
                cell,
                right,
                beyond,
                mods,
            } => {
                if tab.selecting {
                    if beyond != 0 {
                        tab.terminal.scroll(beyond);
                    }
                    tab.terminal.extend_selection(cell, right);
                } else {
                    tab.terminal.mouse(Mouse::Move(button), cell, mods);
                }
            }
            TermEvent::Release { button, cell, mods } => {
                if !std::mem::take(&mut tab.selecting) {
                    tab.terminal.mouse(Mouse::Release(button), cell, mods);
                }
            }
            TermEvent::Wheel { lines, cell, mods } => tab.terminal.wheel(lines, cell, mods),
        }
        // The history, the selection: nothing comes from the shell.
        tab.refresh();
        Task::none()
    }

    /// The titles of the terminals with a program running.
    fn running_terminals(&self, closing: &Closing) -> Vec<String> {
        if !self.settings.config.terminal.confirm_close {
            return Vec::new();
        }
        let tabs = self.terminals.tabs.iter();
        tabs.filter(|t| !matches!(closing, Closing::Tab(id) if *id != t.id))
            .filter(|t| t.terminal.running())
            .map(|t| self.terminal_title(t.id))
            .collect()
    }

    /// Quitting would ask.
    pub(crate) fn terminals_busy(&self) -> bool {
        !self.running_terminals(&Closing::Quit).is_empty()
    }

    /// Asks before `closing` if it would stop a program: true, it asked.
    pub(crate) fn asks_about_terminals(&mut self, closing: &Closing) -> bool {
        let names = self.running_terminals(closing);
        if names.is_empty() {
            return false;
        }
        self.show_modal(Modal::TerminalsRunning {
            names,
            closing: closing.clone(),
        });
        true
    }

    fn close_terminals(&mut self, closing: Closing) -> Task<Message> {
        if self.asks_about_terminals(&closing) {
            // Enter and Esc are for the question.
            return operation::focus(file_tree::KEYBOARD_ID);
        }
        self.terminals_confirmed(closing)
    }

    pub(crate) fn terminals_confirmed(&mut self, closing: Closing) -> Task<Message> {
        match closing {
            Closing::Tab(id) => {
                let close = self.terminals.close(id);
                if self.terminals.visible && self.terminals.cover.is_none() {
                    return Task::batch([close, operation::focus(TERMINAL_ID)]);
                }
                close
            }
            Closing::Folder(path) => self.change_folder(path),
            Closing::Quit => self.quit_now(),
        }
    }

    /// The link in a cell: a file only if it exists.
    fn terminal_link(&mut self, cell: (usize, usize)) -> Option<Link> {
        let mut link = self.terminals.current()?.terminal.link(cell)?;
        if let Target::File { path, .. } = &mut link.target {
            // The shell may be elsewhere, but does not say where.
            let full = match self.ws.root() {
                Some(root) => root.join(&path),
                None => PathBuf::from(&path),
            };
            if !full.is_absolute() || !full.is_file() {
                return None;
            }
            *path = full.to_string_lossy().into_owned();
        }
        Some(link)
    }

    fn open_terminal_link(&mut self, target: Target) -> Task<Message> {
        match target {
            Target::Url(url) => {
                self.open_address(&url);
                Task::none()
            }
            Target::File { path, line, column } => {
                let column = column.unwrap_or(1) - 1;
                self.open_match(Path::new(&path), line.unwrap_or(1) - 1, column, column)
            }
        }
    }

    /// Ctrl+Shift+F in the terminal: a field that searches in the history.
    pub(crate) fn open_terminal_find(&mut self) -> Task<Message> {
        let selected = self.terminals.current();
        let selected = selected.and_then(|tab| tab.terminal.selected_text());
        let t = &mut self.terminals;
        if !t.visible || t.cover.is_some() || t.tabs.is_empty() {
            return Task::none();
        }
        let old = t.find.take().map(|f| f.text);
        t.find = Some(Find {
            text: selected
                .filter(|s| !s.contains('\n'))
                .or(old)
                .unwrap_or_default(),
            missing: false,
            focused: true,
        });
        Task::batch([operation::focus(FIND_ID), operation::select_all(FIND_ID)])
    }

    fn find_in_terminal(&mut self, up: bool, again: bool) {
        let t = &mut self.terminals;
        let (Some(find), Some(tab)) = (&mut t.find, t.tabs.get_mut(t.active)) else {
            return;
        };
        find.missing = !tab.terminal.find(&find.text, up, again) && !find.text.is_empty();
        tab.refresh();
    }

    pub(crate) fn terminal_copy(&mut self) {
        let text = self
            .terminals
            .current()
            .and_then(|tab| tab.terminal.selected_text());
        if let Some(text) = text {
            self.copy_text(text);
        }
    }

    pub(crate) fn terminal_paste(&mut self) {
        let text = self.clipboard.as_mut().and_then(|c| c.get_text().ok());
        if let (Some(text), Some(tab)) = (text, self.terminals.current()) {
            tab.terminal.paste(&text);
            tab.refresh();
        }
    }

    fn copy_text(&mut self, text: String) {
        if let Some(clipboard) = &mut self.clipboard
            && let Err(e) = clipboard.set_text(text)
        {
            self.notice = Some(tf!("Clipboard not available: {e}", e));
        }
    }

    /// The title set by the programs, or the name of the shell.
    fn terminal_title(&self, id: u64) -> String {
        let tab = self.terminals.tabs.iter().find(|tab| tab.id == id);
        if let Some(title) = tab.and_then(|t| t.title.as_deref())
            && !title.trim().is_empty()
        {
            let short: String = title.trim().chars().take(MAX_TITLE).collect();
            let cut = if short.len() < title.trim().len() {
                "…"
            } else {
                ""
            };
            return format!("{short}{cut}");
        }
        let shell = match &self.settings.config.terminal.shell {
            Some(shell) => Some(shell.clone()),
            None => editor_terminal::default_shell()
                .or_else(|| std::env::var(if cfg!(windows) { "ComSpec" } else { "SHELL" }).ok()),
        };
        shell
            .as_deref()
            .and_then(|s| Path::new(s).file_stem())
            .map_or_else(|| "shell".to_owned(), |s| s.to_string_lossy().into_owned())
    }

    /// The separator and the panel, below the editors (nothing if hidden).
    pub(crate) fn terminal_panel(&self) -> [Element<'_, Message>; 2] {
        let t = &self.terminals;
        if !t.visible {
            return [space().height(0).into(), space().height(0).into()];
        }
        let theme = &self.theme;
        let splitter = mouse_area(space().width(Length::Fill).height(ui::GAP))
            .on_press(Message::Term(Msg::StartResize))
            .interaction(mouse::Interaction::ResizingVertically);
        let (errors, warnings) = self.diagnostics.counts();
        let tint = if errors > 0 {
            theme.diagnostics.error
        } else {
            theme.diagnostics.warning
        };
        let label = row![
            ui::label(t!("Problems")).font(ui::MEDIUM),
            (errors + warnings > 0).then(|| ui::badge(errors + warnings, tint, theme)),
        ]
        .spacing(1.5 * GRID)
        .align_y(Alignment::Center);
        let problems_tab = mouse_area(ui::tab(
            label,
            t.cover == Some(Cover::Problems),
            false,
            theme,
        ))
        .on_press(Message::Problems(problems::Msg::Show))
        .interaction(mouse::Interaction::Pointer);
        let tabs = t.tabs.iter().enumerate().map(|(i, tab)| {
            let active = i == t.active && t.cover.is_none();
            let cover = if active {
                theme.ui.tab_active
            } else {
                theme.ui.panel
            };
            let label = row![
                tab.busy
                    .then(|| ui::dot(7.0, color(theme.diagnostics.success))),
                ui::label(self.terminal_title(tab.id)).font(ui::MEDIUM),
            ]
            .spacing(1.5 * GRID)
            .align_y(Alignment::Center);
            let close = ui::small_icon_button(Icon::Close, false, theme)
                .on_press(Message::Term(Msg::Close(tab.id)));
            let close = container(close).style(move |_| container::background(color(cover)));
            let close = container(close)
                .width(Length::Fill)
                .height(Length::Fill)
                .padding(iced::Padding::ZERO.right(GRID))
                .align_x(Alignment::End)
                .align_y(Alignment::Center);
            mouse_area(hover(ui::tab(label, active, false, theme), close))
                .on_press(Message::Term(Msg::Activate(tab.id)))
                .on_middle_press(Message::Term(Msg::Close(tab.id)))
                .interaction(mouse::Interaction::Pointer)
                .into()
        });
        let button =
            |icon, msg| ui::small_icon_button(icon, false, theme).on_press(Message::Term(msg));
        let bar = row![
            problems_tab,
            self.debug_tab(t.cover == Some(Cover::Debug)),
            row(tabs).spacing(GRID),
            button(Icon::Plus, Msg::New),
            space().width(Length::Fill),
            t.find.as_ref().filter(|_| t.cover.is_none()).map(|find| {
                let field = ui::field(t!("Find in the terminal"), &find.text, theme)
                    .id(FIND_ID)
                    .on_input(|text| Message::Term(Msg::FindInput(text)))
                    .width(60.0 * GRID);
                row![
                    // Always there: the field would lose the keyboard.
                    ui::small(if find.missing { t!("No results") } else { "" })
                        .color(color(theme.ui.muted)),
                    field,
                    button(Icon::ArrowUp, Msg::Find { up: true }),
                    button(Icon::ArrowDown, Msg::Find { up: false }),
                    button(Icon::Close, Msg::FindClose),
                ]
                .spacing(GRID)
                .align_y(Alignment::Center)
            }),
            (t.cover == Some(Cover::Debug)).then(|| self.debug_bar()),
            button(Icon::ChevronDown, Msg::Hide)
        ]
        .spacing(GRID)
        .padding([0.0, 2.0 * GRID])
        .height(10.0 * GRID)
        .align_y(Alignment::Center);
        let view = TerminalView {
            frame: t.tabs.get(t.active).map(|tab| &tab.frame),
            size: t.size,
            link: tab_link(t),
            theme: &self.theme,
            font: &self.settings.font,
            keymap: &self.keymap,
            app_keys: &t.app_keys,
            on_event: |event| Message::Term(Msg::Event(event)),
        };
        let view = container(Element::from(view))
            .padding(iced::Padding::from([0.0, 2.0 * GRID]).bottom(ui::GAP));
        // Over the terminal, which keeps its state (and its size) below.
        let panel_color = color(theme.ui.panel);
        let cover: Element<'_, Message> = if let Some(cover) = t.cover {
            let content = match cover {
                Cover::Problems => self.problems_view(),
                Cover::Debug => self.debug_view(),
            };
            opaque(
                container(content)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .padding(iced::Padding::ZERO.bottom(ui::GAP))
                    .style(move |_| container::background(panel_color)),
            )
        } else {
            space().into()
        };
        let view = stack![view, cover];
        let panel = ui::pane(column![bar, view], theme).height(t.height);
        [splitter.into(), panel.into()]
    }

    /// While resizing: a layer over the window that follows the mouse.
    pub(crate) fn terminal_resize_layer(&self) -> Option<Element<'_, Message>> {
        self.terminals.resizing?;
        Some(opaque(
            mouse_area(space().width(Length::Fill).height(Length::Fill))
                .on_move(|p| Message::Term(Msg::Resize(p.y)))
                .on_release(Message::Term(Msg::EndResize))
                .interaction(mouse::Interaction::ResizingVertically),
        ))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use editor_core::Workspace;
    use iced::keyboard::{Modifiers, key::Named};

    use super::*;
    use crate::ui_test::{MOD, TempDir, Ui};

    const NONE: Modifiers = Modifiers::empty();

    /// The app with `script` as the shell, and its terminal open.
    fn open(dir: &TempDir, script: &str) -> Ui {
        let mut ws = Workspace::new(&dir.0);
        ws.open(dir.write("a.txt", "testo\n")).unwrap();
        let mut ui = Ui::new(ws);
        let config = &mut ui.app.settings.config.terminal;
        config.shell = Some("/bin/sh".into());
        config.args = vec!["-c".into(), script.into()];
        let config = config.clone();
        assert!(ui.app.terminals.set_app_keys(&config).is_empty());
        ui.chord("`", Modifiers::CTRL);
        wait(&mut ui, "shell", |app| !app.terminals.tabs.is_empty());
        ui
    }

    /// `ui.wait`, showing the screen if it never happens.
    fn wait(ui: &mut Ui, what: &str, done: impl Fn(&App) -> bool) {
        let start = std::time::Instant::now();
        while !done(&ui.app) {
            let t = &ui.app.terminals;
            assert!(
                start.elapsed().as_secs() < 30,
                "mai: {what} (focus {}, visibile {})\n{}",
                t.focused,
                t.visible,
                screen(&ui.app)
            );
            ui.frame();
        }
        ui.frame();
    }

    fn screen(app: &App) -> String {
        let t = &app.terminals;
        t.tabs
            .get(t.active)
            .map_or_else(String::new, |t| t.frame.text())
    }

    /// "Apri cartella": the shell of the old folder closes and a new one
    /// starts in the new folder.
    #[test]
    fn another_folder_restarts_the_shell_there() {
        let dir = TempDir::new("term-folder");
        let script = "pwd; sleep 1000";
        let mut ui = open(&dir, script);
        let root = dir.0.file_name().unwrap().to_string_lossy().into_owned();
        // The path can wrap.
        let shown = |app: &App, what: &str| screen(app).replace('\n', "").contains(what);
        wait(&mut ui, "cartella", |app| shown(app, &root));
        let other = dir.0.join("altra");
        // The settings are read again there: without its own, the shell
        // would be the user's.
        let shell = format!("[terminal]\nshell = \"/bin/sh\"\nargs = [\"-c\", \"{script}\"]\n");
        dir.write("altra/.krustycode/config.toml", &shell);
        ui.send(Message::FolderPicked(Some(other)));
        wait(&mut ui, "cartella nuova", |app| {
            shown(app, &format!("{root}/altra"))
        });
        assert_eq!(ui.app.terminals.tabs.len(), 1);
        assert!(ui.app.terminals.visible);
    }

    #[test]
    fn keys_go_to_the_shell_and_back_to_the_editor() {
        let dir = TempDir::new("term-keys");
        let mut ui = open(&dir, "pwd; while read a; do echo \"[$a]\"; done");
        let root = dir.0.file_name().unwrap().to_string_lossy().into_owned();
        wait(&mut ui, "cartella", |app| screen(app).contains(&root));
        assert!(ui.app.terminals.focused());
        ui.type_text("ciao");
        ui.key(Named::Enter, NONE);
        wait(&mut ui, "risposta", |app| screen(app).contains("[ciao]"));
        assert_eq!(ui.app.doc().rope().to_string(), "testo\n");
        // Not an exception: nothing for the editor.
        ui.chord("n", MOD);
        ui.key(Named::Escape, NONE);
        assert_eq!(ui.app.ws.ids().count(), 1);
        // Ctrl+P is: the picker, and Esc goes back to the terminal.
        ui.chord("p", MOD);
        assert!(ui.app.omnibar.is_some() && !ui.app.terminals.focused());
        ui.key(Named::Escape, NONE);
        assert!(ui.app.omnibar.is_none() && ui.app.terminals.focused());
        ui.shot("terminal");
        // The editor again, with the terminal hidden; the shell goes on.
        ui.chord("`", Modifiers::CTRL);
        assert!(!ui.app.terminals.visible && !ui.app.terminals.focused());
        ui.type_text("x");
        assert_eq!(ui.app.doc().rope().to_string(), "xtesto\n");
        ui.chord("j", MOD);
        assert!(screen(&ui.app).contains("[ciao]"));
        // The end of the shell closes its tab, the last one the panel.
        ui.key(Named::Enter, NONE);
        ui.chord("d", Modifiers::CTRL);
        wait(&mut ui, "fine", |app| app.terminals.tabs.is_empty());
        assert!(!ui.app.terminals.visible);
        assert!(ui.app.notice.is_none());
    }

    #[test]
    fn colors_boxes_and_selection() {
        let dir = TempDir::new("term-look");
        let script = "printf '\\033[1;32mverde\\033[0m normale \\033[7minverso\\033[0m \
            \\033[4;31msotto\\033[0m\\n┌──┬──┐\\n│è │日│ ▁▂▃▄▅▆▇█ ░▒▓ ▚▞\\n└──┴──┘\\n\
            uno due tre\\n'; read a";
        let mut ui = open(&dir, script);
        wait(&mut ui, "testo", |app| screen(app).contains("uno due tre"));
        // A double click on "due": the panel is at the bottom.
        let cell = ui.app.terminals.size.unwrap().cell;
        let bounds = ui.bounds(crate::widget::terminal::TERMINAL_ID);
        let y = bounds.y + 4.0 + 4.5 * f32::from(cell.1);
        let x = bounds.x + 8.0 + 5.5 * f32::from(cell.0);
        ui.click(x, y);
        ui.click(x, y);
        let tab = ui.app.terminals.current().unwrap();
        assert_eq!(tab.terminal.selected_text().as_deref(), Some("due"));
        ui.shot("colors");
    }

    #[test]
    fn several_tabs_and_resize() {
        let dir = TempDir::new("term-tabs");
        let mut ui = open(&dir, "echo $$; while read a; do stty size; done");
        wait(&mut ui, "pid", |app| !screen(app).trim().is_empty());
        let first = screen(&ui.app);
        ui.send(Message::Term(Msg::New));
        ui.settle();
        wait(&mut ui, "seconda", |app| !screen(app).trim().is_empty());
        assert_eq!(ui.app.terminals.tabs.len(), 2);
        assert_ne!(screen(&ui.app), first);
        // Drag the separator up.
        let rows = ui.app.terminals.size.unwrap().rows;
        let y = ui.bounds(crate::widget::terminal::TERMINAL_ID).y - 40.0;
        ui.move_to(600.0, y - 5.0);
        file_tree::set_cursor(iced::Point::new(600.0, y));
        ui.send(Message::Term(Msg::StartResize));
        ui.move_to(600.0, y - 100.0);
        ui.release();
        assert!(ui.app.terminals.resizing.is_none());
        let now = ui.app.terminals.size.unwrap();
        assert!(now.rows > rows);
        ui.key(Named::Enter, NONE);
        let size = format!("{} {}", now.rows, now.cols);
        wait(&mut ui, "dimensioni", |app| screen(app).contains(&size));
        let id = ui.app.terminals.tabs[1].id;
        ui.send(Message::Term(Msg::Close(id)));
        assert_eq!(screen(&ui.app).lines().next(), first.lines().next());
        ui.shot("resized");
    }

    /// To look at (`KRUSTY_SHOTS`): the real shell and a full screen program.
    #[test]
    #[ignore = "serve vim"]
    fn vim() {
        let dir = TempDir::new("term-vim");
        let text: String = (1..=100).map(|i| format!("riga {i}\n")).collect();
        dir.write("b.txt", &text);
        let mut ui = open(
            &dir,
            "vim -u NONE -N -c 'set number mouse=a ttymouse=sgr laststatus=2 hlsearch' -c vsplit b.txt",
        );
        wait(&mut ui, "vim", |app| screen(app).contains("riga 5"));
        ui.type_text("/riga 9");
        ui.key(Named::Enter, NONE);
        ui.type_text("G");
        wait(&mut ui, "fondo", |app| screen(app).contains("riga 100"));
        ui.shot("vim");
        // The wheel is vim's: it scrolls its window.
        let bounds = ui.bounds(crate::widget::terminal::TERMINAL_ID);
        ui.move_to(bounds.x + 50.0, bounds.center_y());
        ui.wheel(3.0);
        wait(&mut ui, "rotella", |app| !screen(app).contains("riga 100"));
        ui.type_text(":qa!");
        ui.key(Named::Enter, NONE);
        wait(&mut ui, "fine", |app| app.terminals.tabs.is_empty());
    }
}

/// With the shell that every Windows has.
#[cfg(all(test, windows))]
mod windows_tests {
    use editor_core::Workspace;
    use iced::keyboard::{Modifiers, key::Named};

    use super::*;
    use crate::modal::Choice;
    use crate::ui_test::{TempDir, Ui};

    #[test]
    fn links_search_and_the_question_before_closing() {
        const NONE: Modifiers = Modifiers::empty();
        let dir = TempDir::new("term-windows");
        dir.write("b.txt", "uno\ndue\ntre\n");
        let mut ws = Workspace::new(&dir.0);
        ws.open(dir.write("a.txt", "testo\n")).unwrap();
        let mut ui = Ui::new(ws);
        let config = &mut ui.app.settings.config.terminal;
        config.shell = Some("cmd.exe".into());
        config.args = vec!["/q".into(), "/k".into(), "prompt $g".into()];
        let screen = |app: &App| {
            let tab = app.terminals.tabs.first();
            tab.map_or_else(String::new, |t| t.frame.text())
        };
        ui.chord("`", Modifiers::CTRL);
        ui.wait("shell", |app| screen(app).contains('>'));
        ui.type_text("echo in b.txt:2:3 qui");
        ui.key(Named::Enter, NONE);
        ui.wait("risposta", |app| {
            screen(app).lines().any(|l| l.starts_with("in b.txt"))
        });

        // The file is a link, the words around it are not.
        let text = screen(&ui.app);
        let row = text
            .lines()
            .position(|l| l.starts_with("in b.txt"))
            .unwrap();
        let hover = |cell| Message::Term(Msg::Event(TermEvent::Hover(cell)));
        ui.send(hover(Some((1, row))));
        assert!(tab_link(&ui.app.terminals).is_empty());
        ui.send(hover(Some((5, row))));
        assert_eq!(tab_link(&ui.app.terminals).len(), 1);

        // The search selects; Esc gives the keyboard back.
        ui.chord("f", Modifiers::CTRL | Modifiers::SHIFT);
        assert!(ui.app.terminals.finding());
        ui.type_text("B.t");
        assert!(ui.app.terminals.find.as_ref().unwrap().missing);
        ui.key(Named::Backspace, NONE);
        ui.key(Named::Backspace, NONE);
        ui.key(Named::Backspace, NONE);
        ui.type_text("b.t");
        let selected = |ui: &mut Ui| {
            let tab = ui.app.terminals.current().unwrap();
            tab.terminal.selected_text()
        };
        assert_eq!(selected(&mut ui).as_deref(), Some("b.t"));
        ui.key(Named::Enter, NONE);
        assert_eq!(selected(&mut ui).as_deref(), Some("b.t"));
        ui.send(hover(Some((5, row))));
        ui.shot("terminal-find");
        ui.key(Named::Escape, NONE);
        assert!(ui.app.terminals.find.is_none() && ui.app.terminals.focused());

        let press = TermEvent::Press {
            button: 0,
            cell: (5, row),
            right: false,
            clicks: 1,
            mods: editor_terminal::Mods::default(),
            open: true,
        };
        ui.send(Message::Term(Msg::Event(press)));
        assert_eq!(ui.app.doc().buffer().display_name(), "b.txt");
        assert_eq!(ui.app.primary().head, 6);

        // Nothing running: no question. Then a program.
        let id = ui.app.terminals.tabs[0].id;
        assert!(!ui.app.asks_about_terminals(&Closing::Tab(id)));
        ui.send(Message::Term(Msg::Activate(id)));
        ui.type_text("ping -n 60 127.0.0.1");
        ui.key(Named::Enter, NONE);
        ui.wait("ping", |app| app.terminals.tabs[0].terminal.running());
        ui.send(Message::CloseWindow);
        assert!(ui.app.modal.is_some());
        ui.key(Named::Escape, NONE);
        assert!(ui.app.modal.is_none() && !ui.app.quitting);
        let other = dir.0.join("altra");
        std::fs::create_dir(&other).unwrap();
        ui.send(Message::FolderPicked(Some(other.clone())));
        assert!(ui.app.modal.is_some() && ui.app.ws.root() != Some(&other));
        ui.send(Message::Modal(Choice::Dismiss));
        ui.send(Message::Term(Msg::Close(id)));
        ui.shot("terminal-close");
        assert_eq!(ui.app.terminals.tabs.len(), 1);
        ui.key(Named::Enter, NONE);
        assert!(ui.app.modal.is_none());
        assert!(ui.app.terminals.tabs.is_empty());
    }
}
