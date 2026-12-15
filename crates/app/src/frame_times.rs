//! I tempi di disegno a schermo ("Vista: mostra i tempi di disegno"): quanto
//! passa dal messaggio (un tasto) alla fine del disegno, e le sue parti. Non
//! comprende la GPU né l'attesa dello schermo.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use iced::advanced::layout::{Layout, Limits, Node};
use iced::advanced::mouse;
use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::text::{self, Renderer as _, Text};
use iced::advanced::widget::{Tree, Widget};
use iced::{Color, Element, Font, Length, Pixels, Point, Rectangle, Size, Theme, alignment};

/// The worst and the median are of this time.
const WINDOW: Duration = Duration::from_secs(3);
const SIZE: Size = Size::new(250.0, 92.0);
const TEXT_SIZE: f32 = 12.0;
const LINE_HEIGHT: f32 = 16.0;

#[derive(Debug, Default)]
pub struct FrameTimes {
    pub shown: bool,
    /// The first message since the last frame.
    started: Cell<Option<Instant>>,
    update: Cell<Duration>,
    view: Cell<Duration>,
    editors: Cell<Duration>,
    recent: RefCell<VecDeque<(Instant, Duration)>>,
}

fn add(cell: &Cell<Duration>, since: Instant) {
    cell.set(cell.get() + since.elapsed());
}

impl FrameTimes {
    pub fn updated(&self, since: Instant) {
        if self.started.get().is_none() {
            self.started.set(Some(since));
        }
        add(&self.update, since);
    }

    pub fn viewed(&self, since: Instant) {
        add(&self.view, since);
    }

    pub fn editor_drawn(&self, since: Instant) {
        add(&self.editors, since);
    }

    /// The frame is over: its lines of text, and the next one starts.
    fn end(&self) -> [String; 5] {
        let now = Instant::now();
        let [update, view, editors] =
            [&self.update, &self.view, &self.editors].map(|c| c.replace(Duration::ZERO));
        let mut recent = self.recent.borrow_mut();
        // Without a message (the cursor blinks) only the editors were drawn.
        let total = self.started.take().map_or(editors, |t| now - t);
        recent.push_back((now, total));
        while recent.front().is_some_and(|(t, _)| now - *t > WINDOW) {
            recent.pop_front();
        }
        let mut sorted: Vec<Duration> = recent.iter().map(|(_, d)| *d).collect();
        sorted.sort_unstable();
        let ms = |d: Duration| format!("{:7.2} ms", d.as_secs_f64() * 1000.0);
        let median = sorted.get(sorted.len() / 2).copied().unwrap_or_default();
        let worst = sorted.last().copied().unwrap_or_default();
        [
            format!("frame   {}", ms(total)),
            format!("update  {}", ms(update)),
            format!("view    {}", ms(view)),
            format!("editor  {}", ms(editors)),
            format!("3 s: {} max{}", ms(median).trim(), ms(worst)),
        ]
    }

    /// To be drawn last: it ends the frame.
    pub fn overlay<'a, Message: 'a>(&'a self) -> Element<'a, Message> {
        Element::new(Overlay(self))
    }
}

struct Overlay<'a>(&'a FrameTimes);

impl<Message> Widget<Message, Theme, iced::Renderer> for Overlay<'_> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, _: &mut Tree, _: &iced::Renderer, limits: &Limits) -> Node {
        Node::new(limits.max())
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let lines = self.0.end();
        let window = layout.bounds();
        let corner = Point::new(
            window.x + window.width - SIZE.width - 20.0,
            window.y + window.height - SIZE.height - 40.0,
        );
        let bounds = Rectangle::new(corner, SIZE);
        renderer.with_layer(bounds, |renderer| {
            let background = theme.extended_palette().background.strong;
            renderer.fill_quad(
                Quad {
                    bounds,
                    border: iced::border::rounded(5.0),
                    ..Quad::default()
                },
                Color {
                    a: 0.9,
                    ..background.color
                },
            );
            for (i, line) in lines.into_iter().enumerate() {
                let text = Text {
                    content: line,
                    bounds: Size::new(SIZE.width, LINE_HEIGHT),
                    size: Pixels(TEXT_SIZE),
                    line_height: text::LineHeight::Absolute(Pixels(LINE_HEIGHT)),
                    font: Font::MONOSPACE,
                    align_x: text::Alignment::Left,
                    align_y: alignment::Vertical::Top,
                    shaping: text::Shaping::Basic,
                    wrapping: text::Wrapping::None,
                };
                let y = corner.y + 6.0 + i as f32 * LINE_HEIGHT;
                let at = Point::new(corner.x + 10.0, y);
                renderer.fill_text(text, at, background.text, bounds);
            }
        });
    }
}
