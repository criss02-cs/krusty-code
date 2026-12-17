//! La finestra senza decorazioni di sistema: la barra del titolo (logo,
//! progetto, branch, ricerca, pannelli, controlli), il trascinamento e il
//! ridimensionamento dai bordi.
//!
//! Su macOS la finestra resta "titled" con la barra trasparente e i pulsanti
//! nativi nascosti (`mac_window.rs`): winit non sa ridimensionare una finestra
//! senza bordi, e così angoli e ombra sono quelli di sistema.

use std::path::Path;

use iced::widget::{button, column, container, mouse_area, row, space};
use iced::window::{self, Direction};
use iced::{Alignment, Border, Element, Length, Size, Task, mouse};

use crate::commands::Cmd;
use crate::theme::color;
use crate::ui::{self, GAP, GRID, Icon, PillTone};
use crate::{App, Message, menu};

pub const HEIGHT: f32 = 48.0;
/// The invisible handles on the edges, inside the space around the panes.
const EDGE: f32 = 6.0;
/// What is left and right of the omnibar's button takes about this much.
const SIDES: f32 = 330.0;
/// From this width the name of the app is shown too. The left half is
/// shorter on macOS, where the window's buttons are on the left: with the
/// name the branch was cut.
const NAME_FROM: f32 = if MAC { 1440.0 } else { 1280.0 };
const MAC: bool = cfg!(target_os = "macos");

#[derive(Debug, Clone)]
pub enum Msg {
    /// The window, as it opens and whenever its size changes.
    Resized(window::Id, Size),
    Maximized(bool),
    Drag,
    DragEdge(Direction),
    Minimize,
    ToggleMaximize,
}

#[derive(Debug, Default)]
pub struct State {
    id: Option<window::Id>,
    size: Size,
    maximized: bool,
}

impl State {
    pub fn size(&self) -> Size {
        self.size
    }
}

pub fn settings() -> window::Settings {
    let settings = window::Settings {
        size: Size::new(1280.0, 800.0),
        min_size: Some(Size::new(640.0, 400.0)),
        ..window::Settings::default()
    };
    #[cfg(target_os = "macos")]
    let settings = window::Settings {
        platform_specific: window::settings::PlatformSpecific {
            title_hidden: true,
            titlebar_transparent: true,
            fullsize_content_view: true,
        },
        ..settings
    };
    #[cfg(windows)]
    let settings = window::Settings {
        decorations: false,
        platform_specific: window::settings::PlatformSpecific {
            undecorated_shadow: true,
            corner_preference: window::settings::platform::CornerPreference::Round,
            ..Default::default()
        },
        ..settings
    };
    #[cfg(not(any(windows, target_os = "macos")))]
    let settings = window::Settings {
        decorations: false,
        ..settings
    };
    settings
}

impl App {
    pub(crate) fn window_message(&mut self, msg: Msg) -> Task<Message> {
        if let Msg::Resized(id, size) = msg {
            self.window.id = Some(id);
            self.window.size = size;
            return window::is_maximized(id).map(|on| Message::Window(Msg::Maximized(on)));
        }
        let Some(id) = self.window.id else {
            return Task::none();
        };
        match msg {
            Msg::Resized(..) => Task::none(),
            Msg::Maximized(on) => {
                self.window.maximized = on;
                Task::none()
            }
            Msg::Drag => window::drag(id),
            Msg::DragEdge(direction) => window::drag_resize(id, direction),
            Msg::Minimize => window::minimize(id, true),
            Msg::ToggleMaximize => window::toggle_maximize(id),
        }
    }

    pub(crate) fn title_bar(&self) -> Element<'_, Message> {
        let theme = &self.theme;
        let ui = theme.ui;
        let width = self.window.size.width;
        let max = match width {
            ..1440.0 => 12,
            ..1600.0 => 14,
            _ => 28,
        };
        let narrow = width < 2.0 * SIDES + 200.0;

        let mark = container(ui::icon(Icon::Logo, 20.0, color(ui.on_accent)))
            .center(24)
            .style(move |_| container::Style {
                background: Some(color(ui.accent).into()),
                border: Border::default().rounded(6),
                ..container::Style::default()
            });
        let logo = button(mark)
            .padding(GRID)
            .style(move |_, status| {
                let hot = matches!(status, button::Status::Hovered | button::Status::Pressed);
                button::Style {
                    background: hot.then(|| color(ui.tab_active).into()),
                    border: Border::default().rounded(ui::RADIUS),
                    ..button::Style::default()
                }
            })
            .on_press(Message::OpenMenu(menu::Which::App));
        let project = self
            .ws
            .root()
            .and_then(Path::file_name)
            .map_or_else(|| "Nessuna cartella".into(), |n| n.to_string_lossy());
        let project = ui::pill(
            row![
                ui::small(shorten(&project, max))
                    .font(ui::MEDIUM)
                    .color(color(ui.foreground)),
                ui::icon(Icon::ChevronDown, 12.0, color(ui.muted)),
            ]
            .spacing(GRID)
            .align_y(Alignment::Center),
            PillTone::Normal,
            Some(Message::OpenMenu(menu::Which::Project)),
            theme,
        );
        let branch = self.git.branch().filter(|_| !narrow).map(|branch| {
            ui::pill(
                row![
                    ui::icon(Icon::Branch, 12.0, color(ui.muted)),
                    ui::small(shorten(&branch, max)),
                ]
                .spacing(1.5 * GRID)
                .align_y(Alignment::Center),
                PillTone::Normal,
                Some(Message::Menu(menu::Msg::Pick(Cmd::SwitchBranch))),
                theme,
            )
        });
        let name = (width >= NAME_FROM).then(|| {
            ui::label("Krusty Code")
                .size(ui::TITLE)
                .font(ui::SEMIBOLD)
                .color(color(ui.foreground))
        });
        let left = row![
            MAC.then(|| self.window_controls()),
            logo,
            name,
            project,
            branch
        ]
        .spacing(GAP)
        .align_y(Alignment::Center);

        let toggle = |icon, on, cmd| {
            let button =
                ui::icon_button(icon, on, theme).on_press(Message::Menu(menu::Msg::Pick(cmd)));
            let label = crate::commands::info(cmd).label;
            let keys = self.keymap.shortcut_text(cmd);
            let words = if keys.is_empty() {
                label.to_owned()
            } else {
                format!("{label}  {keys}")
            };
            ui::tip(
                button,
                words,
                iced::widget::tooltip::Position::Bottom,
                theme,
            )
        };
        let many = self.panes.many();
        let right = row![
            toggle(Icon::PanelLeft, self.sidebar.visible, Cmd::ToggleSidebar),
            toggle(Icon::Split, many, Cmd::ToggleSplit),
            toggle(
                Icon::PanelBottom,
                self.terminals.visible,
                Cmd::ToggleTerminal
            ),
            (!MAC).then(|| ui::vertical_divider(16.0, theme)),
            (!MAC).then(|| self.window_controls()),
        ]
        .spacing(GRID)
        .align_y(Alignment::Center);

        let bar = row![
            container(left).width(Length::Fill).clip(true),
            self.omnibar_button((width - 2.0 * SIDES).clamp(180.0, 460.0)),
            container(right).width(Length::Fill).align_x(Alignment::End),
        ]
        .spacing(GAP)
        .padding([0.0, 1.5 * GAP])
        .height(HEIGHT)
        .align_y(Alignment::Center);
        mouse_area(bar)
            .on_press(Message::Window(Msg::Drag))
            .on_double_click(Message::Window(Msg::ToggleMaximize))
            .into()
    }

    fn omnibar_button(&self, width: f32) -> Element<'_, Message> {
        let ui = self.theme.ui;
        let keys = self.keymap.shortcut_text(Cmd::Omnibar);
        let content = row![
            ui::icon(Icon::Search, 14.0, color(ui.muted)),
            container(ui::label("Cerca file, comandi, simboli…"))
                .width(Length::Fill)
                .clip(true),
            (!keys.is_empty()).then(|| ui::kbd(&keys, &self.theme)),
        ]
        .spacing(2.5 * GRID)
        .align_y(Alignment::Center);
        button(container(content).center_y(Length::Fill))
            .width(width)
            .height(32)
            .padding(iced::Padding::ZERO.left(3.0 * GRID).right(1.5 * GRID))
            .style(move |_, status| {
                let hot = matches!(status, button::Status::Hovered | button::Status::Pressed);
                button::Style {
                    background: Some(color(if hot { ui.popup } else { ui.background }).into()),
                    text_color: color(ui.muted),
                    border: Border {
                        color: color(if hot { ui.popup_border } else { ui.border }),
                        width: 1.0,
                        radius: 10.0.into(),
                    },
                    ..button::Style::default()
                }
            })
            .on_press(Message::Menu(menu::Msg::Pick(Cmd::Omnibar)))
            .into()
    }

    /// Minimize, maximize and close; on macOS close comes first.
    fn window_controls(&self) -> Element<'_, Message> {
        let theme = &self.theme;
        let maximize = if self.window.maximized {
            Icon::Restore
        } else {
            Icon::Maximize
        };
        let minimize = control(Icon::Minimize, Message::Window(Msg::Minimize), false, theme);
        let maximize = control(maximize, Message::Window(Msg::ToggleMaximize), false, theme);
        let close = control(Icon::Close, Message::CloseWindow, true, theme);
        if MAC {
            row![close, minimize, maximize]
        } else {
            row![minimize, maximize, close]
        }
        .into()
    }

    /// Over everything: the handles on the edges (macOS has its own).
    pub(crate) fn resize_edges(&self) -> Element<'_, Message> {
        if MAC || self.window.maximized || self.window.id.is_none() {
            return space().into();
        }
        use mouse::Interaction as I;
        let edge = |direction, width: Length, height: Length, interaction| {
            mouse_area(space().width(width).height(height))
                .on_press(Message::Window(Msg::DragEdge(direction)))
                .interaction(interaction)
        };
        let thin = Length::Fixed(EDGE);
        let corner = Length::Fixed(2.0 * EDGE);
        column![
            row![
                edge(
                    Direction::NorthWest,
                    corner,
                    thin,
                    I::ResizingDiagonallyDown
                ),
                edge(Direction::North, Length::Fill, thin, I::ResizingVertically),
                edge(Direction::NorthEast, corner, thin, I::ResizingDiagonallyUp),
            ],
            row![
                edge(Direction::West, thin, Length::Fill, I::ResizingHorizontally),
                space().width(Length::Fill),
                edge(Direction::East, thin, Length::Fill, I::ResizingHorizontally),
            ]
            .height(Length::Fill),
            row![
                edge(Direction::SouthWest, corner, thin, I::ResizingDiagonallyUp),
                edge(Direction::South, Length::Fill, thin, I::ResizingVertically),
                edge(
                    Direction::SouthEast,
                    corner,
                    thin,
                    I::ResizingDiagonallyDown
                ),
            ],
        ]
        .into()
    }
}

/// A button of the window; the one that closes turns red.
fn control(
    which: Icon,
    message: Message,
    closes: bool,
    theme: &crate::theme::AppTheme,
) -> Element<'static, Message> {
    let ui = theme.ui;
    let error = color(theme.diagnostics.error);
    let glyph = ui::icon(which, 14.0, color(ui.muted));
    button(container(glyph).center(Length::Fill))
        .width(32)
        .height(32)
        .padding(0)
        .style(move |_, status| {
            let hot = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let bg = if closes {
                // The gray icon stays readable on a veil, not on the solid red.
                error.scale_alpha(0.3)
            } else {
                color(ui.tab_active)
            };
            button::Style {
                background: hot.then(|| bg.into()),
                border: Border::default().rounded(ui::RADIUS),
                ..button::Style::default()
            }
        })
        .on_press(message)
        .into()
}

fn shorten(name: &str, max: usize) -> String {
    match name.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &name[..at]),
        None => name.to_owned(),
    }
}
