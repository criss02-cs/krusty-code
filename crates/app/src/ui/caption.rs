//! Etichetta di una sezione: maiuscole da 11 px con i caratteri distanziati,
//! che il testo di iced non sa fare.

use std::sync::Arc;

use iced::advanced::graphics::text::{Raw, Renderer as _, cosmic_text as ct};
use iced::advanced::widget::{Tree, Widget, tree};
use iced::advanced::{Layout, layout, mouse, renderer, widget};
use iced::{Color, Element, Length, Rectangle, Renderer, Size, Theme};

use super::CAPTION;
use crate::theme::{AppTheme, color};
use crate::widget::lock_fonts;

/// In em.
const SPACING: f32 = 0.06;
const HEIGHT: f32 = 16.0;

pub struct Caption {
    text: String,
    color: Color,
}

pub fn caption(text: &str, theme: &AppTheme) -> Caption {
    Caption {
        text: text.to_uppercase(),
        color: color(theme.ui.muted),
    }
}

#[derive(Default)]
struct State {
    text: String,
    buffer: Option<Arc<ct::Buffer>>,
}

impl<Message> Widget<Message, Theme, Renderer> for Caption {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Fixed(HEIGHT))
    }

    fn layout(&mut self, tree: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        let state = tree.state.downcast_mut::<State>();
        if state.buffer.is_none() || state.text != self.text {
            let mut fonts = lock_fonts();
            let fonts = fonts.raw();
            let mut buffer = ct::Buffer::new(fonts, ct::Metrics::new(CAPTION, HEIGHT));
            buffer.set_size(fonts, None, None);
            buffer.set_wrap(fonts, ct::Wrap::None);
            let attrs = ct::Attrs::new()
                .family(ct::Family::Name(super::SANS_FAMILY))
                .weight(ct::Weight::SEMIBOLD)
                .letter_spacing(SPACING);
            buffer.set_text(fonts, &self.text, &attrs, ct::Shaping::Advanced, None);
            // With a size, the software renderer knows that it is all in view
            // and does not cut it as the text drawn before.
            let width = buffer.layout_runs().next().map(|r| r.line_w.ceil());
            buffer.set_size(fonts, width, Some(HEIGHT));
            state.buffer = Some(Arc::new(buffer));
            state.text.clone_from(&self.text);
        }
        let width = state
            .buffer
            .as_ref()
            .and_then(|b| b.layout_runs().next().map(|r| r.line_w))
            .unwrap_or(0.0);
        layout::Node::new(limits.resolve(
            Length::Shrink,
            Length::Fixed(HEIGHT),
            Size::new(width.ceil(), HEIGHT),
        ))
    }

    fn operate(
        &mut self,
        _: &mut Tree,
        layout: Layout<'_>,
        _: &Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        operation.text(None, layout.bounds(), &self.text);
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        if let Some(buffer) = &tree.state.downcast_ref::<State>().buffer {
            renderer.fill_raw(Raw {
                buffer: Arc::downgrade(buffer),
                position: layout.position(),
                color: self.color,
                clip_bounds: *viewport,
            });
        }
    }
}

impl<'a, Message: 'a> From<Caption> for Element<'a, Message> {
    fn from(caption: Caption) -> Self {
        Element::new(caption)
    }
}
