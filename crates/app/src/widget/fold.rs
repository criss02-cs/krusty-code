//! Due parti una sopra l'altra, con un titolo in mezzo: quella sotto si apre
//! e si chiude scorrendo, e il titolo scende in fondo.

use std::time::Duration;

use iced::advanced::layout::{Layout, Limits, Node};
use iced::advanced::renderer::{self, Renderer as _};
use iced::advanced::widget::{Operation, Tree, Widget, tree};
use iced::advanced::{Clipboard, Shell, mouse, overlay};
use iced::animation::{Animation, Easing};
use iced::time::Instant;
use iced::{Element, Event, Length, Point, Rectangle, Size, Theme, Vector, window};

use super::Renderer;

const DURATION: Duration = Duration::from_millis(220);

pub struct Fold<'a, Message> {
    /// Above, title, below.
    children: [Element<'a, Message>; 3],
    open: bool,
    limit: Limit,
}

/// Which part has a maximum height when both are shown: the other takes the rest.
#[derive(Debug, Clone, Copy)]
enum Limit {
    Top(f32),
    Bottom(f32),
}

impl<'a, Message> Fold<'a, Message> {
    /// The part above is at most `max_top` tall when the other is open.
    pub fn new(
        top: impl Into<Element<'a, Message>>,
        title: impl Into<Element<'a, Message>>,
        bottom: impl Into<Element<'a, Message>>,
        open: bool,
        max_top: f32,
    ) -> Self {
        Self {
            children: [top.into(), title.into(), bottom.into()],
            open,
            limit: Limit::Top(max_top),
        }
    }

    /// The part below is at most `max_bottom` tall, the one above takes the rest.
    pub fn below(
        top: impl Into<Element<'a, Message>>,
        title: impl Into<Element<'a, Message>>,
        bottom: impl Into<Element<'a, Message>>,
        open: bool,
        max_bottom: f32,
    ) -> Self {
        Self {
            children: [top.into(), title.into(), bottom.into()],
            open,
            limit: Limit::Bottom(max_bottom),
        }
    }
}

struct State {
    animation: Animation<bool>,
    /// From 0 (closed) to 1, for the layout.
    progress: f32,
}

impl State {
    /// As it is, without moving.
    fn new(open: bool) -> Self {
        Self {
            animation: Animation::new(open)
                .duration(DURATION)
                .easing(Easing::EaseInOutCubic),
            progress: if open { 1.0 } else { 0.0 },
        }
    }

    /// At every frame: whether the layout changes, and whether another frame
    /// is needed.
    fn tick(&mut self, open: bool, now: Instant) -> (bool, bool) {
        if self.animation.value() != open {
            self.animation.go_mut(open, now);
        }
        let moving = self.animation.is_animating(now);
        let progress = if moving {
            self.animation.interpolate(0.0, 1.0, now)
        } else {
            f32::from(u8::from(open))
        };
        let changed = progress != self.progress;
        self.progress = progress;
        (changed, moving)
    }
}

/// The part below that is on screen.
fn visible(layout: Layout<'_>) -> Rectangle {
    let bounds = layout.bounds();
    let y = layout.child(2).bounds().y;
    Rectangle {
        y,
        height: (bounds.y + bounds.height - y).max(0.0),
        ..bounds
    }
}

/// The mouse for each child: not over what is hidden.
fn cursor_for(i: usize, layout: Layout<'_>, cursor: mouse::Cursor, state: &State) -> mouse::Cursor {
    if i < 2 || state.progress >= 1.0 || cursor.is_over(visible(layout)) {
        cursor
    } else {
        mouse::Cursor::Unavailable
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Fold<'_, Message> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::new(self.open))
    }

    fn children(&self) -> Vec<Tree> {
        self.children.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.children);
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &Limits) -> Node {
        let progress = tree.state.downcast_ref::<State>().progress;
        let size = limits.max();
        let mut child = |i: usize, min: f32, max: f32| {
            let limits = Limits::new(Size::new(size.width, min), Size::new(size.width, max));
            let widget = self.children[i].as_widget_mut();
            widget.layout(&mut tree.children[i], renderer, &limits)
        };
        let title = child(1, 0.0, size.height);
        let height = title.size().height;
        let free = (size.height - height).max(0.0);
        // The height of the part above when the other is open.
        let opened = match self.limit {
            Limit::Top(max) => child(0, 0.0, free.min(max)).size().height,
            Limit::Bottom(max) => free - child(2, 0.0, free.min(max)).size().height,
        };
        // Up: a missing fraction of a pixel would show a scrollbar.
        let top = (free + (opened - free) * progress).ceil().min(free);
        let above = child(0, top, top);
        // Always as tall as when it is open: it slides, without changing.
        let below = child(2, 0.0, free - opened);
        Node::with_children(
            size,
            vec![
                above,
                title.move_to(Point::new(0.0, top)),
                below.move_to(Point::new(0.0, top + height)),
            ],
        )
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(None, layout.bounds());
        operation.traverse(&mut |operation| {
            let children = self.children.iter_mut().zip(&mut tree.children);
            for ((child, tree), layout) in children.zip(layout.children()) {
                let widget = child.as_widget_mut();
                widget.operate(tree, layout, renderer, operation);
            }
        });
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
        let state = tree.state.downcast_mut::<State>();
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            let (changed, moving) = state.tick(self.open, *now);
            if changed {
                shell.invalidate_layout();
            }
            if moving {
                shell.request_redraw();
            }
        }
        for (i, child) in self.children.iter_mut().enumerate() {
            let cursor = cursor_for(i, layout, cursor, state);
            child.as_widget_mut().update(
                &mut tree.children[i],
                event,
                layout.child(i),
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<State>();
        let children = self.children.iter().enumerate();
        let interactions = children.map(|(i, child)| {
            let cursor = cursor_for(i, layout, cursor, state);
            let (tree, layout) = (&tree.children[i], layout.child(i));
            let widget = child.as_widget();
            widget.mouse_interaction(tree, layout, cursor, viewport, renderer)
        });
        interactions.max().unwrap_or_default()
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
        let state = tree.state.downcast_ref::<State>();
        let draw = |i: usize, renderer: &mut Renderer, viewport: &Rectangle| {
            let cursor = cursor_for(i, layout, cursor, state);
            let (tree, layout) = (&tree.children[i], layout.child(i));
            let widget = self.children[i].as_widget();
            widget.draw(tree, renderer, theme, style, layout, cursor, viewport);
        };
        draw(0, renderer, viewport);
        draw(1, renderer, viewport);
        if let Some(clip) = visible(layout).intersection(viewport) {
            renderer.with_layer(clip, |renderer| draw(2, renderer, &clip));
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
        overlay::from_children(
            &mut self.children,
            tree,
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message: 'a> From<Fold<'a, Message>> for Element<'a, Message> {
    fn from(fold: Fold<'a, Message>) -> Self {
        Self::new(fold)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_moves_in_steps_and_stops() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut state = State::new(true);
        assert_eq!(state.tick(true, at(0)), (false, false));
        // Closing: always down, up to the end.
        let mut last = 1.0;
        state.tick(false, at(10));
        for ms in (40..=220).step_by(30) {
            assert_eq!(state.tick(false, at(ms)), (true, true), "{ms}");
            assert!(state.progress < last, "{ms}");
            last = state.progress;
        }
        assert_eq!(state.tick(false, at(300)), (true, false));
        assert_eq!(state.progress, 0.0);
        assert_eq!(state.tick(false, at(310)), (false, false));
        // Opened again halfway: from where it is.
        state.tick(true, at(400));
        state.tick(true, at(510));
        let half = state.progress;
        assert!(half > 0.2 && half < 0.8, "{half}");
        state.tick(false, at(511));
        assert!((state.progress - half).abs() < 0.1);
    }
}
