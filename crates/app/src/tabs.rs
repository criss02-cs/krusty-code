//! Barra delle tab: una per documento, con `●` per le modifiche non salvate.

use editor_core::{DocId, Workspace};
use iced::widget::{button, container, mouse_area, row, scrollable, text};
use iced::{Element, Length, Theme};

#[derive(Debug, Clone, Copy)]
pub enum Msg {
    Activate(DocId),
    Close(DocId),
    /// The "File" button: opens or closes the menu.
    Menu,
}

pub fn view(ws: &Workspace) -> Element<'_, Msg> {
    let active = ws.active_id();
    let tabs = ws.labels().into_iter().map(|(id, label)| {
        let modified = ws.get(id).is_some_and(|d| d.is_modified());
        let is_active = id == active;
        let label = if modified {
            format!("{label} ●")
        } else {
            label
        };
        let close = button(text("×").size(13))
            .padding([0, 4])
            .style(button::text)
            .on_press(Msg::Close(id));
        let content = row![text(label).size(13), close]
            .spacing(6)
            .align_y(iced::Alignment::Center);
        let tab = container(content)
            .padding([4, 10])
            .style(move |theme: &Theme| tab_style(theme, is_active));
        mouse_area(tab)
            .on_press(Msg::Activate(id))
            .on_middle_press(Msg::Close(id))
            .into()
    });
    let bar = scrollable(row(tabs).spacing(1))
        .direction(scrollable::Direction::Horizontal(
            scrollable::Scrollbar::new().width(2).scroller_width(2),
        ))
        .width(Length::Fill);
    let menu = button(text("File").size(13))
        .padding([4, 10])
        .style(button::text)
        .on_press(Msg::Menu);
    container(row![menu, bar].align_y(iced::Alignment::Center))
        .width(Length::Fill)
        .style(|theme: &Theme| {
            container::background(theme.extended_palette().background.weakest.color)
        })
        .into()
}

fn tab_style(theme: &Theme, is_active: bool) -> container::Style {
    let palette = theme.extended_palette();
    let (bg, fg) = if is_active {
        (palette.background.base.color, palette.background.base.text)
    } else {
        (
            palette.background.weak.color,
            palette.background.strong.text,
        )
    };
    container::background(bg).color(fg)
}
