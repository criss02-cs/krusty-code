//! Quello che il widget prepara di una riga: tutta, o, se è lunghissima, solo
//! il pezzo che si vede. La posizione di tutto il resto viene dalle colonne
//! visive ([`Columns`]), quindi con caratteri larghi può essere imprecisa.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use editor_core::columns::Columns;
use editor_core::grapheme::{line_end, line_start};
use editor_core::ropey::Rope;
use editor_core::{DocId, Document};

use super::inlay::Slots;
use super::layout::LineLayout;

/// Beyond this many chars only the visible part of a line is shaped, without
/// colors: the whole would take more than 10 ms at each key.
pub const LONG_LINE: usize = 10_000;

pub fn is_long(rope: &Rope, line: usize) -> bool {
    line_end(rope, line) - line_start(rope, line) > LONG_LINE
}

/// The columns of the long lines on screen, for one text of one document.
#[derive(Debug, Default)]
pub struct LongLines {
    key: Option<(DocId, u64)>,
    lines: HashMap<usize, Arc<Columns>>,
}

impl LongLines {
    pub fn get(&mut self, id: Option<DocId>, doc: &Document, line: usize) -> Arc<Columns> {
        let key = id.map(|id| (id, doc.revision()));
        if self.key != key {
            self.key = key;
            self.lines.clear();
        }
        let columns = self.lines.entry(line);
        columns
            .or_insert_with(|| Arc::new(Columns::new(doc.rope(), line)))
            .clone()
    }
}

#[derive(Debug)]
pub struct Piece {
    pub layout: Arc<LineLayout>,
    /// None: the whole line.
    part: Option<Part>,
    /// The inlay hints shaped with the text (none in a part).
    slots: Slots,
}

#[derive(Debug)]
struct Part {
    columns: Arc<Columns>,
    /// Of the line.
    bytes: Range<usize>,
    /// Where it starts, in columns.
    column: usize,
    char_width: f32,
}

impl Piece {
    pub fn whole(layout: Arc<LineLayout>, slots: Slots) -> Self {
        Self {
            layout,
            part: None,
            slots,
        }
    }

    pub fn part(
        layout: Arc<LineLayout>,
        columns: Arc<Columns>,
        bytes: Range<usize>,
        column: usize,
        char_width: f32,
    ) -> Self {
        let part = Part {
            columns,
            bytes,
            column,
            char_width,
        };
        Self {
            layout,
            part: Some(part),
            slots: Slots::default(),
        }
    }

    /// The bytes of the line that are shaped, if not all.
    pub fn bytes(&self) -> Option<Range<usize>> {
        self.part.as_ref().map(|p| p.bytes.clone())
    }

    /// Where the piece starts, from the start of the line. In `f64`: an `f32`
    /// has no single pixels left at the end of a line of 10 MB.
    pub fn start(&self) -> f64 {
        self.part
            .as_ref()
            .map_or(0.0, |p| p.column as f64 * f64::from(p.char_width))
    }

    /// Where the piece is drawn: whole pixels, or the glyphs are blurry.
    pub fn left(&self, origin_x: f32, scroll_x: f32) -> f32 {
        (f64::from(origin_x) + self.start() - f64::from(scroll_x)).round() as f32
    }

    /// X of the caret before `byte` of the line, from the start of the piece.
    pub fn x_for_byte(&self, byte: usize) -> f32 {
        match &self.part {
            Some(p) if !(p.bytes.start..=p.bytes.end).contains(&byte) => {
                ((p.columns.column(byte) - p.column as f64) * f64::from(p.char_width)) as f32
            }
            Some(p) => self.layout.x_for_byte(byte - p.bytes.start),
            None => self.layout.x_for_byte(self.slots.caret(byte)),
        }
    }

    /// Where the text from `from` to `to` is drawn, without the hints at its
    /// two ends.
    pub fn span(&self, from: usize, to: usize) -> (f32, f32) {
        if from == to || self.part.is_some() {
            return (self.x_for_byte(from), self.x_for_byte(to));
        }
        let x = |byte| self.layout.x_for_byte(byte);
        (x(self.slots.after(from)), x(self.slots.before(to)))
    }

    /// Where the labels of the hints are.
    pub fn hints(&self) -> impl Iterator<Item = (f32, f32)> {
        let labels = self.slots.labels();
        labels.map(|l| {
            (
                self.layout.x_for_byte(l.start),
                self.layout.x_for_byte(l.end),
            )
        })
    }

    /// The byte of the line closest to `x` (from the start of the piece).
    pub fn byte_at_x(&self, x: f32, line_height: f32) -> usize {
        match &self.part {
            Some(p) if x < 0.0 || x > self.layout.width => {
                let column = f64::from(x / p.char_width) + p.column as f64;
                p.columns.byte(column.max(0.0))
            }
            Some(p) => p.bytes.start + self.layout.byte_at_x(x, line_height),
            None => self.slots.byte(self.layout.byte_at_x(x, line_height)),
        }
    }

    /// The end of the line, from the start of the piece.
    pub fn end(&self) -> f32 {
        match &self.part {
            Some(p) => self.x_for_byte(p.columns.byte(f64::INFINITY)),
            None => self.layout.width,
        }
    }
}
