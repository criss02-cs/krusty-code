//! Widget del terminale: disegna un [`Frame`] e traduce tasti e mouse. Come
//! l'editor non ha logica propria: pubblica [`TermEvent`].

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use editor_terminal::{CursorShape, Frame, Key, Mods, Rgb, Size as GridSize, Span, TermMode};
use iced::advanced::graphics::text::{Raw, Renderer as _, cosmic_text as ct};
use iced::advanced::input_method::{self, InputMethod};
use iced::advanced::layout::{Layout, Limits, Node};
use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::widget::operation::Focusable;
use iced::advanced::widget::{Id, Operation, Tree, Widget, tree};
use iced::advanced::{Clipboard, Shell, mouse};
use iced::keyboard::{self, Modifiers, key::Named, key::Physical};
use iced::{Color, Element, Event, Length, Point, Rectangle, Size, Theme, window};

use super::Font;
use super::layout::{TextStyle, lock_fonts};
use crate::commands::Cmd;
use crate::keymap::{Keymap, chord};
use crate::theme::{AppTheme, color};

type Renderer = iced::Renderer;

pub const TERMINAL_ID: Id = Id::new("terminal");

const PADDING: Size = Size::new(8.0, 4.0);
const WHEEL_LINES: f32 = 3.0;

#[derive(Debug, Clone, PartialEq)]
pub enum TermEvent {
    /// The cells that fit, when they are not those of the terminal.
    Resize(GridSize),
    Focus(bool),
    Key(Key, Mods),
    Text(String),
    /// A shortcut of the terminal.
    Run(Cmd),
    /// Cells are (column, row); `right`: the right half of the cell.
    Press {
        button: u8,
        cell: (usize, usize),
        right: bool,
        clicks: usize,
        mods: Mods,
        /// With Ctrl (Cmd on macOS): opens a link, if there is one.
        open: bool,
    },
    /// The cell under the mouse with Ctrl (Cmd on macOS): is it a link?
    Hover(Option<(usize, usize)>),
    /// `beyond`: lines above (positive) or below the edge.
    Move {
        button: Option<u8>,
        cell: (usize, usize),
        right: bool,
        beyond: i32,
        mods: Mods,
    },
    Release {
        button: u8,
        cell: (usize, usize),
        mods: Mods,
    },
    Wheel {
        lines: i32,
        cell: (usize, usize),
        mods: Mods,
    },
}

pub struct TerminalView<'a, Message> {
    /// None until the shell has started.
    pub frame: Option<&'a Frame>,
    pub size: Option<GridSize>,
    /// The cells of the link under the mouse.
    pub link: &'a [Span],
    pub theme: &'a AppTheme,
    pub font: &'a Font,
    pub keymap: &'a Keymap,
    pub app_keys: &'a [Cmd],
    pub on_event: fn(TermEvent) -> Message,
}

type Text = (String, bool, bool);

/// Shaped texts by content and style (the color is given when drawing).
/// Those not used in the last two frames go: the renderer holds only
/// `Weak` references.
#[derive(Default)]
struct Cache {
    entries: HashMap<Text, (Arc<ct::Buffer>, u64)>,
    frame: u64,
}

#[derive(Default)]
struct State {
    style: Option<TextStyle>,
    cache: RefCell<Cache>,
    is_focused: bool,
    /// As last published.
    told_focus: bool,
    window_unfocused: bool,
    modifiers: Modifiers,
    pressed: Option<u8>,
    last_click: Option<mouse::Click>,
    last_cell: Option<((usize, usize), bool)>,
    /// As last published ([`TermEvent::Hover`]).
    hover: Option<(usize, usize)>,
    /// Part of a line not scrolled yet (touchpads).
    wheel: f32,
    preedit: Option<input_method::Preedit>,
}

impl Focusable for State {
    fn is_focused(&self) -> bool {
        self.is_focused
    }

    fn focus(&mut self) {
        self.is_focused = true;
    }

    fn unfocus(&mut self) {
        self.is_focused = false;
        self.preedit = None;
    }
}

/// Where the cells are.
#[derive(Clone, Copy)]
struct Grid {
    origin: Point,
    cell: Size,
}

impl Grid {
    fn new(bounds: Rectangle, style: &TextStyle) -> Self {
        Self {
            origin: Point::new(bounds.x + PADDING.width, bounds.y + PADDING.height),
            cell: Size::new(style.char_width, style.line_height),
        }
    }

    /// Cells `col..col + cells` of a row, on whole pixels: the next ones
    /// start exactly where these end.
    fn cells(&self, col: usize, row: usize, cells: usize) -> Rectangle {
        let x = |col: usize| (self.origin.x + col as f32 * self.cell.width).round();
        let y = |row: usize| (self.origin.y + row as f32 * self.cell.height).round();
        Rectangle {
            x: x(col),
            y: y(row),
            width: x(col + cells) - x(col),
            height: y(row + 1) - y(row),
        }
    }

    fn size(&self, bounds: Rectangle) -> GridSize {
        let count = |length: f32, cell: f32, least: usize| ((length / cell) as usize).max(least);
        GridSize {
            cols: count(bounds.width - 2.0 * PADDING.width, self.cell.width, 2),
            rows: count(bounds.height - 2.0 * PADDING.height, self.cell.height, 1),
            cell: (self.cell.width as u16, self.cell.height as u16),
        }
    }

    /// The cell at `p` (the closest one, outside), whether `p` is in its
    /// right half and how many lines beyond the top (bottom) edge.
    fn at(&self, p: Point, size: GridSize) -> ((usize, usize), bool, i32) {
        let x = ((p.x - self.origin.x) / self.cell.width).max(0.0);
        let y = (p.y - self.origin.y) / self.cell.height;
        let rows = size.rows as f32;
        let beyond = if y < 0.0 {
            (-y).ceil() as i32
        } else if y >= rows {
            -((y - rows).floor() as i32 + 1)
        } else {
            0
        };
        let col = x as usize;
        let cell = (
            col.min(size.cols - 1),
            (y.max(0.0) as usize).min(size.rows - 1),
        );
        (cell, col >= size.cols || x.fract() >= 0.5, beyond)
    }
}

fn mods(m: Modifiers) -> Mods {
    Mods {
        shift: m.shift(),
        ctrl: m.control(),
        alt: m.alt(),
    }
}

/// What a key sends to the shell. None: a modifier alone, or a key that
/// means nothing there (Cmd on macOS).
fn translate(
    key: &keyboard::Key,
    physical: Physical,
    m: Modifiers,
    text: Option<&str>,
) -> Option<TermEvent> {
    if m.logo() {
        return None;
    }
    if let keyboard::Key::Named(named) = key {
        let key = match named {
            Named::Enter => Key::Enter,
            Named::Tab => Key::Tab,
            Named::Backspace => Key::Backspace,
            Named::Escape => Key::Escape,
            Named::Insert => Key::Insert,
            Named::Delete => Key::Delete,
            Named::Home => Key::Home,
            Named::End => Key::End,
            Named::PageUp => Key::PageUp,
            Named::PageDown => Key::PageDown,
            Named::ArrowUp => Key::Up,
            Named::ArrowDown => Key::Down,
            Named::ArrowLeft => Key::Left,
            Named::ArrowRight => Key::Right,
            Named::F1 => Key::F(1),
            Named::F2 => Key::F(2),
            Named::F3 => Key::F(3),
            Named::F4 => Key::F(4),
            Named::F5 => Key::F(5),
            Named::F6 => Key::F(6),
            Named::F7 => Key::F(7),
            Named::F8 => Key::F(8),
            Named::F9 => Key::F(9),
            Named::F10 => Key::F(10),
            Named::F11 => Key::F(11),
            Named::F12 => Key::F(12),
            Named::Space if m.control() => Key::Char(' '),
            Named::Space => return Some(TermEvent::Text(" ".into())),
            _ => return None,
        };
        return Some(TermEvent::Key(key, mods(m)));
    }
    // The platform may give no text with Ctrl.
    let text: String = text
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    let typed = (!text.is_empty()).then_some(TermEvent::Text(text));
    let latin = || {
        key.to_latin(physical)
            .map(|c| TermEvent::Key(Key::Char(c), mods(m)))
    };
    // Ctrl+Alt with a text is AltGr on Windows. On macOS Option is how many
    // layouts type `[`, `{`, `@`: there Alt is text too.
    match (m.control(), m.alt()) {
        (true, true) => typed.or_else(latin),
        (true, false) => latin(),
        (false, true) if !cfg!(target_os = "macos") => latin(),
        _ => typed,
    }
}

impl<Message> TerminalView<'_, Message> {
    /// Publishes the cell under the mouse while Ctrl is held.
    fn hover(
        &self,
        state: &mut State,
        grid: &Grid,
        size: GridSize,
        bounds: Rectangle,
        cursor: mouse::Cursor,
        shell: &mut Shell<'_, Message>,
    ) {
        let point = cursor.position_over(bounds);
        let point = point.filter(|_| state.modifiers.command() && state.pressed.is_none());
        let cell = point.map(|p| grid.at(p, size).0);
        if state.hover != cell {
            state.hover = cell;
            shell.publish((self.on_event)(TermEvent::Hover(cell)));
        }
    }
}

impl<Message> Widget<Message, Theme, Renderer> for TerminalView<'_, Message> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn layout(&mut self, tree: &mut Tree, _renderer: &Renderer, limits: &Limits) -> Node {
        let state = tree.state.downcast_mut::<State>();
        if state.style.as_ref().is_none_or(|s| s.font != *self.font) {
            let mut style = TextStyle::new(lock_fonts().raw(), self.font);
            // Closer lines than in the editor, as terminals have.
            style.line_height = (style.font_size * 1.3).round();
            state.style = Some(style);
            state.cache.take();
        }
        Node::new(limits.max())
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        _renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let state = tree.state.downcast_mut::<State>();
        operation.focusable(Some(&TERMINAL_ID), layout.bounds(), state);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        let Some(style) = &state.style else { return };
        let grid = Grid::new(bounds, style);
        let size = grid.size(bounds);
        let font_size = style.font_size;

        match event {
            Event::Window(window::Event::RedrawRequested(_)) => {
                if self.size != Some(size) {
                    shell.publish((self.on_event)(TermEvent::Resize(size)));
                }
                let focused = state.is_focused && !state.window_unfocused;
                if state.told_focus != focused {
                    state.told_focus = focused;
                    shell.publish((self.on_event)(TermEvent::Focus(focused)));
                }
                if let (true, Some(frame)) = (focused, self.frame) {
                    let (col, row) = frame.cursor.as_ref().map_or((0, 0), |c| (c.col, c.row));
                    shell.request_input_method(&InputMethod::Enabled {
                        cursor: grid.cells(col, row, 1),
                        purpose: input_method::Purpose::Terminal,
                        preedit: state.preedit.as_ref().map(input_method::Preedit::as_ref),
                    });
                }
            }
            Event::Window(window::Event::Focused) => {
                state.window_unfocused = false;
                shell.request_redraw();
            }
            Event::Window(window::Event::Unfocused) => {
                state.window_unfocused = true;
                shell.request_redraw();
            }
            Event::InputMethod(event) if state.is_focused => {
                match event {
                    input_method::Event::Opened | input_method::Event::Closed => {
                        state.preedit = None;
                    }
                    input_method::Event::Preedit(content, selection) => {
                        state.preedit = Some(input_method::Preedit {
                            content: content.clone(),
                            selection: selection.clone(),
                            text_size: Some(font_size.into()),
                        });
                    }
                    input_method::Event::Commit(text) => {
                        state.preedit = None;
                        shell.publish((self.on_event)(TermEvent::Text(text.clone())));
                    }
                }
                shell.request_redraw();
            }
            Event::Keyboard(keyboard::Event::ModifiersChanged(m)) => {
                state.modifiers = *m;
                self.hover(state, &grid, size, bounds, cursor, shell);
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                physical_key,
                modifiers,
                text,
                ..
            }) if state.is_focused => {
                let chord = chord(key, *physical_key, *modifiers);
                let cmd = chord.and_then(|c| self.keymap.terminal_command(&c, self.app_keys));
                let event = match cmd {
                    Some(cmd) if self.app_keys.contains(&cmd) => return,
                    Some(cmd) => Some(TermEvent::Run(cmd)),
                    None => translate(key, *physical_key, *modifiers, text.as_deref()),
                };
                if let Some(event) = event {
                    shell.publish((self.on_event)(event));
                }
                // Also what means nothing here: it is not for the editor.
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonPressed(button)) => {
                let Some(point) = cursor.position_over(bounds) else {
                    if state.is_focused {
                        state.unfocus();
                        shell.request_redraw();
                    }
                    return;
                };
                let number = match button {
                    mouse::Button::Left => 0,
                    mouse::Button::Middle => 1,
                    mouse::Button::Right => 2,
                    _ => return,
                };
                let click = mouse::Click::new(point, *button, state.last_click);
                state.last_click = Some(click);
                state.is_focused = true;
                state.pressed = Some(number);
                let (cell, right, _) = grid.at(point, size);
                state.last_cell = Some((cell, right));
                shell.publish((self.on_event)(TermEvent::Press {
                    button: number,
                    cell,
                    right,
                    clicks: match click.kind() {
                        mouse::click::Kind::Single => 1,
                        mouse::click::Kind::Double => 2,
                        mouse::click::Kind::Triple => 3,
                    },
                    mods: mods(state.modifiers),
                    open: state.modifiers.command(),
                }));
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                self.hover(state, &grid, size, bounds, cursor, shell);
                // Without a button only for the programs that follow the mouse.
                let follows = self
                    .frame
                    .is_some_and(|f| f.mode.contains(TermMode::MOUSE_MOTION));
                if state.pressed.is_none() && !(follows && cursor.is_over(bounds)) {
                    return;
                }
                let (cell, right, beyond) = grid.at(*position, size);
                if state.last_cell == Some((cell, right)) && beyond == 0 {
                    return;
                }
                state.last_cell = Some((cell, right));
                shell.publish((self.on_event)(TermEvent::Move {
                    button: state.pressed,
                    cell,
                    right,
                    beyond,
                    mods: mods(state.modifiers),
                }));
            }
            Event::Mouse(mouse::Event::ButtonReleased(_)) => {
                // Wherever the mouse is: the press was here.
                if let Some(button) = state.pressed.take() {
                    let point = cursor.position().unwrap_or(grid.origin);
                    let (cell, ..) = grid.at(point, size);
                    shell.publish((self.on_event)(TermEvent::Release {
                        button,
                        cell,
                        mods: mods(state.modifiers),
                    }));
                }
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let Some(point) = cursor.position_over(bounds) else {
                    return;
                };
                state.wheel += match *delta {
                    mouse::ScrollDelta::Lines { y, .. } => y * WHEEL_LINES,
                    mouse::ScrollDelta::Pixels { y, .. } => y / grid.cell.height,
                };
                let lines = state.wheel.trunc();
                state.wheel -= lines;
                if lines != 0.0 {
                    shell.publish((self.on_event)(TermEvent::Wheel {
                        lines: lines as i32,
                        cell: grid.at(point, size).0,
                        mods: mods(state.modifiers),
                    }));
                }
                shell.capture_event();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        let reports = |f: &Frame| f.mode.intersects(TermMode::MOUSE_MODE);
        if !cursor.is_over(layout.bounds()) {
            mouse::Interaction::None
        } else if !self.link.is_empty() {
            mouse::Interaction::Pointer
        } else if self.frame.is_some_and(reports) {
            mouse::Interaction::Idle
        } else {
            mouse::Interaction::Text
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let bounds = layout.bounds();
        let background = self
            .frame
            .map_or(color(self.theme.terminal.background), |f| rgb(f.background));
        fill(renderer, bounds, background);
        let (Some(style), Some(frame)) = (&state.style, self.frame) else {
            return;
        };
        let grid = Grid::new(bounds, style);

        // While resizing the frame may still be larger than the view. A
        // layer also keeps the text inside with the software renderer.
        renderer.with_layer(bounds, |renderer| {
            for (row, line) in frame.rows.iter().enumerate() {
                for f in &line.fills {
                    fill(renderer, grid.cells(f.col, row, f.cells), rgb(f.color));
                }
            }
            let selection = color(self.theme.terminal.selection);
            for s in &frame.selection {
                fill(
                    renderer,
                    grid.cells(s.start, s.row, s.end - s.start),
                    selection,
                );
            }

            let mut fonts = lock_fonts();
            let mut cache = state.cache.borrow_mut();
            let mut text = |renderer: &mut Renderer, text: &str, flags: (bool, bool), at, color| {
                let buffer = cache.get(fonts.raw(), style, text, flags);
                renderer.fill_raw(Raw {
                    buffer: Arc::downgrade(&buffer),
                    position: at,
                    color,
                    clip_bounds: bounds,
                });
            };
            for (row, line) in frame.rows.iter().enumerate() {
                for run in &line.runs {
                    let cells = grid.cells(run.col, row, run.cells);
                    let color = rgb(run.style.color);
                    let mut chars = run.text.chars();
                    let drawn = match (chars.next(), chars.next()) {
                        (Some(c), None) => draw_box(renderer, c, cells, color),
                        _ => false,
                    };
                    if !drawn {
                        let flags = (run.style.bold, run.style.italic);
                        text(renderer, &run.text, flags, cells.position(), color);
                    }
                    let line = |y: f32| Rectangle {
                        y: cells.y + y.round(),
                        height: 1.0,
                        ..cells
                    };
                    if run.style.underline {
                        fill(renderer, line(cells.height - 2.0), color);
                    }
                    if run.style.strikeout {
                        fill(renderer, line(cells.height / 2.0), color);
                    }
                }
            }

            let link = color(self.theme.ui.link);
            for s in self.link {
                let cells = grid.cells(s.start, s.row, s.end - s.start);
                let line = Rectangle {
                    y: cells.y + cells.height - 2.0,
                    height: 1.0,
                    ..cells
                };
                fill(renderer, line, link);
            }

            if let Some(cursor) = &frame.cursor {
                let cells = grid.cells(cursor.col, cursor.row, cursor.cells);
                let ink = rgb(cursor.color);
                let focused = state.is_focused && !state.window_unfocused;
                let shape = if focused {
                    cursor.shape
                } else {
                    CursorShape::HollowBlock
                };
                // Above the text.
                renderer.with_layer(bounds, |renderer| match shape {
                    CursorShape::Block => {
                        fill(renderer, cells, ink);
                        if cursor.text != " " {
                            let at = cells.position();
                            text(renderer, &cursor.text, (false, false), at, background);
                        }
                    }
                    CursorShape::Beam => fill(
                        renderer,
                        Rectangle {
                            width: 2.0,
                            ..cells
                        },
                        ink,
                    ),
                    CursorShape::Underline => fill(
                        renderer,
                        Rectangle {
                            y: cells.y + cells.height - 2.0,
                            height: 2.0,
                            ..cells
                        },
                        ink,
                    ),
                    CursorShape::HollowBlock => renderer.fill_quad(
                        Quad {
                            bounds: cells,
                            border: iced::Border {
                                color: ink,
                                width: 1.0,
                                radius: 0.0.into(),
                            },
                            ..Quad::default()
                        },
                        Color::TRANSPARENT,
                    ),
                    CursorShape::Hidden => {}
                });
            }
            cache.end_frame();

            // Where the view is in the history, only while scrolled.
            if frame.offset > 0 {
                let rows = frame.rows.len() as f32;
                let total = rows + frame.history as f32;
                let height = (bounds.height * rows / total).max(24.0);
                let top = (frame.history - frame.offset) as f32 / frame.history as f32;
                let thumb = Rectangle {
                    x: bounds.x + bounds.width - 7.0,
                    y: bounds.y + (bounds.height - height) * top,
                    width: 5.0,
                    height,
                };
                fill(renderer, thumb, color(self.theme.ui.muted).scale_alpha(0.5));
            }
        });
    }
}

impl Cache {
    fn get(
        &mut self,
        fonts: &mut ct::FontSystem,
        style: &TextStyle,
        text: &str,
        (bold, italic): (bool, bool),
    ) -> Arc<ct::Buffer> {
        let frame = self.frame;
        let (buffer, used) = self
            .entries
            .entry((text.to_owned(), bold, italic))
            .or_insert_with(|| {
                let buffer = style.shape_styled(fonts, text, bold, italic);
                (Arc::new(buffer), frame)
            });
        *used = frame;
        buffer.clone()
    }

    fn end_frame(&mut self) {
        let keep_from = self.frame.saturating_sub(1);
        self.entries.retain(|_, (_, used)| *used >= keep_from);
        self.frame += 1;
    }
}

fn rgb(c: Rgb) -> Color {
    crate::theme::from_rgb(c.r, c.g, c.b)
}

fn fill(renderer: &mut Renderer, bounds: Rectangle, color: Color) {
    let quad = Quad {
        bounds,
        ..Quad::default()
    };
    renderer.fill_quad(quad, color);
}

/// Lines and blocks fill their cell, which is taller than the glyph of the
/// font: drawn here, the frames of full screen programs have no gaps.
/// False for any other character.
fn draw_box(renderer: &mut Renderer, c: char, cell: Rectangle, color: Color) -> bool {
    if let Some([up, right, down, left]) = line_arms(c) {
        let thin = (cell.width / 8.0).round().max(1.0);
        let middle = Point::new(
            (cell.x + (cell.width - thin) / 2.0).round(),
            (cell.y + (cell.height - thin) / 2.0).round(),
        );
        let mut arm = |weight: u8, horizontal: bool, before: bool| {
            if weight == 0 {
                return;
            }
            let thick = thin * f32::from(weight);
            // Heavier lines grow around the thin one.
            let grow = ((thick - thin) / 2.0).floor();
            let bounds = match (horizontal, before) {
                (true, true) => Rectangle {
                    y: middle.y - grow,
                    width: middle.x + thin - cell.x,
                    height: thick,
                    ..cell
                },
                (true, false) => Rectangle {
                    x: middle.x,
                    y: middle.y - grow,
                    width: cell.x + cell.width - middle.x,
                    height: thick,
                },
                (false, true) => Rectangle {
                    x: middle.x - grow,
                    width: thick,
                    height: middle.y + thin - cell.y,
                    ..cell
                },
                (false, false) => Rectangle {
                    x: middle.x - grow,
                    y: middle.y,
                    width: thick,
                    height: cell.y + cell.height - middle.y,
                },
            };
            fill(renderer, bounds, color);
        };
        arm(up, false, true);
        arm(right, true, false);
        arm(down, false, false);
        arm(left, true, true);
        return true;
    }
    let mut part = |x: f32, y: f32, width: f32, height: f32, alpha: f32| {
        let x0 = (cell.x + cell.width * x).round();
        let y0 = (cell.y + cell.height * y).round();
        let bounds = Rectangle {
            x: x0,
            y: y0,
            width: (cell.x + cell.width * (x + width)).round() - x0,
            height: (cell.y + cell.height * (y + height)).round() - y0,
        };
        fill(renderer, bounds, color.scale_alpha(alpha));
    };
    let n = c as u32;
    match c {
        '▀' => part(0.0, 0.0, 1.0, 0.5, 1.0),
        // Lower eighths, up to the full block.
        '▁'..='█' => {
            let height = (n - 0x2580) as f32 / 8.0;
            part(0.0, 1.0 - height, 1.0, height, 1.0);
        }
        // Left eighths, from seven down to one.
        '▉'..='▏' => part(0.0, 0.0, (0x2590 - n) as f32 / 8.0, 1.0, 1.0),
        '▐' => part(0.5, 0.0, 0.5, 1.0, 1.0),
        '░' | '▒' | '▓' => part(0.0, 0.0, 1.0, 1.0, (n - 0x2590) as f32 / 4.0),
        '▔' => part(0.0, 0.0, 1.0, 0.125, 1.0),
        '▕' => part(0.875, 0.0, 0.125, 1.0, 1.0),
        '▖'..='▟' => {
            // Quadrants: upper left, upper right, lower left, lower right.
            const PARTS: [u8; 10] = [2, 1, 8, 11, 9, 14, 13, 4, 6, 7];
            let quadrants = PARTS[(n - 0x2596) as usize];
            for (bit, x, y) in [(8, 0.0, 0.0), (4, 0.5, 0.0), (2, 0.0, 0.5), (1, 0.5, 0.5)] {
                if quadrants & bit != 0 {
                    part(x, y, 0.5, 0.5, 1.0);
                }
            }
        }
        _ => return false,
    }
    true
}

/// The weight (0 none, 1 light, 2 heavy) of the arms of a line character:
/// up, right, down, left. Rounded corners are drawn square.
fn line_arms(c: char) -> Option<[u8; 4]> {
    Some(match c {
        '─' => [0, 1, 0, 1],
        '━' => [0, 2, 0, 2],
        '│' => [1, 0, 1, 0],
        '┃' => [2, 0, 2, 0],
        '┌' | '╭' => [0, 1, 1, 0],
        '┐' | '╮' => [0, 0, 1, 1],
        '└' | '╰' => [1, 1, 0, 0],
        '┘' | '╯' => [1, 0, 0, 1],
        '├' => [1, 1, 1, 0],
        '┤' => [1, 0, 1, 1],
        '┬' => [0, 1, 1, 1],
        '┴' => [1, 1, 0, 1],
        '┼' => [1, 1, 1, 1],
        '┏' => [0, 2, 2, 0],
        '┓' => [0, 0, 2, 2],
        '┗' => [2, 2, 0, 0],
        '┛' => [2, 0, 0, 2],
        '┣' => [2, 2, 2, 0],
        '┫' => [2, 0, 2, 2],
        '┳' => [0, 2, 2, 2],
        '┻' => [2, 2, 0, 2],
        '╋' => [2, 2, 2, 2],
        '╴' => [0, 0, 0, 1],
        '╵' => [1, 0, 0, 0],
        '╶' => [0, 1, 0, 0],
        '╷' => [0, 0, 1, 0],
        _ => return None,
    })
}

impl<'a, Message: 'a> From<TerminalView<'a, Message>> for Element<'a, Message> {
    fn from(view: TerminalView<'a, Message>) -> Self {
        Element::new(view)
    }
}

#[cfg(test)]
mod tests {
    use iced::keyboard::key::NativeCode;

    use super::*;

    #[test]
    fn keys_for_the_shell() {
        let no_code = Physical::Unidentified(NativeCode::Unidentified);
        let key =
            |c: &str, m, text| translate(&keyboard::Key::Character(c.into()), no_code, m, text);
        let text = |t: &str| Some(TermEvent::Text(t.into()));
        assert_eq!(key("a", Modifiers::empty(), Some("a")), text("a"));
        assert_eq!(key("è", Modifiers::empty(), Some("è")), text("è"));
        let ctrl = Mods {
            ctrl: true,
            ..Mods::default()
        };
        for text in [Some("\u{3}"), None] {
            assert_eq!(
                key("c", Modifiers::CTRL, text),
                Some(TermEvent::Key(Key::Char('c'), ctrl))
            );
        }
        // AltGr on Windows, Option on macOS: what the layout types.
        assert_eq!(
            key("ò", Modifiers::CTRL | Modifiers::ALT, Some("@")),
            text("@")
        );
        assert_eq!(key("q", Modifiers::LOGO, Some("q")), None);
        let named = |n| translate(&keyboard::Key::Named(n), no_code, Modifiers::CTRL, None);
        assert_eq!(
            named(Named::ArrowLeft),
            Some(TermEvent::Key(Key::Left, ctrl))
        );
        assert_eq!(
            named(Named::Space),
            Some(TermEvent::Key(Key::Char(' '), ctrl))
        );
        assert_eq!(named(Named::Shift), None);
    }

    #[test]
    fn cells_under_the_mouse() {
        let grid = Grid {
            origin: Point::new(10.0, 10.0),
            cell: Size::new(8.0, 20.0),
        };
        let size = GridSize {
            cols: 80,
            rows: 5,
            cell: (8, 20),
        };
        assert_eq!(grid.at(Point::new(27.0, 31.0), size), ((2, 1), false, 0));
        assert_eq!(grid.at(Point::new(32.0, 31.0), size), ((2, 1), true, 0));
        assert_eq!(grid.at(Point::new(0.0, 5.0), size), ((0, 0), false, 1));
        assert_eq!(grid.at(Point::new(900.0, 135.0), size), ((79, 4), true, -2));
        // No gaps between cells.
        let (a, b) = (grid.cells(3, 0, 1), grid.cells(4, 0, 1));
        assert_eq!(a.x + a.width, b.x);
    }
}
