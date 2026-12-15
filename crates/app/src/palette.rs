//! Command palette (Ctrl+Shift+P) e scelta del tema, nell'overlay del
//! picker: un elenco fisso filtrato con il matcher di nucleo.

use iced::widget::{
    Column, Id, button, column, container, rich_text, row, space, text, text_input,
};
use iced::{Alignment, Element, Length, Theme};
use nucleo::pattern::{CaseMatching, Normalization, Pattern};
use nucleo::{Config, Matcher, Utf32String};

use crate::commands::{COMMANDS, Cmd};
use crate::keymap::Keymap;
use crate::picker::{highlighted, overlay_style, row_style};
use crate::theme::{AppTheme, color};

/// The palette's field (to give it the focus).
pub const INPUT_ID: Id = Id::new("palette");

/// Rows shown at once; the list scrolls with the selection.
const ROWS: usize = 14;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Cmd(Cmd),
    Theme(String),
}

#[derive(Debug, Clone)]
struct Entry {
    label: String,
    /// On the right: the shortcut, or nothing.
    detail: String,
    /// Searched too (the command's id).
    extra: &'static str,
    value: Value,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Query(String),
    /// Choose the selected row (Enter) or row `i` of those visible (click).
    Choose(Option<usize>),
}

pub struct Palette {
    placeholder: &'static str,
    entries: Vec<Entry>,
    query: String,
    /// Indices of the entries matching the query, with the matched chars.
    shown: Vec<(usize, Vec<u32>)>,
    selected: usize,
    /// First visible row.
    offset: usize,
    /// For the theme list: the theme in use before (Esc goes back to it).
    pub previous_theme: Option<String>,
}

impl Palette {
    /// Every command, with its current shortcut.
    pub fn commands(keymap: &Keymap) -> Self {
        let entries = COMMANDS
            .iter()
            .map(|info| Entry {
                label: info.label.to_owned(),
                detail: keymap.shortcut_text(info.cmd),
                extra: info.id,
                value: Value::Cmd(info.cmd),
            })
            .collect();
        Self::new("Comando", entries, None)
    }

    /// The themes, the current one selected.
    pub fn themes(names: Vec<String>, current: &str) -> Self {
        let entries = names
            .into_iter()
            .map(|name| Entry {
                detail: if name.eq_ignore_ascii_case(current) {
                    "attuale".to_owned()
                } else {
                    String::new()
                },
                label: name.clone(),
                extra: "",
                value: Value::Theme(name),
            })
            .collect();
        let mut palette = Self::new("Tema", entries, Some(current.to_owned()));
        palette.selected = palette
            .entries
            .iter()
            .position(|e| e.label.eq_ignore_ascii_case(current))
            .unwrap_or(0);
        palette.scroll_to_selected();
        palette
    }

    fn new(placeholder: &'static str, entries: Vec<Entry>, previous_theme: Option<String>) -> Self {
        let shown = (0..entries.len()).map(|i| (i, Vec::new())).collect();
        Self {
            placeholder,
            entries,
            query: String::new(),
            shown,
            selected: 0,
            offset: 0,
            previous_theme,
        }
    }

    pub fn is_themes(&self) -> bool {
        self.previous_theme.is_some()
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
        self.scroll_to_selected();
    }

    fn scroll_to_selected(&mut self) {
        if self.selected < self.offset {
            self.offset = self.selected;
        } else if self.selected >= self.offset + ROWS {
            self.offset = self.selected + 1 - ROWS;
        }
    }

    /// The value of the selected row (the theme to preview).
    pub fn selected_value(&self) -> Option<&Value> {
        let (i, _) = self.shown.get(self.selected)?;
        Some(&self.entries[*i].value)
    }

    /// Handles a message; returns the chosen value.
    pub fn update(&mut self, msg: Msg) -> Option<Value> {
        match msg {
            Msg::Query(query) => {
                self.query = query;
                self.filter();
                None
            }
            Msg::Choose(row) => {
                let row = row.map_or(self.selected, |r| self.offset + r);
                let (i, _) = self.shown.get(row)?;
                Some(self.entries[*i].value.clone())
            }
        }
    }

    fn filter(&mut self) {
        self.selected = 0;
        self.offset = 0;
        if self.query.is_empty() {
            self.shown = (0..self.entries.len()).map(|i| (i, Vec::new())).collect();
            return;
        }
        let mut matcher = Matcher::new(Config::DEFAULT);
        let pattern = Pattern::parse(&self.query, CaseMatching::Ignore, Normalization::Smart);
        let mut scored: Vec<(u32, usize, Vec<u32>)> = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                let label = Utf32String::from(e.label.as_str());
                let mut indices = Vec::new();
                if let Some(score) = pattern.indices(label.slice(..), &mut matcher, &mut indices) {
                    indices.sort_unstable();
                    indices.dedup();
                    return Some((score, i, indices));
                }
                // The id matches: no chars to show in the label.
                let id = Utf32String::from(e.extra);
                pattern
                    .score(id.slice(..), &mut matcher)
                    .map(|score| (score / 2, i, Vec::new()))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        self.shown = scored.into_iter().map(|(_, i, idx)| (i, idx)).collect();
    }

    pub fn view(&self, theme: &AppTheme) -> Element<'_, Msg> {
        let input = text_input(self.placeholder, &self.query)
            .id(INPUT_ID)
            .on_input(Msg::Query)
            .on_submit(Msg::Choose(None))
            .padding(8);
        let accent = color(theme.ui.accent);
        let muted = color(theme.ui.muted);
        let rows = self
            .shown
            .iter()
            .enumerate()
            .skip(self.offset)
            .take(ROWS)
            .map(|(row_index, (i, indices))| {
                let entry = &self.entries[*i];
                let selected = row_index == self.selected;
                let content = row![
                    rich_text(highlighted(&entry.label, indices, accent)).size(14),
                    space::horizontal(),
                    text(entry.detail.as_str()).size(12).color(muted),
                ]
                .align_y(Alignment::Center);
                button(content)
                    .width(Length::Fill)
                    .padding([4, 8])
                    .style(move |theme: &Theme, status| row_style(theme, status, selected))
                    .on_press(Msg::Choose(Some(row_index - self.offset)))
                    .into()
            });
        let list: Element<'_, Msg> = if self.shown.is_empty() {
            text("Nessun risultato").size(13).color(muted).into()
        } else {
            Column::with_children(rows).into()
        };
        container(column![input, list].spacing(6))
            .width(600)
            .padding(8)
            .style(overlay_style)
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_finds_commands_by_label_and_id() {
        let mut p = Palette::commands(&Keymap::default());
        p.update(Msg::Query("salva".to_owned()));
        assert_eq!(p.selected_value(), Some(&Value::Cmd(Cmd::FileSave)));
        p.update(Msg::Query("quick_open".to_owned()));
        assert_eq!(p.selected_value(), Some(&Value::Cmd(Cmd::QuickOpen)));
        assert_eq!(
            p.update(Msg::Choose(None)),
            Some(Value::Cmd(Cmd::QuickOpen))
        );
    }

    #[test]
    fn themes_start_on_the_current_one() {
        let names = vec!["Carapace".to_owned(), "Chiaro".to_owned()];
        let mut p = Palette::themes(names, "chiaro");
        assert_eq!(p.selected_value(), Some(&Value::Theme("Chiaro".to_owned())));
        p.step(false);
        assert_eq!(
            p.selected_value(),
            Some(&Value::Theme("Carapace".to_owned()))
        );
        assert!(p.is_themes());
    }
}
