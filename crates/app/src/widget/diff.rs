//! Due testi affiancati in sola lettura: a sinistra quello di riferimento, a
//! destra quello attuale, con le righe allineate e le modifiche colorate. In
//! mezzo, per ogni modifica, una freccia che rimette il testo di sinistra.

use std::cell::RefCell;
use std::ops::Range;
use std::sync::Arc;

use editor_core::Movement;
use editor_core::grapheme::{line_end, line_start, line_text};
use editor_core::ropey::Rope;
use editor_git::{Hunk, Kind};
use editor_syntax::{Span, Syntax};
use iced::advanced::graphics::text::{Raw, Renderer as _};
use iced::advanced::layout::{Layout, Limits, Node};
use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::widget::operation::Focusable;
use iced::advanced::widget::{Operation, Tree, Widget, tree};
use iced::advanced::{Clipboard, Shell, mouse};
use iced::{
    Color, Element, Event, Length, Point, Rectangle, Size, Theme, Vector, keyboard, window,
};

use super::layout::{Font, LineCache, LineLayout, TextStyle, lock_fonts};
use super::{
    EDITOR_ID, LONG_LINE, Renderer, SCROLL_MARGIN_COLS, SCROLLBAR_WIDTH, Scrollbar, WHEEL_LINES,
};
use crate::commands::Cmd;
use crate::keymap::{self, Action, Keymap};
use crate::theme::{AppTheme, color};

/// The strip between the two texts, with the arrows.
const MIDDLE: f32 = 28.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffEvent {
    /// A press: the pane gets the focus.
    Focus,
    /// Undo or redo.
    Run(Cmd),
    /// A double click on a row: this line of the text on the right.
    Edit { line: usize },
    /// The arrow of a change.
    Revert { hunk: usize },
}

/// Lines side by side from `row` on; the shorter side is followed by filler.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Block {
    row: usize,
    old: Range<usize>,
    new: Range<usize>,
    /// None: the same on both sides.
    hunk: Option<usize>,
}

impl Block {
    fn rows(&self) -> usize {
        self.old.len().max(self.new.len())
    }

    fn kind(&self) -> Kind {
        let (old, new) = (self.old.clone(), self.new.clone());
        Hunk { old, new }.kind()
    }
}

/// A row with its line on each side.
type Row = (usize, Option<usize>, Option<usize>);

/// Lines as the diff counts them: no empty one after the last `\n`.
fn line_count(rope: &Rope) -> usize {
    let last = rope.len_lines() - 1;
    last + usize::from(rope.line_to_char(last) < rope.len_chars())
}

fn blocks(old: &Rope, new: &Rope, hunks: &[Hunk]) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::with_capacity(hunks.len() * 2 + 1);
    let mut row = 0;
    let mut push = |old: Range<usize>, new: Range<usize>, hunk| {
        if old.is_empty() && new.is_empty() {
            return;
        }
        let block = Block {
            row,
            old,
            new,
            hunk,
        };
        row += block.rows();
        out.push(block);
    };
    let (mut o, mut n) = (0, 0);
    for (i, h) in hunks.iter().enumerate() {
        push(o..h.old.start, n..h.new.start, None);
        // A last line that only gained its `\n` is not worth a color, if
        // there is more to see in the hunk.
        let both = h.old.len().min(h.new.len());
        let same = (0..both)
            .take_while(|k| line_text(old, h.old.start + k) == line_text(new, h.new.start + k))
            .count();
        let same = if h.old.len() == h.new.len() && same == both {
            0
        } else {
            same
        };
        let (old_from, new_from) = (h.old.start + same, h.new.start + same);
        push(h.old.start..old_from, h.new.start..new_from, None);
        push(old_from..h.old.end, new_from..h.new.end, Some(i));
        (o, n) = (h.old.end, h.new.end);
    }
    push(o..line_count(old), n..line_count(new), None);
    out
}

/// The bytes of two versions of a line that differ, between what they have
/// in common at the start and at the end.
fn changed_bytes(a: &str, b: &str) -> (Range<usize>, Range<usize>) {
    let common = |x: &mut dyn Iterator<Item = (char, char)>| -> usize {
        x.take_while(|(a, b)| a == b)
            .map(|(a, _)| a.len_utf8())
            .sum()
    };
    let start = common(&mut a.chars().zip(b.chars()));
    let (a, b) = (&a[start..], &b[start..]);
    let end = common(&mut a.chars().rev().zip(b.chars().rev()));
    (start..start + a.len() - end, start..start + b.len() - end)
}

pub struct Side<'a> {
    pub text: &'a Rope,
    pub syntax: Option<&'a Syntax>,
}

pub struct DiffView<'a, Message> {
    old: Side<'a>,
    new: Side<'a>,
    blocks: Vec<Block>,
    theme: &'a AppTheme,
    font: &'a Font,
    keymap: &'a Keymap,
    chord_pending: bool,
    active: bool,
    /// With the arrows that put the old text back.
    revertible: bool,
    /// When the number changes, the view shows this change.
    center: (u64, usize),
    on_event: Box<dyn Fn(DiffEvent) -> Message + 'a>,
}

impl<'a, Message> DiffView<'a, Message> {
    pub fn new(
        old: Side<'a>,
        new: Side<'a>,
        hunks: &[Hunk],
        theme: &'a AppTheme,
        font: &'a Font,
        on_event: impl Fn(DiffEvent) -> Message + 'a,
        (keymap, chord_pending): (&'a Keymap, bool),
    ) -> Self {
        Self {
            blocks: blocks(old.text, new.text, hunks),
            old,
            new,
            theme,
            font,
            keymap,
            chord_pending,
            active: true,
            revertible: true,
            center: (0, 0),
            on_event: Box::new(on_event),
        }
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn revertible(mut self, revertible: bool) -> Self {
        self.revertible = revertible;
        self
    }

    pub fn center(mut self, generation: u64, hunk: usize) -> Self {
        self.center = (generation, hunk);
        self
    }

    fn rows(&self) -> usize {
        self.blocks.last().map_or(0, |b| b.row + b.rows())
    }

    /// The blocks that reach `rows`.
    fn blocks_in(&self, rows: &Range<usize>) -> &[Block] {
        let first = self
            .blocks
            .partition_point(|b| b.row + b.rows() <= rows.start);
        let end = self.blocks.partition_point(|b| b.row < rows.end);
        &self.blocks[first..end.max(first)]
    }

    /// The line of the right text at `row`, or the closest.
    fn new_line(&self, row: usize) -> usize {
        let block = self.blocks_in(&(row..row + 1)).first();
        block.map_or(0, |b| {
            b.new.start + (row - b.row).min(b.new.len().saturating_sub(1))
        })
    }
}

#[derive(Debug, Default)]
struct State {
    style: Option<TextStyle>,
    theme_generation: u64,
    cache: RefCell<LineCache>,
    /// Of both sides, in pixels.
    scroll: Vector,
    is_focused: bool,
    modifiers: keyboard::Modifiers,
    centered: u64,
    thumb_grab: Option<f32>,
    last_click: Option<mouse::Click>,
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
    }
}

/// The areas of the two sides, each with its line numbers, and between them.
#[derive(Debug, Clone, Copy)]
struct Areas {
    /// Old, new: the whole side and its text.
    sides: [(Rectangle, Rectangle); 2],
    middle: Rectangle,
    track: Rectangle,
}

impl Areas {
    fn new(bounds: Rectangle, style: &TextStyle, lines: usize) -> Self {
        let digits = lines.max(1).ilog10() as f32 + 1.0;
        let width = ((bounds.width - MIDDLE - SCROLLBAR_WIDTH) / 2.0)
            .floor()
            .max(0.0);
        let gutter = ((digits.max(3.0) + 3.0) * style.char_width)
            .round()
            .min(width);
        let side = |x: f32| {
            let all = Rectangle { x, width, ..bounds };
            let text = Rectangle {
                x: x + gutter,
                width: width - gutter,
                ..bounds
            };
            (all, text)
        };
        let middle = Rectangle {
            x: bounds.x + width,
            width: MIDDLE,
            ..bounds
        };
        Self {
            sides: [side(bounds.x), side(middle.x + MIDDLE)],
            middle,
            track: Rectangle {
                x: bounds.x + bounds.width - SCROLLBAR_WIDTH,
                width: SCROLLBAR_WIDTH,
                ..bounds
            },
        }
    }
}

impl<Message> DiffView<'_, Message> {
    fn areas(&self, bounds: Rectangle, style: &TextStyle) -> Areas {
        let lines = line_count(self.old.text).max(line_count(self.new.text));
        Areas::new(bounds, style, lines)
    }

    fn visible(&self, state: &State, style: &TextStyle, height: f32) -> Range<usize> {
        let first = (state.scroll.y / style.line_height).floor().max(0.0) as usize;
        let end = ((state.scroll.y + height) / style.line_height).ceil() as usize;
        first.min(self.rows())..end.min(self.rows())
    }

    fn scrollbar(&self, state: &State, style: &TextStyle, areas: &Areas) -> Option<Scrollbar> {
        let view = areas.track.height;
        let max = self.rows() as f32 * style.line_height - view;
        (max > 0.0).then(|| Scrollbar::new(areas.track, view, max, state.scroll.y, true))
    }

    fn clamp_scroll(&self, state: &mut State, bounds: Rectangle) {
        let Some(style) = state.style.clone() else {
            return;
        };
        let max = (self.rows() as f32 * style.line_height - bounds.height).max(0.0);
        state.scroll.y = state.scroll.y.clamp(0.0, max);
        if state.scroll.x <= 0.0 {
            state.scroll.x = 0.0;
            return;
        }
        // Up to the widest line on screen, like the editor.
        let rows = self.visible(state, &style, bounds.height);
        let mut widest = 0.0_f32;
        {
            let mut fonts = lock_fonts();
            let mut cache = state.cache.borrow_mut();
            for (_, old, new) in self.lines_in(&rows) {
                for (rope, line) in [(self.old.text, old), (self.new.text, new)] {
                    if let Some(line) = line {
                        let text = shown_text(rope, line);
                        widest = widest.max(cache.get(fonts.raw(), &style, &text).width);
                    }
                }
            }
        }
        let width = self.areas(bounds, &style).sides[0].1.width;
        let max = widest + SCROLL_MARGIN_COLS * style.char_width - width;
        state.scroll.x = state.scroll.x.min(max.max(0.0));
    }

    /// The rows on screen with their line on each side.
    fn lines_in<'b>(&'b self, rows: &'b Range<usize>) -> impl Iterator<Item = Row> + 'b {
        self.blocks_in(rows).iter().flat_map(move |b| {
            let from = b.row.max(rows.start);
            let to = (b.row + b.rows()).min(rows.end);
            (from..to).map(move |row| {
                let i = row - b.row;
                let line = |r: &Range<usize>| (i < r.len()).then(|| r.start + i);
                (row, line(&b.old), line(&b.new))
            })
        })
    }

    /// The change whose arrow is under `point`.
    fn arrow_at(&self, state: &State, bounds: Rectangle, point: Point) -> Option<usize> {
        let style = state.style.as_ref()?;
        if !self.revertible || !self.areas(bounds, style).middle.contains(point) {
            return None;
        }
        let row = ((point.y - bounds.y + state.scroll.y) / style.line_height).floor() as usize;
        let block = self.blocks_in(&(row..row + 1)).first()?;
        block.hunk.filter(|_| block.row == row)
    }

    /// The colors of the lines of one side on screen, from the first.
    fn spans(side: &Side<'_>, lines: &Range<usize>) -> Vec<Vec<Span>> {
        side.syntax
            .map(|s| s.highlight_lines(side.text, lines.clone()))
            .unwrap_or_default()
    }
}

impl<Message> Widget<Message, Theme, Renderer> for DiffView<'_, Message> {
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
            if state.style.is_none() {
                state.is_focused = self.active;
            }
            state.style = Some(TextStyle::new(lock_fonts().raw(), self.font));
            *state.cache.borrow_mut() = LineCache::default();
        }
        if state.theme_generation != self.theme.generation {
            state.theme_generation = self.theme.generation;
            *state.cache.borrow_mut() = LineCache::default();
        }
        let size = limits.max();
        let bounds = Rectangle::with_size(size);
        if state.centered != self.center.0 {
            state.centered = self.center.0;
            let block = self.blocks.iter().find(|b| b.hunk == Some(self.center.1));
            let line_height = state.style.as_ref().map_or(0.0, |s| s.line_height);
            let y = block.map_or(0.0, |b| b.row as f32 * line_height);
            // A few lines of context above.
            state.scroll = Vector::new(0.0, y - (size.height / 4.0).min(6.0 * line_height));
        }
        self.clamp_scroll(state, bounds);
        Node::new(size)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        _renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let state = tree.state.downcast_mut::<State>();
        // It takes the place of the editor: what gives it the keyboard
        // gives it to this.
        let id = self.active.then_some(EDITOR_ID);
        operation.focusable(id.as_ref(), layout.bounds(), state);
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
        let Some(style) = state.style.clone() else {
            return;
        };
        let (line_height, char_width) = (style.line_height, style.char_width);
        match event {
            Event::Keyboard(keyboard::Event::ModifiersChanged(m)) => state.modifiers = *m,
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                physical_key,
                modifiers,
                text,
                ..
            }) if state.is_focused && !self.chord_pending => {
                let action =
                    keymap::map(self.keymap, key, *physical_key, *modifiers, text.as_deref());
                let page = (bounds.height - line_height).max(line_height);
                match action {
                    Some(Action::Run(cmd @ (Cmd::Undo | Cmd::Redo))) => {
                        shell.publish((self.on_event)(DiffEvent::Run(cmd)));
                    }
                    Some(Action::Edit(editor_core::Command::Move { movement, .. })) => {
                        match movement {
                            Movement::Up => state.scroll.y -= line_height,
                            Movement::Down => state.scroll.y += line_height,
                            Movement::PageUp => state.scroll.y -= page,
                            Movement::PageDown => state.scroll.y += page,
                            Movement::Left => state.scroll.x -= 4.0 * char_width,
                            Movement::Right => state.scroll.x += 4.0 * char_width,
                            Movement::DocStart | Movement::LineStart => {
                                state.scroll = Vector::ZERO;
                            }
                            Movement::DocEnd | Movement::LineEnd => {
                                state.scroll.y = self.rows() as f32 * line_height;
                            }
                            Movement::WordLeft | Movement::WordRight => {}
                        }
                        self.clamp_scroll(state, bounds);
                        shell.request_redraw();
                    }
                    // Read-only. Not captured: the app may want the key.
                    _ => return,
                }
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let Some(point) = cursor.position_over(bounds) else {
                    state.is_focused = false;
                    return;
                };
                state.is_focused = true;
                shell.publish((self.on_event)(DiffEvent::Focus));
                shell.capture_event();
                shell.request_redraw();
                let areas = self.areas(bounds, &style);
                if let Some(bar) = self.scrollbar(state, &style, &areas)
                    && bar.track.contains(point)
                {
                    let grab = if bar.thumb.contains(point) {
                        point.y - bar.thumb.y
                    } else {
                        bar.thumb.height / 2.0
                    };
                    state.scroll.y = bar.scroll_for(point.y - grab);
                    state.thumb_grab = Some(grab);
                } else if let Some(hunk) = self.arrow_at(state, bounds, point) {
                    shell.publish((self.on_event)(DiffEvent::Revert { hunk }));
                } else {
                    let click = mouse::Click::new(point, mouse::Button::Left, state.last_click);
                    state.last_click = Some(click);
                    let row = ((point.y - bounds.y + state.scroll.y) / line_height) as usize;
                    if click.kind() == mouse::click::Kind::Double && row < self.rows() {
                        let line = self.new_line(row);
                        shell.publish((self.on_event)(DiffEvent::Edit { line }));
                    }
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if let Some(grab) = state.thumb_grab {
                    let areas = self.areas(bounds, &style);
                    if let Some(bar) = self.scrollbar(state, &style, &areas) {
                        state.scroll.y = bar.scroll_for(position.y - grab);
                    }
                    shell.capture_event();
                }
                // The arrow and the bar under the mouse are brighter.
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                state.thumb_grab = None;
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if cursor.is_over(bounds) => {
                let (mut dx, mut dy) = match *delta {
                    mouse::ScrollDelta::Lines { x, y } => {
                        (x * WHEEL_LINES * char_width, y * WHEEL_LINES * line_height)
                    }
                    mouse::ScrollDelta::Pixels { x, y } => (x, y),
                };
                if state.modifiers.shift() && dx == 0.0 {
                    (dx, dy) = (dy, 0.0);
                }
                state.scroll -= Vector::new(dx, dy);
                self.clamp_scroll(state, bounds);
                shell.request_redraw();
                shell.capture_event();
            }
            Event::Window(window::Event::Unfocused) => state.thumb_grab = None,
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<State>();
        match cursor.position_over(layout.bounds()) {
            Some(p) if self.arrow_at(state, layout.bounds(), p).is_some() => {
                mouse::Interaction::Pointer
            }
            Some(_) => mouse::Interaction::Idle,
            None => mouse::Interaction::None,
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let Some(style) = state.style.as_ref() else {
            return;
        };
        let bounds = layout.bounds();
        let (ui, git) = (&self.theme.ui, &self.theme.git);
        let areas = self.areas(bounds, style);
        let rows = self.visible(state, style, bounds.height);
        let row_y =
            |row: usize| (bounds.y + row as f32 * style.line_height - state.scroll.y).round();
        let fill = |renderer: &mut Renderer, rect: Rectangle, clip: &Rectangle, c: Color| {
            if let Some(bounds) = rect.intersection(clip) {
                let quad = Quad {
                    bounds,
                    ..Quad::default()
                };
                renderer.fill_quad(quad, c);
            }
        };
        fill(renderer, bounds, &bounds, color(ui.background));
        fill(renderer, areas.middle, &bounds, color(ui.background));

        // The colors of the changed blocks, and the filler.
        let sides = [(git.removed, 0), (git.added, 1)];
        for block in self.blocks_in(&rows).iter().filter(|b| b.hunk.is_some()) {
            for (tint, i) in sides {
                let lines = if i == 0 { &block.old } else { &block.new };
                let area = areas.sides[i].0;
                let band = |from: usize, to: usize| Rectangle {
                    y: row_y(from),
                    height: (to - from) as f32 * style.line_height,
                    ..area
                };
                let end = block.row + lines.len();
                let tint = Color {
                    a: 0.16,
                    ..color(tint)
                };
                fill(renderer, band(block.row, end), &area, tint);
                let empty = Color {
                    a: 0.1,
                    ..color(ui.muted)
                };
                fill(renderer, band(end, block.row + block.rows()), &area, empty);
            }
        }

        // Highlighting before the fonts are locked.
        let shown: Vec<_> = self.lines_in(&rows).collect();
        let range = |pick: fn(&Row) -> Option<usize>| {
            let first = shown.iter().find_map(pick).unwrap_or(0);
            let last = shown.iter().rev().find_map(pick);
            first..last.map_or(first, |l| l + 1)
        };
        let ranges = [range(|r| r.1), range(|r| r.2)];
        let spans = [
            Self::spans(&self.old, &ranges[0]),
            Self::spans(&self.new, &ranges[1]),
        ];
        let mut fonts = lock_fonts();
        let mut cache = state.cache.borrow_mut();
        let mut texts: [Vec<(usize, usize, Arc<LineLayout>)>; 2] = Default::default();
        for &(row, old, new) in &shown {
            let lines = [(self.old.text, old), (self.new.text, new)];
            let lines = lines.map(|(rope, line)| line.map(|l| (l, shown_text(rope, l))));
            let mut layouts = [None, None];
            for (i, line) in lines.iter().enumerate() {
                let Some((line, text)) = line else { continue };
                let spans = spans[i].get(line - ranges[i].start);
                let syntax = Some(&self.theme.syntax);
                let spans = spans.map_or(&[][..], Vec::as_slice);
                let layout = cache.get_colored(fonts.raw(), style, text, spans, syntax);
                layouts[i] = Some(layout.clone());
                texts[i].push((row, *line, layout));
            }
            // What changed inside a line that has a counterpart.
            let ([Some((_, a)), Some((_, b))], [Some(la), Some(lb)]) = (&lines, &layouts) else {
                continue;
            };
            if a == b {
                continue;
            }
            let (ra, rb) = changed_bytes(a, b);
            if (ra.start, ra.end) == (0, a.len()) && rb.len() == b.len() {
                continue;
            }
            for ((bytes, line), (tint, i)) in [(ra, la), (rb, lb)].into_iter().zip(sides) {
                let area = areas.sides[i].1;
                let x = area.x - state.scroll.x;
                let (x1, x2) = (line.x_for_byte(bytes.start), line.x_for_byte(bytes.end));
                let rect = Rectangle::new(
                    Point::new(x + x1, row_y(row)),
                    Size::new(x2 - x1, style.line_height),
                );
                let tint = Color {
                    a: 0.3,
                    ..color(tint)
                };
                fill(renderer, rect, &area, tint);
            }
        }

        // The texts and their line numbers, each clipped by its layer.
        for (i, side) in texts.iter().enumerate() {
            let (all, text) = areas.sides[i];
            renderer.with_layer(text, |renderer| {
                for (row, _, layout) in side {
                    renderer.fill_raw(Raw {
                        buffer: Arc::downgrade(&layout.buffer),
                        position: Point::new((text.x - state.scroll.x).round(), row_y(*row)),
                        color: color(ui.foreground),
                        clip_bounds: text,
                    });
                }
            });
            let gutter = Rectangle {
                width: text.x - all.x,
                ..all
            };
            renderer.with_layer(gutter, |renderer| {
                for (row, line, _) in side {
                    let block = self.blocks_in(&(*row..row + 1)).first();
                    let changed = block.is_some_and(|b| b.hunk.is_some());
                    let number = cache.get(fonts.raw(), style, &(line + 1).to_string());
                    let right = text.x - 2.0 * style.char_width;
                    let mut put = |layout: &LineLayout, x: f32, c| {
                        renderer.fill_raw(Raw {
                            buffer: Arc::downgrade(&layout.buffer),
                            position: Point::new(x.round(), row_y(*row)),
                            color: c,
                            clip_bounds: gutter,
                        });
                    };
                    let c = if changed {
                        ui.line_number_active
                    } else {
                        ui.line_number
                    };
                    put(&number, right - number.width, color(c));
                    if changed {
                        let sign = cache.get(fonts.raw(), style, ["-", "+"][i]);
                        put(&sign, right + 0.4 * style.char_width, color(sides[i].0));
                    }
                }
            });
        }

        let hovered = cursor
            .position_over(bounds)
            .and_then(|p| self.arrow_at(state, bounds, p));
        renderer.with_layer(areas.middle, |renderer| {
            let arrow = cache.get(fonts.raw(), style, "→");
            for block in self.blocks_in(&rows) {
                if !self.revertible || block.hunk.is_none() || block.row < rows.start {
                    continue;
                }
                let x = areas.middle.x + (MIDDLE - arrow.width) / 2.0;
                let c = if block.hunk == hovered {
                    ui.foreground
                } else {
                    ui.muted
                };
                renderer.fill_raw(Raw {
                    buffer: Arc::downgrade(&arrow.buffer),
                    position: Point::new(x.round(), row_y(block.row)),
                    color: color(c),
                    clip_bounds: areas.middle,
                });
            }
        });
        cache.end_frame();
        drop((fonts, cache));

        renderer.with_layer(areas.track, |renderer| {
            // Where the changes are, in the whole text.
            let track = areas.track;
            let total = (self.rows() as f32 * style.line_height).max(track.height);
            let y_of = |row: usize| (row as f32 * style.line_height / total * track.height).round();
            let mut last = -1.0;
            for block in self.blocks.iter().filter(|b| b.hunk.is_some()) {
                let (from, to) = (y_of(block.row), y_of(block.row + block.rows()));
                let end = to.max(from + 2.0);
                if end <= last {
                    continue;
                }
                last = end;
                let tint = match block.kind() {
                    Kind::Added => git.added,
                    Kind::Modified => git.modified,
                    Kind::Removed => git.removed,
                };
                let mark = Rectangle {
                    x: track.x + 2.0,
                    y: track.y + from,
                    width: track.width - 4.0,
                    height: end - from,
                };
                fill(renderer, mark, &track, color(tint));
            }
            if let Some(bar) = self.scrollbar(state, style, &areas) {
                let active = state.thumb_grab.is_some() || cursor.is_over(track);
                let mut thumb = color(ui.muted);
                thumb.a *= if active { 0.6 } else { 0.35 };
                fill(renderer, bar.thumb, &track, thumb);
            }
        });
    }
}

impl<'a, Message: 'a> From<DiffView<'a, Message>> for Element<'a, Message, Theme, Renderer> {
    fn from(view: DiffView<'a, Message>) -> Self {
        Element::new(view)
    }
}

/// The text of a line, up to what can be shaped in time: the rest of a very
/// long one is not shown.
fn shown_text(rope: &Rope, line: usize) -> String {
    let (start, end) = (line_start(rope, line), line_end(rope, line));
    rope.slice(start..end.min(start + LONG_LINE)).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(old: &str, new: &str) -> Vec<(usize, Range<usize>, Range<usize>, bool)> {
        let hunks = editor_git::hunks(old, new);
        blocks(&Rope::from_str(old), &Rope::from_str(new), &hunks)
            .into_iter()
            .map(|b| (b.row, b.old, b.new, b.hunk.is_some()))
            .collect()
    }

    #[test]
    fn lines_are_aligned() {
        assert_eq!(
            rows("a\nb\nc\nd\n", "a\nB\nB\nc\nd\n"),
            [
                (0, 0..1, 0..1, false),
                (1, 1..2, 1..3, true),
                (3, 2..4, 3..5, false)
            ]
        );
        assert_eq!(rows("a\n", ""), [(0, 0..1, 0..0, true)]);
        assert_eq!(rows("", ""), []);
        // Lines added after one that had no `\n`: that one is the same.
        assert_eq!(
            rows("a\nb", "a\nb\n\nc"),
            [
                (0, 0..1, 0..1, false),
                (1, 1..2, 1..2, false),
                (2, 2..2, 2..4, true)
            ]
        );
        // Only the `\n`: it must show.
        assert_eq!(
            rows("a\nb", "a\nb\n"),
            [(0, 0..1, 0..1, false), (1, 1..2, 1..2, true)]
        );
    }

    #[test]
    fn the_changed_part_of_a_line() {
        assert_eq!(changed_bytes("let a = 1;", "let è = 1;"), (4..5, 4..6));
        assert_eq!(changed_bytes("aa", "aaa"), (2..2, 2..3));
        assert_eq!(changed_bytes("x", "y"), (0..1, 0..1));
    }
}
