//! Barra di stato: linguaggio, posizione, server LSP e progresso,
//! diagnostiche.

use crate::theme::{AppTheme, color};
use iced::widget::{button, container, row, space, text};
use iced::{Alignment, Element, Length};

use crate::lsp::ServerStatus;

pub struct Info<'a> {
    /// The git branch (or commit) of the folder.
    pub branch: Option<String>,
    pub language: Option<&'a str>,
    /// See `huge.rs`.
    pub huge: bool,
    /// 1-based line and column (in graphemes).
    pub line: usize,
    pub column: usize,
    pub server: Option<ServerStatus>,
    /// Errors and warnings in the workspace.
    pub counts: (usize, usize),
    /// See `App::notice`.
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

/// Longest message or server text shown (progress messages of
/// rust-analyzer can be whole paths).
const MAX_CHARS: usize = 90;

fn shorten(s: &str) -> String {
    match s.char_indices().nth(MAX_CHARS) {
        Some((at, _)) => format!("{}…", &s[..at]),
        None => s.to_owned(),
    }
}

pub fn view<'a>(info: Info<'a>, theme: &AppTheme) -> Element<'a, Msg> {
    let ui = theme.ui;
    // Message and server text take what is left and are clipped: position,
    // counts and language always stay visible.
    let mut left = row![].spacing(14).align_y(Alignment::Center);
    if let Some(branch) = &info.branch {
        left = left.push(label(format!("⎇ {}", shorten(branch))));
    }
    if let Some(message) = info.message {
        left = left.push(
            button(label(shorten(message)))
                .padding(0)
                .style(button::text)
                .on_press(Msg::DismissMessage),
        );
    }
    left = left.push(space().width(Length::Fill));
    let mut restart = None;
    if let Some(server) = info.server {
        left = left.push(label(shorten(&server.text)));
        restart = server.restart;
    }
    let mut items = row![container(left).width(Length::Fill).clip(true)]
        .spacing(14)
        .align_y(Alignment::Center);
    if let Some(id) = restart {
        items = items.push(
            button(label("Riavvia"))
                .padding([0, 6])
                .style(button::secondary)
                .on_press(Msg::Restart(id)),
        );
    }
    let (errors, warnings) = info.counts;
    items = items.push(label(format!("✖ {errors}  ⚠ {warnings}")));
    items = items.push(label(format!("Riga {}, Col {}", info.line, info.column)));
    if let Some(language) = info.language {
        items = items.push(if info.huge {
            label(format!("{language} (file enorme: senza colori e LSP)"))
        } else {
            label(language)
        });
    }
    container(items)
        .padding([2, 10])
        .width(Length::Fill)
        .clip(true)
        .style(move |_| {
            container::background(color(ui.status_bar)).color(color(ui.status_bar_foreground))
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_texts_are_shortened() {
        assert_eq!(shorten("breve"), "breve");
        let long = "è".repeat(MAX_CHARS + 5);
        let short = shorten(&long);
        assert_eq!(short.chars().count(), MAX_CHARS + 1);
        assert!(short.ends_with('…'));
    }
}
