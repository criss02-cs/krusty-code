//! Barra delle tab di un pannello: una per documento, con `●` per le modifiche non salvate.

use editor_core::{DocId, Document, PaneId, Workspace};
use iced::widget::{button, container, mouse_area, row, scrollable, text};
use iced::{Element, Length};

use crate::git::Git;
use crate::theme::{AppTheme, color};

#[derive(Debug, Clone, Copy)]
pub enum Msg {
    Activate(DocId),
    Close(DocId),
    /// The "File" button: opens or closes the menu.
    Menu,
}

/// The tabs of `pane`. With several panes only the `focused` one has its
/// active tab in full color; only the first has the `menu`.
pub fn view<'a>(
    ws: &'a Workspace,
    pane: PaneId,
    focused: bool,
    menu: bool,
    git: &Git,
    theme: &AppTheme,
) -> Element<'a, Msg> {
    let ui = theme.ui;
    let active = ws.active_in(pane);
    let tabs = ws.labels(pane).into_iter().map(|(id, label)| {
        let modified = ws.get(id).is_some_and(|d| d.is_modified());
        // Deleted on disk (file watcher): still open, marked.
        let deleted = ws.get(id).is_some_and(Document::is_deleted);
        let is_active = Some(id) == active;
        let label = match (deleted, modified) {
            (true, _) => format!("{label} (eliminato){}", if modified { " ●" } else { "" }),
            (false, true) => format!("{label} ●"),
            (false, false) => label,
        };
        let path = ws.get(id).and_then(|d| d.buffer().path());
        let fg = if deleted {
            Some(color(theme.diagnostics.error))
        } else {
            path.and_then(|p| git.color(p, theme))
        };
        let label = text(label).size(13).color_maybe(fg);
        let close = button(text("×").size(13))
            .padding([0, 4])
            .style(button::text)
            .on_press(Msg::Close(id));
        let content = row![label, close]
            .spacing(6)
            .align_y(iced::Alignment::Center);
        let tab = container(content).padding([4, 10]).style(move |_| {
            let (bg, fg) = match (is_active, focused) {
                (true, true) => (ui.tab_active, ui.foreground),
                (true, false) => (ui.tab_active, ui.muted),
                (false, _) => (ui.tab_inactive, ui.muted),
            };
            container::background(color(bg)).color(color(fg))
        });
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
    let menu = menu.then(|| {
        button(text("File").size(13))
            .padding([4, 10])
            .style(button::text)
            .on_press(Msg::Menu)
    });
    container(row![menu, bar].align_y(iced::Alignment::Center))
        .width(Length::Fill)
        .style(move |_| container::background(color(ui.tab_bar)).color(color(ui.foreground)))
        .into()
}
