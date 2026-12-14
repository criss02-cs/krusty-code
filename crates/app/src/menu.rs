//! Menu "File" disegnato dall'app (iced non ha menu nativi): si apre dal
//! pulsante a sinistra della barra delle tab.

use iced::widget::{button, column, container, mouse_area, opaque, row, rule, space, text};
use iced::{Border, Color, Element, Length, Padding, Shadow, Theme, Vector};

/// The menu's entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    NewFile,
    OpenFile,
    OpenFolder,
    Save,
    CloseTab,
    Settings,
    ProjectSettings,
    Quit,
}

#[derive(Debug, Clone, Copy)]
pub enum Msg {
    Pick(Item),
    /// A click outside the menu.
    Close,
}

/// Height of the tab bar: the menu opens just below it.
const TOP: f32 = 25.0;

pub fn view() -> Element<'static, Msg> {
    let entries = column![
        entry("Nuovo file", "Ctrl+N", Item::NewFile),
        entry("Apri file…", "Ctrl+O", Item::OpenFile),
        entry("Apri cartella…", "Ctrl+K Ctrl+O", Item::OpenFolder),
        separator(),
        entry("Salva", "Ctrl+S", Item::Save),
        entry("Chiudi tab", "Ctrl+W", Item::CloseTab),
        separator(),
        entry("Impostazioni", "", Item::Settings),
        entry("Impostazioni del progetto", "", Item::ProjectSettings),
        separator(),
        entry("Esci", "", Item::Quit),
    ]
    .padding(4);
    let card = container(entries).width(260).style(card_style);
    let placed = container(opaque(card))
        .padding(Padding::ZERO.top(TOP).left(2))
        .width(Length::Fill)
        .height(Length::Fill);
    // Clicks outside the menu close it and never reach what is behind.
    opaque(mouse_area(placed).on_press(Msg::Close))
}

fn entry(label: &'static str, shortcut: &'static str, item: Item) -> Element<'static, Msg> {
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
        .on_press(Msg::Pick(item))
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
