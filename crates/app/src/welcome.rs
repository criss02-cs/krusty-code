//! La pagina di benvenuto e il pannello vuoto.
//!
//! Il `Workspace` tiene sempre almeno un documento per pannello: quando è
//! un buffer senza file mai toccato e non chiesto con Ctrl+N (all'avvio senza
//! file, o dopo aver chiuso l'ultima tab) il pannello è "vuoto": niente tab
//! `untitled`, niente editor, ma la pagina di benvenuto o, chiusa quella,
//! qualche suggerimento. Ctrl+N mostra proprio quel buffer.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use editor_core::{DocId, PaneId};
use iced::widget::{Column, column, container, opaque, row, space};
use iced::{Alignment, Element, Length, Task};

use crate::commands::Cmd;
use crate::theme::color;
use crate::ui::{self, GRID, Icon, RowState};
use crate::{App, Message};

/// Recent folders and files shown.
const RECENT: usize = 5;

#[derive(Debug, Clone)]
pub enum Msg {
    Close,
    Run(Cmd),
    Folder(PathBuf),
    File(PathBuf),
}

#[derive(Default)]
pub struct Welcome {
    /// The pane the page is over, if open, and the document it covers:
    /// another one there (a file opened, a session restored) closes it.
    pub over: Option<(PaneId, DocId)>,
    /// Empty buffers asked for (Ctrl+N): they are shown, with their tab.
    pub asked: HashSet<DocId>,
}

impl App {
    /// The only document of `pane` is an empty buffer nobody asked for.
    pub(crate) fn is_blank(&self, pane: PaneId) -> bool {
        let tabs = self.ws.tabs(pane);
        let [id] = tabs else {
            return false;
        };
        !self.welcome.asked.contains(id) && self.ws.get(*id).is_some_and(|d| d.is_pristine())
    }

    /// At the start, without files: the page over the empty pane.
    pub(crate) fn welcome_at_start(&mut self) {
        let pane = self.ws.pane();
        if self.is_blank(pane) {
            self.welcome.over = Some((pane, self.ws.active_id()));
        }
    }

    /// The page is open over `pane`.
    pub(crate) fn welcome_shown(&self, pane: PaneId) -> bool {
        matches!(self.welcome.over, Some((p, doc)) if p == pane && self.ws.active_in(p) == Some(doc))
    }

    /// Ctrl+N: the empty buffer of an empty pane is shown, otherwise a new one.
    pub(crate) fn new_file(&mut self) {
        let pane = self.ws.pane();
        if !self.is_blank(pane) {
            self.ws.new_untitled();
        }
        self.welcome.asked.insert(self.ws.active_id());
        self.welcome.asked.retain(|id| self.ws.get(*id).is_some());
        if self.welcome_shown(pane) {
            self.welcome.over = None;
        }
    }

    /// The command: the page over the active pane, or closed.
    pub(crate) fn toggle_welcome(&mut self) -> Task<Message> {
        let pane = self.ws.pane();
        if self.welcome_shown(pane) {
            self.welcome.over = None;
            return iced::widget::operation::focus(crate::widget::EDITOR_ID);
        }
        self.git.compare = None;
        self.welcome.over = Some((pane, self.ws.active_id()));
        Task::none()
    }

    /// The editor of the pane takes no input (covered, or not shown).
    pub(crate) fn editor_hidden(&self, pane: PaneId) -> bool {
        self.welcome_shown(pane)
            || self.is_blank(pane)
            || self.preview_mode(pane) == crate::preview::Show::Only
    }

    pub(crate) fn welcome_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Close => {
                self.welcome.over = None;
                iced::widget::operation::focus(crate::widget::EDITOR_ID)
            }
            Msg::Run(cmd) => self.run(cmd),
            Msg::Folder(path) => self.update(Message::FolderPicked(Some(path))),
            Msg::File(path) => self.open(path),
        }
    }

    /// Over the editor of `pane`: the page, the hints of an empty pane, or
    /// nothing. Always a child of the pane's stack.
    pub(crate) fn welcome_view(&self, pane: PaneId) -> Element<'_, Message> {
        // A file of a commit can be compared with nothing open.
        if self.comparing(pane).is_some() {
            return space().into();
        }
        let content = if self.welcome_shown(pane) {
            self.welcome_page()
        } else if self.is_blank(pane) {
            self.empty_hints()
        } else {
            return space().into();
        };
        let bg = color(self.theme.ui.panel);
        opaque(
            container(content)
                .width(Length::Fill)
                .height(Length::Fill)
                .style(move |_| container::background(bg)),
        )
        .map(Message::Welcome)
    }

    fn welcome_page(&self) -> Element<'_, Msg> {
        let theme = &self.theme;
        let ui = theme.ui;
        let muted = color(ui.muted);
        let title = row![
            ui::icon(Icon::Logo, 40.0, color(ui.accent)),
            column![
                ui::label("Krusty Code")
                    .size(22)
                    .font(ui::SEMIBOLD)
                    .color(color(ui.foreground)),
                ui::small(tf!(
                    "Version {version}",
                    version = env!("CARGO_PKG_VERSION")
                ))
                .color(muted),
            ]
            .spacing(GRID / 2.0),
            space().width(Length::Fill),
            ui::small_icon_button(Icon::Close, false, theme).on_press(Msg::Close),
        ]
        .spacing(3.0 * GRID)
        .align_y(Alignment::Center);

        let start = [
            (t!("New File"), Cmd::FileNew),
            (t!("Open File…"), Cmd::FileOpen),
            (t!("Open Folder…"), Cmd::FolderOpen),
            (t!("Find a file"), Cmd::QuickOpen),
            (t!("All commands"), Cmd::Palette),
            (t!("Settings"), Cmd::Settings),
        ]
        .into_iter()
        .fold(Column::new().spacing(GRID / 2.0), |list, (words, cmd)| {
            let keys = self.keymap.shortcut_text(cmd);
            let keys: Element<'_, Msg> = if keys.is_empty() {
                space().into()
            } else {
                ui::kbd(&keys, theme)
            };
            let content = row![
                ui::label(words).color(color(ui.foreground)),
                space().width(Length::Fill),
                keys,
            ]
            .align_y(Alignment::Center);
            list.push(ui::list_row(content, RowState::Normal, theme).on_press(Msg::Run(cmd)))
        });

        // The tests must not depend on the user's data.
        let mut folders = if cfg!(test) {
            Vec::new()
        } else {
            editor_config::recent_folders()
        };
        folders.retain(|f| self.ws.root() != Some(f.as_path()));
        folders.truncate(RECENT);
        let files: Vec<&Path> = self
            .ws
            .recent()
            .iter()
            .map(PathBuf::as_path)
            .filter(|p| p.is_file())
            .take(RECENT)
            .collect();
        let any_recent = !folders.is_empty() || !files.is_empty();
        let mut recent = Column::new().spacing(GRID / 2.0);
        for folder in folders {
            let name = folder.file_name().map_or_else(
                || folder.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            let parent = folder
                .parent()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            recent = recent.push(self.recent_row(name, parent, Msg::Folder(folder.clone())));
        }
        for file in files {
            let name = file
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let place = self.label(file);
            recent = recent.push(self.recent_row(name, place, Msg::File(file.to_path_buf())));
        }

        let section = |title: &str, body: Element<'static, Msg>| -> Element<'static, Msg> {
            column![
                container(ui::caption(title, theme)).padding([0.0, 2.0 * GRID]),
                body
            ]
            .spacing(GRID)
            .width(Length::Fill)
            .into()
        };
        let start = section(t!("Start##welcome"), start.into());
        let body: Element<'_, Msg> = if !any_recent {
            start
        } else {
            row![start, section(t!("Recent"), recent.into())]
                .spacing(6.0 * GRID)
                .into()
        };
        let page = column![
            title,
            body,
            ui::small(t!(
                "Esc or × to close: the editor stays empty. Again with \"Help: Welcome\"."
            ))
            .color(muted),
        ]
        .spacing(8.0 * GRID)
        .max_width(880);
        container(page)
            .padding(8.0 * GRID)
            .center_x(Length::Fill)
            .into()
    }

    fn recent_row(&self, name: String, place: String, msg: Msg) -> Element<'static, Msg> {
        let theme = &self.theme;
        let ui = theme.ui;
        let content = row![
            ui::label(name).color(color(ui.foreground)),
            container(ui::small(place).color(color(ui.muted)))
                .width(Length::Fill)
                .clip(true),
        ]
        .spacing(2.0 * GRID)
        .align_y(Alignment::Center);
        ui::list_row(content, RowState::Normal, theme)
            .on_press(msg)
            .into()
    }

    /// An empty pane: a few ways out.
    fn empty_hints(&self) -> Element<'_, Msg> {
        let theme = &self.theme;
        let ui = theme.ui;
        let hints = [
            (t!("Find a file"), Cmd::QuickOpen),
            (t!("All commands"), Cmd::Palette),
            (t!("New File"), Cmd::FileNew),
            (t!("Welcome"), Cmd::Welcome),
        ]
        .into_iter()
        .fold(
            Column::new().spacing(GRID).width(320),
            |list, (words, cmd)| {
                let keys = self.keymap.shortcut_text(cmd);
                let keys: Element<'_, Msg> = if keys.is_empty() {
                    space().width(0).into()
                } else {
                    ui::kbd(&keys, theme)
                };
                let hint = row![
                    ui::label(words).color(color(ui.muted)),
                    space().width(Length::Fill),
                    keys,
                ]
                .align_y(Alignment::Center);
                list.push(ui::list_row(hint, RowState::Normal, theme).on_press(Msg::Run(cmd)))
            },
        );
        let page = column![ui::icon(Icon::Logo, 64.0, color(ui.border)), hints,]
            .spacing(6.0 * GRID)
            .align_x(Alignment::Center);
        container(page).center(Length::Fill).into()
    }
}

#[cfg(test)]
mod tests {
    use iced::keyboard::{Modifiers, key::Named};

    use crate::Message;
    use crate::ui_test::{MOD, TempDir, Ui};

    #[test]
    fn the_welcome_page_closes_on_an_empty_editor() {
        let dir = TempDir::new("welcome");
        let file = dir.write("nota.txt", "testo\n");
        let mut ui = Ui::new(editor_core::Workspace::new(&dir.0));
        ui.app.welcome_at_start();
        let pane = ui.app.ws.pane();
        assert!(ui.app.welcome_shown(pane));
        ui.shot("welcome");
        assert!(ui.find_all("untitled").is_empty(), "no untitled tab");
        assert!(!ui.app.title().contains("untitled"));
        // The hidden buffer takes no typing.
        ui.type_text("x");
        assert_eq!(ui.app.doc().rope().len_chars(), 0);
        // Esc: the editor stays empty, with a few hints.
        ui.key(Named::Escape, Modifiers::empty());
        assert!(!ui.app.welcome_shown(pane));
        assert!(ui.app.is_blank(pane));
        ui.shot("empty");
        assert!(ui.find_all("untitled").is_empty());
        // Ctrl+N shows that buffer, with its tab.
        ui.chord("n", MOD);
        assert!(!ui.app.is_blank(pane));
        assert_eq!(ui.app.ws.len(), 1, "no second buffer");
        ui.find("untitled");
        ui.type_text("x");
        assert_eq!(ui.app.doc().rope().to_string(), "x");
        // Again, from the command: over a document it covers it.
        ui.send(Message::Global(
            crate::keymap::Global::Run(crate::commands::Cmd::Welcome),
            iced::event::Status::Ignored,
        ));
        assert!(ui.app.welcome_shown(pane));
        // A file opened in the pane closes it.
        ui.send(Message::Welcome(super::Msg::File(file.clone())));
        assert!(!ui.app.welcome_shown(pane));
        assert_eq!(ui.app.doc().buffer().path(), Some(file.as_path()));
        // Closing every tab: empty again, not a new untitled.
        ui.chord("w", MOD);
        ui.chord("w", MOD);
        assert!(ui.app.modal.is_some(), "the untitled one has text");
        ui.send(Message::Modal(crate::modal::Choice::Discard));
        assert!(ui.app.is_blank(ui.app.ws.pane()));
        assert!(ui.find_all("untitled").is_empty());
    }
}
