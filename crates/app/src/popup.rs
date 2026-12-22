//! Il popup dell'editor: diagnostiche sotto il mouse o il cursore (e, più
//! avanti, l'hover del server). Lo posiziona il widget, che conosce la
//! geometria; qui si costruisce il contenuto.

use editor_core::DocId;
use iced::font::{Style, Weight};
use iced::widget::text::{Span, Wrapping};
use iced::widget::{Column, column, container, rich_text, row, scrollable, text};
use iced::{Alignment, Element, Font, Length};

use crate::diagnostics::{Diagnostic, Severity};
use crate::goto::Ticket;
use crate::markdown::{Block, Piece};
use crate::theme::{AppTheme, color};
use crate::ui::{self, GRID, Icon};

pub struct Popup {
    pub doc: DocId,
    /// The char it is anchored at.
    pub anchor: usize,
    pub diagnostics: Vec<Diagnostic>,
    /// The server's hover, once it answered.
    pub hover: Vec<Block>,
    /// The hover request still waiting for this popup.
    pub hover_ticket: Option<Ticket>,
    /// While debugging: an expression and its value.
    pub value: Option<(String, String)>,
    pub value_ticket: Option<Ticket>,
}

/// The words wrap here.
const DOCS_WIDTH: f32 = 480.0;

impl Popup {
    /// Nothing to show (yet): no diagnostics and no hover.
    pub fn is_empty(&self) -> bool {
        self.diagnostics.is_empty() && self.hover.is_empty() && self.value.is_none()
    }

    pub fn view<'a, Message: 'a>(&'a self, theme: &AppTheme) -> Element<'a, Message> {
        let mut parts: Vec<Element<'a, Message>> = Vec::new();
        if let Some((expression, value)) = &self.value {
            let words = row![
                text(expression.as_str()).color(color(theme.ui.secondary)),
                text(value.as_str()),
            ]
            .spacing(2.0 * GRID);
            let words = container(words).max_width(DOCS_WIDTH);
            parts.push(container(words).padding([2.5 * GRID, 3.0 * GRID]).into());
        }
        if !self.diagnostics.is_empty() {
            let items = self.diagnostics.iter().map(|d| diagnostic(d, theme));
            let items = Column::with_children(items).spacing(2.0 * GRID);
            parts.push(container(items).padding([2.5 * GRID, 3.0 * GRID]).into());
        }
        parts.extend(card(&self.hover, theme));
        // As tall as the widget lets it be; the rest scrolls.
        let content = scrollable(stacked(parts, theme))
            .direction(ui::list_bar())
            .style(ui::scroll_style(theme.ui));
        ui::popover(content, theme).clip(true).into()
    }
}

/// The parts of a popup, one below the other with a line between them.
pub fn sections<'a, Message: 'a>(
    parts: Vec<Element<'a, Message>>,
    theme: &AppTheme,
) -> Element<'a, Message> {
    ui::popover(stacked(parts, theme), theme).clip(true).into()
}

fn stacked<'a, Message: 'a>(
    parts: Vec<Element<'a, Message>>,
    theme: &AppTheme,
) -> Column<'a, Message> {
    let mut all = Column::new();
    for (i, part) in parts.into_iter().enumerate() {
        if i > 0 {
            all = all.push(ui::divider(theme));
        }
        all = all.push(part);
    }
    // After the lines, which would make it as wide as it can be.
    all.width(Length::Shrink)
}

/// The answer of a hover: the signature (the code it starts with) in a part
/// of its own, then the documentation, then where it comes from (the path
/// rust-analyzer sends before the signature).
fn card<'a, Message: 'a>(blocks: &'a [Block], theme: &AppTheme) -> Vec<Element<'a, Message>> {
    let code = blocks
        .iter()
        .take_while(|b| matches!(b, Block::Code(_)))
        .count();
    let (head, rest) = blocks.split_at(code);
    let (source, head) = match head {
        [Block::Code(path), signature @ ..] if !signature.is_empty() && path.len() == 1 => {
            let path: String = path[0].iter().map(|(t, _)| t.as_str()).collect();
            (Some(path.replace("::", " · ")), signature)
        }
        _ => (None, head),
    };
    let mut parts = Vec::new();
    if !head.is_empty() {
        let lines = head.iter().map(|b| markdown_block(b, theme));
        parts.push(
            container(Column::with_children(lines))
                .padding([2.5 * GRID, 3.0 * GRID])
                .into(),
        );
    }
    let rest = match rest {
        [Block::Rule, rest @ ..] => rest,
        rest => rest,
    };
    if let Some(docs) = docs(rest, source, theme) {
        parts.push(docs);
    }
    parts
}

/// Paragraphs, and a small line below them.
pub fn docs<'a, Message: 'a>(
    blocks: &'a [Block],
    source: Option<String>,
    theme: &AppTheme,
) -> Option<Element<'a, Message>> {
    if blocks.is_empty() && source.is_none() {
        return None;
    }
    let mut column = Column::new().spacing(2.0 * GRID).max_width(DOCS_WIDTH);
    for block in blocks {
        column = column.push(markdown_block(block, theme));
    }
    column = column.push(source.map(|s| ui::small(s).color(color(theme.ui.muted))));
    Some(container(column).padding([2.5 * GRID, 3.0 * GRID]).into())
}

fn diagnostic<'a, Message: 'a>(d: &'a Diagnostic, theme: &AppTheme) -> Element<'a, Message> {
    let tint = theme.severity(d.severity);
    let origin = match (&d.source, &d.code) {
        (Some(s), Some(c)) => format!("{s} · {c}"),
        (Some(s), None) => s.clone(),
        (None, Some(c)) => c.clone(),
        (None, None) => String::new(),
    };
    let which = match d.severity {
        Severity::Error => Icon::Error,
        _ => Icon::Warning,
    };
    let title = row![
        ui::icon(which, 14.0, tint),
        ui::small(d.severity.label()).color(tint),
        ui::small(origin).color(color(theme.ui.muted)),
    ]
    .spacing(1.5 * GRID)
    .align_y(Alignment::Center);
    column![title, text(d.message.as_str()).size(ui::TEXT)]
        .spacing(GRID)
        .max_width(DOCS_WIDTH)
        .into()
}

pub fn markdown_block<'a, Message: 'a>(block: &'a Block, theme: &AppTheme) -> Element<'a, Message> {
    match block {
        Block::Text(pieces) => {
            let spans: Vec<Span<'a, (), Font>> = pieces.iter().map(|p| piece(p, theme)).collect();
            rich_text(spans).size(ui::TEXT).into()
        }
        Block::Code(lines) => {
            let bright = color(theme.ui.foreground);
            let lines = lines.iter().map(|line| {
                let spans: Vec<Span<'a, (), Font>> = line
                    .iter()
                    .map(|(t, tint)| Span::new(t.as_str()).color(tint.unwrap_or(bright)))
                    .collect();
                rich_text(spans)
                    .size(ui::TEXT)
                    .font(ui::MONO)
                    .wrapping(Wrapping::None)
                    .into()
            });
            Column::with_children(lines).clip(true).into()
        }
        Block::Rule => ui::divider(theme),
    }
}

/// A styled piece of a paragraph. Bold and italic change the font, which
/// cosmic-text 0.15 chooses per word: fine for Markdown, where emphasis
/// covers whole words.
fn piece<'a>(p: &'a Piece, theme: &AppTheme) -> Span<'a, (), Font> {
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
    if p.code {
        span.color(color(theme.ui.foreground))
            .background(color(theme.ui.tab_active))
            .padding([0.0, GRID])
    } else {
        span
    }
}
