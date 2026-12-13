//! Barra di stato: linguaggio, posizione, server LSP e progresso,
//! diagnostiche.

use iced::widget::{button, container, row, space, text};
use iced::{Alignment, Element, Length, Theme};

use crate::lsp::ServerStatus;

pub struct Info<'a> {
    pub language: Option<&'a str>,
    /// 1-based line and column (in graphemes).
    pub line: usize,
    pub column: usize,
    pub server: Option<ServerStatus>,
    /// Errors and warnings in the workspace.
    pub counts: (usize, usize),
    /// The last message of a server (`window/showMessage`).
    pub message: Option<&'a str>,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Restart(editor_lsp::ServerId),
    DismissMessage,
}

const SIZE: u32 = 12;

fn label<'a>(s: impl text::IntoFragment<'a>) -> text::Text<'a> {
    text(s).size(SIZE).wrapping(text::Wrapping::None)
}

pub fn view(info: Info<'_>) -> Element<'_, Msg> {
    let mut items = row![].spacing(14).align_y(Alignment::Center);
    if let Some(message) = info.message {
        items = items.push(
            button(label(message))
                .padding(0)
                .style(button::text)
                .on_press(Msg::DismissMessage),
        );
    }
    items = items.push(space().width(Length::Fill));
    if let Some(server) = info.server {
        items = items.push(label(server.text));
        if let Some(id) = server.restart {
            items = items.push(
                button(label("Riavvia"))
                    .padding([0, 6])
                    .style(button::secondary)
                    .on_press(Msg::Restart(id)),
            );
        }
    }
    let (errors, warnings) = info.counts;
    items = items.push(label(format!("✖ {errors}  ⚠ {warnings}")));
    items = items.push(label(format!("Riga {}, Col {}", info.line, info.column)));
    if let Some(language) = info.language {
        items = items.push(label(language));
    }
    container(items)
        .padding([2, 10])
        .width(Length::Fill)
        .clip(true)
        .style(|theme: &Theme| {
            container::background(theme.extended_palette().background.weakest.color)
        })
        .into()
}
