//! Barra delle tab di un pannello: una pill per documento. Il punto delle
//! modifiche non salvate lascia il posto alla × sotto il mouse.

use std::path::Path;

use editor_core::{DocId, Document, PaneId, Workspace};
use iced::widget::{Id, container, hover, mouse_area, row, scrollable, space, stack};
use iced::{Alignment, Element, Length, Padding, mouse};

use crate::preview::Show;
use crate::theme::{AppTheme, color};
use crate::ui::{self, GRID, Icon};

#[derive(Debug, Clone, Copy)]
pub enum Msg {
    Activate(DocId),
    Close(DocId),
    /// While a tab is dragged: the mouse is over this one, or left it.
    Over(DocId),
    Left(DocId),
    /// What can be done with the pane.
    Menu,
    /// The text or the preview of a Markdown document.
    Show(Show),
}

pub const HEIGHT: f32 = 44.0;

/// Where a dragged tab would go: on a side of the tab under the mouse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Drop {
    pub on: DocId,
    pub after: bool,
}

/// What [`crate::panes`] scrolls: the bar of `pane` and its active tab.
pub fn bar_id(pane: PaneId) -> Id {
    Id::from(format!("tabs-{pane:?}"))
}

pub fn active_id(pane: PaneId) -> Id {
    Id::from(format!("active-tab-{pane:?}"))
}

/// The tabs of `pane`. With several panes only the `focused` one has the
/// rust line under its active tab. `preview`: the active document is Markdown,
/// shown that way (a choice on the right, as in VS Code). `dragging`: a tab is
/// dragged, maybe over one of these.
pub fn view<'a>(
    ws: &'a Workspace,
    pane: PaneId,
    focused: bool,
    blank: bool,
    preview: Option<Show>,
    dragging: Option<Option<Drop>>,
    theme: &AppTheme,
) -> Element<'a, Msg> {
    let active = ws.active_in(pane);
    let labels = if blank { Vec::new() } else { ws.labels(pane) };
    let tabs = labels.into_iter().map(|(id, label)| {
        let tab = tab(id, &label, ws.get(id), Some(id) == active, focused, theme);
        let line = |side| {
            let accent = color(theme.ui.accent);
            let line = container(space().width(2).height(6.0 * GRID))
                .style(move |_| container::background(accent));
            container(line)
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(side)
                .align_y(Alignment::Center)
        };
        let mark: Element<'a, Msg> = match dragging.flatten().filter(|d| d.on == id) {
            Some(drop) if drop.after => line(Alignment::End).into(),
            Some(_) => line(Alignment::Start).into(),
            None => space().into(),
        };
        let mut area = mouse_area(stack![tab, mark])
            .on_press(Msg::Activate(id))
            .on_middle_press(Msg::Close(id))
            .interaction(mouse::Interaction::Pointer);
        if dragging.is_some() {
            area = area.on_enter(Msg::Over(id)).on_exit(Msg::Left(id));
        }
        let area = container(area);
        let area: Element<'a, Msg> = if Some(id) == active {
            area.id(active_id(pane)).into()
        } else {
            area.into()
        };
        area
    });
    let bar = scrollable(
        row(tabs)
            .spacing(GRID)
            .height(HEIGHT)
            .align_y(Alignment::Center),
    )
    .direction(scrollable::Direction::Horizontal(
        scrollable::Scrollbar::new().width(2).scroller_width(2),
    ))
    .id(bar_id(pane))
    .style(ui::scroll_style(theme.ui))
    .width(Length::Fill);
    row![
        bar,
        preview.map(|shown| show_choice(shown, theme)),
        ui::small_icon_button(Icon::More, false, theme).on_press(Msg::Menu),
    ]
    .spacing(2.0 * GRID)
    .padding([0.0, 2.0 * GRID])
    .height(HEIGHT)
    .align_y(Alignment::Center)
    .into()
}

/// Text, both, preview.
fn show_choice<'a>(shown: Show, theme: &AppTheme) -> Element<'a, Msg> {
    let ui = theme.ui;
    let segment = |which: Icon, words: &'static str, show: Show| {
        let tint = if shown == show {
            ui.foreground
        } else {
            ui.muted
        };
        let glyph = ui::icon(which, 14.0, color(tint));
        let content = ui::tip(glyph, words, iced::widget::tooltip::Position::Bottom, theme);
        (content, shown == show, Msg::Show(show))
    };
    let segments = [
        segment(Icon::Code, t!("Text"), Show::Text),
        segment(Icon::Split, t!("Text and preview"), Show::Side),
        segment(Icon::Eye, t!("Preview"), Show::Only),
    ];
    container(ui::segmented(segments, theme))
        .width(3.0 * 8.0 * GRID)
        .into()
}

fn tab<'a>(
    id: DocId,
    label: &str,
    doc: Option<&Document>,
    active: bool,
    focused: bool,
    theme: &AppTheme,
) -> Element<'a, Msg> {
    let ui = theme.ui;
    let modified = doc.is_some_and(Document::is_modified);
    // Deleted on disk (file watcher): still open, marked.
    let deleted = doc.is_some_and(Document::is_deleted);
    // An old text of a file has the file's icon; no file, the generic one.
    let path = doc.map(Document::buffer).and_then(|buffer| {
        let version = buffer.version_of().map(|(path, _)| path);
        buffer.path().or(version)
    });
    let icon = ui::file_mark(path.unwrap_or(Path::new("")), theme);
    // Two files with the same name: the folder after it.
    let (dir, name) = label.rsplit_once('/').unwrap_or(("", label));
    let name = ui::label(name.to_owned()).font(ui::MEDIUM);
    let name = if deleted {
        name.color(color(theme.diagnostics.error))
    } else {
        name
    };
    let mark: Element<'a, Msg> = if modified {
        ui::dot(7.0, color(ui.accent_bright))
    } else {
        space().into()
    };
    let content = row![
        icon,
        name,
        (!dir.is_empty()).then(|| ui::label(dir.to_owned()).color(color(ui.muted))),
        deleted.then(|| ui::small(t!("(deleted)")).color(color(theme.diagnostics.error))),
        container(mark).center(if modified { 16.0 } else { 2.0 * GRID }),
    ]
    .spacing(1.5 * GRID)
    .align_y(Alignment::Center);
    // The × covers the dot: same place, same background.
    let cover = if active { ui.tab_active } else { ui.panel };
    let close =
        container(ui::small_icon_button(Icon::Close, false, theme).on_press(Msg::Close(id)))
            .style(move |_| container::background(color(cover)));
    let close = container(close)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding::ZERO.right(2.0 * GRID))
        .align_x(Alignment::End)
        .align_y(Alignment::Center);
    hover(ui::tab(content, active, focused, theme), close)
}
