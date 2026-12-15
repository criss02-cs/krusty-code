//! Shaping delle righe con cosmic-text e cache dei layout.

use std::collections::HashMap;
use std::sync::{Arc, RwLockWriteGuard};

use editor_syntax::Span;
use iced::advanced::graphics::text::{FontSystem, cosmic_text as ct, font_system};

use crate::theme::SyntaxTheme;

/// Il `FontSystem` condiviso con il renderer di iced: i glifi devono venire
/// dallo stesso database di font usato per disegnarli.
pub fn lock_fonts() -> RwLockWriteGuard<'static, FontSystem> {
    font_system()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// 22 px for 13.5.
const LINE_RATIO: f32 = 1.63;

/// The font asked for by the configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct Font {
    /// None (or not installed): the font of the app ([`crate::ui::MONO`]).
    pub family: Option<String>,
    pub size: f32,
    /// None: in proportion to the size.
    pub line_height: Option<f32>,
}

impl Default for Font {
    fn default() -> Self {
        Self {
            family: None,
            size: 13.5,
            line_height: None,
        }
    }
}

/// Font e misure del testo.
#[derive(Debug, Clone)]
pub struct TextStyle {
    /// What it was made from: a different one means a new style.
    pub font: Font,
    family: String,
    /// Without an italic face the shaper would take another family's, with
    /// cells of another width.
    italic: bool,
    pub font_size: f32,
    pub line_height: f32,
    /// Larghezza di una cella monospace.
    pub char_width: f32,
}

impl TextStyle {
    pub fn new(fonts: &mut ct::FontSystem, font: &Font) -> Self {
        let has = |name: &str, italic: bool| {
            fonts.db().faces().any(|f| {
                (!italic || f.style == ct::Style::Italic)
                    && f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case(name))
            })
        };
        let family = font
            .family
            .clone()
            .filter(|name| has(name, false))
            .unwrap_or_else(|| crate::ui::MONO_FAMILY.to_owned());
        let italic = has(&family, true);
        let font_size = font.size;
        let mut style = Self {
            font: font.clone(),
            family,
            italic,
            font_size,
            line_height: font
                .line_height
                .unwrap_or_else(|| (font_size * LINE_RATIO).round()),
            char_width: font_size * 0.6,
        };
        let probe = style.shape(fonts, "0000000000");
        if let Some(run) = probe.layout_runs().next()
            && run.line_w > 0.0
        {
            style.char_width = run.line_w / 10.0;
        }
        style
    }

    fn attrs(&self) -> ct::Attrs<'_> {
        ct::Attrs::new().family(ct::Family::Name(&self.family))
    }

    /// Shapes a single line (no wrapping).
    pub fn shape(&self, fonts: &mut ct::FontSystem, text: &str) -> ct::Buffer {
        self.shape_colored(fonts, text, &[], None)
    }

    /// Text of the terminal, without its color.
    pub fn shape_styled(
        &self,
        fonts: &mut ct::FontSystem,
        text: &str,
        bold: bool,
        italic: bool,
    ) -> ct::Buffer {
        let mut buffer = ct::Buffer::new(fonts, ct::Metrics::new(self.font_size, self.line_height));
        buffer.set_wrap(fonts, ct::Wrap::None);
        buffer.set_size(fonts, None, None);
        let mut attrs = self.attrs();
        if bold {
            attrs = attrs.weight(ct::Weight::BOLD);
        }
        if italic && self.italic {
            attrs = attrs.style(ct::Style::Italic);
        }
        buffer.set_text(fonts, text, &attrs, ct::Shaping::Advanced, None);
        buffer
    }

    /// Shapes a line colored by `spans` (bytes of `text`). Colors do not
    /// change the glyph positions.
    pub fn shape_colored(
        &self,
        fonts: &mut ct::FontSystem,
        text: &str,
        spans: &[Span],
        theme: Option<&SyntaxTheme>,
    ) -> ct::Buffer {
        let mut buffer = ct::Buffer::new(fonts, ct::Metrics::new(self.font_size, self.line_height));
        buffer.set_wrap(fonts, ct::Wrap::None);
        buffer.set_tab_width(fonts, editor_core::grapheme::TAB_WIDTH as u16);
        buffer.set_size(fonts, None, None);
        let attrs = self.attrs();
        match theme {
            Some(theme) if !spans.is_empty() => {
                let pieces = colored_pieces(text, spans, theme, &attrs, self.italic);
                buffer.set_rich_text(fonts, pieces, &attrs, ct::Shaping::Advanced, None);
            }
            _ => buffer.set_text(fonts, text, &attrs, ct::Shaping::Advanced, None),
        }
        buffer
    }
}

/// `text` cut at the span edges, each piece with its color. Spans are sorted
/// and disjoint; an edge that is not a char boundary is skipped.
fn colored_pieces<'t, 'a>(
    text: &'t str,
    spans: &[Span],
    theme: &SyntaxTheme,
    attrs: &ct::Attrs<'a>,
    italics: bool,
) -> Vec<(&'t str, ct::Attrs<'a>)> {
    let mut pieces = Vec::with_capacity(spans.len() * 2 + 1);
    let mut at = 0;
    for span in spans {
        let (start, end) = (span.start.max(at), span.end.min(text.len()));
        if start >= end || !text.is_char_boundary(start) || !text.is_char_boundary(end) {
            continue;
        }
        if at < start {
            pieces.push((&text[at..start], attrs.clone()));
        }
        let mut piece_attrs = match theme.color(span.highlight) {
            Some(color) => attrs.clone().color(color),
            None => attrs.clone(),
        };
        if italics && theme.italic(span.highlight) {
            piece_attrs = piece_attrs.style(ct::Style::Italic);
        }
        pieces.push((&text[start..end], piece_attrs));
        at = end;
    }
    if at < text.len() {
        pieces.push((&text[at..], attrs.clone()));
    }
    pieces
}

/// Layout di una riga, con le funzioni per passare da byte a x e viceversa.
#[derive(Debug)]
pub struct LineLayout {
    pub buffer: Arc<ct::Buffer>,
    pub width: f32,
}

impl LineLayout {
    fn new(buffer: ct::Buffer) -> Self {
        let width = buffer.layout_runs().next().map_or(0.0, |r| r.line_w);
        Self {
            buffer: Arc::new(buffer),
            width,
        }
    }

    /// X offset of the caret placed before byte `byte` of the line.
    pub fn x_for_byte(&self, byte: usize) -> f32 {
        let Some(run) = self.buffer.layout_runs().next() else {
            return 0.0;
        };
        for g in run.glyphs {
            if byte <= g.start {
                return g.x;
            }
            if byte < g.end {
                // Inside a multi-grapheme cluster (ligature): interpolate.
                let t = (byte - g.start) as f32 / (g.end - g.start) as f32;
                return g.x + g.w * t;
            }
        }
        run.line_w
    }

    /// Byte index of the caret position closest to `x`.
    pub fn byte_at_x(&self, x: f32, line_height: f32) -> usize {
        if x <= 0.0 {
            return 0;
        }
        self.buffer
            .hit(x, line_height / 2.0)
            .map_or(0, |cursor| cursor.index)
    }
}

#[derive(Debug)]
struct Entry {
    spans: Vec<Span>,
    layout: Arc<LineLayout>,
    used: u64,
}

/// Cache dei layout delle righe, indicizzata per contenuto (testo e span di
/// colore, relativi alla riga): sopravvive allo scroll e alle modifiche che
/// spostano le righe; una riga che non cambia non si ridisegna da zero. Le
/// voci non usate in un frame vengono scartate alla fine del frame successivo.
#[derive(Debug, Default)]
pub struct LineCache {
    /// Per testo, un layout per ogni colorazione vista (di solito una).
    entries: HashMap<String, Vec<Entry>>,
    frame: u64,
}

impl LineCache {
    /// A layout of `text` for its geometry (x of a byte, byte at an x): any
    /// coloring will do, the glyph positions are the same.
    pub fn get(
        &mut self,
        fonts: &mut ct::FontSystem,
        style: &TextStyle,
        text: &str,
    ) -> Arc<LineLayout> {
        let frame = self.frame;
        if let Some(entry) = self.entries.get_mut(text).and_then(|v| v.first_mut()) {
            entry.used = frame;
            return entry.layout.clone();
        }
        self.get_colored(fonts, style, text, &[], None)
    }

    /// The layout of `text` colored by `spans`.
    pub fn get_colored(
        &mut self,
        fonts: &mut ct::FontSystem,
        style: &TextStyle,
        text: &str,
        spans: &[Span],
        theme: Option<&SyntaxTheme>,
    ) -> Arc<LineLayout> {
        let frame = self.frame;
        let spans = if theme.is_some() { spans } else { &[] };
        let variants = self.entries.entry(text.to_owned()).or_default();
        if let Some(entry) = variants.iter_mut().find(|e| e.spans == spans) {
            entry.used = frame;
            return entry.layout.clone();
        }
        let buffer = style.shape_colored(fonts, text, spans, theme);
        let layout = Arc::new(LineLayout::new(buffer));
        variants.push(Entry {
            spans: spans.to_vec(),
            layout: layout.clone(),
            used: frame,
        });
        layout
    }

    /// Drops layouts not used since the previous frame. The renderer only holds
    /// `Weak` references, so what was drawn this frame must stay alive.
    pub fn end_frame(&mut self) {
        let keep_from = self.frame.saturating_sub(1);
        self.entries.retain(|_, variants| {
            variants.retain(|e| e.used >= keep_from);
            !variants.is_empty()
        });
        self.frame += 1;
    }
}
