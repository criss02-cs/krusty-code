//! Shaping delle righe con cosmic-text e cache dei layout.

use std::collections::HashMap;
use std::sync::{Arc, RwLockWriteGuard};

use iced::advanced::graphics::text::{FontSystem, cosmic_text as ct, font_system};

/// Font monospace preferiti, nell'ordine; se nessuno è installato si usa la
/// famiglia monospace generica di fontdb.
const PREFERRED_FONTS: &[&str] = &[
    "Cascadia Mono",
    "Consolas",
    "SF Mono",
    "Menlo",
    "JetBrains Mono",
    "DejaVu Sans Mono",
    "Liberation Mono",
];

/// Il `FontSystem` condiviso con il renderer di iced: i glifi devono venire
/// dallo stesso database di font usato per disegnarli.
pub fn lock_fonts() -> RwLockWriteGuard<'static, FontSystem> {
    font_system()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Font e misure del testo.
#[derive(Debug, Clone)]
pub struct TextStyle {
    family: Option<String>,
    pub font_size: f32,
    pub line_height: f32,
    /// Larghezza di una cella monospace.
    pub char_width: f32,
}

impl TextStyle {
    pub fn new(fonts: &mut ct::FontSystem, font_size: f32) -> Self {
        let family = PREFERRED_FONTS
            .iter()
            .find(|name| {
                fonts
                    .db()
                    .faces()
                    .any(|f| f.families.iter().any(|(n, _)| n == *name))
            })
            .map(|s| (*s).to_owned());
        let mut style = Self {
            family,
            font_size,
            line_height: (font_size * 1.45).round(),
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
        let family = match &self.family {
            Some(name) => ct::Family::Name(name),
            None => ct::Family::Monospace,
        };
        ct::Attrs::new().family(family)
    }

    /// Shapes a single line (no wrapping).
    pub fn shape(&self, fonts: &mut ct::FontSystem, text: &str) -> ct::Buffer {
        let mut buffer = ct::Buffer::new(fonts, ct::Metrics::new(self.font_size, self.line_height));
        buffer.set_wrap(fonts, ct::Wrap::None);
        buffer.set_tab_width(fonts, editor_core::grapheme::TAB_WIDTH as u16);
        buffer.set_size(fonts, None, None);
        buffer.set_text(fonts, text, &self.attrs(), ct::Shaping::Advanced, None);
        buffer
    }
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

/// Cache dei layout delle righe, indicizzata per contenuto: sopravvive allo
/// scroll e alle modifiche che spostano le righe. Le voci non usate in un frame
/// vengono scartate alla fine del frame successivo.
#[derive(Debug, Default)]
pub struct LineCache {
    entries: HashMap<String, (Arc<LineLayout>, u64)>,
    frame: u64,
}

impl LineCache {
    pub fn get(
        &mut self,
        fonts: &mut ct::FontSystem,
        style: &TextStyle,
        text: &str,
    ) -> Arc<LineLayout> {
        let frame = self.frame;
        if let Some((layout, used)) = self.entries.get_mut(text) {
            *used = frame;
            return layout.clone();
        }
        let layout = Arc::new(LineLayout::new(style.shape(fonts, text)));
        self.entries
            .insert(text.to_owned(), (layout.clone(), frame));
        layout
    }

    /// Drops layouts not used since the previous frame. The renderer only holds
    /// `Weak` references, so what was drawn this frame must stay alive.
    pub fn end_frame(&mut self) {
        let keep_from = self.frame.saturating_sub(1);
        self.entries.retain(|_, (_, used)| *used >= keep_from);
        self.frame += 1;
    }
}
