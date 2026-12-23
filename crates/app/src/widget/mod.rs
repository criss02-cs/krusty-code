//! Widget editor: disegna un `Document` e traduce gli input in comandi.
//! Non contiene logica di editing.

pub mod clip;
pub mod diff;
pub mod fold;
mod inlay;
pub mod layout;
mod long;
pub mod row_tools;
pub mod terminal;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use editor_core::folding;
use editor_core::grapheme::{line_end, line_start, line_text, visual_col};
use editor_core::ropey::Rope;
use editor_core::{
    Command, DocId, Document, Movement, PaneId, Range, Rows, Searcher, Selection, Unit,
};
use editor_git::Kind;
use editor_syntax::{Span, Syntax};
use iced::advanced::graphics::text::cosmic_text::FontSystem;
use iced::advanced::graphics::text::{Raw, Renderer as _};
use iced::advanced::input_method::{self, InputMethod};
use iced::advanced::layout::{Layout, Limits, Node};
use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::svg::{self, Renderer as _};
use iced::advanced::widget::operation::Focusable;
use iced::advanced::widget::{Id, Operation, Tree, Widget, tree};
use iced::advanced::{Clipboard, Shell, mouse, overlay};
use iced::{
    Color, Element, Event, Length, Point, Rectangle, Size, Theme, Vector, keyboard, window,
};

use crate::commands::Cmd;
use crate::diagnostics::{Diagnostic, Severity};
use crate::frame_times::FrameTimes;
use editor_core::conflict::Conflict;

use crate::keymap::{self, Action, Keymap};
use crate::lightbulb::Bulb;
use crate::occurrences::Shown;
use crate::semantic::{self, Token};
use crate::session::Scrolls;
use crate::theme::{AppTheme, LINK, color};
use crate::ui::{self, Icon};
pub use inlay::Hint;
pub use layout::Font;
pub use layout::lock_fonts;
use layout::{LineCache, TextStyle};
pub use long::LONG_LINE;
use long::{LongLines, Piece, is_long};

type Renderer = iced::Renderer;

/// Righe per tacca della rotella.
const WHEEL_LINES: f32 = 3.0;
const BLINK_INTERVAL: Duration = Duration::from_millis(530);
const CURSOR_WIDTH: f32 = 2.0;
/// The marks of the changes, at the right edge of the gutter.
const CHANGE_WIDTH: f32 = 3.0;
const BULB_SIZE: f32 = 12.0;
/// Diameter of a breakpoint, in the same strip as the lightbulb.
const BREAKPOINT_SIZE: f32 = 10.0;
/// The arrow of a block, between the numbers and the marks of the changes.
const FOLD_SIZE: f32 = 12.0;
/// The `…` after a folded line.
const FOLD_PATCH: Size = Size::new(20.0, 14.0);
/// Colonne di margine lasciate a destra/sinistra del cursore nello scroll.
const SCROLL_MARGIN_COLS: f32 = 4.0;
/// Width of the vertical scrollbar, over the right edge of the text.
const SCROLLBAR_WIDTH: f32 = 12.0;
/// The thumb never gets shorter than this.
const THUMB_MIN: f32 = 24.0;
/// Righe evidenziate in più sopra e sotto la vista: piccoli scroll non
/// richiedono una nuova query.
const HIGHLIGHT_MARGIN_LINES: usize = 30;

/// Mouse fermo per tanto su un simbolo: tooltip delle diagnostiche e hover.
const HOVER_DELAY: Duration = Duration::from_millis(500);
/// Pixel di movimento tollerati prima di chiudere il popup.
const HOVER_SLOP: f32 = 4.0;
/// Dimensioni massime del popup.
const POPUP_MAX: Size = Size::new(640.0, 360.0);

/// Per dare il focus all'editor del pannello attivo con
/// `widget::operation::focus`.
pub const EDITOR_ID: Id = Id::new("editor");

/// Un'azione richiesta dall'utente, con il contesto che solo la vista conosce.
#[derive(Debug, Clone)]
pub struct Edit {
    pub action: Action,
    pub page_lines: usize,
}

/// What the mouse does over the text, beyond editing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pointer {
    /// Still for [`HOVER_DELAY`] over char `pos` (on the text, not past the
    /// end of a line).
    Rest { pos: usize },
    /// Moved while a popup is shown: it must go.
    Moved,
    /// Ctrl+click (Cmd on macOS) on char `pos`: go to its definition.
    Definition { pos: usize },
    /// The mouse is over char `pos` with Ctrl held: is it a link? `None`:
    /// Ctrl released, or the mouse left the text.
    Link { pos: Option<usize> },
    /// A click on the mark of a change (its index in those given to the
    /// widget), at this line.
    Change { index: usize, line: usize },
    /// A click on the lightbulb.
    Bulb,
    /// A click where the breakpoint of this line is, or would be.
    Breakpoint { line: usize },
    /// A click on the arrow of a block, or on the `…` of a folded one.
    Fold { line: usize },
    /// A press that edits nothing (the scrollbar) in an inactive pane.
    Focus,
}

/// A popup anchored at a char of the document, drawn as an overlay above
/// everything: diagnostics and hover, signature help (above the line),
/// completion and rename (below it).
pub struct Popup<'a, Message> {
    pub anchor: usize,
    /// Below the anchor's line if there is room (otherwise above), or the
    /// other way round.
    pub below: bool,
    /// The mouse can go into it (to scroll it) without closing it.
    pub reachable: bool,
    pub content: Element<'a, Message, Theme, Renderer>,
}

/// Lines marked in the gutter; none (`Kind::Removed`): something was
/// removed before the first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub lines: std::ops::Range<usize>,
    pub kind: Kind,
}

pub struct EditorView<'a, Message> {
    id: DocId,
    doc: &'a Document,
    pane: PaneId,
    /// The pane with the focus: it follows its cursor, the others stay on
    /// the lines they show.
    active: bool,
    on_edit: Box<dyn Fn(Edit) -> Message + 'a>,
    on_pointer: Option<Box<dyn Fn(Pointer) -> Message + 'a>>,
    /// Told where the view is when it scrolls: the first line over the last.
    on_scroll: Option<Box<dyn Fn(f32) -> Message + 'a>>,
    /// Popups, each with its own tree: a popup with state (the rename
    /// field) must keep its place in the list while it is open.
    popups: Vec<Popup<'a, Message>>,
    /// When it changes, the view is centered on the primary cursor.
    center: u64,
    /// Matches of this search are highlighted (only on the visible lines).
    search: Option<&'a Searcher>,
    /// Syntax highlighting, if the document has a language.
    syntax: Option<&'a Syntax>,
    theme: &'a AppTheme,
    /// Diagnostics of the document, sorted by start.
    diagnostics: &'a [Diagnostic],
    /// The names the server knows, sorted: their colors over `syntax`.
    tokens: Arc<Vec<Token>>,
    /// Drawn between the text, sorted.
    hints: Arc<Vec<Hint>>,
    /// The messages at the end of their lines.
    inline_messages: bool,
    /// The occurrences of the symbol at the cursor.
    occurrences: Option<&'a Shown>,
    /// There is something to do at the cursor's line.
    bulb: Option<Bulb>,
    /// Line and whether the program can stop there; `None`: it is not code.
    breakpoints: Option<Vec<(usize, bool)>>,
    /// The line the program is stopped at; false: it is a caller's.
    stopped: Option<(usize, bool)>,
    /// The two versions git left in the text, in order.
    conflicts: &'a [Conflict],
    /// Lines changed since the last commit, in order.
    changes: Vec<Change>,
    font: Option<&'a Font>,
    keymap: Option<&'a Keymap>,
    /// The first key of a two-key shortcut was pressed: the app takes the
    /// next one.
    chord_pending: bool,
    /// Chars shown as a link (Ctrl over a symbol with a definition).
    link: Option<(usize, usize)>,
    /// Every match of the search, sorted, marked on the scrollbar.
    search_marks: &'a [(usize, usize)],
    times: Option<&'a FrameTimes>,
    /// Where the scroll is kept for the session.
    scrolls: Option<&'a Scrolls>,
}

impl<'a, Message> EditorView<'a, Message> {
    pub fn search(mut self, searcher: Option<&'a Searcher>) -> Self {
        self.search = searcher;
        self
    }

    pub fn syntax(mut self, syntax: Option<&'a Syntax>) -> Self {
        self.syntax = syntax;
        self
    }

    pub fn keymap(mut self, keymap: &'a Keymap, chord_pending: bool) -> Self {
        self.keymap = Some(keymap);
        self.chord_pending = chord_pending;
        self
    }

    pub fn font(mut self, font: &'a Font) -> Self {
        self.font = Some(font);
        self
    }

    pub fn diagnostics(mut self, diagnostics: &'a [Diagnostic]) -> Self {
        self.diagnostics = diagnostics;
        self
    }

    pub fn tokens(mut self, tokens: Arc<Vec<Token>>) -> Self {
        self.tokens = tokens;
        self
    }

    pub fn hints(mut self, hints: Arc<Vec<Hint>>) -> Self {
        self.hints = hints;
        self
    }

    pub fn occurrences(mut self, shown: Option<&'a Shown>) -> Self {
        self.occurrences = shown;
        self
    }

    pub fn bulb(mut self, bulb: Option<Bulb>) -> Self {
        self.bulb = bulb;
        self
    }

    pub fn breakpoints(mut self, breakpoints: Option<Vec<(usize, bool)>>) -> Self {
        self.breakpoints = breakpoints;
        self
    }

    pub fn conflicts(mut self, conflicts: &'a [Conflict]) -> Self {
        self.conflicts = conflicts;
        self
    }

    pub fn stopped(mut self, line: Option<(usize, bool)>) -> Self {
        self.stopped = line;
        self
    }

    pub fn inline_messages(mut self, on: bool) -> Self {
        self.inline_messages = on;
        self
    }

    pub fn changes(mut self, changes: Vec<Change>) -> Self {
        self.changes = changes;
        self
    }

    pub fn on_scroll(mut self, f: impl Fn(f32) -> Message + 'a) -> Self {
        self.on_scroll = Some(Box::new(f));
        self
    }

    pub fn on_pointer(mut self, f: impl Fn(Pointer) -> Message + 'a) -> Self {
        self.on_pointer = Some(Box::new(f));
        self
    }

    pub fn popups(mut self, popups: Vec<Popup<'a, Message>>) -> Self {
        self.popups = popups;
        self
    }

    /// Who wants to know how long drawing takes.
    pub fn times(mut self, times: &'a FrameTimes) -> Self {
        self.times = Some(times);
        self
    }

    pub fn scrolls(mut self, scrolls: &'a Scrolls) -> Self {
        self.scrolls = Some(scrolls);
        self
    }

    pub fn search_marks(mut self, matches: &'a [(usize, usize)]) -> Self {
        self.search_marks = matches;
        self
    }

    pub fn link(mut self, range: Option<(usize, usize)>) -> Self {
        self.link = range;
        self
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// Centers the view of the active pane on the cursor whenever `generation` changes.
    pub fn center(mut self, generation: u64) -> Self {
        self.center = generation;
        self
    }
}

pub fn editor_view<'a, Message>(
    id: DocId,
    doc: &'a Document,
    pane: PaneId,
    theme: &'a AppTheme,
    on_edit: impl Fn(Edit) -> Message + 'a,
) -> EditorView<'a, Message> {
    EditorView {
        id,
        doc,
        pane,
        active: true,
        theme,
        on_edit: Box::new(on_edit),
        on_pointer: None,
        on_scroll: None,
        popups: Vec::new(),
        center: 0,
        search: None,
        syntax: None,
        diagnostics: &[],
        tokens: Arc::default(),
        hints: Arc::default(),
        inline_messages: false,
        occurrences: None,
        bulb: None,
        breakpoints: None,
        stopped: None,
        conflicts: &[],
        changes: Vec::new(),
        font: None,
        keymap: None,
        chord_pending: false,
        link: None,
        search_marks: &[],
        scrolls: None,
        times: None,
    }
}

/// Span di highlight di un blocco di righe intorno alla vista, validi per un
/// documento, una revisione del testo e una generazione dell'albero. Lo
/// scroll e il lampeggio li riusano; una modifica o un nuovo albero li
/// ricalcola (una query sulle sole righe visibili, sotto il millisecondo).
#[derive(Debug, Default)]
struct HighlightCache {
    key: Option<(DocId, u64, u64)>,
    tokens: Arc<Vec<Token>>,
    /// The first line of each block, and its lines.
    blocks: Vec<(usize, Vec<Vec<Span>>)>,
}

/// The lines on screen, in order: not all adjacent if something is folded.
#[derive(Debug, Clone, Default)]
struct Visible(Vec<usize>);

impl Visible {
    fn contains(&self, line: usize) -> bool {
        self.index(line).is_some()
    }

    fn index(&self, line: usize) -> Option<usize> {
        self.0.binary_search(&line).ok()
    }

    fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.0.iter().copied()
    }

    /// The first and the last.
    fn ends(&self) -> Option<(usize, usize)> {
        Some((*self.0.first()?, *self.0.last()?))
    }

    /// Those on screen among `from..to`.
    fn among(&self, from: usize, to: usize) -> &[usize] {
        let start = self.0.partition_point(|l| *l < from);
        let end = self.0.partition_point(|l| *l < to);
        &self.0[start..end.max(start)]
    }

    /// The adjacent ones together.
    fn runs(&self) -> Vec<std::ops::Range<usize>> {
        let adjacent = self.0.chunk_by(|a, b| a + 1 == *b);
        adjacent.map(|run| run[0]..run[0] + run.len()).collect()
    }
}

impl HighlightCache {
    /// Finds the spans of the lines in `visible`, for [`Self::spans`].
    fn prepare(
        &mut self,
        id: DocId,
        doc: &Document,
        syntax: &Syntax,
        tokens: &Arc<Vec<Token>>,
        visible: &Visible,
    ) {
        let key = Some((id, doc.revision(), syntax.generation()));
        let runs = visible.runs();
        if self.key != key
            || !Arc::ptr_eq(&self.tokens, tokens)
            || self.blocks.len() > 2 * runs.len() + 8
        {
            self.blocks.clear();
            self.key = key;
            self.tokens = tokens.clone();
        }
        // Between folded blocks a margin would be mostly hidden lines.
        let margin = if runs.len() == 1 {
            HIGHLIGHT_MARGIN_LINES
        } else {
            0
        };
        for run in runs {
            let covers = |(first, lines): &(usize, Vec<_>)| {
                *first <= run.start && run.end <= first + lines.len()
            };
            if self.blocks.iter().any(covers) {
                continue;
            }
            let first = run.start.saturating_sub(margin);
            let rope = doc.rope();
            let end = (run.end + margin).min(rope.len_lines());
            let mut lines: Vec<Vec<Span>> = Vec::new();
            // Long lines are not colored: asking for them would take too long.
            let mut from = first;
            while from < end {
                let to = (from..end).find(|l| is_long(rope, *l)).unwrap_or(end);
                if from < to {
                    lines.extend(syntax.highlight_lines(rope, from..to));
                }
                lines.resize(to - first, Vec::new());
                if to < end {
                    lines.push(Vec::new());
                }
                from = to + 1;
            }
            for (line, spans) in (first..).zip(&mut lines) {
                let tokens = token_spans(rope, line, tokens);
                if !tokens.is_empty() {
                    *spans = semantic::over(spans, &tokens);
                }
            }
            self.blocks.push((first, lines));
        }
    }

    fn spans(&self, line: usize) -> &[Span] {
        let of = |(first, lines): &(usize, Vec<Vec<Span>>)| {
            line.checked_sub(*first).filter(|i| *i < lines.len())
        };
        let found = self.blocks.iter().find_map(|b| Some(&b.1[of(b)?]));
        found.map_or(&[], Vec::as_slice)
    }
}

#[derive(Debug)]
struct State {
    /// Initialized in `layout`, the first place with mutable access to the tree.
    style: Option<TextStyle>,
    /// The theme the cached layouts were colored with.
    theme_generation: u64,
    cache: RefCell<LineCache>,
    highlights: RefCell<HighlightCache>,
    long_lines: RefCell<LongLines>,
    /// For the messages at the end of the lines.
    cuts: RefCell<row_tools::Cuts>,
    /// Those of the view, for whoever measures a line.
    hints: Arc<Vec<Hint>>,
    /// Where each line is, with the folded blocks of the view.
    rows: Rows,
    /// The rows just changed: the line that was the first on screen, and how
    /// much of it was above, to put it back there.
    first_line: Option<(usize, f32)>,
    /// The width of the widget: how much of a long line is shaped.
    width: f32,
    /// Scroll in pixels (logical).
    scroll: Vector,
    modifiers: keyboard::Modifiers,
    is_focused: bool,
    is_window_focused: bool,
    /// The blink cycle restarts here, so the cursor is solid while typing.
    blink_start: Instant,
    now: Instant,
    /// (revision, primary head) last seen: a change means the cursor moved
    /// and the view must follow it.
    last_seen: Option<(u64, usize)>,
    /// The last fraction given to `on_scroll`.
    told_scroll: Option<f32>,
    /// Testo in composizione dell'IME (disegnato da iced sopra al cursore).
    preedit: Option<input_method::Preedit>,
    /// Left button held after a click in the editor: moving extends the selection.
    is_dragging: bool,
    /// Alt+drag selects columns: where it started and the last corner.
    drag_columns: Option<((usize, usize), (usize, usize))>,
    /// After a double or triple click the drag goes by words or lines: the
    /// unit, where it started, where the mouse was last.
    drag_unit: Option<(Unit, usize, usize)>,
    last_click: Option<mouse::Click>,
    /// "Select all" was just asked: the view stays where it is.
    hold: bool,
    /// The document shown: `scroll` and `last_seen` belong to it.
    doc_id: Option<DocId>,
    /// Scroll and `last_seen` of the other documents, restored when they
    /// are shown again.
    views: HashMap<DocId, (Vector, Option<(u64, usize)>)>,
    /// Where the mouse stopped over the text, since when, and whether
    /// `Pointer::Rest` was already sent for it.
    hover: Option<(Point, Instant, bool)>,
    /// The last `center` generation applied.
    centered: u64,
    /// The char last sent with `Pointer::Link` (`None`: no link asked).
    link_pos: Option<usize>,
    /// Dragging a scrollbar's thumb (vertical or not), grabbed this far
    /// from its start.
    thumb_grab: Option<(bool, f32)>,
    /// The mouse is over the scrollbar (drawn brighter).
    over_scrollbar: bool,
    /// The line whose breakpoint is under the mouse.
    over_strip: Option<usize>,
    /// The mouse is over the gutter: it shows what can be folded.
    over_gutter: bool,
    /// Where the reachable popup was last drawn, in the window.
    reachable: Cell<Rectangle>,
}

impl Default for State {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            style: None,
            theme_generation: 0,
            cache: RefCell::default(),
            highlights: RefCell::default(),
            long_lines: RefCell::default(),
            cuts: RefCell::default(),
            hints: Arc::default(),
            rows: Rows::default(),
            first_line: None,
            width: 0.0,
            scroll: Vector::ZERO,
            modifiers: keyboard::Modifiers::default(),
            is_focused: false,
            is_window_focused: true,
            blink_start: now,
            now,
            last_seen: None,
            told_scroll: None,
            preedit: None,
            is_dragging: false,
            drag_columns: None,
            drag_unit: None,
            last_click: None,
            hold: false,
            doc_id: None,
            views: HashMap::new(),
            hover: None,
            link_pos: None,
            thumb_grab: None,
            over_scrollbar: false,
            over_strip: None,
            over_gutter: false,
            reachable: Cell::default(),
            centered: 0,
        }
    }
}

/// Aree del widget: gutter dei numeri di riga e area del testo.
#[derive(Debug, Clone, Copy)]
struct Scrollbar {
    track: Rectangle,
    thumb: Rectangle,
    /// The largest scroll on this axis.
    max: f32,
    vertical: bool,
}

impl Scrollbar {
    /// `view`: the visible length of the content; `max`: the largest scroll.
    fn new(track: Rectangle, view: f32, max: f32, scroll: f32, vertical: bool) -> Self {
        let len = if vertical { track.height } else { track.width };
        let thumb_len = (len * view / (max + view)).clamp(THUMB_MIN.min(len), len);
        let at = (len - thumb_len) * (scroll / max).clamp(0.0, 1.0);
        let thumb = if vertical {
            Rectangle {
                y: track.y + at,
                height: thumb_len,
                ..track
            }
        } else {
            Rectangle {
                x: track.x + at,
                width: thumb_len,
                ..track
            }
        };
        Self {
            track,
            thumb,
            max,
            vertical,
        }
    }

    /// The coordinate of `p` along the bar.
    fn along(&self, p: Point) -> f32 {
        if self.vertical { p.y } else { p.x }
    }

    fn thumb_start(&self) -> f32 {
        if self.vertical {
            self.thumb.y
        } else {
            self.thumb.x
        }
    }

    fn thumb_len(&self) -> f32 {
        if self.vertical {
            self.thumb.height
        } else {
            self.thumb.width
        }
    }

    /// The scroll that puts the thumb's start at `at`.
    fn scroll_for(&self, at: f32) -> f32 {
        let (start, len) = if self.vertical {
            (self.track.y, self.track.height)
        } else {
            (self.track.x, self.track.width)
        };
        let travel = len - self.thumb_len();
        if travel > 0.0 {
            ((at - start) / travel).clamp(0.0, 1.0) * self.max
        } else {
            0.0
        }
    }
}

struct Geometry {
    gutter: Rectangle,
    text: Rectangle,
    /// X where column 0 of the text starts when not scrolled.
    origin_x: f32,
}

impl Geometry {
    fn new(bounds: Rectangle, style: &TextStyle, line_count: usize) -> Self {
        let digits = line_count.max(1).ilog10() as f32 + 1.0;
        let gutter_width = (digits.max(3.0) + 4.5) * style.char_width;
        let gutter = Rectangle {
            width: gutter_width.min(bounds.width),
            ..bounds
        };
        let text = Rectangle {
            x: bounds.x + gutter.width,
            width: (bounds.width - gutter.width).max(0.0),
            ..bounds
        };
        let origin_x = text.x + (style.char_width * 0.5).round();
        Self {
            gutter,
            text,
            origin_x,
        }
    }
}

impl Focusable for State {
    fn is_focused(&self) -> bool {
        self.is_focused
    }

    fn focus(&mut self) {
        self.is_focused = true;
        self.blink_start = Instant::now();
    }

    fn unfocus(&mut self) {
        self.is_focused = false;
        self.is_dragging = false;
        self.drag_columns = None;
    }
}

impl State {
    fn style(&self) -> Option<&TextStyle> {
        self.style.as_ref()
    }

    /// Swaps the per-document view state when another document is shown.
    /// `first`: the scroll (line, pixels) of a document never shown here.
    fn show_doc(&mut self, id: DocId, first: Option<(f32, f32)>) {
        if self.doc_id == Some(id) {
            return;
        }
        if let Some(old) = self.doc_id {
            self.views.insert(old, (self.scroll, self.last_seen));
        }
        (self.scroll, self.last_seen) = self.views.remove(&id).unwrap_or_else(|| {
            let line_height = self.style().map_or(0.0, |s| s.line_height);
            let (line, x) = first.unwrap_or_default();
            let row = self.rows.row_of(line as usize) as f32 + line.fract();
            (Vector::new(x, row * line_height), None)
        });
        self.doc_id = Some(id);
        self.is_dragging = false;
        self.drag_columns = None;
        self.preedit = None;
    }

    /// The lines intersecting the viewport.
    fn visible_lines(&self, height: f32, line_count: usize) -> Visible {
        let Some(style) = self.style() else {
            return Visible::default();
        };
        let count = self.rows.count(line_count);
        let first = (self.scroll.y / style.line_height).floor().max(0.0) as usize;
        let last = ((self.scroll.y + height) / style.line_height).ceil() as usize + 1;
        let rows = first.min(count)..last.min(count);
        Visible(rows.map(|row| self.rows.line_of(row)).collect())
    }

    fn page_lines(&self, height: f32) -> usize {
        self.style().map_or(1, |s| {
            ((height / s.line_height).floor() as usize)
                .saturating_sub(1)
                .max(1)
        })
    }

    /// The layout of a line; of a long one, only what is in view.
    fn piece(
        &self,
        fonts: &mut FontSystem,
        cache: &mut LineCache,
        style: &TextStyle,
        doc: &Document,
        line: usize,
    ) -> Piece {
        let rope = doc.rope();
        if !is_long(rope, line) {
            let text = line_text(rope, line);
            let (text, _, slots) = inlay::weave(&text, &[], rope, line, &self.hints);
            return Piece::whole(cache.get(fonts, style, &text), slots);
        }
        let columns = self.long_lines.borrow_mut().get(self.doc_id, doc, line);
        let cells = |x: f32| (x / style.char_width).max(0.0) as usize;
        let (bytes, column) = columns.window(cells(self.scroll.x), cells(self.width) + 1);
        let start = rope.line_to_byte(line);
        let text = rope.byte_slice(start + bytes.start..start + bytes.end);
        let layout = cache.get(fonts, style, &text.to_string());
        Piece::part(layout, columns, bytes, column, style.char_width)
    }

    /// The piece of the line of char `pos`, and the caret's x in it.
    fn caret(&self, doc: &Document, pos: usize) -> Option<(Piece, f32)> {
        let style = self.style()?;
        let rope = doc.rope();
        let line = rope.char_to_line(pos);
        let byte = rope.char_to_byte(pos) - rope.line_to_byte(line);
        let mut fonts = lock_fonts();
        let mut cache = self.cache.borrow_mut();
        let piece = self.piece(fonts.raw(), &mut cache, style, doc, line);
        let x = piece.x_for_byte(byte);
        Some((piece, x))
    }

    /// X of the caret at char `pos` on screen, if the text starts at
    /// `origin_x` when not scrolled.
    fn caret_x(&self, doc: &Document, pos: usize, origin_x: f32) -> f32 {
        self.caret(doc, pos)
            .map_or(origin_x, |(p, x)| p.left(origin_x, self.scroll.x) + x)
    }

    /// Char offset under `point` (absolute window coordinates).
    fn pos_at(&self, doc: &Document, bounds: Rectangle, point: Point) -> usize {
        let Some(style) = self.style() else {
            return 0;
        };
        let rope = doc.rope();
        let geo = Geometry::new(bounds, style, rope.len_lines());
        let y = point.y - bounds.y + self.scroll.y;
        let row = (y / style.line_height).floor().max(0.0) as usize;
        let last = self.rows.count(rope.len_lines()) - 1;
        if row > last {
            return line_end(rope, self.rows.line_of(last));
        }
        let line = self.rows.line_of(row);
        let mut fonts = lock_fonts();
        let mut cache = self.cache.borrow_mut();
        let piece = self.piece(fonts.raw(), &mut cache, style, doc, line);
        let x = point.x - piece.left(geo.origin_x, self.scroll.x);
        let byte = rope.line_to_byte(line) + piece.byte_at_x(x, style.line_height);
        rope.byte_to_char(byte.min(rope.len_bytes()))
            .min(line_end(rope, line))
    }

    /// The line and the visual column at `point`, also past the end of the
    /// line: a corner of a rectangle.
    fn corner_at(&self, doc: &Document, bounds: Rectangle, point: Point) -> (usize, usize) {
        let Some(style) = self.style() else {
            return (0, 0);
        };
        let rope = doc.rope();
        let geo = Geometry::new(bounds, style, rope.len_lines());
        let y = ((point.y - bounds.y + self.scroll.y) / style.line_height).max(0.0);
        let row = (y as usize).min(self.rows.count(rope.len_lines()) - 1);
        let line = self.rows.line_of(row);
        let past = {
            let mut fonts = lock_fonts();
            let mut cache = self.cache.borrow_mut();
            let piece = self.piece(fonts.raw(), &mut cache, style, doc, line);
            point.x - piece.left(geo.origin_x, self.scroll.x) - piece.end()
        };
        if past > 0.0 {
            let more = (past / style.char_width).round() as usize;
            return (line, visual_col(rope, line_end(rope, line)) + more);
        }
        // On the line, not below the last one.
        let y = bounds.y - self.scroll.y + (row as f32 + 0.5) * style.line_height;
        let pos = self.pos_at(doc, bounds, Point::new(point.x, y));
        (line, visual_col(rope, pos))
    }

    /// The line at the height of `point`, if there is one.
    fn line_at(&self, doc: &Document, bounds: Rectangle, point: Point) -> Option<usize> {
        let row = ((point.y - bounds.y + self.scroll.y) / self.style()?.line_height).floor();
        (row >= 0.0 && (row as usize) < self.rows.count(doc.rope().len_lines()))
            .then(|| self.rows.line_of(row as usize))
    }

    /// The char under `point` if it is on the text of a line (not past its
    /// end nor below the last line).
    fn text_at(&self, doc: &Document, bounds: Rectangle, point: Point) -> Option<usize> {
        let style = self.style()?;
        let rope = doc.rope();
        let geo = Geometry::new(bounds, style, rope.len_lines());
        let line = self.line_at(doc, bounds, point)?;
        {
            let mut fonts = lock_fonts();
            let mut cache = self.cache.borrow_mut();
            let piece = self.piece(fonts.raw(), &mut cache, style, doc, line);
            let x = point.x - piece.left(geo.origin_x, self.scroll.x);
            let start = -piece.start() as f32;
            if x < start || x >= piece.end() {
                return None;
            }
        }
        // The char whose cell contains the point (not the nearest boundary).
        let pos = self.pos_at(doc, bounds, point);
        let x_pos = self.caret_x(doc, pos, geo.origin_x);
        Some(if x_pos > point.x && pos > 0 {
            pos - 1
        } else {
            pos
        })
    }

    /// Top-left (absolute) of char `pos` and the line height, if its line
    /// is in view.
    fn char_point(&self, doc: &Document, bounds: Rectangle, pos: usize) -> Option<Point> {
        let style = self.style()?;
        let rope = doc.rope();
        let geo = Geometry::new(bounds, style, rope.len_lines());
        let row = self
            .rows
            .row_of(rope.char_to_line(pos.min(rope.len_chars())));
        let y = bounds.y + row as f32 * style.line_height - self.scroll.y;
        let x = self.caret_x(doc, pos, geo.origin_x);
        (y + style.line_height >= bounds.y && y <= bounds.y + bounds.height)
            .then(|| Point::new(x.clamp(geo.text.x, geo.text.x + geo.text.width), y))
    }

    /// Width of the widest visible line plus the margin: how far the text
    /// reaches horizontally (measuring every line of a large file would
    /// cost too much).
    fn content_width(&self, doc: &Document, bounds: Rectangle) -> f32 {
        let Some(style) = self.style() else {
            return 0.0;
        };
        let rope = doc.rope();
        let mut fonts = lock_fonts();
        let mut cache = self.cache.borrow_mut();
        let widest = self
            .visible_lines(bounds.height, rope.len_lines())
            .iter()
            .map(|line| {
                if is_long(rope, line) {
                    let columns = self.long_lines.borrow_mut().get(self.doc_id, doc, line);
                    return columns.width() as f32 * style.char_width;
                }
                let piece = self.piece(fonts.raw(), &mut cache, style, doc, line);
                piece.layout.width
            })
            .fold(0.0, f32::max);
        widest + SCROLL_MARGIN_COLS * style.char_width
    }

    /// The vertical scrollbar when the document is taller than the view, and
    /// the horizontal one when the visible lines are wider than it (or the
    /// view is already scrolled that way).
    fn scrollbars(&self, doc: &Document, bounds: Rectangle) -> [Option<Scrollbar>; 2] {
        let Some(style) = self.style() else {
            return [None, None];
        };
        let lines = doc.rope().len_lines();
        let rows = self.rows.count(lines);
        let max_y = (rows - 1) as f32 * style.line_height;
        let tall = rows as f32 * style.line_height > bounds.height || self.scroll.y > 0.0;
        let vertical = (tall && max_y > 0.0 && bounds.height >= THUMB_MIN).then(|| {
            let track = Rectangle {
                x: bounds.x + bounds.width - SCROLLBAR_WIDTH,
                width: SCROLLBAR_WIDTH,
                ..bounds
            };
            // The content is max_y + one view: the last line can reach the top.
            Scrollbar::new(track, bounds.height, max_y, self.scroll.y, true)
        });
        let text = Geometry::new(bounds, style, lines).text;
        let max_x = (self.content_width(doc, bounds) - text.width)
            .max(0.0)
            .max(self.scroll.x);
        let width = text.width - vertical.as_ref().map_or(0.0, |_| SCROLLBAR_WIDTH);
        let horizontal = (max_x > 0.0 && width >= THUMB_MIN).then(|| {
            let track = Rectangle {
                y: bounds.y + bounds.height - SCROLLBAR_WIDTH,
                height: SCROLLBAR_WIDTH,
                width,
                ..text
            };
            Scrollbar::new(track, text.width, max_x, self.scroll.x, false)
        });
        [vertical, horizontal]
    }

    fn set_scroll(&mut self, bar: &Scrollbar, value: f32) {
        if bar.vertical {
            self.scroll.y = value;
        } else {
            self.scroll.x = value;
        }
    }

    /// The scrollbar under `point`, if any.
    fn scrollbar_at(&self, doc: &Document, bounds: Rectangle, point: Point) -> Option<Scrollbar> {
        self.scrollbars(doc, bounds)
            .into_iter()
            .flatten()
            .find(|b| b.track.contains(point))
    }

    /// Keeps the scroll inside the content. Horizontally the limit is the
    /// widest visible line.
    fn clamp_scroll(&mut self, doc: &Document, bounds: Rectangle) {
        let Some(style) = self.style() else { return };
        let rope = doc.rope();
        let geo = Geometry::new(bounds, style, rope.len_lines());
        let max_y = (self.rows.count(rope.len_lines()) - 1) as f32 * style.line_height;
        let scroll_y = self.scroll.y.clamp(0.0, max_y);
        let max_x = (self.content_width(doc, bounds) - geo.text.width).max(0.0);
        self.scroll = Vector::new(self.scroll.x.clamp(0.0, max_x), scroll_y);
    }

    /// The text changed from elsewhere: the first visible line stays the
    /// first (at the top of the document the view does not move).
    fn stay_on_lines(&mut self, doc: &Document, bounds: Rectangle, revision: u64) {
        let Some(lh) = self.style().map(|s| s.line_height) else {
            return;
        };
        let top = (self.scroll.y / lh).floor();
        if top > 0.0 {
            let line = doc.map_line(revision, self.rows.line_of(top as usize));
            self.scroll.y += (self.rows.row_of(line) as f32 - top) * lh;
        }
        self.clamp_scroll(doc, bounds);
    }

    /// Something was folded or opened: the first line on screen stays there.
    /// Says whether it was so.
    fn stay_after_folding(&mut self, doc: &Document, bounds: Rectangle) -> bool {
        let Some((line, above)) = self.first_line.take() else {
            return false;
        };
        let line = match self.last_seen {
            Some((revision, _)) if line > 0 => doc.map_line(revision, line),
            _ => line,
        };
        let lh = self.style().map_or(0.0, |s| s.line_height);
        self.scroll.y = self.rows.row_of(line) as f32 * lh + above;
        self.clamp_scroll(doc, bounds);
        true
    }

    /// Puts the primary cursor's line in the middle of the view.
    fn center_on_cursor(&mut self, doc: &Document, head: usize, bounds: Rectangle) {
        let Some(style) = self.style() else { return };
        let row = self.rows.row_of(doc.rope().char_to_line(head));
        let lh = style.line_height;
        self.scroll.y = row as f32 * lh - ((bounds.height - lh) / 2.0).max(0.0);
        // Horizontally: the minimum, as when following the cursor.
        self.scroll_to_cursor(doc, head, bounds);
    }

    /// Scrolls the minimum needed to show the primary cursor.
    fn scroll_to_cursor(&mut self, doc: &Document, head: usize, bounds: Rectangle) {
        let Some(style) = self.style() else { return };
        let (lh, cw) = (style.line_height, style.char_width);
        let geo = Geometry::new(bounds, style, doc.rope().len_lines());

        let top = self.rows.row_of(doc.rope().char_to_line(head)) as f32 * lh;
        // The bottom edge stays free: the horizontal scrollbar may be there.
        let height = (bounds.height - SCROLLBAR_WIDTH).max(lh);
        if top < self.scroll.y {
            self.scroll.y = top;
        } else if top + lh > self.scroll.y + height {
            self.scroll.y = top + lh - height;
        }

        let margin = (SCROLL_MARGIN_COLS * cw).min(geo.text.width / 3.0);
        // Twice: in a long line the place of what is not shaped yet is a guess.
        for _ in 0..2 {
            let Some((piece, x)) = self.caret(doc, head) else {
                return;
            };
            let x = (piece.start() + f64::from(x)) as f32;
            if x < self.scroll.x + margin {
                self.scroll.x = (x - margin).max(0.0);
            } else if x > self.scroll.x + geo.text.width - margin {
                self.scroll.x = x - geo.text.width + margin;
            }
        }
        self.clamp_scroll(doc, bounds);
    }

    /// Where the platform IME should open: on the primary cursor.
    fn input_method(&self, doc: &Document, head: usize, bounds: Rectangle) -> InputMethod<&str> {
        let Some(style) = self.style() else {
            return InputMethod::Disabled;
        };
        if !(self.is_focused && self.is_window_focused) {
            return InputMethod::Disabled;
        }
        let geo = Geometry::new(bounds, style, doc.rope().len_lines());
        let row = self.rows.row_of(doc.rope().char_to_line(head));
        let x = self.caret_x(doc, head, geo.origin_x);
        let y = bounds.y + row as f32 * style.line_height - self.scroll.y;
        InputMethod::Enabled {
            cursor: Rectangle::new(Point::new(x, y), Size::new(CURSOR_WIDTH, style.line_height)),
            purpose: input_method::Purpose::Normal,
            preedit: self.preedit.as_ref().map(input_method::Preedit::as_ref),
        }
    }

    fn cursor_visible(&self) -> bool {
        self.is_focused
            && self.is_window_focused
            && (self
                .now
                .saturating_duration_since(self.blink_start)
                .as_millis()
                / BLINK_INTERVAL.as_millis())
            .is_multiple_of(2)
    }
}

impl<Message> EditorView<'_, Message> {
    fn selection(&self) -> &Selection {
        self.doc.selection(self.pane)
    }

    /// The primary cursor.
    fn head(&self) -> usize {
        self.selection().primary().head
    }

    fn is_all_selected(&self) -> bool {
        let r = self.selection().primary();
        r.from() == 0 && r.to() == self.doc.rope().len_chars()
    }

    fn publish(
        &self,
        shell: &mut Shell<'_, Message>,
        state: &mut State,
        action: impl Into<Action>,
        height: f32,
    ) {
        state.blink_start = Instant::now();
        shell.publish((self.on_edit)(Edit {
            action: action.into(),
            page_lines: state.page_lines(height),
        }));
        shell.capture_event();
    }

    /// With Ctrl (Cmd) held over the text, tells the app which char is under
    /// the mouse (`Pointer::Link`), once per char; `None` when that ends.
    fn update_link(
        &self,
        state: &mut State,
        shell: &mut Shell<'_, Message>,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) {
        let (Some(on_pointer), Some(style)) = (&self.on_pointer, state.style()) else {
            return;
        };
        let held = keymap::primary(state.modifiers)
            && !state.modifiers.alt()
            && !state.modifiers.shift()
            && !state.is_dragging;
        let geo = Geometry::new(bounds, style, self.doc.rope().len_lines());
        let pos = cursor
            .position_over(geo.text)
            .filter(|_| held)
            .and_then(|p| state.text_at(self.doc, bounds, p));
        if pos != state.link_pos {
            state.link_pos = pos;
            shell.publish(on_pointer(Pointer::Link { pos }));
            shell.request_redraw();
        }
    }

    /// The mouse is on the link.
    fn on_link(&self, state: &State) -> bool {
        matches!((self.link, state.link_pos), (Some((from, to)), Some(pos)) if from <= pos && pos < to)
    }
}

impl<Message> Widget<Message, Theme, Renderer> for EditorView<'_, Message> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        self.popups.iter().map(|p| Tree::new(&p.content)).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        let popups: Vec<_> = self.popups.iter().map(|p| p.content.as_widget()).collect();
        tree.diff_children(&popups);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        _renderer: &Renderer,
        _viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let state = tree.state.downcast_ref::<State>();
        let line_height = state.style()?.line_height;
        let bounds = layout.bounds();
        let children: Vec<_> = self
            .popups
            .iter_mut()
            .zip(&mut tree.children)
            .filter_map(|(popup, tree)| {
                let at = state.char_point(self.doc, bounds, popup.anchor)? + translation;
                Some(overlay::Element::new(Box::new(PopupOverlay {
                    element: &mut popup.content,
                    tree,
                    at,
                    below: popup.below,
                    line_height,
                    placed: popup.reachable.then_some(&state.reachable),
                })))
            })
            .collect();
        (!children.is_empty()).then(|| overlay::Group::with_children(children).overlay())
    }

    fn layout(&mut self, tree: &mut Tree, _renderer: &Renderer, limits: &Limits) -> Node {
        let state = tree.state.downcast_mut::<State>();
        let default_font = Font::default();
        let font = self.font.unwrap_or(&default_font);
        if state.style.as_ref().is_none_or(|s| s.font != *font) {
            if state.style.is_none() {
                // Just created: at the start, or by a split.
                state.is_focused = self.active;
            }
            state.style = Some(TextStyle::new(lock_fonts().raw(), font));
            // Layouts of another font.
            *state.cache.borrow_mut() = LineCache::default();
        }
        if state.theme_generation != self.theme.generation {
            // Layouts with the colors of another theme.
            state.theme_generation = self.theme.generation;
            *state.cache.borrow_mut() = LineCache::default();
        }
        // `layout` runs after every rebuild of the view, before `update` and `draw`.
        let rows = self.doc.rows(self.pane);
        if state.doc_id != Some(self.id) {
            state.first_line = None;
        } else if rows != state.rows && state.first_line.is_none() {
            let lh = state.style().map_or(1.0, |s| s.line_height);
            let line = state.rows.line_of((state.scroll.y / lh) as usize);
            state.first_line = Some((line, state.scroll.y % lh));
        }
        state.rows = rows;
        let first = self.scrolls.and_then(|s| s.get(self.pane, self.id));
        state.show_doc(self.id, first);
        state.width = limits.max().width;
        state.hints = self.hints.clone();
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
        // Another pane took the keyboard (a split, Ctrl+1, a click there):
        // the caret and the keys are its own. A click here gives it back.
        if !self.active {
            state.is_focused = false;
        }
        let Some(style) = state.style() else { return };
        let (line_height, char_width) = (style.line_height, style.char_width);

        match event {
            Event::Window(window::Event::RedrawRequested(now)) => {
                state.now = *now;
                let seen = (self.doc.revision(), self.selection().primary().head);
                let stayed = state.stay_after_folding(self.doc, bounds);
                if state.last_seen.is_none() {
                    // A scroll of the last session: the file may be shorter.
                    state.clamp_scroll(self.doc, bounds);
                }
                if !self.active {
                    state.centered = self.center;
                    if let Some((revision, _)) = state.last_seen
                        && revision != seen.0
                        && !stayed
                    {
                        state.stay_on_lines(self.doc, bounds, revision);
                    }
                    state.last_seen = Some(seen);
                } else if state.centered != self.center {
                    state.centered = self.center;
                    state.center_on_cursor(self.doc, self.head(), bounds);
                    state.last_seen = Some(seen);
                    state.blink_start = *now;
                } else if state.hold && self.is_all_selected() {
                    // `last_seen` waits: the next move is followed, wherever
                    // it goes.
                } else if state.last_seen != Some(seen) {
                    state.hold = false;
                    if state.last_seen.is_some() {
                        state.scroll_to_cursor(self.doc, self.head(), bounds);
                    }
                    state.last_seen = Some(seen);
                    state.blink_start = *now;
                }
                let row = state.scroll.y / line_height;
                let line = state.rows.line_of(row as usize) as f32 + row.fract();
                if let Some(scrolls) = self.scrolls {
                    scrolls.set(self.pane, self.id, (line, state.scroll.x));
                }
                if let Some(on_scroll) = &self.on_scroll {
                    let last = self.doc.rope().len_lines().saturating_sub(1).max(1) as f32;
                    let fraction = (line / last).clamp(0.0, 1.0);
                    if state.told_scroll != Some(fraction) {
                        state.told_scroll = Some(fraction);
                        shell.publish(on_scroll(fraction));
                    }
                }
                if state.is_focused && state.is_window_focused {
                    let elapsed = now.saturating_duration_since(state.blink_start).as_millis();
                    let interval = BLINK_INTERVAL.as_millis();
                    let wait = interval - elapsed % interval;
                    shell.request_redraw_at(*now + Duration::from_millis(wait as u64));
                }
                shell.request_input_method(&state.input_method(self.doc, self.head(), bounds));
                if let (Some((point, since, false)), Some(on_pointer)) =
                    (state.hover, &self.on_pointer)
                {
                    if now.saturating_duration_since(since) >= HOVER_DELAY {
                        state.hover = Some((point, since, true));
                        if let Some(pos) = state.text_at(self.doc, bounds, point) {
                            shell.publish(on_pointer(Pointer::Rest { pos }));
                        }
                    } else {
                        shell.request_redraw_at(since + HOVER_DELAY);
                    }
                }
            }
            Event::InputMethod(event) if state.is_focused => match event {
                input_method::Event::Opened | input_method::Event::Closed => {
                    state.preedit = None;
                    shell.request_redraw();
                }
                input_method::Event::Preedit(content, selection) => {
                    state.preedit = Some(input_method::Preedit {
                        content: content.clone(),
                        selection: selection.clone(),
                        text_size: state.style.as_ref().map(|s| s.font_size.into()),
                    });
                    shell.request_redraw();
                }
                input_method::Event::Commit(text) => {
                    state.preedit = None;
                    self.publish(
                        shell,
                        state,
                        Command::InsertText(text.clone()),
                        bounds.height,
                    );
                }
            },
            Event::Window(window::Event::Focused) => {
                state.is_window_focused = true;
                state.blink_start = Instant::now();
                shell.request_redraw();
            }
            Event::Window(window::Event::Unfocused) => {
                state.is_window_focused = false;
                shell.request_redraw();
            }
            Event::Keyboard(keyboard::Event::ModifiersChanged(m)) => {
                state.modifiers = *m;
                self.update_link(state, shell, bounds, cursor);
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                physical_key,
                modifiers,
                text,
                ..
            }) if state.is_focused && !self.chord_pending => {
                let default_keymap;
                let keymap = match self.keymap {
                    Some(k) => k,
                    None => {
                        default_keymap = Keymap::default();
                        &default_keymap
                    }
                };
                let Some(action) =
                    keymap::map(keymap, key, *physical_key, *modifiers, text.as_deref())
                else {
                    return;
                };
                // PageUp/PageDown also move the view by a page, like most editors.
                if let Action::Edit(Command::Move {
                    movement: m @ (Movement::PageUp | Movement::PageDown),
                    ..
                }) = action
                {
                    let delta = state.page_lines(bounds.height) as f32 * line_height;
                    state.scroll.y += if m == Movement::PageUp { -delta } else { delta };
                    state.clamp_scroll(self.doc, bounds);
                }
                state.hold |= action == Action::Run(Cmd::SelectAll);
                self.publish(shell, state, action, bounds.height);
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                if let Some(point) = cursor.position_over(bounds)
                    && let Some(bar) = state.scrollbar_at(self.doc, bounds, point) =>
            {
                // On the thumb: drag it. On the track: the thumb jumps there
                // (centered on the click) and can be dragged on.
                let grab = if bar.thumb.contains(point) {
                    bar.along(point) - bar.thumb_start()
                } else {
                    let grab = bar.thumb_len() / 2.0;
                    state.set_scroll(&bar, bar.scroll_for(bar.along(point) - grab));
                    grab
                };
                state.thumb_grab = Some((bar.vertical, grab));
                state.is_focused = true;
                if let (false, Some(on_pointer)) = (self.active, &self.on_pointer) {
                    shell.publish(on_pointer(Pointer::Focus));
                }
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) if state.thumb_grab.is_some() => {
                if let Some((vertical, grab)) = state.thumb_grab
                    && let Some(bar) = state.scrollbars(self.doc, bounds)[usize::from(!vertical)]
                {
                    state.set_scroll(&bar, bar.scroll_for(bar.along(*position) - grab));
                    state.clamp_scroll(self.doc, bounds);
                    shell.request_redraw();
                }
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                if state.thumb_grab.is_some() =>
            {
                state.thumb_grab = None;
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                if let Some(point) = cursor.position_over(bounds)
                    && let Some(pointer) = self.mark_at(state, bounds, point) =>
            {
                state.is_focused = true;
                if let Some(on_pointer) = &self.on_pointer {
                    shell.publish(on_pointer(pointer));
                }
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                match cursor.position_over(bounds) {
                    Some(point) => {
                        state.is_focused = true;
                        let pos = state.pos_at(self.doc, bounds, point);
                        // Ctrl+click: go to the definition.
                        if keymap::primary(state.modifiers)
                            && !state.modifiers.alt()
                            && let Some(on_pointer) = &self.on_pointer
                        {
                            shell.publish(on_pointer(Pointer::Definition { pos }));
                            shell.capture_event();
                            shell.request_redraw();
                            return;
                        }
                        // Alt+click adds a cursor, dragging selects columns.
                        let command = if state.modifiers.alt() {
                            state.last_click = None;
                            let corner = state.corner_at(self.doc, bounds, point);
                            state.drag_columns = Some((corner, corner));
                            Command::AddCursor { pos }
                        } else {
                            state.is_dragging = true;
                            let extend = state.modifiers.shift();
                            let button = mouse::Button::Left;
                            let click = mouse::Click::new(point, button, state.last_click);
                            state.last_click = Some(click);
                            let unit = match click.kind() {
                                _ if extend => None,
                                mouse::click::Kind::Single => None,
                                mouse::click::Kind::Double => Some(Unit::Word),
                                mouse::click::Kind::Triple => Some(Unit::Line),
                            };
                            state.drag_unit = unit.map(|unit| (unit, pos, pos));
                            match unit {
                                Some(unit) => Command::SelectUnits {
                                    unit,
                                    origin: pos,
                                    pos,
                                },
                                None => Command::SetCursor { pos, extend },
                            }
                        };
                        self.publish(shell, state, command, bounds.height);
                    }
                    None => state.is_focused = false,
                }
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::CursorMoved { position })
                if state.drag_columns.is_some() =>
            {
                let to = state.corner_at(self.doc, bounds, *position);
                if let Some((from, last)) = &mut state.drag_columns
                    && *last != to
                {
                    *last = to;
                    let command = Command::SelectColumns { from: *from, to };
                    self.publish(shell, state, command, bounds.height);
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) if state.is_dragging => {
                // Outside the widget too: dragging past the edges scrolls via
                // the cursor-following logic.
                let pos = state.pos_at(self.doc, bounds, *position);
                if let Some((unit, origin, last)) = &mut state.drag_unit {
                    if pos != *last {
                        *last = pos;
                        let command = Command::SelectUnits {
                            unit: *unit,
                            origin: *origin,
                            pos,
                        };
                        self.publish(shell, state, command, bounds.height);
                    }
                } else if pos != self.selection().primary().head {
                    let command = Command::SetCursor { pos, extend: true };
                    self.publish(shell, state, command, bounds.height);
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                state.is_dragging = false;
                state.drag_columns = None;
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                let over = state.scrollbar_at(self.doc, bounds, *position).is_some();
                let text_area = Geometry::new(bounds, style, self.doc.rope().len_lines()).text;
                if over != state.over_scrollbar {
                    state.over_scrollbar = over;
                    shell.request_redraw();
                }
                let strip = cursor.position_over(bounds);
                let strip = strip.and_then(|p| self.breakpoint_at(state, bounds, p));
                if strip != state.over_strip {
                    state.over_strip = strip;
                    shell.request_redraw();
                }
                let gutter = Rectangle {
                    width: text_area.x - bounds.x,
                    ..bounds
                };
                let over = cursor.is_over(gutter);
                if over != state.over_gutter {
                    state.over_gutter = over;
                    shell.request_redraw();
                }
                self.update_link(state, shell, bounds, cursor);
                let moved = state
                    .hover
                    .is_none_or(|(p, _, _)| p.distance(*position) > HOVER_SLOP);
                if !moved {
                    return;
                }
                if self.popups.iter().any(|p| p.reachable)
                    && on_the_way(
                        state.hover.map(|(p, _, _)| p),
                        *position,
                        state.reachable.get(),
                    )
                {
                    return;
                }
                if let (false, Some(on_pointer)) = (self.popups.is_empty(), &self.on_pointer) {
                    shell.publish(on_pointer(Pointer::Moved));
                }
                state.hover = cursor
                    .position_over(text_area)
                    .map(|p| (p, Instant::now(), false));
                if let Some((_, since, _)) = state.hover {
                    shell.request_redraw_at(since + HOVER_DELAY);
                }
            }
            Event::Mouse(mouse::Event::CursorLeft) => {
                if state.over_scrollbar || state.over_gutter {
                    state.over_scrollbar = false;
                    state.over_gutter = false;
                    shell.request_redraw();
                }
                self.update_link(state, shell, bounds, mouse::Cursor::Unavailable);
                if let (false, Some(on_pointer)) = (self.popups.is_empty(), &self.on_pointer) {
                    shell.publish(on_pointer(Pointer::Moved));
                }
                state.hover = None;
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
                state.clamp_scroll(self.doc, bounds);
                shell.request_redraw();
                shell.capture_event();
            }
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
        let Some(style) = state.style() else {
            return mouse::Interaction::None;
        };
        let geo = Geometry::new(layout.bounds(), style, self.doc.rope().len_lines());
        let over_bar = cursor
            .position()
            .is_some_and(|p| state.scrollbar_at(self.doc, layout.bounds(), p).is_some());
        let over_change = cursor
            .position_over(layout.bounds())
            .is_some_and(|p| self.mark_at(state, layout.bounds(), p).is_some());
        if state.thumb_grab.is_some() || over_bar {
            mouse::Interaction::Idle
        } else if over_change || (cursor.is_over(geo.text) && self.on_link(state)) {
            mouse::Interaction::Pointer
        } else if cursor.is_over(geo.text) {
            mouse::Interaction::Text
        } else {
            mouse::Interaction::None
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
        let start = Instant::now();
        let state = tree.state.downcast_ref::<State>();
        let Some(style) = state.style() else { return };
        let bounds = layout.bounds();
        let rope = self.doc.rope();
        let geo = Geometry::new(bounds, style, rope.len_lines());
        let ui = &self.theme.ui;

        let quad = |bounds| Quad {
            bounds,
            ..Quad::default()
        };
        renderer.fill_quad(quad(bounds), color(ui.background));
        renderer.fill_quad(quad(geo.gutter), color(ui.background));

        let visible = state.visible_lines(bounds.height, rope.len_lines());
        // Colored layouts first: the geometry lookups below (selections,
        // cursors) then find them in the cache instead of shaping again.
        let layouts: Vec<Piece> = {
            let mut highlights = state.highlights.borrow_mut();
            if let Some(syntax) = self.syntax {
                highlights.prepare(self.id, self.doc, syntax, &self.tokens, &visible);
            }
            let theme = self.syntax.map(|_| &self.theme.syntax);
            let mut fonts = lock_fonts();
            let mut cache = state.cache.borrow_mut();
            visible
                .iter()
                .map(|line| {
                    if is_long(rope, line) {
                        return state.piece(fonts.raw(), &mut cache, style, self.doc, line);
                    }
                    let line_spans = match self.syntax {
                        Some(_) => highlights.spans(line),
                        None => &[],
                    };
                    let text = line_text(rope, line);
                    let link = self.link.filter(|_| state.link_pos.is_some());
                    let linked =
                        link_bytes(rope, line, link).map(|(a, b)| with_link(line_spans, a, b));
                    let spans = linked.as_deref().unwrap_or(line_spans);
                    let (text, spans, slots) = inlay::weave(&text, spans, rope, line, &self.hints);
                    let theme = theme.or_else(|| {
                        (linked.is_some() || !slots.is_empty()).then_some(&self.theme.syntax)
                    });
                    let layout = cache.get_colored(fonts.raw(), style, &text, &spans, theme);
                    Piece::whole(layout, slots)
                })
                .collect()
        };
        let ranges = match visible.ends() {
            Some((first, last)) => visible_ranges(
                self.selection().ranges(),
                line_start(rope, first),
                line_end(rope, last),
            ),
            _ => &[],
        };
        // Lines holding a cursor: highlighted, with a bright line number.
        let mut cursor_lines: Vec<usize> = ranges
            .iter()
            .map(|r| rope.char_to_line(r.head))
            .filter(|l| visible.contains(*l))
            .collect();
        cursor_lines.dedup();
        // Whole pixels: fractional positions make glyphs blurry.
        let line_y = |line: usize| {
            let row = state.rows.row_of(line) as f32;
            (bounds.y + row * style.line_height - state.scroll.y).round()
        };
        let left = |piece: &Piece| piece.left(geo.origin_x, state.scroll.x);

        // The first and the last line may be cut: what marks them ends with
        // the editor. No `return` before the end of the layer.
        renderer.start_layer(bounds);
        for &line in &cursor_lines {
            renderer.fill_quad(
                quad(Rectangle {
                    y: line_y(line),
                    height: style.line_height,
                    ..bounds
                }),
                color(ui.current_line),
            );
        }

        if let Some((line, innermost)) = self.stopped.filter(|s| visible.contains(s.0)) {
            let d = &self.theme.diagnostics;
            let tint = if innermost { d.warning } else { d.success };
            let bounds = Rectangle {
                y: line_y(line),
                height: style.line_height,
                ..bounds
            };
            renderer.fill_quad(quad(bounds), color(tint).scale_alpha(0.2));
        }

        if !self.conflicts.is_empty() {
            for line in visible.iter() {
                let at = self.conflicts.partition_point(|c| c.lines.end <= line);
                let Some(c) = self.conflicts.get(at).filter(|c| c.lines.contains(&line)) else {
                    continue;
                };
                let (first, second) = (self.theme.diagnostics.info, self.theme.git.added);
                // The markers are the titles of the two versions.
                let (tint, alpha) = if line == c.lines.start {
                    (first, 0.3)
                } else if c.first.contains(&line) {
                    (first, 0.12)
                } else if line + 1 == c.lines.end {
                    (second, 0.3)
                } else if c.second.contains(&line) {
                    (second, 0.12)
                } else {
                    continue;
                };
                let bounds = Rectangle {
                    y: line_y(line),
                    height: style.line_height,
                    ..bounds
                };
                renderer.fill_quad(quad(bounds), color(tint).scale_alpha(alpha));
            }
        }

        // The labels of the inlay hints: a patch says they are not text.
        for (line, layout) in visible.iter().zip(&layouts) {
            for (x1, x2) in layout.hints() {
                let rect = Rectangle::new(
                    Point::new(left(layout) + x1 - 1.0, line_y(line) + 2.0),
                    Size::new(x2 - x1 + 2.0, style.line_height - 4.0),
                );
                if let Some(bounds) = rect.intersection(&geo.text) {
                    let mut patch = quad(bounds);
                    patch.border = iced::border::rounded(ui::GRID);
                    renderer.fill_quad(patch, color(ui.tab_active));
                }
            }
        }

        // The link (Ctrl over a symbol): underlined.
        if state.link_pos.is_some() {
            let mut fonts = lock_fonts();
            let mut cache = state.cache.borrow_mut();
            for line in visible.iter() {
                let Some((from, to)) = link_bytes(rope, line, self.link) else {
                    continue;
                };
                let layout = state.piece(fonts.raw(), &mut cache, style, self.doc, line);
                let (x1, x2) = layout.span(from, to);
                let rect = Rectangle::new(
                    Point::new(left(&layout) + x1, line_y(line) + style.line_height - 2.0),
                    Size::new(x2 - x1, 1.0),
                );
                if let Some(visible) = rect.intersection(&geo.text) {
                    renderer.fill_quad(quad(visible), color(ui.link));
                }
            }
        }

        // Search matches, then selections (quads are drawn below the text).
        {
            let match_color = color(ui.search_match);
            let selection_color = color(ui.selection);
            let (first, last) = visible.ends().unwrap_or_default();
            let (first, last) = (line_start(rope, first), line_end(rope, last));
            // Sorted and disjoint: those that touch the lines on screen.
            let among = |all: &[(usize, usize)]| {
                let from = all.partition_point(|m| m.1 < first);
                let to = all.partition_point(|m| m.0 <= last);
                all[from..to.max(from)].to_vec()
            };
            let find = |s: &Searcher| -> Vec<(usize, usize)> {
                let runs = visible.runs().into_iter();
                runs.flat_map(|run| s.find_in_lines(rope, run)).collect()
            };
            let matches = match self.search {
                // The ones already found in the whole text.
                Some(s) if s.is_multiline() => among(self.search_marks),
                Some(s) => find(s),
                None => Vec::new(),
            };
            let occurrences = match self.occurrences {
                Some(Shown::Ranges(all)) => among(all),
                Some(Shown::Word(s)) => find(s),
                None => Vec::new(),
            };
            let spans: Vec<(usize, usize, Color)> = occurrences
                .iter()
                .map(|&(from, to)| (from, to, color(ui.occurrence)))
                .chain(matches.iter().map(|&(from, to)| (from, to, match_color)))
                .chain(
                    ranges
                        .iter()
                        .filter(|r| !r.is_empty())
                        .map(|r| (r.from(), r.to(), selection_color)),
                )
                .collect();
            let mut fonts = lock_fonts();
            let mut cache = state.cache.borrow_mut();
            for (line, piece) in visible.iter().zip(&layouts) {
                let (start, end) = (line_start(rope, line), line_end(rope, line));
                let line_byte = rope.line_to_byte(line);
                let mut layout = None;
                // Of a long line only what is near the view: it may have
                // thousands of matches.
                let near = piece.bytes().map(|b| {
                    let char = |byte| rope.byte_to_char(line_byte + byte);
                    (char(b.start), char(b.end))
                });
                for &(span_from, span_to, color) in &spans {
                    if near.is_some_and(|(a, b)| span_to < a || span_from > b) {
                        continue;
                    }
                    let (from, to) = (span_from.max(start), span_to.min(end));
                    let covers_newline = span_to > end && span_from <= end;
                    if from > to || (from == to && !covers_newline) {
                        continue;
                    }
                    let layout = layout.get_or_insert_with(|| {
                        state.piece(fonts.raw(), &mut cache, style, self.doc, line)
                    });
                    let byte = |pos| rope.char_to_byte(pos) - line_byte;
                    let (x1, mut x2) = layout.span(byte(from), byte(to));
                    if covers_newline {
                        x2 += style.char_width * 0.5;
                    }
                    let rect = Rectangle::new(
                        Point::new(left(layout) + x1, line_y(line)),
                        Size::new(x2 - x1, style.line_height),
                    );
                    if let Some(visible) = rect.intersection(&geo.text) {
                        renderer.fill_quad(quad(visible), color);
                    }
                }
            }
        }

        // The bracket at the cursor and its partner: an outline on both.
        if let Some(syntax) = self.syntax
            && let primary = self.selection().primary()
            && primary.is_empty()
            && let Some((a, b)) = syntax.bracket_pair(rope.char_to_byte(primary.head))
        {
            for byte in [a, b] {
                let line = rope.byte_to_line(byte.min(rope.len_bytes()));
                let Some(layout) = visible.index(line).and_then(|i| layouts.get(i)) else {
                    continue;
                };
                // Brackets are ASCII: one byte.
                let col = byte - rope.line_to_byte(line);
                let (x1, x2) = layout.span(col, col + 1);
                let rect = Rectangle::new(
                    Point::new(left(layout) + x1, line_y(line)),
                    Size::new(x2 - x1, style.line_height),
                );
                if let Some(bounds) = rect.intersection(&geo.text) {
                    renderer.fill_quad(
                        Quad {
                            bounds,
                            border: iced::Border {
                                color: color(ui.bracket),
                                width: 1.0,
                                radius: 2.0.into(),
                            },
                            ..Quad::default()
                        },
                        Color::TRANSPARENT,
                    );
                }
            }
        }

        let severities = self.draw_diagnostics(renderer, state, &geo, &visible, &line_y);
        self.draw_changes(renderer, state, style, &geo, &visible);

        if state.cursor_visible() {
            for r in ranges {
                let line = rope.char_to_line(r.head);
                if !visible.contains(line) {
                    continue;
                }
                let x = state.caret_x(self.doc, r.head, geo.origin_x).round();
                if x >= geo.text.x && x < geo.text.x + geo.text.width {
                    let mut cursor = quad(Rectangle::new(
                        Point::new(x, line_y(line) + 1.0),
                        Size::new(CURSOR_WIDTH, style.line_height - 2.0),
                    ));
                    cursor.border = iced::border::rounded(1.0);
                    renderer.fill_quad(cursor, color(ui.cursor));
                }
            }
        }

        renderer.end_layer();

        // In layers of their own: the software renderer of iced ignores
        // `clip_bounds` for raw text.
        renderer.with_layer(geo.text, |renderer| {
            for (line, text) in visible.iter().zip(&layouts) {
                renderer.fill_raw(Raw {
                    buffer: Arc::downgrade(&text.layout.buffer),
                    position: Point::new(left(text), line_y(line)),
                    color: color(ui.foreground),
                    clip_bounds: geo.text,
                });
            }
        });
        let mut fonts = lock_fonts();
        let mut cache = state.cache.borrow_mut();
        renderer.with_layer(geo.gutter, |renderer| {
            for line in visible.iter() {
                let number = cache.get(fonts.raw(), style, &(line + 1).to_string());
                let x = (geo.gutter.x + geo.gutter.width - 3.0 * style.char_width - number.width)
                    .round();
                renderer.fill_raw(Raw {
                    buffer: Arc::downgrade(&number.buffer),
                    position: Point::new(x, line_y(line)),
                    color: match severities.iter().find(|s| s.0 == line) {
                        Some((_, severity)) => self.theme.severity(*severity),
                        None if cursor_lines.contains(&line) => color(ui.line_number_active),
                        None => color(ui.line_number),
                    },
                    clip_bounds: geo.gutter,
                });
            }
            self.draw_breakpoints(renderer, state, style, &geo, &visible, &line_y);
            for line in visible.iter() {
                let folded = state.rows.folded_under(line).is_some();
                if !folded && !(state.over_gutter && folding::is_foldable(rope, line)) {
                    continue;
                }
                let icon = if folded {
                    Icon::ChevronRight
                } else {
                    Icon::ChevronDown
                };
                let place = Rectangle::new(
                    Point::new(
                        fold_x(&geo, style),
                        (line_y(line) + (style.line_height - FOLD_SIZE) / 2.0).round(),
                    ),
                    Size::new(FOLD_SIZE, FOLD_SIZE),
                );
                let icon = svg::Svg::new(icon.handle()).color(color(ui.muted));
                renderer.draw_svg(icon, place, geo.gutter);
            }
            if let Some((bulb, bounds)) = self.bulb.zip(self.bulb_bounds(state, &geo, style)) {
                let tint = if bulb.fix {
                    self.theme.diagnostics.warning
                } else {
                    ui.muted
                };
                let icon = svg::Svg::new(Icon::Lightbulb.handle()).color(color(tint));
                renderer.draw_svg(icon, bounds, geo.gutter);
            }
        });
        cache.end_frame();
        drop((fonts, cache));
        // What is folded: a patch after the line that stays.
        let patch = |line, text: &Piece| {
            state.rows.folded_under(line)?;
            Some(fold_patch(style, left(text) + text.end(), line_y(line)))
        };
        renderer.with_layer(geo.text, |renderer| {
            for (line, text) in visible.iter().zip(&layouts) {
                let Some(bounds) = patch(line, text) else {
                    continue;
                };
                let mut back = quad(bounds);
                back.border = iced::border::rounded(ui::GRID);
                renderer.fill_quad(back, color(ui.tab_active));
                let icon = Rectangle::new(
                    Point::new(
                        bounds.x + (bounds.width - FOLD_SIZE) / 2.0,
                        bounds.y + (bounds.height - FOLD_SIZE) / 2.0,
                    ),
                    Size::new(FOLD_SIZE, FOLD_SIZE),
                );
                let more = svg::Svg::new(Icon::More.handle()).color(color(ui.muted));
                renderer.draw_svg(more, icon, geo.text);
            }
        });
        if self.inline_messages {
            let ends = visible.iter().zip(&layouts).map(|(line, text)| {
                let end = (!is_long(rope, line))
                    .then(|| patch(line, text).map_or(left(text) + text.end(), |p| p.x + p.width));
                (line, line_y(line), end)
            });
            self.draw_messages(renderer, &geo, style, &state.cuts, ends);
        }

        // The scrollbars, above the text; the vertical one marks the
        // diagnostics and the search matches of the whole document.
        let [vertical, horizontal] = state.scrollbars(self.doc, bounds);
        if let Some(bar) = &vertical {
            renderer.with_layer(bar.track, |renderer| {
                self.draw_marks(renderer, &state.rows, bar.track);
            });
        }
        for bar in [vertical, horizontal].into_iter().flatten() {
            let active = state.thumb_grab.is_some_and(|(v, _)| v == bar.vertical)
                || cursor.is_over(bar.track);
            renderer.with_layer(bar.track, |renderer| {
                let mut thumb = color(ui.muted);
                thumb.a *= if active { 0.6 } else { 0.35 };
                let inset = if active { 2.0 } else { 3.0 };
                let bounds = if bar.vertical {
                    Rectangle {
                        x: bar.thumb.x + inset,
                        width: bar.thumb.width - 2.0 * inset,
                        ..bar.thumb
                    }
                } else {
                    Rectangle {
                        y: bar.thumb.y + inset,
                        height: bar.thumb.height - 2.0 * inset,
                        ..bar.thumb
                    }
                };
                renderer.fill_quad(
                    Quad {
                        bounds,
                        border: iced::border::rounded(3.0),
                        ..Quad::default()
                    },
                    thumb,
                );
            });
        }
        if let Some(times) = self.times {
            times.editor_drawn(start);
        }
    }
}

impl<Message> EditorView<'_, Message> {
    /// On the vertical scrollbar's track: search matches on the left,
    /// diagnostics on the right (the most severe on top), each where its
    /// line is in the whole document.
    fn draw_marks(&self, renderer: &mut Renderer, rows: &Rows, track: Rectangle) {
        let rope = self.doc.rope();
        let lines = rows.count(rope.len_lines());
        let height = track.height;
        let mark_h = (height / lines as f32).clamp(2.0, 6.0);
        let y_of = |line: usize| {
            (track.y + rows.row_of(line) as f32 / lines as f32 * height)
                .min(track.y + height - mark_h)
                .round()
        };
        let mark = |renderer: &mut Renderer, x: f32, width: f32, line: usize, c: Color| {
            let bounds = Rectangle::new(
                Point::new(track.x + x, y_of(line)),
                Size::new(width, mark_h),
            );
            renderer.fill_quad(
                Quad {
                    bounds,
                    ..Quad::default()
                },
                c,
            );
        };
        let half = (track.width / 2.0).floor();
        if !self.search_marks.is_empty() {
            let mut c = color(self.theme.ui.search_match);
            c.a = 0.9;
            // One check per pixel row (or per line, when there are fewer):
            // a binary search in the sorted matches, whatever their number.
            let slots = (height as usize).clamp(1, lines);
            let marks = self.search_marks;
            for i in 0..slots {
                let (lo, hi) = (i * lines / slots, (i + 1) * lines / slots);
                let (lo, hi) = (rows.line_of(lo), rows.line_of(hi));
                let from = rope.line_to_char(lo.min(rope.len_lines()));
                let to = if hi >= rope.len_lines() {
                    usize::MAX
                } else {
                    rope.line_to_char(hi)
                };
                let k = marks.partition_point(|m| m.0 < from);
                if marks.get(k).is_some_and(|m| m.0 < to) {
                    mark(renderer, 1.0, half - 1.0, lo, c);
                }
            }
        }
        let mut shown: Vec<(Severity, usize)> = self
            .diagnostics
            .iter()
            .filter(|d| d.severity != Severity::Hint)
            .map(|d| (d.severity, rope.char_to_line(d.start.min(rope.len_chars()))))
            .collect();
        // Errors last, so they are drawn over the rest.
        shown.sort_unstable_by(|a, b| b.cmp(a));
        shown.dedup();
        for (severity, line) in shown {
            mark(
                renderer,
                half,
                track.width - half - 1.0,
                line,
                self.theme.severity(severity),
            );
        }
    }

    /// The lightbulb: left of the line numbers.
    fn bulb_bounds(&self, state: &State, geo: &Geometry, style: &TextStyle) -> Option<Rectangle> {
        let bulb = self.bulb?;
        // The breakpoint of the line has the place, or the arrow.
        let stopped = self.stopped.is_some_and(|s| s.0 == bulb.line);
        if stopped || self.breakpoint(bulb.line).is_some() {
            return None;
        }
        let y =
            geo.text.y + state.rows.row_of(bulb.line) as f32 * style.line_height - state.scroll.y;
        Some(Rectangle {
            x: geo.gutter.x + 1.0,
            y: (y + (style.line_height - BULB_SIZE) / 2.0).round(),
            width: BULB_SIZE,
            height: BULB_SIZE,
        })
    }

    /// The mark of the gutter under `point`.
    fn mark_at(&self, state: &State, bounds: Rectangle, point: Point) -> Option<Pointer> {
        let style = state.style()?;
        let geo = Geometry::new(bounds, style, self.doc.rope().len_lines());
        let bulb = self.bulb_bounds(state, &geo, style);
        if bulb.is_some_and(|b| b.expand(2.0).contains(point)) {
            return Some(Pointer::Bulb);
        }
        self.breakpoint_at(state, bounds, point)
            .map(|line| Pointer::Breakpoint { line })
            .or_else(|| self.fold_at(state, bounds, point))
            .or_else(|| self.change_at(state, bounds, point))
    }

    /// The arrow of a block, or the `…` of a folded one, under `point`.
    fn fold_at(&self, state: &State, bounds: Rectangle, point: Point) -> Option<Pointer> {
        let style = state.style()?;
        let rope = self.doc.rope();
        let line = state.line_at(self.doc, bounds, point)?;
        let geo = Geometry::new(bounds, style, rope.len_lines());
        let folded = state.rows.folded_under(line).is_some();
        let x = fold_x(&geo, style);
        let on_arrow = (x..x + FOLD_SIZE).contains(&point.x);
        let on = if on_arrow {
            folded || folding::is_foldable(rope, line)
        } else {
            folded && geo.text.contains(point) && {
                let mut fonts = lock_fonts();
                let mut cache = state.cache.borrow_mut();
                let piece = state.piece(fonts.raw(), &mut cache, style, self.doc, line);
                let end = piece.left(geo.origin_x, state.scroll.x) + piece.end();
                let patch = fold_patch(style, end, point.y);
                (patch.x..patch.x + patch.width).contains(&point.x)
            }
        };
        on.then_some(Pointer::Fold { line })
    }

    /// The breakpoint of a line: whether it is good.
    fn breakpoint(&self, line: usize) -> Option<bool> {
        let all = self.breakpoints.as_deref()?;
        let i = all.binary_search_by_key(&line, |b| b.0).ok()?;
        Some(all[i].1)
    }

    /// The line whose breakpoint is, or would be, under `point`.
    fn breakpoint_at(&self, state: &State, bounds: Rectangle, point: Point) -> Option<usize> {
        self.breakpoints.as_ref()?;
        let strip = bounds.x..bounds.x + BULB_SIZE + 2.0;
        let line = state.line_at(self.doc, bounds, point)?;
        strip.contains(&point.x).then_some(line)
    }

    fn draw_breakpoints(
        &self,
        renderer: &mut Renderer,
        state: &State,
        style: &TextStyle,
        geo: &Geometry,
        visible: &Visible,
        line_y: &dyn Fn(usize) -> f32,
    ) {
        let ui = &self.theme.ui;
        let red = color(self.theme.diagnostics.error);
        let mut dot = |line, fill, edge| {
            let y = line_y(line) + (style.line_height - BREAKPOINT_SIZE) / 2.0;
            let quad = Quad {
                bounds: Rectangle::new(
                    Point::new(geo.gutter.x + 2.0, y.round()),
                    Size::new(BREAKPOINT_SIZE, BREAKPOINT_SIZE),
                ),
                border: iced::Border {
                    color: edge,
                    width: 1.5,
                    radius: (BREAKPOINT_SIZE / 2.0).into(),
                },
                ..Quad::default()
            };
            renderer.fill_quad(quad, fill);
        };
        for &(line, good) in self.breakpoints.iter().flatten() {
            if visible.contains(line) {
                // Only the ring: the program does not stop there.
                let edge = if good { red } else { color(ui.muted) };
                dot(line, if good { red } else { color(ui.background) }, edge);
            }
        }
        let arrow = self.stopped.filter(|s| visible.contains(s.0));
        if let Some((line, innermost)) = arrow.filter(|s| self.breakpoint(s.0).is_none()) {
            let d = &self.theme.diagnostics;
            let tint = if innermost { d.warning } else { d.success };
            let y = line_y(line) + (style.line_height - BULB_SIZE) / 2.0;
            let place = Rectangle::new(
                Point::new(geo.gutter.x + 1.0, y.round()),
                Size::new(BULB_SIZE, BULB_SIZE),
            );
            let icon = svg::Svg::new(Icon::Play.handle()).color(color(tint));
            renderer.draw_svg(icon, place, geo.gutter);
            return;
        }
        // What a click would do.
        let bulb = self.bulb.map(|b| b.line);
        if let Some(line) = state.over_strip
            && bulb != Some(line)
            && self.breakpoint(line).is_none()
        {
            let faint = red.scale_alpha(0.4);
            dot(line, faint, faint);
        }
    }

    /// The change whose mark is under `point`: the strip at the right edge
    /// of the gutter, wider than the marks.
    fn change_at(&self, state: &State, bounds: Rectangle, point: Point) -> Option<Pointer> {
        let style = state.style()?;
        let geo = Geometry::new(bounds, style, self.doc.rope().len_lines());
        if !(geo.text.x - 2.0 * style.char_width..geo.text.x).contains(&point.x) {
            return None;
        }
        let at = (point.y - bounds.y + state.scroll.y) / style.line_height;
        let line = state.rows.line_of(at.floor().max(0.0) as usize);
        let on_lines = self.changes.iter().position(|c| c.lines.contains(&line));
        // A removal has no lines: half a line around its place.
        let index = on_lines.or_else(|| {
            let place = state.rows.line_of(at.round().max(0.0) as usize);
            self.changes
                .iter()
                .position(|c| c.lines.is_empty() && c.lines.start == place)
        })?;
        Some(Pointer::Change { index, line })
    }

    fn draw_changes(
        &self,
        renderer: &mut Renderer,
        state: &State,
        style: &TextStyle,
        geo: &Geometry,
        visible: &Visible,
    ) {
        let Some((top, bottom)) = visible.ends() else {
            return;
        };
        // Also of the line after the last.
        let row_y =
            |row: usize| (geo.gutter.y + row as f32 * style.line_height - state.scroll.y).round();
        let x = geo.text.x - CHANGE_WIDTH - 7.0;
        let mut fill = |bounds, radius: f32, c| {
            let quad = Quad {
                bounds,
                border: iced::border::rounded(radius),
                ..Quad::default()
            };
            renderer.fill_quad(quad, c);
        };
        // In order: the first that reaches the view, up to those below it.
        let first = self.changes.partition_point(|c| c.lines.end < top);
        for change in &self.changes[first..] {
            if change.lines.start > bottom + 1 {
                break;
            }
            let git = &self.theme.git;
            let (start, end) = (change.lines.start, change.lines.end);
            let mark = match change.kind {
                Kind::Added => git.added,
                Kind::Modified => git.modified,
                Kind::Removed => {
                    // A triangle between two lines, in columns of one pixel.
                    if state.rows.is_hidden(start) {
                        continue;
                    }
                    let y = row_y(state.rows.row_of(start));
                    for i in 0..5_u8 {
                        let half = f32::from(5 - i);
                        let column = Rectangle::new(
                            Point::new(x + f32::from(i), y - half),
                            Size::new(1.0, 2.0 * half),
                        );
                        // Above the first line there is the tab bar.
                        if let Some(column) = column.intersection(&geo.gutter) {
                            fill(column, 0.0, color(git.removed));
                        }
                    }
                    continue;
                }
            };
            let shown = visible.among(start, end);
            if let Some(first) = shown.first() {
                let height = shown.len() as f32 * style.line_height;
                let y = row_y(state.rows.row_of(*first));
                let bar = Rectangle::new(Point::new(x, y), Size::new(CHANGE_WIDTH, height));
                fill(bar, CHANGE_WIDTH / 2.0, color(mark));
            }
        }
    }

    /// The most severe diagnostic of each line, after its text: the first
    /// line of the message, as long as there is room.
    fn draw_messages(
        &self,
        renderer: &mut Renderer,
        geo: &Geometry,
        style: &TextStyle,
        cuts: &RefCell<row_tools::Cuts>,
        lines: impl Iterator<Item = (usize, f32, Option<f32>)>,
    ) {
        use iced::advanced::svg::{self, Renderer as _};
        use iced::advanced::text::{self, Renderer as _};
        const ICON: f32 = 12.0;

        if self.diagnostics.is_empty() {
            return;
        }
        let rope = self.doc.rope();
        let right = geo.text.x + geo.text.width - SCROLLBAR_WIDTH;
        // The layer cuts the messages: the software renderer ignores a
        // `clip_bounds` that is inside it.
        let area = Rectangle {
            width: (right - geo.text.x).max(0.0),
            ..geo.text
        };
        renderer.with_layer(area, |renderer| {
            for (line, y, end) in lines {
                let (start, stop) = (line_start(rope, line), line_end(rope, line));
                let from = self.diagnostics.partition_point(|d| d.start < start);
                let worst = self.diagnostics[from..]
                    .iter()
                    .take_while(|d| d.start <= stop)
                    .filter(|d| d.severity != Severity::Hint)
                    .min_by_key(|d| d.severity);
                let (Some(d), Some(end)) = (worst, end) else {
                    continue;
                };
                let mut tint = self.theme.severity(d.severity);
                tint.a *= 0.85;
                let x = (end + 3.0 * style.char_width).round();
                if x + 8.0 * ICON > right || x < geo.text.x {
                    continue;
                }
                let which = match d.severity {
                    Severity::Error => Icon::Error,
                    _ => Icon::Warning,
                };
                let middle = y + style.line_height / 2.0;
                let icon = Rectangle::new(
                    Point::new(x, (middle - ICON / 2.0).round()),
                    Size::new(ICON, ICON),
                );
                renderer.draw_svg(svg::Svg::new(which.handle()).color(tint), icon, geo.text);
                let x = x + ICON + ui::GRID;
                let message = d.message.lines().next().unwrap_or_default();
                renderer.fill_text(
                    text::Text {
                        content: cuts.borrow_mut().cut(message, right - x).into_owned(),
                        // iced ignores `wrapping` here: with less room than
                        // it needs the message would go on over other lines.
                        bounds: Size::new(f32::INFINITY, style.line_height),
                        size: ui::SMALL.into(),
                        line_height: text::LineHeight::default(),
                        font: ui::SANS,
                        align_x: text::Alignment::Left,
                        align_y: iced::alignment::Vertical::Center,
                        // As it was measured.
                        shaping: text::Shaping::Advanced,
                        wrapping: text::Wrapping::None,
                    },
                    Point::new(x, middle),
                    tint,
                    geo.text,
                );
            }
        });
    }

    /// Wavy underlines under the diagnostics of the visible lines (hints
    /// only in the tooltip); returns the most severe one starting on each
    /// line, for the colors of the numbers.
    fn draw_diagnostics(
        &self,
        renderer: &mut Renderer,
        state: &State,
        geo: &Geometry,
        visible: &Visible,
        line_y: &dyn Fn(usize) -> f32,
    ) -> Vec<(usize, Severity)> {
        let (Some(style), Some((first, last))) = (state.style(), visible.ends()) else {
            return Vec::new();
        };
        let rope = self.doc.rope();
        let (first_char, last_char) = (line_start(rope, first), line_end(rope, last));
        // Sorted by start: everything past the view is skipped at once.
        let end = self.diagnostics.partition_point(|d| d.start <= last_char);
        let shown = self.diagnostics[..end]
            .iter()
            .filter(|d| d.end >= first_char);
        let mut gutter: Vec<(usize, Severity)> = Vec::new();
        let mut fonts = lock_fonts();
        let mut cache = state.cache.borrow_mut();
        for d in shown {
            let color = self.theme.severity(d.severity);
            let first_line = rope.char_to_line(d.start);
            if visible.contains(first_line) && d.severity != Severity::Hint {
                match gutter.iter_mut().find(|(l, _)| *l == first_line) {
                    Some((_, s)) => *s = (*s).min(d.severity),
                    None => gutter.push((first_line, d.severity)),
                }
            }
            if d.severity == Severity::Hint {
                continue;
            }
            for &line in visible.among(first_line, rope.char_to_line(d.end) + 1) {
                let (start, end) = (line_start(rope, line), line_end(rope, line));
                let (from, to) = (d.start.max(start), d.end.min(end));
                let layout = state.piece(fonts.raw(), &mut cache, style, self.doc, line);
                let left = layout.left(geo.origin_x, state.scroll.x);
                let line_byte = rope.line_to_byte(line);
                let byte = |pos| rope.char_to_byte(pos) - line_byte;
                let (x1, mut x2) = layout.span(byte(from), byte(to));
                // An empty range (or at the end of a line) still shows.
                if x2 - x1 < style.char_width {
                    x2 = x1 + style.char_width;
                }
                let y = line_y(line) + style.line_height - 3.0;
                squiggle(renderer, left + x1, left + x2, y, color, geo.text);
            }
        }
        gutter
    }
}

/// Where the arrows of the blocks are.
fn fold_x(geo: &Geometry, style: &TextStyle) -> f32 {
    (geo.text.x - 3.0 * style.char_width).round() + 1.0
}

/// The `…` of a folded line whose text ends at `end`, in the row at `y`.
fn fold_patch(style: &TextStyle, end: f32, y: f32) -> Rectangle {
    let y = y + (style.line_height - FOLD_PATCH.height) / 2.0;
    let x = end + style.char_width / 2.0;
    Rectangle::new(Point::new(x.round(), y.round()), FOLD_PATCH)
}

/// The tokens on `line`, in bytes of the line (none on a long one).
fn token_spans(rope: &Rope, line: usize, tokens: &[Token]) -> Vec<Span> {
    let (start, end) = (line_start(rope, line), line_end(rope, line));
    let from = tokens.partition_point(|t| t.start < start);
    if tokens.get(from).is_none_or(|t| t.start >= end) || is_long(rope, line) {
        return Vec::new();
    }
    let line_byte = rope.line_to_byte(line);
    let byte = |pos: usize| rope.char_to_byte(pos.min(end)) - line_byte;
    tokens[from..]
        .iter()
        .take_while(|t| t.start < end)
        .map(|t| Span {
            start: byte(t.start),
            end: byte(t.end),
            highlight: t.highlight,
        })
        .collect()
}

/// The link's part on `line`, in bytes of the line.
fn link_bytes(rope: &Rope, line: usize, link: Option<(usize, usize)>) -> Option<(usize, usize)> {
    let (from, to) = link?;
    let (start, end) = (line_start(rope, line), line_end(rope, line));
    let (from, to) = (from.max(start), to.min(end));
    if from >= to {
        return None;
    }
    let line_byte = rope.line_to_byte(line);
    Some((
        rope.char_to_byte(from) - line_byte,
        rope.char_to_byte(to) - line_byte,
    ))
}

/// `spans` with `[from, to)` (bytes) colored as [`LINK`] over them.
fn with_link(spans: &[Span], from: usize, to: usize) -> Vec<Span> {
    let mut out = Vec::with_capacity(spans.len() + 2);
    for s in spans {
        if s.start < from {
            out.push(Span {
                end: s.end.min(from),
                ..*s
            });
        }
        if s.end > to {
            out.push(Span {
                start: s.start.max(to),
                ..*s
            });
        }
    }
    out.push(Span {
        start: from,
        end: to,
        highlight: LINK,
    });
    out.sort_by_key(|s| s.start);
    out
}

/// A triangle wave from `x1` to `x2` (2 px high, 4 px period) made of 1 px
/// quads: iced has no paths in custom widgets without `canvas`.
fn squiggle(renderer: &mut Renderer, x1: f32, x2: f32, y: f32, color: Color, clip: Rectangle) {
    const OFFSETS: [f32; 4] = [0.0, 1.0, 2.0, 1.0];
    let (x1, x2) = (x1.round().max(clip.x), x2.round().min(clip.x + clip.width));
    let mut x = x1;
    let mut i = 0;
    while x < x2 {
        renderer.fill_quad(
            Quad {
                bounds: Rectangle::new(Point::new(x, y + OFFSETS[i % 4]), Size::new(1.0, 1.0)),
                ..Quad::default()
            },
            color,
        );
        x += 1.0;
        i += 1;
    }
}

/// The ranges touching chars `[start, end]`. Ranges are sorted and disjoint,
/// so both edges are sorted: two binary searches, even with thousands of cursors.
fn visible_ranges(ranges: &[Range], start: usize, end: usize) -> &[Range] {
    let lo = ranges.partition_point(|r| r.to() < start);
    let hi = ranges.partition_point(|r| r.from() <= end).max(lo);
    &ranges[lo..hi]
}

/// A popup of the editor on its side of the anchor's line if there is
/// room, otherwise on the other, kept inside the window. Clicks and the
/// wheel over it stay in it: the editor keeps the focus.
struct PopupOverlay<'a, 'b, Message> {
    element: &'b mut Element<'a, Message, Theme, Renderer>,
    tree: &'b mut Tree,
    /// Top-left of the anchor char.
    at: Point,
    below: bool,
    line_height: f32,
    /// Where to say its place.
    placed: Option<&'b Cell<Rectangle>>,
}

/// Whether the mouse, now at `at`, is on a popup or going there from the
/// symbol where it stopped.
fn on_the_way(from: Option<Point>, at: Point, popup: Rectangle) -> bool {
    /// How far sideways, before reaching it.
    const SIDE: f32 = 60.0;
    if popup.expand(HOVER_SLOP).contains(at) {
        return true;
    }
    from.is_some_and(|from| {
        let edge = if popup.y < from.y {
            popup.y + popup.height
        } else {
            popup.y
        };
        let between = (from.y.min(edge)..=from.y.max(edge)).contains(&at.y);
        // Not along the line: that is towards another symbol.
        between && at.y != from.y && (at.x - from.x).abs() <= SIDE
    })
}

impl<Message> overlay::Overlay<Message, Theme, Renderer> for PopupOverlay<'_, '_, Message> {
    fn layout(&mut self, renderer: &Renderer, bounds: Size) -> Node {
        let max = Size::new(
            POPUP_MAX.width.min(bounds.width - 8.0).max(0.0),
            POPUP_MAX.height.min(bounds.height - 8.0).max(0.0),
        );
        let node =
            self.element
                .as_widget_mut()
                .layout(self.tree, renderer, &Limits::new(Size::ZERO, max));
        let size = node.size();
        let above = self.at.y - size.height - 2.0;
        let below = self.at.y + self.line_height + 2.0;
        let fits_below = below + size.height <= bounds.height;
        let y = match (self.below, fits_below, above >= 0.0) {
            (true, true, _) | (false, true, false) => below,
            (false, _, true) | (true, false, true) => above,
            _ => bounds.height - size.height,
        };
        let x = self.at.x.min(bounds.width - size.width - 4.0).max(4.0);
        let at = Point::new(x, y.max(0.0));
        if let Some(placed) = self.placed {
            placed.set(Rectangle::new(at, size));
        }
        node.move_to(at)
    }

    fn draw(
        &self,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        self.element.as_widget().draw(
            self.tree,
            renderer,
            theme,
            style,
            layout,
            cursor,
            &layout.bounds(),
        );
    }

    fn operate(&mut self, layout: Layout<'_>, renderer: &Renderer, operation: &mut dyn Operation) {
        self.element
            .as_widget_mut()
            .operate(self.tree, layout, renderer, operation);
    }

    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        let bounds = layout.bounds();
        self.element.as_widget_mut().update(
            self.tree, event, layout, cursor, renderer, clipboard, shell, &bounds,
        );
        let over = cursor.is_over(bounds);
        if over
            && matches!(
                event,
                Event::Mouse(
                    mouse::Event::ButtonPressed(_)
                        | mouse::Event::ButtonReleased(_)
                        | mouse::Event::WheelScrolled { .. }
                )
            )
        {
            shell.capture_event();
        }
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        if !cursor.is_over(layout.bounds()) {
            return mouse::Interaction::None;
        }
        let bounds = layout.bounds();
        self.element
            .as_widget()
            .mouse_interaction(self.tree, layout, cursor, &bounds, renderer)
            .max(mouse::Interaction::Idle)
    }
}

impl<'a, Message: 'a> From<EditorView<'a, Message>> for Element<'a, Message, Theme, Renderer> {
    fn from(view: EditorView<'a, Message>) -> Self {
        Element::new(view)
    }
}

/// Width of the gutter (up to 999 lines) and height of a line, with the
/// default font.
#[cfg(test)]
pub fn gutter_size() -> (f32, f32) {
    let style = TextStyle::new(lock_fonts().raw(), &Font::default());
    (6.0 * style.char_width, style.line_height)
}

#[cfg(test)]
mod tests {
    use editor_syntax::Highlight;

    use super::*;

    fn span(start: usize, end: usize, h: u16) -> Span {
        Span {
            start,
            end,
            highlight: Highlight(h),
        }
    }

    #[test]
    fn the_link_covers_the_syntax_colors() {
        // `let valore = calcola(1);` with the link on "calcola" (13..20).
        let spans = [
            span(0, 3, 1),
            span(13, 20, 2),
            span(20, 21, 3),
            span(21, 22, 4),
        ];
        assert_eq!(
            with_link(&spans, 13, 20),
            [
                span(0, 3, 1),
                span(13, 20, LINK.0),
                span(20, 21, 3),
                span(21, 22, 4)
            ]
        );
        // A span cut on both sides keeps its two ends.
        assert_eq!(
            with_link(&[span(0, 10, 1)], 4, 6),
            [span(0, 4, 1), span(4, 6, LINK.0), span(6, 10, 1)]
        );
        let rope = Rope::from_str("uno\nè due\n");
        assert_eq!(link_bytes(&rope, 1, Some((6, 9))), Some((3, 6)));
        assert_eq!(link_bytes(&rope, 0, Some((6, 9))), None);
    }
}
