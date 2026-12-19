//! Barra delle tab di un pannello: una pill per documento. Il punto delle
//! modifiche non salvate lascia il posto alla × sotto il mouse.

use editor_core::{DocId, Document, PaneId, Workspace};
use iced::widget::{container, hover, mouse_area, row, scrollable, space};
use iced::{Alignment, Element, Length, Padding, mouse};

use crate::preview::Show;
use crate::theme::{AppTheme, color};
use crate::ui::{self, GRID, Icon};

#[derive(Debug, Clone, Copy)]
pub enum Msg {
    Activate(DocId),
    Close(DocId),
    /// What can be done with the pane.
    Menu,
    /// The text or the preview of a Markdown document.
    Show(Show),
}

pub const HEIGHT: f32 = 44.0;

/// The tabs of `pane`. With several panes only the `focused` one has the
/// rust line under its active tab. `preview`: the active document is Markdown,
/// shown that way (a choice on the right, as in VS Code).
pub fn view<'a>(
    ws: &'a Workspace,
    pane: PaneId,
    focused: bool,
    blank: bool,
    preview: Option<Show>,
    theme: &AppTheme,
) -> Element<'a, Msg> {
    let active = ws.active_in(pane);
    let labels = if blank { Vec::new() } else { ws.labels(pane) };
    let tabs = labels.into_iter().map(|(id, label)| {
        let doc = ws.get(id);
        tab(
            id,
            &label,
            Some(id) == active,
            focused,
            doc.is_some_and(Document::is_modified),
            // Deleted on disk (file watcher): still open, marked.
            doc.is_some_and(Document::is_deleted),
            theme,
        )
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
        segment(Icon::Code, "Testo", Show::Text),
        segment(Icon::Split, "Testo e anteprima", Show::Side),
        segment(Icon::Eye, "Anteprima", Show::Only),
    ];
    container(ui::segmented(segments, theme))
        .width(3.0 * 8.0 * GRID)
        .into()
}

fn tab<'a>(
    id: DocId,
    label: &str,
    active: bool,
    focused: bool,
    modified: bool,
    deleted: bool,
    theme: &AppTheme,
) -> Element<'a, Msg> {
    let ui = theme.ui;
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
        name,
        (!dir.is_empty()).then(|| ui::label(dir.to_owned()).color(color(ui.muted))),
        deleted.then(|| ui::small("(eliminato)").color(color(theme.diagnostics.error))),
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
    mouse_area(hover(ui::tab(content, active, focused, theme), close))
        .on_press(Msg::Activate(id))
        .on_middle_press(Msg::Close(id))
        .interaction(mouse::Interaction::Pointer)
        .into()
}
