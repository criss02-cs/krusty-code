//! Elenco di posizioni (definizioni multiple, riferimenti) nell'overlay del
//! picker: pochi elementi fissi, filtrati con il matcher di nucleo.

use iced::widget::text::Span;
use iced::widget::{Id, button, column, container, rich_text, text, text_input};
use iced::{Element, Font, Length, Theme};
use nucleo::pattern::{CaseMatching, Normalization, Pattern};
use nucleo::{Config, Matcher, Utf32String};

use crate::picker::{overlay_style, row_style};
use crate::theme::{AppTheme, color};

/// Campo di ricerca dell'elenco (per dargli il focus).
pub const INPUT_ID: Id = Id::new("locations");

#[derive(Debug, Clone)]
pub struct Item<T> {
    /// What is shown and searched: the path relative to the root.
    pub label: String,
    /// 1-based, shown after the label.
    pub line: u32,
    /// The text of the line, trimmed.
    pub preview: String,
    pub target: T,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Query(String),
    /// Choose the selected row (Enter) or row `i` (click).
    Choose(Option<usize>),
}

pub struct List<T> {
    title: String,
    items: Vec<Item<T>>,
    query: String,
    /// Indices of the items matching the query, best first.
    shown: Vec<usize>,
    selected: usize,
}

impl<T: Clone> List<T> {
    pub fn new(title: String, items: Vec<Item<T>>) -> Self {
        let shown = (0..items.len()).collect();
        Self {
            title,
            items,
            query: String::new(),
            shown,
            selected: 0,
        }
    }

    pub fn step(&mut self, down: bool) {
        let n = self.shown.len();
        if n == 0 {
            return;
        }
        self.selected = if down {
            (self.selected + 1).min(n - 1)
        } else {
            self.selected.saturating_sub(1)
        };
    }

    /// Handles a message; returns the chosen target.
    pub fn update(&mut self, msg: Msg) -> Option<T> {
        match msg {
            Msg::Query(query) => {
                self.query = query;
                self.filter();
                None
            }
            Msg::Choose(row) => {
                let i = *self.shown.get(row.unwrap_or(self.selected))?;
                Some(self.items[i].target.clone())
            }
        }
    }

    fn filter(&mut self) {
        self.selected = 0;
        if self.query.is_empty() {
            self.shown = (0..self.items.len()).collect();
            return;
        }
        let mut config = Config::DEFAULT;
        config.set_match_paths();
        let mut matcher = Matcher::new(config);
        let pattern = Pattern::parse(&self.query, CaseMatching::Smart, Normalization::Smart);
        let mut scored: Vec<(u32, usize)> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| {
                let haystack = Utf32String::from(format!("{} {}", item.label, item.preview));
                pattern
                    .score(haystack.slice(..), &mut matcher)
                    .map(|score| (score, i))
            })
            .collect();
        // Best first; equal scores keep the server's order.
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        self.shown = scored.into_iter().map(|(_, i)| i).collect();
    }

    pub fn view(&self, theme: &AppTheme) -> Element<'_, Msg> {
        let input = text_input("Filtra…", &self.query)
            .id(INPUT_ID)
            .on_input(Msg::Query)
            .on_submit(Msg::Choose(None))
            .padding(8);
        let rows = self.shown.iter().enumerate().map(|(row, &i)| {
            let item = &self.items[i];
            let selected = row == self.selected;
            let spans: Vec<Span<'_, (), Font>> = vec![
                Span::new(format!("{}:{}", item.label, item.line)),
                Span::new("  "),
                Span::new(item.preview.as_str())
                    .font(crate::ui::MONO)
                    .color(color(theme.ui.muted)),
            ];
            let content = rich_text(spans).size(14);
            button(content)
                .width(Length::Fill)
                .padding([3, 8])
                .style(move |theme: &Theme, status| row_style(theme, status, selected))
                .on_press(Msg::Choose(Some(row)))
                .into()
        });
        let content = column![
            input,
            text(&self.title).size(12),
            iced::widget::scrollable(column(rows).spacing(1)).height(Length::Shrink),
        ]
        .spacing(6)
        .padding(8);
        container(content)
            .width(720)
            .max_height(480)
            .style(overlay_style)
            .into()
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn item(label: &str, line: u32) -> Item<PathBuf> {
        Item {
            label: label.to_owned(),
            line,
            preview: format!("fn f{line}()"),
            target: PathBuf::from(label),
        }
    }

    #[test]
    fn filter_select_and_choose() {
        let mut list = List::new(
            "3 definizioni".into(),
            vec![
                item("src/a.rs", 1),
                item("src/b.rs", 2),
                item("lib/c.rs", 3),
            ],
        );
        assert_eq!(
            list.update(Msg::Choose(None)),
            Some(PathBuf::from("src/a.rs"))
        );
        list.step(true);
        list.step(true);
        list.step(true);
        assert_eq!(
            list.update(Msg::Choose(None)),
            Some(PathBuf::from("lib/c.rs"))
        );
        list.update(Msg::Query("brs".into()));
        assert_eq!(
            list.update(Msg::Choose(None)),
            Some(PathBuf::from("src/b.rs"))
        );
        list.update(Msg::Query("zzz".into()));
        assert_eq!(list.update(Msg::Choose(None)), None);
        list.update(Msg::Query(String::new()));
        assert_eq!(
            list.update(Msg::Choose(Some(2))),
            Some(PathBuf::from("lib/c.rs"))
        );
    }
}
