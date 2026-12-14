//! Menu "File" disegnato dall'app (iced non ha menu nativi): si apre dal
//! pulsante a sinistra della barra delle tab.

use iced::widget::{button, column, container, mouse_area, opaque, row, rule, space, text};
use iced::{Border, Color, Element, Length, Padding, Shadow, Theme, Vector};

use crate::commands::Cmd;
use crate::keymap::Keymap;

#[derive(Debug, Clone, Copy)]
pub enum Msg {
    Pick(Cmd),
    /// A click outside the menu.
    Close,
}

/// Height of the tab bar: the menu opens just below it, at `left` (the
/// start of the tab bar, after the side panel).
const TOP: f32 = 25.0;

pub fn view(keymap: &Keymap, left: f32) -> Element<'static, Msg> {
    let entry = |label, cmd| entry(label, keymap.shortcut_text(cmd), cmd);
    let entries = column![
        entry("Nuovo file", Cmd::FileNew),
        entry("Apri file…", Cmd::FileOpen),
        entry("Apri cartella…", Cmd::FolderOpen),
        separator(),
        entry("Salva", Cmd::FileSave),
        entry("Chiudi tab", Cmd::TabClose),
        separator(),
        entry("Tutti i comandi…", Cmd::Palette),
        entry("Impostazioni", Cmd::Settings),
        entry("Impostazioni del progetto", Cmd::ProjectSettings),
        entry("Tema…", Cmd::ThemeSelect),
        separator(),
        entry("Esci", Cmd::Quit),
    ]
    .padding(4);
    let card = container(entries).width(260).style(card_style);
    let placed = container(opaque(card))
        .padding(Padding::ZERO.top(TOP).left(left + 2.0))
        .width(Length::Fill)
        .height(Length::Fill);
    // Clicks outside the menu close it and never reach what is behind.
    opaque(mouse_area(placed).on_press(Msg::Close))
}

fn entry(label: &'static str, shortcut: String, cmd: Cmd) -> Element<'static, Msg> {
    let content = row![
        text(label).size(13),
        space::horizontal(),
        text(shortcut).size(12).style(|theme: &Theme| text::Style {
            color: Some(
                theme
                    .extended_palette()
                    .background
                    .base
                    .text
                    .scale_alpha(0.55)
            ),
        }),
    ];
    button(content)
        .width(Length::Fill)
        .padding([4, 10])
        .style(|theme: &Theme, status| {
            let palette = theme.extended_palette();
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: hovered.then(|| palette.primary.weak.color.into()),
                text_color: palette.background.base.text,
                border: Border::default().rounded(4),
                ..button::Style::default()
            }
        })
        .on_press(Msg::Pick(cmd))
        .into()
}

fn separator() -> Element<'static, Msg> {
    container(rule::horizontal(1)).padding([4, 6]).into()
}

fn card_style(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style {
        background: Some(palette.background.weak.color.into()),
        border: Border {
            color: palette.background.strong.color,
            width: 1.0,
            radius: 6.0.into(),
        },
        shadow: Shadow {
            color: Color::BLACK.scale_alpha(0.4),
            offset: Vector::new(0.0, 4.0),
            blur_radius: 16.0,
        },
        ..container::Style::default()
    }
}
