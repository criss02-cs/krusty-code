//! Barra di stato: pillole separate, direttamente sullo sfondo della
//! finestra. A sinistra server LSP e diagnostiche, a destra posizione,
//! rientro, file e linguaggio.

use editor_core::indent::Indent;
use editor_core::{Encoding, LineEnding};
use iced::widget::{container, row, space, tooltip};
use iced::{Alignment, Element, Length};

use crate::commands::Cmd;
use crate::lsp::{ServerStatus, State};
use crate::theme::{AppTheme, color};
use crate::ui::{self, GRID, Icon, PillTone};

pub struct Info<'a> {
    /// An empty pane (see `welcome.rs`): nothing about the document.
    pub blank: bool,
    pub language: Option<&'a str>,
    /// See `huge.rs`.
    pub huge: bool,
    /// 1-based line and column (in graphemes).
    pub line: usize,
    pub column: usize,
    pub indent: Indent,
    pub line_ending: LineEnding,
    pub encoding: Encoding,
    pub servers: Vec<ServerStatus>,
    /// Errors and warnings in the workspace.
    pub counts: (usize, usize),
    /// Who changed the line last: in short, and the whole.
    pub blame: Option<(String, String)>,
    /// A new version of the editor (see `update.rs`).
    pub update: Option<String>,
    /// See `App::notice`.
    pub message: Option<&'a str>,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Install(editor_lsp::ServerId),
    Restart(editor_lsp::ServerId),
    DismissMessage,
    Update,
    Run(Cmd),
}

pub const HEIGHT: f32 = 34.0;

/// Longest message or server text shown (progress messages of
/// rust-analyzer can be whole paths).
const MAX_CHARS: usize = 70;

fn shorten(s: &str) -> String {
    match s.char_indices().nth(MAX_CHARS) {
        Some((at, _)) => format!("{}…", &s[..at]),
        None => s.to_owned(),
    }
}

pub fn view<'a>(info: Info<'a>, theme: &AppTheme) -> Element<'a, Msg> {
    let d = theme.diagnostics;
    let tip = |content, words: &'a str| ui::tip(content, words, tooltip::Position::Top, theme);
    let words = |s: String| ui::pill(ui::small(s), PillTone::Normal, None, theme);

    // These take what is left and are clipped: the others always stay
    // visible.
    let mut left = row![].spacing(1.5 * GRID).align_y(Alignment::Center);
    for server in info.servers {
        let tint = match server.state {
            State::Ready => d.success,
            State::Busy => d.warning,
            State::Down => d.error,
        };
        let content = row![
            ui::dot(1.75 * GRID, color(tint)),
            ui::small(shorten(&server.text))
        ];
        let content = content.spacing(1.5 * GRID).align_y(Alignment::Center);
        let (message, explain) = match (server.install, server.restart) {
            (Some(id), _) => (Msg::Install(id), t!("Install the server")),
            (None, Some(id)) => (Msg::Restart(id), t!("Restart the server")),
            (None, None) => (Msg::Run(Cmd::OpenLspLog), t!("Open the server log")),
        };
        let pill = ui::pill(content, PillTone::Normal, Some(message), theme);
        left = left.push(tip(pill, explain));
    }
    let (errors, warnings) = info.counts;
    let count = |which, n: usize, tint| {
        row![
            ui::icon(which, 14.0, tint),
            ui::small(n.to_string()).color(tint)
        ]
        .spacing(GRID)
        .align_y(Alignment::Center)
    };
    let content = row![
        count(Icon::Error, errors, color(d.error)),
        count(Icon::Warning, warnings, color(d.warning)),
    ]
    .spacing(2.0 * GRID);
    let show = Msg::Run(Cmd::Problems);
    let pill = ui::pill(content, PillTone::Normal, Some(show), theme);
    left = left.push(tip(pill, t!("Show problems")));
    if let Some(message) = info.message {
        let muted = color(theme.ui.muted);
        let content = row![
            ui::small(shorten(message)).color(color(theme.ui.foreground)),
            ui::icon(Icon::Close, 12.0, muted)
        ];
        let content = content.spacing(1.5 * GRID).align_y(Alignment::Center);
        left = left.push(ui::pill(
            content,
            PillTone::Normal,
            Some(Msg::DismissMessage),
            theme,
        ));
    }

    // Last: it is what one can do without if there is no room.
    if let Some((short, whole)) = info.blame.filter(|_| !info.blank) {
        let words = ui::small(shorten(&short)).color(color(theme.ui.muted));
        let open = Msg::Run(Cmd::GitLineCommit);
        let pill = ui::pill(words, PillTone::Normal, Some(open), theme);
        left = left.push(ui::tip(pill, whole, tooltip::Position::Top, theme));
    }

    let place = tf!(
        "Ln {line}, Col {column}",
        line = info.line,
        column = info.column
    );
    let place = ui::pill(ui::small(place), PillTone::Normal, None, theme);
    let indent = match info.indent {
        Indent::Tabs => t!("Tabs").to_owned(),
        Indent::Spaces(1) => t!("1 space").to_owned(),
        Indent::Spaces(n) => tf!("{n} spaces", n),
    };
    let ending = match info.line_ending {
        LineEnding::Lf => "LF",
        LineEnding::CrLf => "CRLF",
    };
    let language = info.language.map(|language| {
        let pill = ui::pill(ui::small(language), PillTone::Accent, None, theme);
        if info.huge {
            tip(pill, t!("Huge file: no colors or servers"))
        } else {
            pill
        }
    });
    let right = if info.blank {
        row![]
    } else {
        row![
            tip(place, t!("Go to line")),
            words(indent),
            words(format!("{} · {ending}", info.encoding.label())),
            language,
        ]
    }
    .spacing(1.5 * GRID)
    .align_y(Alignment::Center);
    let update = info
        .update
        .map(|words| ui::pill(ui::small(words), PillTone::Accent, Some(Msg::Update), theme));
    container(
        row![
            container(left).width(Length::Fill).clip(true),
            space().width(GRID),
            row![update, right].spacing(1.5 * GRID)
        ]
        .align_y(Alignment::Center),
    )
    .height(HEIGHT)
    .padding([0.0, 3.0 * GRID])
    .align_y(Alignment::Center)
    .width(Length::Fill)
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
