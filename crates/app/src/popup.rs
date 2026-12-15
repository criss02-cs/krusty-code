//! Il popup dell'editor: diagnostiche sotto il mouse o il cursore (e, più
//! avanti, l'hover del server). Lo posiziona il widget, che conosce la
//! geometria; qui si costruisce il contenuto.

use editor_core::DocId;
use iced::font::{Style, Weight};
use iced::widget::text::{Span, Wrapping};
use iced::widget::{Column, column, container, rich_text, rule, text};
use iced::{Color, Element, Font, Theme};

use crate::diagnostics::Diagnostic;
use crate::goto::Ticket;
use crate::markdown::{Block, Piece};
use crate::theme::AppTheme;

pub struct Popup {
    pub doc: DocId,
    /// The char it is anchored at.
    pub anchor: usize,
    pub diagnostics: Vec<Diagnostic>,
    /// The server's hover, once it answered.
    pub hover: Vec<Block>,
    /// The hover request still waiting for this popup.
    pub hover_ticket: Option<Ticket>,
}

const SIZE: u32 = 13;

impl Popup {
    /// Nothing to show (yet): no diagnostics and no hover.
    pub fn is_empty(&self) -> bool {
        self.diagnostics.is_empty() && self.hover.is_empty()
    }

    pub fn view<'a, Message: 'a>(&'a self, theme: &AppTheme) -> Element<'a, Message> {
        let mut items = Column::new().spacing(8);
        for d in &self.diagnostics {
            items = items.push(diagnostic(d, theme));
        }
        if !self.diagnostics.is_empty() && !self.hover.is_empty() {
            items = items.push(rule::horizontal(1));
        }
        for block in &self.hover {
            items = items.push(markdown_block(block, theme));
        }
        container(items)
            .padding(8)
            .clip(true)
            .style(|theme: &Theme| {
                let palette = theme.extended_palette();
                container::Style {
                    background: Some(palette.background.weak.color.into()),
                    text_color: Some(palette.background.weak.text),
                    border: iced::Border {
                        color: palette.background.strong.color,
                        width: 1.0,
                        radius: 4.0.into(),
                    },
                    ..container::Style::default()
                }
            })
            .into()
    }
}

fn diagnostic<'a, Message: 'a>(d: &'a Diagnostic, theme: &AppTheme) -> Element<'a, Message> {
    let severity_color = theme.severity(d.severity);
    let severity = d.severity;
    let origin = match (&d.source, &d.code) {
        (Some(s), Some(c)) => format!("{s}({c})"),
        (Some(s), None) => s.clone(),
        (None, Some(c)) => c.clone(),
        (None, None) => String::new(),
    };
    let header = format!("{}  {origin}", severity.label());
    column![
        text(header).size(SIZE - 2).color(severity_color),
        text(d.message.as_str()).size(SIZE),
    ]
    .spacing(2)
    .into()
}

pub fn markdown_block<'a, Message: 'a>(block: &'a Block, theme: &AppTheme) -> Element<'a, Message> {
    let code = theme.syntax_color("constant");
    match block {
        Block::Text(pieces) => {
            let spans: Vec<Span<'a, (), Font>> = pieces.iter().map(|p| piece(p, code)).collect();
            rich_text(spans).size(SIZE).into()
        }
        Block::Code(lines) => {
            let lines = lines.iter().map(|line| {
                let spans: Vec<Span<'a, (), Font>> = line
                    .iter()
                    .map(|(t, color)| Span::new(t.as_str()).color_maybe(*color))
                    .collect();
                rich_text(spans)
                    .size(SIZE)
                    .font(crate::ui::MONO)
                    .wrapping(Wrapping::None)
                    .into()
            });
            container(Column::with_children(lines))
                .padding([4, 6])
                .style(|theme: &Theme| {
                    let palette = theme.extended_palette();
                    container::Style {
                        background: Some(palette.background.base.color.into()),
                        border: iced::Border::default().rounded(3),
                        ..container::Style::default()
                    }
                })
                .clip(true)
                .into()
        }
        Block::Rule => rule::horizontal(1).into(),
    }
}

/// A styled piece of a paragraph. Bold and italic change the font, which
/// cosmic-text 0.15 chooses per word: fine for Markdown, where emphasis
/// covers whole words.
fn piece(p: &Piece, code: Color) -> Span<'_, (), Font> {
    let mut font = if p.code {
        crate::ui::MONO
    } else {
        crate::ui::SANS
    };
    if p.bold {
        font.weight = Weight::Bold;
    }
    if p.italic {
        font.style = Style::Italic;
    }
    let span = Span::new(p.text.as_str()).font(font);
    if p.code { span.color(code) } else { span }
}
