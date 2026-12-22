//! Controlli: pulsanti, pill, tab, righe, campi.

use editor_config::theme::{Rgba, Ui};
use iced::widget::text::{IntoFragment, Wrapping};
use iced::widget::{
    Button, Container, Row, Text, TextInput, button, container, row, text, text_input,
};
use iced::{Alignment, Border, Color, Element, Length, Theme};

use super::{
    GRID, ICON, Icon, MEDIUM, MONO, PILL, RADIUS, RADIUS_TAB, ROW, SEMIBOLD, SMALL, TEXT, icon,
};
use crate::theme::{AppTheme, color};

/// Text of the interface, on one line.
pub fn label<'a>(s: impl IntoFragment<'a>) -> Text<'a> {
    text(s).size(TEXT).wrapping(Wrapping::None)
}

pub fn small<'a>(s: impl IntoFragment<'a>) -> Text<'a> {
    text(s).size(SMALL).wrapping(Wrapping::None)
}

/// A line that ends with "…" where it does not fit, in the color of what is
/// around or in its own.
pub fn elided(s: String, size: f32, tint: Option<Color>) -> crate::widget::row_tools::Elided {
    crate::widget::row_tools::Elided::new(s, size, tint)
}

/// The content of a list row whose `tools` appear under the mouse, before
/// `end`: the content makes room for them.
pub fn row_tools<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    tools: impl Into<Element<'a, M>>,
    end: impl Into<Element<'a, M>>,
) -> Element<'a, M> {
    crate::widget::row_tools::RowTools::new(content, tools, end).into()
}

/// What is under the mouse or pressed.
fn hot(status: button::Status) -> bool {
    matches!(status, button::Status::Hovered | button::Status::Pressed)
}

/// `over` painted on `below` (borders show through a transparent one).
fn plain(bg: Option<Rgba>, text: Rgba, radius: f32) -> button::Style {
    button::Style {
        background: bg.map(|c| color(c).into()),
        text_color: color(text),
        border: Border::default().rounded(radius),
        ..button::Style::default()
    }
}

/// A square button with an icon; `active` is on (its panel is shown).
pub fn icon_button<'a, M: Clone + 'a>(
    which: Icon,
    active: bool,
    theme: &AppTheme,
) -> Button<'a, M> {
    sized_icon_button(which, active, 32.0, theme)
}

/// The smaller ones, inside panels and bars.
pub fn small_icon_button<'a, M: Clone + 'a>(
    which: Icon,
    active: bool,
    theme: &AppTheme,
) -> Button<'a, M> {
    sized_icon_button(which, active, 24.0, theme)
}

fn sized_icon_button<'a, M: Clone + 'a>(
    which: Icon,
    active: bool,
    size: f32,
    theme: &AppTheme,
) -> Button<'a, M> {
    let ui = theme.ui;
    let tint = if active { ui.accent_bright } else { ui.muted };
    let glyph = icon(which, ICON, color(tint));
    button(container(glyph).center(Length::Fill))
        .width(size)
        .height(size)
        .padding(0)
        .style(move |_, status| {
            let bg = match (active, hot(status)) {
                (true, _) => Some(ui.accent_veil),
                (false, true) => Some(ui.tab_active),
                (false, false) => None,
            };
            let mut style = plain(bg, tint, RADIUS);
            if active && hot(status) {
                style.border.color = color(ui.accent_bright).scale_alpha(0.5);
                style.border.width = 1.0;
            }
            style
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// What Enter does.
    Primary,
    Secondary,
    /// Loses something.
    Danger,
}

/// A button with words.
pub fn action<'a, M: Clone + 'a>(
    words: impl IntoFragment<'a>,
    kind: Kind,
    theme: &AppTheme,
) -> Button<'a, M> {
    let ui = theme.ui;
    let error = theme.diagnostics.error;
    button(label(words).font(MEDIUM))
        .padding([1.5 * GRID, 3.0 * GRID])
        .style(move |_, status| {
            let hot = hot(status);
            let mut style = match kind {
                Kind::Primary if hot => plain(Some(ui.accent), ui.on_accent, RADIUS),
                Kind::Primary => plain(Some(ui.accent), ui.on_accent, RADIUS),
                Kind::Secondary if hot => plain(Some(ui.row_selected), ui.foreground, RADIUS),
                Kind::Secondary => plain(Some(ui.tab_active), ui.foreground, RADIUS),
                Kind::Danger => plain(Some(ui.tab_active), error, RADIUS),
            };
            style.border.width = 1.0;
            style.border.color = color(match kind {
                // The ring of the default button, brighter under the mouse.
                Kind::Primary if hot => ui.foreground,
                Kind::Primary => ui.accent_bright,
                Kind::Danger if hot => error,
                _ if hot => ui.muted,
                _ => ui.popup_border,
            });
            if status == button::Status::Disabled {
                // Not orange: it cannot be pressed.
                style = plain(Some(ui.tab_active), ui.muted, RADIUS);
                style.border.width = 1.0;
                style.border.color = color(ui.popup_border);
            }
            style
        })
}

/// How a [`pill`] looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PillTone {
    Normal,
    /// Rust text and border.
    Accent,
}

/// A rounded capsule; without `on_press` it only informs.
pub fn pill<'a, M: Clone + 'a>(
    content: impl Into<Element<'a, M>>,
    tone: PillTone,
    on_press: Option<M>,
    theme: &AppTheme,
) -> Element<'a, M> {
    let ui = theme.ui;
    let (fg, line) = match tone {
        PillTone::Normal => (ui.muted, color(ui.border)),
        PillTone::Accent => (ui.accent_bright, color(ui.accent).scale_alpha(0.6)),
    };
    let content = container(content)
        .height(24)
        .padding([0.0, 2.5 * GRID])
        .align_y(Alignment::Center);
    let Some(message) = on_press else {
        return content
            .style(move |_| container::Style {
                background: Some(color(ui.background).into()),
                text_color: Some(color(fg)),
                border: Border {
                    color: line,
                    width: 1.0,
                    radius: PILL.into(),
                },
                ..container::Style::default()
            })
            .into();
    };
    button(content)
        .padding(0)
        .style(move |_, status| {
            let hot = hot(status);
            let bg = if hot { ui.tab_active } else { ui.background };
            let mut style = plain(Some(bg), fg, PILL);
            style.border.width = 1.0;
            style.border.color = if hot { color(ui.popup_border) } else { line };
            style
        })
        .on_press(message)
        .into()
}

/// A step of a path: only its words change under the mouse.
pub fn crumb<'a, M: Clone + 'a>(
    words: String,
    tint: Color,
    on_press: Option<M>,
    theme: &AppTheme,
) -> Element<'a, M> {
    let bright = color(theme.ui.foreground);
    button(small(words))
        .padding(0)
        .style(move |_, status| button::Style {
            text_color: if hot(status) { bright } else { tint },
            ..button::Style::default()
        })
        .on_press_maybe(on_press)
        .into()
}

/// A colored dot: a state, unsaved changes.
pub fn dot<'a, M: 'a>(size: f32, tint: Color) -> Element<'a, M> {
    container(iced::widget::space().width(size).height(size))
        .style(move |_| container::Style {
            background: Some(tint.into()),
            border: Border::default().rounded(PILL),
            ..container::Style::default()
        })
        .into()
}

/// The little square in front of a file's name.
pub fn file_mark<'a, M: 'a>(path: &std::path::Path, theme: &AppTheme) -> Element<'a, M> {
    square(file_color(path, theme))
}

/// The same square, of any color.
pub fn square<'a, M: 'a>(tint: Color) -> Element<'a, M> {
    container(iced::widget::space().width(8).height(8))
        .style(move |_| container::Style {
            background: Some(tint.into()),
            border: Border::default().rounded(2.5),
            ..container::Style::default()
        })
        .into()
}

/// Source code rust, data and settings teal, scripts amber, the rest gray.
fn file_color(path: &std::path::Path, theme: &AppTheme) -> Color {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    match ext {
        "rs" => color(theme.ui.accent),
        "toml" | "json" | "yaml" | "yml" => theme.syntax_color("type"),
        "js" | "jsx" | "py" | "sh" => theme.syntax_color("function"),
        "ts" | "tsx" => color(theme.diagnostics.info),
        "css" | "html" | "svg" => theme.syntax_color("number"),
        _ => color(theme.ui.muted),
    }
}

/// One choice among a few, all visible.
pub fn segmented<'a, M: Clone + 'a>(
    segments: impl IntoIterator<Item = (Element<'a, M>, bool, M)>,
    theme: &AppTheme,
) -> Element<'a, M> {
    let ui = theme.ui;
    let parts = segments.into_iter().map(|(content, active, message)| {
        button(container(content).center(Length::Fill))
            .width(Length::Fill)
            .height(28)
            .padding(0)
            .style(move |_, status| match (active, hot(status)) {
                (true, _) => plain(Some(ui.tab_active), ui.foreground, RADIUS),
                (false, true) => plain(Some(ui.row_hover), ui.secondary, RADIUS),
                (false, false) => plain(None, ui.muted, RADIUS),
            })
            .on_press(message)
            .into()
    });
    container(Row::with_children(parts))
        .padding(3)
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(color(ui.window).into()),
            border: Border::default().rounded(11),
            ..container::Style::default()
        })
        .into()
}

/// The body of a tab: raised if active, with a rust line at the bottom that
/// follows the corners (`underline`: the pane with the keyboard).
pub fn tab<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    active: bool,
    underline: bool,
    theme: &AppTheme,
) -> Container<'a, M> {
    let ui = theme.ui;
    let fg = if active { ui.foreground } else { ui.muted };
    let body = container(content)
        .height(Length::Fill)
        .padding([0.0, 3.0 * GRID])
        .align_y(Alignment::Center)
        .style(move |_| container::Style {
            background: active.then(|| color(ui.tab_active).into()),
            text_color: Some(color(fg)),
            border: Border::default().rounded(RADIUS_TAB),
            ..container::Style::default()
        });
    // The line is what shows of a rust shape under the body.
    let line = active && underline;
    container(body)
        .height(30)
        .padding(iced::Padding::ZERO.bottom(if line { 2.0 } else { 0.0 }))
        .style(move |_| container::Style {
            background: line.then(|| {
                let edge = color(ui.accent);
                iced::gradient::Linear::new(iced::Radians::PI)
                    .add_stop(0.0, color(ui.tab_active))
                    .add_stop(0.6, color(ui.tab_active))
                    .add_stop(0.7, edge)
                    .add_stop(1.0, edge)
                    .into()
            }),
            border: Border::default().rounded(RADIUS_TAB),
            ..container::Style::default()
        })
}

/// A key, or a whole shortcut ("Ctrl K").
pub fn kbd<'a, M: 'a>(keys: &str, theme: &AppTheme) -> Element<'a, M> {
    let keys = keys.replace('+', " ").replace("  ", " +");
    boxed(
        small(keys).font(MEDIUM).line_height(iced::Pixels(14.0)),
        theme,
    )
}

/// A key with an icon (Enter, the arrows).
pub fn kbd_icon<'a, M: 'a>(which: Icon, theme: &AppTheme) -> Element<'a, M> {
    boxed(icon(which, 12.0, color(theme.ui.secondary)), theme)
}

fn boxed<'a, M: 'a>(content: impl Into<Element<'a, M>>, theme: &AppTheme) -> Element<'a, M> {
    let ui = theme.ui;
    container(content)
        .padding([0.0, 1.5 * GRID])
        .height(20)
        .align_y(Alignment::Center)
        .style(move |_| container::Style {
            background: Some(color(ui.tab_active).into()),
            text_color: Some(color(ui.secondary)),
            border: Border {
                color: color(ui.popup_border),
                width: 1.0,
                radius: 6.0.into(),
            },
            ..container::Style::default()
        })
        .into()
}

/// A count on a colored capsule.
pub fn badge<'a, M: 'a>(count: usize, tint: Rgba, theme: &AppTheme) -> Element<'a, M> {
    let window = theme.ui.window;
    container(
        text(count.to_string())
            .size(11)
            .font(SEMIBOLD)
            .line_height(iced::Pixels(14.0)),
    )
    .padding([1.0, 1.5 * GRID])
    .style(move |_| container::Style {
        background: Some(color(tint).into()),
        text_color: Some(color(window)),
        border: Border::default().rounded(PILL),
        ..container::Style::default()
    })
    .into()
}

/// What a row of a list shows besides its words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowState {
    Normal,
    /// Chosen with the keyboard, or the one the cursor is in.
    Selected,
    /// What is open: the veil.
    Active,
    /// Active, and the keyboard is on the list: the ring.
    Focused,
}

pub fn row_style(ui: &Ui, state: RowState, status: button::Status) -> button::Style {
    let (bg, fg) = match state {
        RowState::Normal if hot(status) => (Some(ui.row_hover), ui.foreground),
        RowState::Normal => (None, ui.secondary),
        RowState::Selected => (Some(ui.row_selected), ui.foreground),
        RowState::Active | RowState::Focused => (Some(ui.accent_veil), ui.foreground),
    };
    let mut style = plain(bg, fg, RADIUS);
    if state == RowState::Focused {
        style.border.color = color(ui.accent_bright);
        style.border.width = 2.0;
    }
    style
}

/// A row of a list.
pub fn list_row<'a, M: Clone + 'a>(
    content: impl Into<Element<'a, M>>,
    state: RowState,
    theme: &AppTheme,
) -> Button<'a, M> {
    let ui = theme.ui;
    button(
        container(content)
            .height(Length::Fill)
            .width(Length::Fill)
            .align_y(Alignment::Center)
            .clip(true),
    )
    .width(Length::Fill)
    .height(ROW)
    .padding([0.0, 2.0 * GRID])
    .style(move |_, status| row_style(&ui, state, status))
}

/// The title of a part that opens and closes (see `widget::Fold`): a click
/// sends the message.
pub fn fold_title<'a, M: Clone + 'a>(words: &str, open: bool, theme: &AppTheme) -> Button<'a, M> {
    let arrow = if open {
        super::Icon::ChevronDown
    } else {
        super::Icon::ChevronRight
    };
    let words = iced::widget::row![
        super::icon(arrow, 12.0, color(theme.ui.muted)),
        super::caption(words, theme)
    ]
    .spacing(1.5 * GRID)
    .align_y(Alignment::Center);
    list_row(words, RowState::Normal, theme)
}

/// A text field; the ring shows that it has the keyboard.
pub fn field<'a, M: Clone + 'a>(
    placeholder: &str,
    value: &str,
    theme: &AppTheme,
) -> TextInput<'a, M> {
    let ui = theme.ui;
    text_input(placeholder, value)
        .size(TEXT)
        .padding([1.5 * GRID, 2.0 * GRID])
        .style(move |_, status| field_style(&ui, status))
}

fn field_style(ui: &Ui, status: text_input::Status) -> text_input::Style {
    let (line, width) = match status {
        text_input::Status::Focused { .. } => (ui.accent_bright, 2.0),
        text_input::Status::Hovered => (ui.muted, 1.0),
        _ => (ui.popup_border, 1.0),
    };
    text_input::Style {
        background: color(ui.window).into(),
        border: Border {
            color: color(line),
            width,
            radius: RADIUS.into(),
        },
        icon: color(ui.muted),
        placeholder: color(ui.muted),
        value: color(ui.foreground),
        selection: color(ui.selection),
    }
}

/// The field of the omnibar: the panel is its border.
pub fn bare_field<'a, M: Clone + 'a>(
    placeholder: &str,
    value: &str,
    theme: &AppTheme,
) -> TextInput<'a, M> {
    let ui = theme.ui;
    text_input(placeholder, value)
        .size(16)
        .padding(0)
        .style(move |_, status| text_input::Style {
            background: Color::TRANSPARENT.into(),
            border: Border::default(),
            ..field_style(&ui, status)
        })
}

/// One of the scopes of the omnibar.
pub fn chip<'a, M: Clone + 'a>(
    words: impl IntoFragment<'a>,
    active: bool,
    theme: &AppTheme,
) -> Button<'a, M> {
    let ui = theme.ui;
    button(label(words).font(MEDIUM))
        .padding([GRID, 2.5 * GRID])
        .style(move |_, status| match (active, hot(status)) {
            (true, _) => plain(Some(ui.accent_veil), ui.accent_bright, RADIUS),
            (false, true) => plain(Some(ui.row_hover), ui.foreground, RADIUS),
            (false, false) => plain(None, ui.secondary, RADIUS),
        })
}

/// The letter of a kind (of change, of symbol) in a column of its own.
pub fn letter<'a>(s: impl IntoFragment<'a>, tint: Color) -> Text<'a> {
    text(s)
        .size(SMALL)
        .font(MONO)
        .color(tint)
        .wrapping(Wrapping::None)
}

/// `text` with the chars at `indices` (sorted) in bold rust. Pieces are
/// separate texts: cosmic-text 0.15 chooses the weight per word.
pub fn matched<'a, M: 'a>(
    words: &str,
    indices: &[u32],
    size: f32,
    tint: Color,
    theme: &AppTheme,
) -> Row<'a, M> {
    let bright = color(theme.ui.accent_bright);
    let mut parts = row![].align_y(Alignment::Center);
    for (piece, hit) in pieces(words, indices) {
        let piece = text(piece).size(size).wrapping(Wrapping::None);
        parts = parts.push(if hit {
            piece.font(SEMIBOLD).color(bright)
        } else {
            piece.color(tint)
        });
    }
    parts
}

fn pieces(words: &str, indices: &[u32]) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = Vec::new();
    let mut next = indices.iter().peekable();
    for (i, c) in words.chars().enumerate() {
        let hit = next.next_if(|&&m| m as usize == i).is_some();
        match out.last_mut() {
            Some((piece, was)) if *was == hit => piece.push(c),
            _ => out.push((c.to_string(), hit)),
        }
    }
    out
}

/// Thin scrollbars over the lists.
/// Cut at its edges, underlines and strikethroughs too (see `widget::clip`).
pub fn clipped<'a, M: Clone + 'a>(content: impl Into<Element<'a, M>>) -> Element<'a, M> {
    crate::widget::clip::Clip::new(content).into()
}

/// The bar of a list: beside the rows when it shows, not over them (it
/// covered the ring of the selected row and the counts at the end).
pub fn list_bar() -> iced::widget::scrollable::Direction {
    use iced::widget::scrollable::{Direction, Scrollbar};
    Direction::Vertical(
        Scrollbar::new()
            .width(1.5 * GRID)
            .scroller_width(1.5 * GRID)
            .spacing(GRID / 2.0),
    )
}

pub fn scroll_style(
    ui: Ui,
) -> impl Fn(&Theme, iced::widget::scrollable::Status) -> iced::widget::scrollable::Style {
    use iced::widget::scrollable;
    move |theme, status| {
        let mut style = scrollable::default(theme, status);
        let strong = !matches!(status, scrollable::Status::Active { .. });
        for rail in [&mut style.vertical_rail, &mut style.horizontal_rail] {
            rail.background = None;
            rail.border = Border::default();
            rail.scroller.background = color(ui.muted)
                .scale_alpha(if strong { 0.5 } else { 0.25 })
                .into();
            rail.scroller.border = Border::default().rounded(PILL);
        }
        style.container = container::Style::default();
        style
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matched_chars_are_split() {
        let split = |s: &str, i: &[u32]| {
            pieces(s, i)
                .into_iter()
                .map(|(p, hit)| if hit { format!("[{p}]") } else { p })
                .collect::<String>()
        };
        assert_eq!(split("src/main.rs", &[4, 5, 9]), "src/[ma]in.[r]s");
        assert_eq!(split("perché", &[5]), "perch[é]");
        assert_eq!(split("a", &[]), "a");
    }
}
