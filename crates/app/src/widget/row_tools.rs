//! Le righe strette della barra laterale: un testo su una riga che finisce con
//! "…" quando non ci sta (iced 0.14 lo taglia e basta), e i pulsanti di una
//! riga, che compaiono sotto il mouse e si fanno posto accorciando il testo.

use std::borrow::Cow;
use std::collections::HashMap;

use iced::advanced::graphics::text::Paragraph;
use iced::advanced::layout::{Layout, Limits, Node};
use iced::advanced::renderer;
use iced::advanced::text::{self, Paragraph as _, Renderer as _};
use iced::advanced::widget::{Operation, Tree, Widget, tree};
use iced::advanced::{Clipboard, Shell, mouse, overlay};
use iced::{Color, Element, Event, Length, Rectangle, Size, Theme, Vector};

use super::Renderer;
use crate::ui::{self, GRID};

/// A line of text as wide as it needs, cut with "…" where there is less room.
pub struct Elided {
    content: String,
    size: f32,
    /// `None`: that of what is around.
    color: Option<Color>,
}

impl Elided {
    pub fn new(content: String, size: f32, color: Option<Color>) -> Self {
        Self {
            content,
            size,
            color,
        }
    }

    fn paragraph(&self, content: &str) -> Paragraph {
        Paragraph::with_text(text::Text {
            content,
            bounds: Size::INFINITE,
            size: self.size.into(),
            line_height: text::LineHeight::default(),
            font: ui::SANS,
            align_x: text::Alignment::Default,
            align_y: iced::alignment::Vertical::Top,
            shaping: text::Shaping::Advanced,
            wrapping: text::Wrapping::None,
        })
    }

    /// As much of the text as fits in `width`.
    fn fit(&self, width: f32) -> Paragraph {
        let whole = self.paragraph(&self.content);
        if whole.min_width() <= width {
            return whole;
        }
        let ends: Vec<usize> = self.content.char_indices().map(|(i, _)| i).collect();
        let cut = |chars: usize| {
            let end = ends.get(chars).copied().unwrap_or(self.content.len());
            self.paragraph(&format!("{}…", self.content[..end].trim_end()))
        };
        // The first that does not fit.
        let (mut low, mut high) = (0, ends.len());
        while low < high {
            let middle = usize::midpoint(low, high);
            if cut(middle).min_width() <= width {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        match low {
            // Not even the dots.
            0 => self.paragraph(""),
            n => cut(n - 1),
        }
    }
}

/// The most messages measured at a time.
const MAX_MEASURED: usize = 512;

/// Where the messages at the end of the lines are cut: each is shaped only
/// once, however much room there is.
#[derive(Debug, Default)]
pub struct Cuts(HashMap<String, Measured>);

#[derive(Debug)]
struct Measured {
    /// Where each cluster ends: byte and x.
    ends: Vec<(usize, f32)>,
    dots: f32,
}

impl Cuts {
    /// `content`, in `SMALL`, ending with "…" if it is wider than `width`.
    pub fn cut<'a>(&mut self, content: &'a str, width: f32) -> Cow<'a, str> {
        if !self.0.contains_key(content) {
            if self.0.len() >= MAX_MEASURED {
                self.0.clear();
            }
            self.0.insert(content.to_owned(), Measured::new(content));
        }
        match self.0.get(content).and_then(|m| m.end(width)) {
            Some(end) => format!("{}…", content[..end].trim_end()).into(),
            None => content.into(),
        }
    }
}

impl Measured {
    fn new(content: &str) -> Self {
        let line = |s: &str| Elided::new(String::new(), ui::SMALL, None).paragraph(s);
        let paragraph = line(content);
        let mut ends: Vec<(usize, f32)> = (paragraph.buffer().layout_runs())
            .flat_map(|run| run.glyphs.iter().map(|g| (g.end, g.x + g.w)))
            .collect();
        // In order of text; the x never goes back, whatever the direction.
        ends.sort_by_key(|(end, _)| *end);
        let mut widest = 0.0_f32;
        for (_, x) in &mut ends {
            widest = widest.max(*x);
            *x = widest;
        }
        Self {
            ends,
            dots: line("…").min_width(),
        }
    }

    /// The byte to cut at, if the whole does not fit.
    fn end(&self, width: f32) -> Option<usize> {
        if self.ends.last().is_none_or(|(_, x)| *x <= width) {
            return None;
        }
        let fit = self.ends.partition_point(|(_, x)| x + self.dots <= width);
        Some(fit.checked_sub(1).map_or(0, |i| self.ends[i].0))
    }
}

#[derive(Default)]
struct Line {
    paragraph: Paragraph,
    /// The text, its size and the room it was laid out for.
    key: Option<(String, f32, f32)>,
}

impl<Message> Widget<Message, Theme, Renderer> for Elided {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Line>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Line::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, _renderer: &Renderer, limits: &Limits) -> Node {
        let line = tree.state.downcast_mut::<Line>();
        let width = limits.max().width;
        let same = line
            .key
            .as_ref()
            .is_some_and(|(c, s, w)| *c == self.content && *s == self.size && *w == width);
        if !same {
            line.paragraph = self.fit(width);
            line.key = Some((self.content.clone(), self.size, width));
        }
        Node::new(limits.resolve(Length::Shrink, Length::Shrink, line.paragraph.min_bounds()))
    }

    fn operate(
        &mut self,
        _tree: &mut Tree,
        layout: Layout<'_>,
        _renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.text(None, layout.bounds(), &self.content);
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let line = tree.state.downcast_ref::<Line>();
        let color = self.color.unwrap_or(style.text_color);
        renderer.fill_paragraph(&line.paragraph, layout.position(), color, *viewport);
    }
}

impl<'a, Message: 'a> From<Elided> for Element<'a, Message> {
    fn from(elided: Elided) -> Self {
        Element::new(elided)
    }
}

/// What a list row contains: `content`, the `tools` while the mouse is on
/// the row, and `end`. The content gets the room that is left.
pub struct RowTools<'a, Message> {
    /// Content, tools, end.
    children: [Element<'a, Message>; 3],
}

const SPACING: f32 = 2.0 * GRID;

impl<'a, Message> RowTools<'a, Message> {
    pub fn new(
        content: impl Into<Element<'a, Message>>,
        tools: impl Into<Element<'a, Message>>,
        end: impl Into<Element<'a, Message>>,
    ) -> Self {
        Self {
            children: [content.into(), tools.into(), end.into()],
        }
    }
}

#[derive(Default)]
struct Hovered(bool);

/// The whole row: with the padding of `ui::list_row` at the sides.
fn is_over(cursor: mouse::Cursor, layout: Layout<'_>, viewport: &Rectangle) -> bool {
    let bounds = layout.bounds();
    let row = Rectangle {
        x: bounds.x - 2.0 * GRID,
        width: bounds.width + 4.0 * GRID,
        ..bounds
    };
    cursor.is_over(row) && cursor.is_over(*viewport)
}

impl<Message> Widget<Message, Theme, Renderer> for RowTools<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Hovered>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Hovered::default())
    }

    fn children(&self) -> Vec<Tree> {
        self.children.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.children);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &Limits) -> Node {
        let hovered = tree.state.downcast_ref::<Hovered>().0;
        let size = limits.max();
        let [content, tools, end] = &mut self.children;
        let mut place = |i: usize, child: &mut Element<'_, Message>, width: f32| {
            let limits = Limits::new(Size::ZERO, Size::new(width.max(0.0), size.height));
            let node = child
                .as_widget_mut()
                .layout(&mut tree.children[i], renderer, &limits);
            let y = ((size.height - node.size().height) / 2.0).round();
            (node, y)
        };
        let (end, end_y) = place(2, end, size.width);
        let mut right = size.width - end.size().width;
        let end = end.move_to((right, end_y));
        let (tools, tools_y) = place(1, tools, size.width);
        let tools_x = right - SPACING - tools.size().width;
        let tools = tools.move_to((tools_x, tools_y));
        if hovered {
            right = tools_x;
        }
        let (content, content_y) = place(0, content, right - SPACING);
        let content = content.move_to((0.0, content_y));
        Node::with_children(size, vec![content, tools, end])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let children = self.children.iter_mut().zip(&mut tree.children);
        for ((child, tree), layout) in children.zip(layout.children()) {
            let widget = child.as_widget_mut();
            widget.operate(tree, layout, renderer, operation);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let hovered = is_over(cursor, layout, viewport);
        let state = tree.state.downcast_mut::<Hovered>();
        if state.0 != hovered {
            state.0 = hovered;
            shell.invalidate_layout();
            shell.request_redraw();
        }
        let children = self.children.iter_mut().zip(&mut tree.children);
        for (i, ((child, tree), layout)) in children.zip(layout.children()).enumerate() {
            // Hidden, the tools only learn that the mouse has gone.
            let cursor = if i == 1 && !hovered {
                mouse::Cursor::Unavailable
            } else {
                cursor
            };
            child.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let hovered = tree.state.downcast_ref::<Hovered>().0;
        let children = self.children.iter().zip(&tree.children);
        for (i, ((child, tree), layout)) in children.zip(layout.children()).enumerate() {
            if i != 1 || hovered {
                let widget = child.as_widget();
                widget.draw(tree, renderer, theme, style, layout, cursor, viewport);
            }
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        // The tooltip of a tool.
        if !tree.state.downcast_ref::<Hovered>().0 {
            return None;
        }
        self.children[1].as_widget_mut().overlay(
            &mut tree.children[1],
            layout.child(1),
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message: 'a> From<RowTools<'a, Message>> for Element<'a, Message> {
    fn from(row: RowTools<'a, Message>) -> Self {
        Element::new(row)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_cut_where_it_does_not_fit() {
        let mut cuts = Cuts::default();
        let text = "Il nome di tipo non è stato trovato";
        assert_eq!(cuts.cut(text, 1000.0), text);
        let mut last = 0;
        for width in 20..150 {
            let cut = cuts.cut(text, width as f32);
            let kept = cut.strip_suffix('…').unwrap();
            assert!(text.starts_with(kept) && !kept.ends_with(' '));
            assert!(kept.len() >= last);
            last = kept.len();
            let drawn = Elided::new(String::new(), ui::SMALL, None).paragraph(&cut);
            assert!(drawn.min_width() <= width as f32 + 1.0, "{cut}");
        }
        assert!(last > 15);
        assert_eq!(cuts.cut("", 0.0), "");
    }
}
