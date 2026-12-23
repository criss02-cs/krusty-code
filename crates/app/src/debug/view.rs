//! La tab "Debug" del pannello in basso: comandi nella barra, poi stack e
//! breakpoint, variabili, console.

use iced::widget::{Column, column, container, mouse_area, row, scrollable, text, tooltip};
use iced::{Alignment, Color, Element, Length, Padding, mouse};

use super::{Line, Msg, Source, State};
use crate::commands::Cmd;
use crate::theme::color;
use crate::ui::{self, GRID, Icon, RowState};
use crate::{App, Message};

/// Rows built at most: a list builds them all.
const MAX_ROWS: usize = 1000;
/// Lines of the console built at most, the last ones.
const MAX_LINES: usize = 500;

pub(super) const INPUT_ID: iced::widget::Id = iced::widget::Id::new("debug-input");

type Part<'a> = Element<'a, Message>;

impl App {
    /// The tab, in the bar of the panel.
    pub(crate) fn debug_tab(&self, active: bool) -> Part<'_> {
        let theme = &self.theme;
        let d = theme.diagnostics;
        let dot = self.debug.running.as_ref().map(|r| {
            let tint = if r.state == State::Stopped {
                d.warning
            } else {
                d.success
            };
            ui::dot(7.0, color(tint))
        });
        let label = row![dot, ui::label("Debug").font(ui::MEDIUM)]
            .spacing(1.5 * GRID)
            .align_y(Alignment::Center);
        mouse_area(ui::tab(label, active, false, theme))
            .on_press(Message::Debug(Msg::Show))
            .interaction(mouse::Interaction::Pointer)
            .into()
    }

    /// The commands, on the right of the bar.
    pub(crate) fn debug_bar(&self) -> Part<'_> {
        let theme = &self.theme;
        let running = self.debug.running.as_ref();
        let button = |icon, words: &str, cmd| {
            let keys = self.keymap.shortcut_text(cmd);
            let words = if keys.is_empty() {
                words.to_owned()
            } else {
                format!("{words} ({keys})")
            };
            let button =
                ui::small_icon_button(icon, false, theme).on_press(Message::Debug(Msg::Run(cmd)));
            ui::tip(button, words, tooltip::Position::Top, theme)
        };
        let state = running.map(|r| {
            let words = format!("{} · {}", r.name, r.state_text());
            ui::small(words).color(color(theme.ui.muted))
        });
        let mut bar = row![container(state).padding(Padding::ZERO.right(GRID))]
            .spacing(0.5 * GRID)
            .align_y(Alignment::Center);
        match running.map(|r| r.state) {
            None => {
                bar = bar
                    .push(button(Icon::Play, t!("Start"), Cmd::DebugStart))
                    .push(button(
                        Icon::More,
                        t!("Choose what to start"),
                        Cmd::DebugSelect,
                    ));
            }
            Some(state) => {
                if state == State::Stopped {
                    bar = bar
                        .push(button(Icon::Play, t!("Continue"), Cmd::DebugStart))
                        .push(button(Icon::StepOver, t!("Step over"), Cmd::StepOver))
                        .push(button(Icon::StepInto, t!("Step into"), Cmd::StepInto))
                        .push(button(Icon::StepOut, t!("Step out"), Cmd::StepOut));
                } else if state == State::Running {
                    bar = bar.push(button(Icon::Pause, t!("Pause"), Cmd::DebugPause));
                }
                bar = bar
                    .push(button(Icon::Reset, t!("Restart"), Cmd::DebugRestart))
                    .push(button(Icon::Maximize, t!("Stop"), Cmd::DebugStop));
            }
        }
        bar.into()
    }

    pub(crate) fn debug_view(&self) -> Part<'_> {
        let line = color(self.theme.ui.border);
        let divider = || {
            container(iced::widget::space().width(1).height(Length::Fill))
                .style(move |_| container::background(line))
        };
        row![
            container(self.stack_column()).width(Length::FillPortion(3)),
            divider(),
            container(self.variables_column()).width(Length::FillPortion(4)),
            divider(),
            container(self.console_column()).width(Length::FillPortion(5)),
        ]
        .into()
    }

    fn hint<'a>(&self, words: &'a str) -> Part<'a> {
        container(ui::small(words).color(color(self.theme.ui.muted)))
            .padding([GRID, 2.0 * GRID])
            .into()
    }

    /// Frames, threads (if more than one), breakpoints.
    fn stack_column(&self) -> Part<'_> {
        let theme = &self.theme;
        let muted = color(theme.ui.muted);
        let mut list = Column::new();
        let running = self.debug.running.as_ref();
        let stop = running.and_then(|r| r.stop.as_ref().map(|s| (r, s)));
        if let Some((running, stop)) = stop {
            list = list.push(self.debug_title(t!("Stack")));
            for (i, frame) in stop.frames.iter().enumerate() {
                let place = frame.path().and_then(|p| p.file_name());
                let place = place.map(|n| format!("{}:{}", n.to_string_lossy(), frame.line));
                let tint = if place.is_some() {
                    color(theme.ui.foreground)
                } else {
                    muted
                };
                let content = row![
                    clipped(ui::label(frame.name.as_str()).color(tint)),
                    place.map(|p| ui::small(p).color(muted)),
                ]
                .spacing(1.5 * GRID)
                .align_y(Alignment::Center);
                let row = ui::list_row(content, chosen(i == running.frame), theme);
                list = list.push(row.on_press(Message::Debug(Msg::Frame(i))));
            }
            if stop.threads.len() > 1 {
                list = list.push(self.debug_title(t!("Threads")));
                for thread in stop.threads.iter().take(MAX_ROWS) {
                    let state = chosen(thread.id == stop.thread);
                    let row = ui::list_row(ui::label(thread.name.as_str()), state, theme);
                    list = list.push(row.on_press(Message::Debug(Msg::Thread(thread.id))));
                }
            }
        }
        list = list.push(self.debug_title(t!("Breakpoints")));
        if self.debug.breakpoints.is_empty() {
            list = list.push(self.hint(t!("Click next to a line number to add one")));
        }
        for (path, b) in self
            .debug
            .breakpoints
            .files()
            .flat_map(|(path, list)| list.iter().map(move |b| (path, b)))
            .take(MAX_ROWS)
        {
            let (tint, name) = if b.refused.is_some() {
                (muted, muted)
            } else {
                (color(theme.diagnostics.error), color(theme.ui.foreground))
            };
            let place = format!("{}:{}", self.label(path), b.line + 1);
            let remove = Msg::RemoveBreakpoint(path.clone(), b.line);
            let content = row![
                ui::dot(8.0, tint),
                clipped(ui::label(place).color(name)),
                ui::small_icon_button(Icon::Close, false, theme).on_press(Message::Debug(remove)),
            ]
            .spacing(1.5 * GRID)
            .align_y(Alignment::Center);
            let open = Msg::OpenBreakpoint(path.clone(), b.line);
            let row = ui::list_row(content, RowState::Normal, theme);
            let row = row.on_press(Message::Debug(open));
            list = list.push(match b.refused.as_deref().filter(|why| !why.is_empty()) {
                Some(why) => ui::tip(row, why, tooltip::Position::Top, theme),
                None => row.into(),
            });
        }
        scroll(list)
    }

    fn variables_column(&self) -> Part<'_> {
        let theme = &self.theme;
        let muted = color(theme.ui.muted);
        let mut list = column![self.debug_title(t!("Variables"))];
        let rows = self.debug.variables.rows();
        if rows.is_empty() {
            let running = self.debug.running.is_some();
            let words = if running {
                t!("They appear when the program is paused")
            } else {
                t!("F5 starts the program and stops at breakpoints")
            };
            list = list.push(self.hint(words));
        }
        let more = rows.len() > MAX_ROWS;
        for (depth, node, open) in rows.into_iter().take(MAX_ROWS) {
            let arrow: Part<'_> = if node.reference == 0 {
                iced::widget::space().width(12).into()
            } else {
                let which = if open {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                };
                ui::icon(which, 12.0, muted).into()
            };
            let name = ui::label(node.name.as_str());
            let content = if depth == 0 {
                row![arrow, name.color(color(theme.ui.secondary))]
            } else {
                let value = node.value.lines().next().unwrap_or_default();
                row![
                    arrow,
                    name.font(ui::MONO).color(color(theme.ui.secondary)),
                    clipped(
                        ui::label(value)
                            .font(ui::MONO)
                            .color(color(theme.ui.foreground))
                    ),
                ]
            };
            let content = content.spacing(1.5 * GRID).align_y(Alignment::Center);
            let indent = Padding::ZERO.left(3.0 * GRID * depth as f32);
            let row = ui::list_row(container(content).padding(indent), RowState::Normal, theme);
            let toggle = Msg::Toggle(node.path.clone());
            let row = row.on_press_maybe((node.reference != 0).then_some(Message::Debug(toggle)));
            list = list.push(match node.kind.as_deref().filter(|k| !k.is_empty()) {
                Some(kind) => ui::tip(row, kind, tooltip::Position::Top, theme),
                None => row.into(),
            });
        }
        if more {
            list = list.push(self.hint(t!("Other variables not shown")));
        }
        scroll(list)
    }

    fn console_column(&self) -> Part<'_> {
        let theme = &self.theme;
        let lines = self.debug.console.lines();
        let first = lines.len().saturating_sub(MAX_LINES);
        let lines = lines.iter().skip(first).map(|line| self.console_line(line));
        let output = Column::with_children(lines).padding([GRID, 2.0 * GRID]);
        // It follows what comes, unless one scrolls up.
        let output = scrollable(output.width(Length::Fill))
            .direction(ui::list_bar())
            .anchor_bottom()
            .height(Length::Fill);
        let copy = ui::small_icon_button(Icon::Restore, false, theme)
            .on_press(Message::Debug(Msg::CopyConsole));
        let title = row![
            self.debug_title(t!("Console")),
            iced::widget::space::horizontal(),
            ui::tip(copy, t!("Copy all"), tooltip::Position::Top, theme),
        ]
        .padding(Padding::ZERO.right(2.0 * GRID))
        .align_y(Alignment::Center);
        let stopped = self.debug.stopped().is_some();
        let input = stopped.then(|| {
            let field = ui::field(t!("An expression to evaluate"), &self.debug.input, theme)
                .id(INPUT_ID)
                .on_input(|text| Message::Debug(Msg::Input(text)))
                .on_submit(Message::Debug(Msg::Evaluate));
            container(field).padding([0.0, 2.0 * GRID])
        });
        column![title, output, input].into()
    }

    fn console_line<'a>(&self, line: &'a Line) -> Part<'a> {
        let ui = self.theme.ui;
        let tint: Color = match line.source {
            Source::Stdout => color(ui.foreground),
            Source::Stderr => color(ui.secondary),
            Source::Console => color(ui.muted),
            Source::Error => color(self.theme.diagnostics.error),
        };
        // An empty text has no height.
        let words = if line.text.is_empty() {
            " "
        } else {
            &line.text
        };
        text(words)
            .size(ui::SMALL)
            .font(ui::MONO)
            .color(tint)
            .wrapping(text::Wrapping::WordOrGlyph)
            .into()
    }

    fn debug_title<'a>(&self, words: &str) -> Part<'a> {
        container(ui::caption(words, &self.theme))
            .padding([1.5 * GRID, 2.0 * GRID])
            .into()
    }
}

fn chosen(yes: bool) -> RowState {
    if yes {
        RowState::Active
    } else {
        RowState::Normal
    }
}

fn clipped<'a>(content: impl Into<Part<'a>>) -> Part<'a> {
    container(content).width(Length::Fill).clip(true).into()
}

fn scroll<'a>(list: Column<'a, Message>) -> Part<'a> {
    scrollable(list.padding(Padding::ZERO.bottom(GRID)))
        .direction(ui::list_bar())
        .height(Length::Fill)
        .into()
}
