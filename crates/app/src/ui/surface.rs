//! Superfici: i gusci dei pannelli, ciò che fluttua, i separatori.

use editor_config::theme::Ui;
use iced::widget::{Container, container, mouse_area, opaque, rule, tooltip};
use iced::{Border, Element, Length, Shadow, Theme, Vector};

use super::{GRID, RADIUS, RADIUS_OMNIBAR, RADIUS_PANEL, small};
use crate::theme::{AppTheme, color};

/// A shell: rounded, on the window's background. iced clips only to
/// rectangles, so what is inside must not paint the corners.
pub fn pane<'a, M: 'a>(content: impl Into<Element<'a, M>>, theme: &AppTheme) -> Container<'a, M> {
    let ui = theme.ui;
    // The border is drawn inside the bounds.
    container(content)
        .padding(1)
        .style(move |_| container::Style {
            background: Some(color(ui.panel).into()),
            text_color: Some(color(ui.secondary)),
            border: Border {
                color: color(ui.pane_border),
                width: 1.0,
                radius: RADIUS_PANEL.into(),
            },
            ..container::Style::default()
        })
}

pub fn floating(ui: &Ui, radius: f32) -> container::Style {
    container::Style {
        background: Some(color(ui.popup).into()),
        text_color: Some(color(ui.secondary)),
        border: Border {
            color: color(ui.popup_border),
            width: 1.0,
            radius: radius.into(),
        },
        shadow: Shadow {
            color: color(ui.shadow),
            offset: Vector::new(0.0, 8.0),
            blur_radius: 24.0,
        },
        ..container::Style::default()
    }
}

/// A popup, a menu, a dialog: raised, with a soft shadow.
pub fn popover<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    theme: &AppTheme,
) -> Container<'a, M> {
    let ui = theme.ui;
    container(content)
        .padding(1)
        .style(move |_| floating(&ui, RADIUS_PANEL))
}

/// The panel of the omnibar, in its thin rust halo.
pub fn omnibar<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    theme: &AppTheme,
) -> Container<'a, M> {
    let ui = theme.ui;
    let panel = container(content)
        .padding(1)
        .style(move |_| floating(&ui, RADIUS_OMNIBAR));
    container(panel)
        .padding(GRID)
        .style(move |_| container::Style {
            background: Some(color(ui.accent_glow).into()),
            border: Border::default().rounded(RADIUS_OMNIBAR + GRID),
            ..container::Style::default()
        })
}

/// A thin line between two parts.
pub fn divider<'a, M: 'a>(theme: &AppTheme) -> Element<'a, M> {
    let line = color(theme.ui.border);
    rule::horizontal(1)
        .style(move |_: &Theme| rule::Style {
            color: line,
            radius: 0.0.into(),
            fill_mode: rule::FillMode::Full,
            snap: true,
        })
        .into()
}

/// Between the controls of the title bar.
pub fn vertical_divider<'a, M: 'a>(height: f32, theme: &AppTheme) -> Element<'a, M> {
    let line = color(theme.ui.popup_border);
    container(iced::widget::space().width(1).height(height))
        .style(move |_| container::background(line))
        .into()
}

/// A dark veil over the whole window, with `content` on top: clicks outside
/// send `outside` and never reach what is behind.
pub fn scrim<'a, M: Clone + 'a>(
    content: Container<'a, M>,
    outside: Option<M>,
    theme: &AppTheme,
) -> Element<'a, M> {
    let veil = color(theme.ui.scrim);
    let content = content
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| container::background(veil));
    let area = mouse_area(content);
    opaque(match outside {
        Some(message) => area.on_press(message),
        None => area,
    })
}

/// `content` with a short explanation under the mouse.
pub fn tip<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    words: impl iced::widget::text::IntoFragment<'a>,
    position: tooltip::Position,
    theme: &AppTheme,
) -> Element<'a, M> {
    let ui = theme.ui;
    let words = container(small(words))
        .padding([GRID, 2.0 * GRID])
        .style(move |_| floating(&ui, RADIUS));
    tooltip(content, words, position)
        .gap(GRID)
        .delay(std::time::Duration::from_millis(400))
        .into()
}
