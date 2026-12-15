//! Istantanea dello schermo: testo a tratti dello stesso stile, sfondi,
//! selezione e cursore, con i colori già risolti.

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::{Term, TermMode, point_to_viewport};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Rgb};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Palette {
    pub foreground: Rgb,
    pub background: Rgb,
    pub cursor: Rgb,
    /// The 8 colors, then the bright ones.
    pub ansi: [Rgb; 16],
}

impl Palette {
    /// The color with this index in `term::color::Colors`.
    pub fn indexed(&self, index: usize) -> Rgb {
        let named = |n: NamedColor| n as usize;
        match index {
            0..16 => self.ansi[index],
            16..232 => {
                let level = |n: usize| if n == 0 { 0 } else { 55 + 40 * n as u8 };
                let n = index - 16;
                rgb(level(n / 36), level(n / 6 % 6), level(n % 6))
            }
            232..256 => {
                let level = 8 + 10 * (index - 232) as u8;
                rgb(level, level, level)
            }
            _ if index == named(NamedColor::Background) => self.background,
            _ if index == named(NamedColor::Cursor) => self.cursor,
            _ if index == named(NamedColor::DimForeground) => dim(self.foreground),
            _ if (named(NamedColor::DimBlack)..=named(NamedColor::DimWhite)).contains(&index) => {
                dim(self.ansi[index - named(NamedColor::DimBlack)])
            }
            _ => self.foreground,
        }
    }

    /// Programs can change the colors (OSC 4, 10, 11, 12): `colors`.
    fn resolve(&self, color: Color, colors: &Colors) -> Rgb {
        let index = match color {
            Color::Spec(rgb) => return rgb,
            Color::Named(named) => named as usize,
            Color::Indexed(index) => index.into(),
        };
        colors[index].unwrap_or_else(|| self.indexed(index))
    }
}

fn rgb(r: u8, g: u8, b: u8) -> Rgb {
    Rgb { r, g, b }
}

fn dim(color: Rgb) -> Rgb {
    let dim = |n: u8| (u16::from(n) * 2 / 3) as u8;
    rgb(dim(color.r), dim(color.g), dim(color.b))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    pub color: Rgb,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikeout: bool,
}

/// Text of one style from column `col`. Plain ASCII, one character per
/// cell, or a single character (with its combining marks), which the font
/// may draw wider or narrower than its cells.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub col: usize,
    pub cells: usize,
    pub text: String,
    pub style: Style,
}

/// Background of some cells, where it is not the default one.
#[derive(Debug, Clone, PartialEq)]
pub struct Fill {
    pub col: usize,
    pub cells: usize,
    pub color: Rgb,
}

/// Selected cells `start..end` of a row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    pub row: usize,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cursor {
    pub col: usize,
    pub row: usize,
    /// 2 on a wide character.
    pub cells: usize,
    pub shape: CursorShape,
    pub color: Rgb,
    /// Of the cell: a block cursor covers it.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Row {
    pub fills: Vec<Fill>,
    pub runs: Vec<Run>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub cols: usize,
    pub rows: Vec<Row>,
    pub selection: Vec<Span>,
    /// `None` if hidden or above/below the visible lines.
    pub cursor: Option<Cursor>,
    pub background: Rgb,
    /// Lines of history below the screen / in all.
    pub offset: usize,
    pub history: usize,
    pub mode: TermMode,
}

impl Frame {
    pub(crate) fn new<T: EventListener>(term: &Term<T>, palette: &Palette) -> Self {
        let content = term.renderable_content();
        let (offset, colors) = (content.display_offset, content.colors);
        let background = palette.resolve(Color::Named(NamedColor::Background), colors);
        let grid = term.grid();

        let mut rows = Vec::with_capacity(term.screen_lines());
        let mut selection = Vec::new();
        for row in 0..term.screen_lines() {
            let line = Line(row as i32 - offset as i32);
            let cells = &grid[line];
            let mut out = Row::default();
            for col in 0..term.columns() {
                out.push(col, &cells[Column(col)], palette, colors, background);
            }
            out.trim();
            rows.push(out);

            if let Some(range) = &content.selection {
                let selected = |col: &usize| range.contains(Point::new(line, Column(*col)));
                let mut cols = (0..term.columns()).filter(selected);
                if let Some(start) = cols.next() {
                    let end = cols.next_back().unwrap_or(start) + 1;
                    selection.push(Span { row, start, end });
                }
            }
        }

        let cursor = (content.cursor.shape != CursorShape::Hidden)
            .then(|| point_to_viewport(offset, content.cursor.point))
            .flatten()
            .filter(|point| point.line < term.screen_lines())
            .map(|point| {
                let cell = &grid[content.cursor.point];
                Cursor {
                    col: point.column.0,
                    row: point.line,
                    cells: if cell.flags.contains(Flags::WIDE_CHAR) {
                        2
                    } else {
                        1
                    },
                    shape: content.cursor.shape,
                    color: palette.resolve(Color::Named(NamedColor::Cursor), colors),
                    text: text(cell),
                }
            });
        Self {
            cols: term.columns(),
            rows,
            selection,
            cursor,
            background,
            offset,
            history: term.history_size(),
            mode: content.mode,
        }
    }

    /// The characters on screen, one line per row (for tests).
    pub fn text(&self) -> String {
        let mut text = String::new();
        for row in &self.rows {
            let mut col = 0;
            for run in &row.runs {
                text.extend(std::iter::repeat_n(' ', run.col - col));
                text.push_str(&run.text);
                col = run.col + run.cells;
            }
            text.push('\n');
        }
        text
    }
}

fn text(cell: &Cell) -> String {
    let mut text = String::from(if cell.c.is_control() { ' ' } else { cell.c });
    text.extend(cell.zerowidth().into_iter().flatten());
    text
}

impl Row {
    fn push(&mut self, col: usize, cell: &Cell, palette: &Palette, colors: &Colors, default: Rgb) {
        let flags = cell.flags;
        let mut fg = palette.resolve(cell.fg, colors);
        let mut bg = palette.resolve(cell.bg, colors);
        if flags.contains(Flags::DIM) {
            fg = dim(fg);
        }
        if flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if bg != default {
            match self.fills.last_mut() {
                Some(fill) if fill.color == bg && fill.col + fill.cells == col => fill.cells += 1,
                _ => self.fills.push(Fill {
                    col,
                    cells: 1,
                    color: bg,
                }),
            }
        }
        // The second cell of a wide character.
        if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            return;
        }
        let style = Style {
            color: fg,
            bold: flags.contains(Flags::BOLD),
            italic: flags.contains(Flags::ITALIC),
            underline: flags.intersects(Flags::ALL_UNDERLINES),
            strikeout: flags.contains(Flags::STRIKEOUT),
        };
        let text = if flags.contains(Flags::HIDDEN) {
            " ".into()
        } else {
            text(cell)
        };
        let decorated = style.underline || style.strikeout;
        let blank = text == " " && !decorated;
        let ascii = text.len() == 1;
        match self.runs.last_mut() {
            Some(run)
                if ascii
                    && run.text.len() == run.cells
                    && run.col + run.cells == col
                    && (run.style == style
                        || blank && !run.style.underline && !run.style.strikeout) =>
            {
                run.text.push_str(&text);
                run.cells += 1;
            }
            _ if blank => {}
            _ => self.runs.push(Run {
                col,
                cells: if flags.contains(Flags::WIDE_CHAR) {
                    2
                } else {
                    1
                },
                text,
                style,
            }),
        }
    }

    /// Without the blanks at the end of the runs: they draw nothing.
    fn trim(&mut self) {
        for run in &mut self.runs {
            if !run.style.underline && !run.style.strikeout && run.text.len() == run.cells {
                run.text.truncate(run.text.trim_end_matches(' ').len());
                run.cells = run.text.len();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::Processor;

    use super::*;
    use crate::Size;

    fn palette() -> Palette {
        Palette {
            foreground: rgb(200, 200, 200),
            background: rgb(10, 10, 10),
            cursor: rgb(1, 2, 3),
            ansi: std::array::from_fn(|i| rgb(i as u8, 0, 0)),
        }
    }

    fn screen(output: &str) -> Frame {
        let size = Size {
            cols: 20,
            rows: 3,
            cell: (8, 16),
        };
        let mut term = Term::new(Config::default(), &size, VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, output.as_bytes());
        Frame::new(&term, &palette())
    }

    #[test]
    fn runs_follow_the_style() {
        let frame = screen("a b\x1b[31;1m rosso\x1b[0m  fine");
        let runs = &frame.rows[0].runs;
        let texts: Vec<_> = runs.iter().map(|r| (r.col, r.text.as_str())).collect();
        assert_eq!(texts, [(0, "a b"), (4, "rosso"), (11, "fine")]);
        assert_eq!(runs[1].style.color, rgb(1, 0, 0));
        assert!(runs[1].style.bold);
        assert_eq!(runs[2].style.color, palette().foreground);
    }

    #[test]
    fn backgrounds_and_inverse() {
        let frame = screen("\x1b[44m  \x1b[0;7mx\x1b[0m");
        let row = &frame.rows[0];
        let fill = |col, cells, color| Fill { col, cells, color };
        assert_eq!(
            row.fills,
            [fill(0, 2, rgb(4, 0, 0)), fill(2, 1, palette().foreground)]
        );
        assert_eq!(row.runs[0].style.color, palette().background);
    }

    #[test]
    fn colors_of_the_256_and_changed_by_programs() {
        let frame = screen("\x1b[38;5;196ma\x1b[38;5;244mb\x1b[38;2;7;8;9mc");
        let colors: Vec<_> = frame.rows[0].runs.iter().map(|r| r.style.color).collect();
        assert_eq!(colors, [rgb(255, 0, 0), rgb(128, 128, 128), rgb(7, 8, 9)]);
        let frame = screen("\x1b]4;1;#102030\x07\x1b[31ma");
        assert_eq!(frame.rows[0].runs[0].style.color, rgb(16, 32, 48));
    }

    #[test]
    fn other_characters_stay_on_their_cells() {
        let frame = screen("a日e\u{301}─b");
        let runs: Vec<_> = frame.rows[0]
            .runs
            .iter()
            .map(|r| (r.col, r.cells, r.text.as_str()))
            .collect();
        assert_eq!(
            runs,
            [
                (0, 1, "a"),
                (1, 2, "日"),
                (3, 1, "e\u{301}"),
                (4, 1, "─"),
                (5, 1, "b")
            ]
        );
        let cursor = frame.cursor.unwrap();
        assert_eq!((cursor.col, cursor.row, cursor.cells), (6, 0, 1));
        assert!(screen("\x1b[?25l").cursor.is_none());
    }
}
