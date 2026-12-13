//! Widget editor: disegna un `Document` e traduce gli input in comandi.
//! Non contiene logica di editing.

mod layout;

use std::cell::RefCell;
use std::sync::Arc;

use editor_core::Document;
use editor_core::grapheme::line_text;
use iced::advanced::graphics::text::{Raw, Renderer as _};
use iced::advanced::layout::{Layout, Limits, Node};
use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::widget::{Tree, Widget, tree};
use iced::advanced::{Clipboard, Shell, mouse};
use iced::keyboard;
use iced::{Element, Event, Length, Point, Rectangle, Size, Theme, Vector};

use layout::{LineCache, TextStyle, lock_fonts};

type Renderer = iced::Renderer;

const FONT_SIZE: f32 = 15.0;
/// Righe per tacca della rotella.
const WHEEL_LINES: f32 = 3.0;

pub struct EditorView<'a> {
    doc: &'a Document,
}

pub fn editor_view(doc: &Document) -> EditorView<'_> {
    EditorView { doc }
}

#[derive(Debug, Default)]
struct State {
    /// Initialized in `layout`, the first place with mutable access to the tree.
    style: Option<TextStyle>,
    cache: RefCell<LineCache>,
    /// Scroll in pixels (logical).
    scroll: Vector,
    modifiers: keyboard::Modifiers,
}

/// Aree del widget: gutter dei numeri di riga e area del testo.
struct Geometry {
    gutter: Rectangle,
    text: Rectangle,
}

impl Geometry {
    fn new(bounds: Rectangle, style: &TextStyle, line_count: usize) -> Self {
        let digits = line_count.max(1).ilog10() as f32 + 1.0;
        let gutter_width = (digits.max(3.0) + 3.0) * style.char_width;
        let gutter = Rectangle {
            width: gutter_width.min(bounds.width),
            ..bounds
        };
        let text = Rectangle {
            x: bounds.x + gutter.width,
            width: (bounds.width - gutter.width).max(0.0),
            ..bounds
        };
        Self { gutter, text }
    }
}

impl State {
    /// Range of lines intersecting the viewport.
    fn visible_lines(
        &self,
        style: &TextStyle,
        height: f32,
        line_count: usize,
    ) -> std::ops::Range<usize> {
        let first = (self.scroll.y / style.line_height).floor().max(0.0) as usize;
        let last = ((self.scroll.y + height) / style.line_height).ceil() as usize + 1;
        first.min(line_count)..last.min(line_count)
    }

    /// Keeps the scroll inside the content. Horizontally the limit is the
    /// widest visible line: measuring every line of a large file is too costly.
    fn clamp_scroll(&mut self, doc: &Document, bounds: Rectangle) {
        let Some(style) = &self.style else { return };
        let rope = doc.rope();
        let geo = Geometry::new(bounds, style, rope.len_lines());
        let max_y = (rope.len_lines().saturating_sub(1)) as f32 * style.line_height;
        self.scroll.y = self.scroll.y.clamp(0.0, max_y);

        let mut fonts = lock_fonts();
        let mut cache = self.cache.borrow_mut();
        let widest = self
            .visible_lines(style, bounds.height, rope.len_lines())
            .map(|line| cache.get(fonts.raw(), style, &line_text(rope, line)).width)
            .fold(0.0, f32::max);
        let max_x = (widest + 4.0 * style.char_width - geo.text.width).max(0.0);
        self.scroll.x = self.scroll.x.clamp(0.0, max_x);
    }
}

impl<Message> Widget<Message, Theme, Renderer> for EditorView<'_> {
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
        if state.style.is_none() {
            state.style = Some(TextStyle::new(lock_fonts().raw(), FONT_SIZE));
        }
        Node::new(limits.max())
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

        match event {
            Event::Keyboard(keyboard::Event::ModifiersChanged(m)) => state.modifiers = *m,
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if cursor.is_over(bounds) => {
                let (mut dx, mut dy) = match *delta {
                    mouse::ScrollDelta::Lines { x, y } => (
                        x * WHEEL_LINES * style.char_width,
                        y * WHEEL_LINES * style.line_height,
                    ),
                    mouse::ScrollDelta::Pixels { x, y } => (x, y),
                };
                if state.modifiers.shift() && dx == 0.0 {
                    (dx, dy) = (dy, 0.0);
                }
                state.scroll -= Vector::new(dx, dy);
                state.clamp_scroll(self.doc, bounds);
                shell.request_redraw();
                shell.capture_event();
            }
            _ => {}
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let Some(style) = &state.style else { return };
        let bounds = layout.bounds();
        let rope = self.doc.rope();
        let geo = Geometry::new(bounds, style, rope.len_lines());
        let palette = theme.extended_palette();

        let quad = |bounds| Quad {
            bounds,
            ..Quad::default()
        };
        renderer.fill_quad(quad(bounds), palette.background.base.color);
        renderer.fill_quad(quad(geo.gutter), palette.background.weakest.color);

        let cursor_line = rope.char_to_line(self.doc.selection().primary().head);
        // Whole pixels: fractional positions make glyphs blurry.
        let line_y =
            |line: usize| (bounds.y + line as f32 * style.line_height - state.scroll.y).round();

        // Current line highlight.
        renderer.fill_quad(
            quad(Rectangle {
                y: line_y(cursor_line),
                height: style.line_height,
                ..geo.text
            }),
            palette.background.weakest.color,
        );

        let mut fonts = lock_fonts();
        let mut cache = state.cache.borrow_mut();
        for line in state.visible_lines(style, bounds.height, rope.len_lines()) {
            let y = line_y(line);
            let text = cache.get(fonts.raw(), style, &line_text(rope, line));
            renderer.fill_raw(Raw {
                buffer: Arc::downgrade(&text.buffer),
                position: Point::new((geo.text.x - state.scroll.x).round(), y),
                color: palette.background.base.text,
                clip_bounds: geo.text,
            });

            let number = cache.get(fonts.raw(), style, &(line + 1).to_string());
            let x =
                (geo.gutter.x + geo.gutter.width - 1.5 * style.char_width - number.width).round();
            renderer.fill_raw(Raw {
                buffer: Arc::downgrade(&number.buffer),
                position: Point::new(x, y),
                color: if line == cursor_line {
                    palette.background.base.text
                } else {
                    palette.background.strong.color
                },
                clip_bounds: geo.gutter,
            });
        }
        cache.end_frame();
    }
}

impl<'a, Message: 'a> From<EditorView<'a>> for Element<'a, Message, Theme, Renderer> {
    fn from(view: EditorView<'a>) -> Self {
        Element::new(view)
    }
}
