//! Il popup dell'editor: diagnostiche sotto il mouse o il cursore (e, più
//! avanti, l'hover del server). Lo posiziona il widget, che conosce la
//! geometria; qui si costruisce il contenuto.

use editor_core::DocId;
use iced::widget::{Column, column, container, text};
use iced::{Element, Theme};

use crate::diagnostics::Diagnostic;
use crate::widget::severity_color;

pub struct Popup {
    pub doc: DocId,
    /// The char it is anchored at.
    pub anchor: usize,
    pub diagnostics: Vec<Diagnostic>,
}

const SIZE: u32 = 13;

impl Popup {
    pub fn view<'a, Message: 'a>(&'a self) -> Element<'a, Message> {
        let mut items = Column::new().spacing(8);
        for d in &self.diagnostics {
            items = items.push(diagnostic(d));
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

fn diagnostic<'a, Message: 'a>(d: &'a Diagnostic) -> Element<'a, Message> {
    let severity = d.severity;
    let origin = match (&d.source, &d.code) {
        (Some(s), Some(c)) => format!("{s}({c})"),
        (Some(s), None) => s.clone(),
        (None, Some(c)) => c.clone(),
        (None, None) => String::new(),
    };
    let header = format!("{}  {origin}", severity.label());
    column![
        text(header)
            .size(SIZE - 2)
            .style(move |theme: &Theme| text::Style {
                color: Some(severity_color(theme, severity)),
            }),
        text(d.message.as_str()).size(SIZE),
    ]
    .spacing(2)
    .into()
}
