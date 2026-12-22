//! L'anteprima del Markdown, a lato dell'editor nello stesso pannello
//! (Ctrl+K Ctrl+V) o al suo posto (`Show::Only`): il testo del documento in blocchi (`parse`), ricalcolati a
//! ogni revisione, disegnati con `rich_text`. Segue lo scroll dell'editor in
//! proporzione; i link si aprono nel browser (o nell'editor, se sono file),
//! le immagini locali si vedono.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use editor_core::{DocId, Document, PaneId};
use iced::alignment::Horizontal;
use iced::font::{Style, Weight};
use iced::widget::scrollable::RelativeOffset;
use iced::widget::text::Span;
use iced::widget::{
    Column, Row, column, container, image, operation, rich_text, row, scrollable, space,
};
use iced::{Border, ContentFit, Element, Font, Length, Padding, Task};
use pulldown_cmark::{Alignment as Align, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use crate::markdown::{CodeLine, highlight};
use crate::theme::{AppTheme, SyntaxTheme, color};
use crate::ui::{self, GRID, Icon};
use crate::{App, Message};

/// The widest the text gets: long lines are hard to read.
const MAX_WIDTH: f32 = 760.0;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Piece {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    pub link: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Heading(u8, Vec<Piece>),
    Paragraph(Vec<Piece>),
    /// An item of a list: its depth (from 0), the marker, and the box of a
    /// task.
    Item {
        depth: usize,
        marker: String,
        checked: Option<bool>,
        pieces: Vec<Piece>,
    },
    Code(Vec<CodeLine>),
    /// The first row is the header.
    Table(Vec<Align>, Vec<Vec<Vec<Piece>>>),
    Image {
        src: String,
        alt: String,
    },
    Rule,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub kind: Kind,
    /// Inside how many quotes.
    pub quote: usize,
}

/// The cells of a table row.
type Cells = Vec<Vec<Piece>>;

#[derive(Default)]
struct Marks {
    bold: u32,
    italic: u32,
    strike: u32,
    link: Option<String>,
}

pub fn parse(markdown: &str, theme: &SyntaxTheme) -> Vec<Block> {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM;
    let mut blocks = Vec::new();
    let mut pieces: Vec<Piece> = Vec::new();
    let mut style = Marks::default();
    let mut quote = 0;
    // Inside a code block: its language and text.
    let mut code: Option<(String, String)> = None;
    // The open lists: the next number (None: bullets).
    let mut lists: Vec<Option<u64>> = Vec::new();
    // The item being written: its marker, box and depth.
    let mut item: Option<(String, Option<bool>, usize)> = None;
    let mut heading: Option<u8> = None;
    // A table: alignments, rows, cells of the current row.
    let mut table: Option<(Vec<Align>, Vec<Cells>, Cells)> = None;
    // Inside an image: its address and the alt text so far.
    let mut img: Option<(String, String)> = None;

    let push = |pieces: &mut Vec<Piece>, text: &str, style: &Marks, code: bool| {
        let piece = Piece {
            text: text.to_owned(),
            bold: style.bold > 0,
            italic: style.italic > 0,
            code,
            strike: style.strike > 0,
            link: style.link.clone(),
        };
        match pieces.last_mut() {
            Some(last) if same_style(last, &piece) => last.text.push_str(text),
            _ => pieces.push(piece),
        }
    };

    for event in Parser::new_ext(markdown, options) {
        if let Some((_, text)) = &mut code {
            match event {
                Event::Text(t) => text.push_str(&t),
                Event::End(TagEnd::CodeBlock) => {
                    if let Some((lang, text)) = code.take() {
                        blocks.push(Block {
                            kind: Kind::Code(highlight(&text, &lang, theme)),
                            quote,
                        });
                    }
                }
                _ => {}
            }
            continue;
        }
        if let Some((_, alt)) = &mut img {
            match event {
                Event::Text(t) | Event::Code(t) => alt.push_str(&t),
                Event::End(TagEnd::Image) => {
                    if let Some((src, alt)) = img.take() {
                        flush(&mut pieces, &mut blocks, &mut item, heading, quote);
                        blocks.push(Block {
                            kind: Kind::Image { src, alt },
                            quote,
                        });
                    }
                }
                _ => {}
            }
            continue;
        }
        match event {
            Event::Start(Tag::CodeBlock(kind)) => {
                flush(&mut pieces, &mut blocks, &mut item, heading, quote);
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split([',', ' ']).next().unwrap_or("").to_owned()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
                code = Some((lang, String::new()));
            }
            Event::Start(Tag::Heading { level, .. }) => {
                flush(&mut pieces, &mut blocks, &mut item, heading, quote);
                heading = Some(level as u8);
            }
            Event::End(TagEnd::Heading(_)) => {
                flush(&mut pieces, &mut blocks, &mut item, heading, quote);
                heading = None;
            }
            Event::Start(Tag::BlockQuote(_)) => {
                flush(&mut pieces, &mut blocks, &mut item, heading, quote);
                quote += 1;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                flush(&mut pieces, &mut blocks, &mut item, heading, quote);
                quote = quote.saturating_sub(1);
            }
            Event::Start(Tag::Strong) => style.bold += 1,
            Event::End(TagEnd::Strong) => style.bold = style.bold.saturating_sub(1),
            Event::Start(Tag::Emphasis) => style.italic += 1,
            Event::End(TagEnd::Emphasis) => style.italic = style.italic.saturating_sub(1),
            Event::Start(Tag::Strikethrough) => style.strike += 1,
            Event::End(TagEnd::Strikethrough) => style.strike = style.strike.saturating_sub(1),
            Event::Start(Tag::Link { dest_url, .. }) => style.link = Some(dest_url.into_string()),
            Event::End(TagEnd::Link) => style.link = None,
            Event::Start(Tag::Image { dest_url, .. }) => {
                img = Some((dest_url.into_string(), String::new()));
            }
            Event::Start(Tag::List(start)) => {
                flush(&mut pieces, &mut blocks, &mut item, heading, quote);
                lists.push(start);
            }
            Event::End(TagEnd::List(_)) => {
                flush(&mut pieces, &mut blocks, &mut item, heading, quote);
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                flush(&mut pieces, &mut blocks, &mut item, heading, quote);
                let marker = match lists.last_mut() {
                    Some(Some(n)) => {
                        *n += 1;
                        format!("{}.", *n - 1)
                    }
                    _ => "•".to_owned(),
                };
                item = Some((marker, None, lists.len().saturating_sub(1)));
            }
            Event::TaskListMarker(done) => {
                if let Some((_, checked, _)) = &mut item {
                    *checked = Some(done);
                }
            }
            Event::End(TagEnd::Paragraph | TagEnd::Item) => {
                flush(&mut pieces, &mut blocks, &mut item, heading, quote);
            }
            Event::Start(Tag::Table(align)) => {
                flush(&mut pieces, &mut blocks, &mut item, heading, quote);
                table = Some((align, Vec::new(), Vec::new()));
            }
            Event::End(TagEnd::TableCell) => {
                if let Some((_, _, cells)) = &mut table {
                    cells.push(std::mem::take(&mut pieces));
                }
            }
            Event::End(TagEnd::TableHead | TagEnd::TableRow) => {
                if let Some((_, rows, cells)) = &mut table {
                    rows.push(std::mem::take(cells));
                }
            }
            Event::End(TagEnd::Table) => {
                if let Some((align, rows, _)) = table.take() {
                    blocks.push(Block {
                        kind: Kind::Table(align, rows),
                        quote,
                    });
                }
            }
            Event::Text(t) | Event::Html(t) | Event::InlineHtml(t) => {
                push(&mut pieces, &t, &style, false);
            }
            Event::Code(t) => push(&mut pieces, &t, &style, true),
            Event::SoftBreak => push(&mut pieces, " ", &style, false),
            Event::HardBreak => push(&mut pieces, "\n", &style, false),
            Event::Rule => {
                flush(&mut pieces, &mut blocks, &mut item, heading, quote);
                blocks.push(Block {
                    kind: Kind::Rule,
                    quote,
                });
            }
            _ => {}
        }
    }
    flush(&mut pieces, &mut blocks, &mut item, heading, quote);
    blocks
}

fn same_style(a: &Piece, b: &Piece) -> bool {
    (a.bold, a.italic, a.code, a.strike, &a.link) == (b.bold, b.italic, b.code, b.strike, &b.link)
}

/// The pieces so far become a block: the heading, the item or a paragraph.
fn flush(
    pieces: &mut Vec<Piece>,
    blocks: &mut Vec<Block>,
    item: &mut Option<(String, Option<bool>, usize)>,
    heading: Option<u8>,
    quote: usize,
) {
    let empty = pieces.iter().all(|p| p.text.trim().is_empty());
    let pieces = std::mem::take(pieces);
    let kind = if let Some(level) = heading {
        if empty {
            return;
        }
        Kind::Heading(level, pieces)
    } else if let Some((marker, checked, depth)) = item.take() {
        // An item with only a nested list still shows its marker.
        Kind::Item {
            depth,
            marker,
            checked,
            pieces,
        }
    } else if empty {
        return;
    } else {
        Kind::Paragraph(pieces)
    };
    blocks.push(Block { kind, quote });
}

#[derive(Debug, Clone)]
pub enum Msg {
    /// A link was clicked.
    Link(String),
    /// The editor of `pane` scrolled: the first line over the last.
    Scrolled(PaneId, f32),
}

/// The blocks of a document for one revision and theme.
type Cached = (u64, u64, Rc<Vec<Block>>);

/// What a pane shows of its Markdown document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Show {
    #[default]
    Text,
    /// The preview on the right of the editor.
    Side,
    /// Only the preview, over the editor (which keeps its state).
    Only,
}

#[derive(Default)]
pub struct Previews {
    /// The panes that show the preview of their Markdown document (absent:
    /// the text).
    pub shown: HashMap<PaneId, Show>,
    cache: RefCell<HashMap<DocId, Cached>>,
}

fn id(pane: PaneId) -> iced::widget::Id {
    iced::widget::Id::from(format!("preview-{pane:?}"))
}

/// A document that has a preview.
pub fn is_markdown(doc: &Document) -> bool {
    crate::doc_language(doc).is_some_and(|c| c.name == "Markdown")
}

impl App {
    /// Ctrl+K Ctrl+V: shows or hides the preview in the active pane.
    /// Ctrl+K Ctrl+V: the preview on the side, or the text alone.
    pub(crate) fn toggle_preview(&mut self) -> Task<Message> {
        let pane = self.ws.pane();
        let show = if self.preview_mode(pane) == Show::Side {
            Show::Text
        } else {
            Show::Side
        };
        self.show_preview(pane, show)
    }

    /// What `pane` shows of its Markdown document.
    pub(crate) fn show_preview(&mut self, pane: PaneId, show: Show) -> Task<Message> {
        let markdown = self
            .ws
            .active_in(pane)
            .and_then(|id| self.ws.get(id))
            .is_some_and(is_markdown);
        if !markdown && show != Show::Text {
            self.notice = Some("L'anteprima è per i file Markdown".to_owned());
            return Task::none();
        }
        if show == Show::Text {
            self.previews.shown.remove(&pane);
        } else {
            self.previews.shown.insert(pane, show);
        }
        // Back to the text: it gets the keyboard.
        if show == Show::Text && pane == self.ws.pane() {
            return operation::focus(crate::widget::EDITOR_ID);
        }
        Task::none()
    }

    /// What `pane` shows; `Text` if its document is not Markdown.
    pub(crate) fn preview_mode(&self, pane: PaneId) -> Show {
        let markdown = || {
            self.ws
                .active_in(pane)
                .and_then(|id| self.ws.get(id))
                .is_some_and(is_markdown)
        };
        match self.previews.shown.get(&pane) {
            Some(show) if markdown() => *show,
            _ => Show::Text,
        }
    }

    pub(crate) fn preview_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Link(url) => self.open_link(&url),
            Msg::Scrolled(pane, fraction) => operation::snap_to(
                id(pane),
                RelativeOffset {
                    x: None,
                    y: Some(fraction.clamp(0.0, 1.0)),
                },
            ),
        }
    }

    /// With the program of the system.
    pub(crate) fn open_address(&mut self, url: &str) {
        let lower = url.to_ascii_lowercase();
        let known = ["http://", "https://", "mailto:"];
        if !known.iter().any(|p| lower.starts_with(p)) {
            self.notice = Some(format!("Link non previsto: {url}"));
        } else if let Err(e) = open_external(url) {
            self.notice = Some(format!("Impossibile aprire il link: {e}"));
        }
    }

    /// Addresses go to the browser; files (relative to the document) open
    /// in the editor.
    fn open_link(&mut self, url: &str) -> Task<Message> {
        let lower = url.to_ascii_lowercase();
        if ["http://", "https://", "mailto:"]
            .iter()
            .any(|p| lower.starts_with(p))
        {
            self.open_address(url);
            return Task::none();
        }
        // Anchors in the same document: nothing to open.
        let path = url.split('#').next().unwrap_or_default();
        if path.is_empty() {
            return Task::none();
        }
        let base = self.doc().buffer().path().and_then(Path::parent);
        let Some(target) = base.map(|b| b.join(path)) else {
            return Task::none();
        };
        self.open(target)
    }

    /// Whether `pane` shows a preview now: its document is Markdown.
    /// The document whose preview is on the side of the editor.
    pub(crate) fn previewing(&self, pane: PaneId) -> Option<DocId> {
        (self.preview_mode(pane) == Show::Side)
            .then(|| self.ws.active_in(pane))
            .flatten()
    }

    /// The preview in place of the editor (nothing otherwise): always a
    /// child of the pane's stack, so the editor keeps its state.
    pub(crate) fn preview_only(&self, pane: PaneId) -> Element<'_, Message> {
        let id = self.ws.active_in(pane);
        match id {
            Some(id) if self.preview_mode(pane) == Show::Only => {
                let bg = color(self.theme.ui.panel);
                iced::widget::opaque(
                    container(self.preview_view(pane, id))
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .style(move |_| container::background(bg)),
                )
            }
            _ => space().into(),
        }
    }

    fn preview_blocks(&self, id: DocId) -> Rc<Vec<Block>> {
        let Some(doc) = self.ws.get(id) else {
            return Rc::default();
        };
        let key = (doc.revision(), self.theme.generation);
        let mut cache = self.previews.cache.borrow_mut();
        cache.retain(|doc, _| self.ws.get(*doc).is_some());
        if let Some((revision, generation, blocks)) = cache.get(&id)
            && (*revision, *generation) == key
        {
            return blocks.clone();
        }
        let blocks = Rc::new(parse(&doc.rope().to_string(), &self.theme.syntax));
        cache.insert(id, (key.0, key.1, blocks.clone()));
        blocks
    }

    /// The preview of the Markdown document of `pane`.
    pub(crate) fn preview_view(&self, pane: PaneId, id: DocId) -> Element<'_, Message> {
        let blocks = self.preview_blocks(id);
        let base = self
            .ws
            .get(id)
            .and_then(|d| d.buffer().path())
            .and_then(Path::parent)
            .map(Path::to_path_buf);
        let theme = &self.theme;
        let mut list = Column::new().spacing(3.0 * GRID).max_width(MAX_WIDTH);
        for block in blocks.iter() {
            list = list.push(block_view(block, base.as_deref(), theme));
        }
        let content = container(list)
            .width(Length::Fill)
            .align_x(Horizontal::Center)
            .padding([4.0 * GRID, 6.0 * GRID]);
        scrollable(content)
            .id(id_of(pane))
            .direction(ui::list_bar())
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }
}

fn id_of(pane: PaneId) -> iced::widget::Id {
    id(pane)
}

#[cfg(test)]
thread_local! {
    /// In the tests nothing opens.
    pub(crate) static OPENED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
pub(crate) fn open_external(url: &str) -> std::io::Result<()> {
    OPENED.with_borrow_mut(|o| o.push(url.to_owned()));
    Ok(())
}

/// Opens an address with the program of the system.
#[cfg(not(test))]
pub(crate) fn open_external(url: &str) -> std::io::Result<()> {
    use std::process::Command;
    let mut command = if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg(url);
        c
    } else if cfg!(windows) {
        let mut c = Command::new("rundll32");
        c.args(["url.dll,FileProtocolHandler", url]);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(url);
        c
    };
    command.spawn().map(drop)
}

fn spans<'a>(
    pieces: &[Piece],
    size: f32,
    base: Font,
    theme: &AppTheme,
) -> Vec<Span<'a, String, Font>> {
    let ui = theme.ui;
    pieces
        .iter()
        .map(|p| {
            let mut font = if p.code { ui::MONO } else { base };
            if p.bold {
                font.weight = Weight::Bold;
            }
            if p.italic {
                font.style = Style::Italic;
            }
            let mut span = Span::new(p.text.clone())
                .font(font)
                .size(if p.code { size - 1.0 } else { size })
                .strikethrough(p.strike);
            if p.code {
                span = span
                    .color(color(ui.foreground))
                    .background(color(ui.tab_active))
                    .padding([0.0, GRID]);
            }
            if let Some(link) = &p.link {
                span = span
                    .color(color(ui.link))
                    .underline(true)
                    .link(link.clone());
            }
            span
        })
        .collect()
}

fn text_of<'a>(pieces: &[Piece], size: f32, base: Font, theme: &AppTheme) -> Element<'a, Message> {
    rich_text(spans(pieces, size, base, theme))
        .on_link_click(|url| Message::Preview(Msg::Link(url)))
        .color(color(theme.ui.foreground))
        .line_height(1.5)
        .into()
}

fn block_view<'a>(block: &Block, base: Option<&Path>, theme: &AppTheme) -> Element<'a, Message> {
    let ui = theme.ui;
    let body: Element<'a, Message> = match &block.kind {
        Kind::Heading(level, pieces) => {
            let size = match level {
                1 => 26.0,
                2 => 21.0,
                3 => 17.0,
                _ => 15.0,
            };
            let title = text_of(pieces, size, ui::SEMIBOLD, theme);
            if *level <= 2 {
                column![title, ui::divider(theme)].spacing(GRID).into()
            } else {
                title
            }
        }
        Kind::Paragraph(pieces) => text_of(pieces, ui::TITLE, ui::SANS, theme),
        Kind::Item {
            depth,
            marker,
            checked,
            pieces,
        } => {
            let mark: Element<'a, Message> = match checked {
                Some(true) => ui::icon(Icon::Checked, 15.0, color(ui.accent_bright)).into(),
                Some(false) => ui::icon(Icon::Maximize, 15.0, color(ui.muted)).into(),
                None => ui::label(marker.clone())
                    .size(ui::TITLE)
                    .color(color(ui.muted))
                    .into(),
            };
            let mark = container(mark)
                .width(6.0 * GRID)
                .align_x(Horizontal::Right)
                .padding(Padding::ZERO.top(GRID / 2.0));
            row![
                space().width(*depth as f32 * 6.0 * GRID),
                mark,
                text_of(pieces, ui::TITLE, ui::SANS, theme)
            ]
            .spacing(2.0 * GRID)
            .into()
        }
        Kind::Code(lines) => {
            let bright = color(ui.foreground);
            let lines = lines.iter().map(|line| {
                let spans: Vec<Span<'a, String, Font>> = line
                    .iter()
                    .map(|(t, tint)| Span::new(t.clone()).color(tint.unwrap_or(bright)))
                    .collect();
                rich_text(spans)
                    .size(ui::TEXT)
                    .font(ui::MONO)
                    .wrapping(iced::widget::text::Wrapping::None)
                    .into()
            });
            let lines = scrollable(Column::with_children(lines).padding(3.0 * GRID)).direction(
                scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::new()
                        .width(GRID)
                        .scroller_width(GRID),
                ),
            );
            let back = color(ui.window);
            container(lines)
                .width(Length::Fill)
                .style(move |_| container::Style {
                    background: Some(back.into()),
                    border: Border::default().rounded(ui::RADIUS),
                    ..container::Style::default()
                })
                .into()
        }
        Kind::Table(align, rows) => table(align, rows, theme),
        Kind::Image { src, alt } => image_view(src, alt, base, theme),
        Kind::Rule => ui::divider(theme),
    };
    if block.quote == 0 {
        return body;
    }
    let bar = color(ui.border);
    let bars = (0..block.quote).map(|_| {
        container(space().width(3).height(Length::Fill))
            .style(move |_| container::background(bar))
            .into()
    });
    let content = container(body).padding(Padding::ZERO.left(3.0 * GRID));
    Row::with_children(bars)
        .spacing(3.0 * GRID)
        .push(content)
        .height(Length::Shrink)
        .into()
}

fn table<'a>(align: &[Align], rows: &[Vec<Vec<Piece>>], theme: &AppTheme) -> Element<'a, Message> {
    let ui = theme.ui;
    let line = color(ui.border);
    let mut out = Column::new();
    for (r, cells) in rows.iter().enumerate() {
        let header = r == 0;
        let cells = cells.iter().enumerate().map(|(c, pieces)| {
            let x = match align.get(c) {
                Some(Align::Center) => Horizontal::Center,
                Some(Align::Right) => Horizontal::Right,
                _ => Horizontal::Left,
            };
            let font = if header { ui::SEMIBOLD } else { ui::SANS };
            container(text_of(pieces, ui::TEXT, font, theme))
                .width(Length::Fill)
                .align_x(x)
                .padding([1.5 * GRID, 2.0 * GRID])
                .into()
        });
        let shade = if header {
            Some(color(ui.tab_active))
        } else {
            None
        };
        out = out.push(
            container(Row::with_children(cells)).style(move |_| container::Style {
                background: shade.map(Into::into),
                ..container::Style::default()
            }),
        );
        out = out.push(
            container(space().width(Length::Fill).height(1))
                .style(move |_| container::background(line)),
        );
    }
    container(out)
        .style(move |_| container::Style {
            border: Border {
                color: line,
                width: 1.0,
                radius: ui::RADIUS.into(),
            },
            ..container::Style::default()
        })
        .clip(true)
        .into()
}

/// A local image is shown (no larger than it is); others are their text.
fn image_view<'a>(
    src: &str,
    alt: &str,
    base: Option<&Path>,
    theme: &AppTheme,
) -> Element<'a, Message> {
    let remote = src.contains("://");
    let path = (!remote)
        .then(|| {
            let path = PathBuf::from(src.split(['#', '?']).next().unwrap_or_default());
            if path.is_absolute() {
                Some(path)
            } else {
                base.map(|b| b.join(path))
            }
        })
        .flatten()
        .filter(|p| p.is_file());
    match path {
        Some(path) => image(image::Handle::from_path(path))
            .content_fit(ContentFit::ScaleDown)
            .width(Length::Fill)
            .into(),
        None => {
            let words = if alt.is_empty() {
                src.to_owned()
            } else {
                alt.to_owned()
            };
            ui::label(format!("[immagine: {words}]"))
                .size(ui::TEXT)
                .color(color(theme.ui.muted))
                .into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<Kind> {
        parse(text, &AppTheme::dark().syntax)
            .into_iter()
            .map(|b| b.kind)
            .collect()
    }

    fn plain(text: &str) -> Piece {
        Piece {
            text: text.to_owned(),
            ..Piece::default()
        }
    }

    #[test]
    fn blocks_of_a_document() {
        let text = "# Titolo\n\nUn **forte** e un [link](https://a.b).\n\n- uno\n  - due\n- [x] fatto\n\n> citato\n\n| a | b |\n|:-|-:|\n| 1 | 2 |\n\n![logo](img.png)\n\n---\n";
        let blocks = parse(text, &AppTheme::dark().syntax);
        let kinds: Vec<_> = blocks.iter().map(|b| &b.kind).collect();
        assert_eq!(kinds[0], &Kind::Heading(1, vec![plain("Titolo")]));
        let Kind::Paragraph(pieces) = kinds[1] else {
            panic!("{:?}", kinds[1])
        };
        assert!(pieces.iter().any(|p| p.bold && p.text == "forte"));
        assert!(
            pieces
                .iter()
                .any(|p| p.link.as_deref() == Some("https://a.b"))
        );
        let items: Vec<_> = kinds
            .iter()
            .filter_map(|k| match k {
                Kind::Item { depth, checked, .. } => Some((*depth, *checked)),
                _ => None,
            })
            .collect();
        assert_eq!(items, [(0, None), (1, None), (0, Some(true))]);
        assert!(
            blocks
                .iter()
                .any(|b| b.quote == 1 && b.kind == Kind::Paragraph(vec![plain("citato")]))
        );
        let table = kinds.iter().find_map(|k| match k {
            Kind::Table(align, rows) => Some((align.clone(), rows.len())),
            _ => None,
        });
        assert_eq!(table, Some((vec![Align::Left, Align::Right], 2)));
        assert!(kinds.contains(&&Kind::Image {
            src: "img.png".to_owned(),
            alt: "logo".to_owned()
        }));
        assert_eq!(kinds.last(), Some(&&Kind::Rule));
    }

    #[test]
    fn code_blocks_and_numbers() {
        let kinds = kinds("3. tre\n4. quattro\n\n```rust\nfn x() {}\n```\n");
        let markers: Vec<_> = kinds
            .iter()
            .filter_map(|k| match k {
                Kind::Item { marker, .. } => Some(marker.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(markers, ["3.", "4."]);
        assert!(matches!(kinds.last(), Some(Kind::Code(lines)) if lines.len() == 1));
    }

    #[test]
    fn the_preview_is_beside_the_text_and_follows_it() {
        use crate::ui_test::{MOD, TempDir, Ui};
        let dir = TempDir::new("preview");
        let mut text = String::from(
            "# Anteprima\n\nTesto con **grassetto**, `codice` e [un link](altro.md).\n\n- [x] fatto\n- [ ] da fare\n\n> citazione\n\n| a | b |\n|---|--:|\n| 1 | 2 |\n\n```rust\nfn main() {}\n```\n",
        );
        for i in 0..80 {
            text.push_str(&format!("\nParagrafo {i}.\n"));
        }
        let path = dir.write("a.md", &text);
        let other = dir.write("altro.md", "# Altro\n");
        let mut ws = editor_core::Workspace::new(&dir.0);
        ws.open(&path).unwrap();
        let mut ui = Ui::new(ws);
        let pane = ui.app.ws.pane();
        ui.chord("k", MOD);
        ui.chord("v", MOD);
        assert_eq!(ui.app.previewing(pane), Some(ui.app.ws.active_id()));
        ui.shot("preview");
        // A link to a file opens it.
        ui.send(Message::Preview(Msg::Link("altro.md".to_owned())));
        assert_eq!(ui.app.doc().buffer().path(), Some(other.as_path()));
        // Again: hidden.
        ui.chord("k", MOD);
        ui.chord("v", MOD);
        assert_eq!(ui.app.previewing(pane), None);
    }

    #[test]
    fn the_tree_opens_the_preview_in_place_of_the_text() {
        use crate::ui_test::{TempDir, Ui};
        let dir = TempDir::new("preview-only");
        let path = dir.write("nota.md", "# Titolo\n\nUna **riga**.\n");
        let mut ui = Ui::new(editor_core::Workspace::new(&dir.0));
        ui.send(Message::Tree(crate::file_tree::Msg::RightClick(Some(
            path.clone(),
        ))));
        ui.click_on("Apri l'anteprima");
        assert_eq!(ui.app.doc().buffer().path(), Some(path.as_path()));
        let pane = ui.app.ws.pane();
        assert_eq!(ui.app.preview_mode(pane), Show::Only);
        assert!(ui.app.editor_hidden(pane));
        ui.shot("preview-only");
        // The text cannot be changed under the preview.
        ui.type_text("x");
        assert!(!ui.app.doc().is_modified());
        // The choice on the tab bar.
        ui.send(Message::Tab(pane, crate::tabs::Msg::Show(Show::Side)));
        assert_eq!(ui.app.previewing(pane), Some(ui.app.ws.active_id()));
        ui.shot("preview-choice");
        ui.send(Message::Tab(pane, crate::tabs::Msg::Show(Show::Text)));
        assert_eq!(ui.app.preview_mode(pane), Show::Text);
        assert!(!ui.app.editor_hidden(pane));
        // Not for other files.
        let other = dir.write("a.txt", "");
        ui.send(Message::Tree(crate::file_tree::Msg::RightClick(Some(
            other,
        ))));
        assert!(ui.find_all("Apri l'anteprima").is_empty());
    }

    #[test]
    fn only_markdown_files() {
        let file = |path: &str, text: &str| {
            let mut buffer = editor_core::Buffer::from_text(text);
            buffer.set_path(PathBuf::from(path));
            Document::from_buffer(buffer)
        };
        assert!(is_markdown(&file("a/README.md", "")));
        assert!(is_markdown(&file("x.MARKDOWN", "")));
        assert!(!is_markdown(&file("a.rs", "<!-- vim: ft=markdown -->")));
        assert!(!is_markdown(&Document::from_text("# Titolo")));
        // Without an extension, a modeline says it.
        assert!(is_markdown(&Document::from_text(
            "# Titolo\n<!-- vim: ft=markdown -->"
        )));
    }
}
