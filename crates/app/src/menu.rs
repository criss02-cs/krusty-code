//! I menu disegnati dall'app (iced non ne ha): quello generale dal logo, i
//! progetti recenti dalla pill del progetto, i comandi di un pannello. Si
//! aprono sotto il mouse. Le voci sono i comandi del registro.

use std::path::PathBuf;

use iced::widget::{Column, container, mouse_area, opaque, row, space};
use iced::{Alignment, Element, Length, Padding, Point};

use crate::commands::Cmd;
use crate::keymap::Keymap;
use crate::theme::{AppTheme, color};
use crate::ui::{self, GRID, RowState};

#[derive(Debug, Clone)]
pub enum Msg {
    Pick(Cmd),
    /// A recent project.
    Folder(PathBuf),
    /// A click outside the menu.
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    App,
    Project,
    Pane,
}

/// An open menu.
pub struct Menu {
    which: Which,
    /// Where the click was.
    at: Point,
    folders: Vec<PathBuf>,
}

const WIDTH: f32 = 280.0;

impl Menu {
    /// `folders`: the recent ones, for the project's menu.
    pub fn new(which: Which, at: Point, folders: Vec<PathBuf>) -> Self {
        Self { which, at, folders }
    }

    pub fn view<'a>(
        &'a self,
        keymap: &Keymap,
        window: iced::Size,
        theme: &AppTheme,
    ) -> Element<'a, Msg> {
        let entry = |label: &'a str, cmd| entry(label, keymap.shortcut_text(cmd), cmd, theme);
        let entries: Vec<Element<'a, Msg>> = match self.which {
            Which::App => vec![
                entry("Nuovo file", Cmd::FileNew),
                entry("Apri file…", Cmd::FileOpen),
                entry("Apri cartella…", Cmd::FolderOpen),
                separator(theme),
                entry("Salva", Cmd::FileSave),
                entry("Salva con nome…", Cmd::FileSaveAs),
                entry("Chiudi tab", Cmd::TabClose),
                entry("Chiudi tutte le tab", Cmd::TabCloseAll),
                separator(theme),
                entry("Tutti i comandi…", Cmd::Palette),
                entry("Impostazioni", Cmd::Settings),
                entry("Tema…", Cmd::ThemeSelect),
                entry("Controlla gli aggiornamenti", Cmd::CheckUpdates),
                entry("Segnala un problema…", Cmd::ReportIssue),
                separator(theme),
                entry("Esci", Cmd::Quit),
            ],
            Which::Project => {
                let mut entries: Vec<Element<'a, Msg>> = Vec::new();
                if !self.folders.is_empty() {
                    let title = container(ui::caption("Progetti recenti", theme));
                    entries.push(title.padding([1.5 * GRID, 2.0 * GRID]).into());
                    entries.extend(self.folders.iter().map(|f| folder(f, theme)));
                    entries.push(separator(theme));
                }
                entries.push(entry("Apri cartella…", Cmd::FolderOpen));
                entries
            }
            Which::Pane => vec![
                entry("Dividi a destra", Cmd::SplitRight),
                entry("Dividi in basso", Cmd::SplitDown),
                entry("Unisci i pannelli", Cmd::ToggleSplit),
                separator(theme),
                entry("Cerca nel file", Cmd::Find),
                entry("Formatta", Cmd::Format),
                entry("Formatta la selezione", Cmd::FormatSelection),
                entry("Anteprima del Markdown", Cmd::MarkdownPreview),
                separator(theme),
                entry("Chiudi tab", Cmd::TabClose),
                entry("Chiudi tutte le tab", Cmd::TabCloseAll),
            ],
        };
        let card = ui::popover(Column::with_children(entries).padding(GRID), theme).width(WIDTH);
        // Below the bar the click was in, inside the window.
        let left = (self.at.x - 4.0 * GRID)
            .min(window.width - WIDTH - 2.0 * GRID)
            .max(2.0 * GRID);
        let placed = container(opaque(card))
            .padding(Padding::ZERO.top(self.at.y + 4.0 * GRID).left(left))
            .width(Length::Fill)
            .height(Length::Fill);
        // Clicks outside the menu close it and never reach what is behind.
        opaque(mouse_area(placed).on_press(Msg::Close))
    }
}

fn entry<'a>(label: &'a str, keys: String, cmd: Cmd, theme: &AppTheme) -> Element<'a, Msg> {
    let content = row![
        ui::label(label),
        space::horizontal(),
        ui::small(keys).color(color(theme.ui.muted)),
    ]
    .align_y(Alignment::Center);
    ui::list_row(content, RowState::Normal, theme)
        .on_press(Msg::Pick(cmd))
        .into()
}

fn folder<'a>(path: &'a std::path::Path, theme: &AppTheme) -> Element<'a, Msg> {
    let name = path.file_name().unwrap_or(path.as_os_str());
    let parent = path.parent().map(|p| p.display().to_string());
    let content = row![
        ui::label(name.to_string_lossy()),
        ui::small(parent.unwrap_or_default()).color(color(theme.ui.muted)),
    ]
    .spacing(2.0 * GRID)
    .align_y(Alignment::Center);
    ui::list_row(content, RowState::Normal, theme)
        .on_press(Msg::Folder(path.to_path_buf()))
        .into()
}

fn separator<'a>(theme: &AppTheme) -> Element<'a, Msg> {
    container(ui::divider(theme)).padding([GRID, 0.0]).into()
}
