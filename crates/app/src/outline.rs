//! La struttura del documento attivo: i simboli dal server LSP
//! (`documentSymbol`) o, se non c'è, dall'albero di tree-sitter. Li mostrano
//! il navigatore (STRUTTURA) e il breadcrumb; l'omnibar li cerca con `@`.
//!
//! Si richiedono quando il testo è fermo da [`DELAY`]; intanto quelli di
//! prima seguono le modifiche.

use std::path::{Path, PathBuf};
use std::time::Duration;

use editor_core::transaction::{AppliedTxn, Assoc};
use editor_core::{DocId, PaneId};
use editor_lsp::lsp_types::request::DocumentSymbolRequest;
use editor_lsp::lsp_types::{
    self, DocumentSymbol, DocumentSymbolParams, DocumentSymbolResponse, OneOf,
    TextDocumentIdentifier,
};
use editor_lsp::position::from_lsp;
use iced::widget::{Column, Id, Row, column, container, operation, row, scrollable, space};
use iced::{Alignment, Color, Element, Length, Padding, Task};

use crate::theme::{AppTheme, color};
use crate::ui::{self, GRID, RowState};
use crate::widget::fold::Fold;
use crate::{App, Message, background};

const DELAY: Duration = Duration::from_millis(400);
const SCROLL_ID: Id = Id::new("outline");
/// Height of the section, at most, until another is chosen with the mouse.
const HEIGHT: f32 = 8.5 * ui::ROW;
/// Symbols kept, at most.
const MAX: usize = 5000;
/// Rows built above and below the visible ones.
const MARGIN: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Function,
    Struct,
    Enum,
    Interface,
    /// An `impl` block.
    Object,
    Module,
    Constant,
    Section,
}

impl Kind {
    /// Symbols inside others that only make the list longer (fields, local
    /// variables) have no kind.
    pub fn from_lsp(kind: lsp_types::SymbolKind) -> Option<Self> {
        use lsp_types::SymbolKind as K;
        Some(match kind {
            K::FUNCTION | K::METHOD | K::CONSTRUCTOR | K::OPERATOR | K::EVENT => Self::Function,
            K::CLASS | K::STRUCT | K::TYPE_PARAMETER => Self::Struct,
            K::ENUM => Self::Enum,
            K::INTERFACE => Self::Interface,
            K::OBJECT => Self::Object,
            K::MODULE | K::NAMESPACE | K::PACKAGE => Self::Module,
            K::CONSTANT => Self::Constant,
            K::STRING | K::KEY => Self::Section,
            _ => return None,
        })
    }

    pub fn letter(self) -> &'static str {
        match self {
            Self::Function => "ƒ",
            Self::Struct => "S",
            Self::Enum => "E",
            Self::Interface => "I",
            Self::Object => "{}",
            Self::Module => "M",
            Self::Constant => "C",
            Self::Section => "#",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Function => t!("function"),
            Self::Struct => t!("type"),
            Self::Enum => "enum",
            Self::Interface => t!("interface"),
            Self::Object => "impl",
            Self::Module => t!("module"),
            Self::Constant => t!("constant"),
            Self::Section => t!("section"),
        }
    }

    pub fn color(self, theme: &AppTheme) -> Color {
        theme.syntax_color(match self {
            Self::Function => "function",
            Self::Struct | Self::Enum | Self::Interface | Self::Object => "type",
            Self::Constant => "constant",
            Self::Module | Self::Section => return color(theme.ui.secondary),
        })
    }
}

impl From<editor_syntax::SymbolKind> for Kind {
    fn from(kind: editor_syntax::SymbolKind) -> Self {
        use editor_syntax::SymbolKind as K;
        match kind {
            K::Function => Self::Function,
            K::Struct => Self::Struct,
            K::Enum => Self::Enum,
            K::Interface => Self::Interface,
            K::Object => Self::Object,
            K::Module => Self::Module,
            K::Constant => Self::Constant,
            K::Section => Self::Section,
        }
    }
}

/// Positions in chars.
#[derive(Debug, Clone, PartialEq)]
pub struct Symbol {
    pub name: String,
    pub kind: Kind,
    pub depth: usize,
    /// Where its name is.
    pub at: usize,
    from: usize,
    to: usize,
}

/// What the symbols depend on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    doc: DocId,
    revision: u64,
    /// A server can be asked.
    server: bool,
    parsed: bool,
}

pub type SymbolsResult = Result<Option<DocumentSymbolResponse>, editor_lsp::Error>;

#[derive(Debug, Clone)]
pub enum Msg {
    /// The text has been still for a while.
    Due(Key),
    Symbols(Key, Option<Vec<Symbol>>),
    Lsp(Key, editor_lsp::Encoding, Box<SymbolsResult>),
    Jump(usize),
    /// A folder or the file, in the breadcrumb.
    Reveal(PaneId, PathBuf),
    /// The list moved: its top, in pixels.
    Scrolled(f32),
    /// The title: the list opens or closes.
    Toggle,
    /// The edge of the list was dragged: its height (None: its own again).
    Resize(Option<f32>),
}

#[derive(Default)]
pub struct Outline {
    doc: Option<DocId>,
    symbols: Vec<Symbol>,
    asked: Option<Key>,
    /// The symbol of the cursor last scrolled to.
    shown: Option<usize>,
    /// Where the list is scrolled to: only the rows around are built.
    top: f32,
    pub collapsed: bool,
    /// The height chosen with the mouse.
    pub height: Option<f32>,
}

impl Outline {
    fn view_height(&self) -> f32 {
        self.height.unwrap_or(HEIGHT)
    }

    pub fn of(&self, doc: DocId) -> &[Symbol] {
        if self.doc == Some(doc) {
            &self.symbols
        } else {
            &[]
        }
    }

    pub fn map(&mut self, doc: DocId, changes: &[AppliedTxn]) {
        if self.doc != Some(doc) {
            return;
        }
        for change in changes {
            let map = |pos: &mut usize, assoc| *pos = change.txn.map_pos(*pos, assoc);
            for s in &mut self.symbols {
                map(&mut s.at, Assoc::After);
                map(&mut s.from, Assoc::After);
                map(&mut s.to, Assoc::Before);
            }
        }
    }

    /// The symbols around `pos`, from the outermost.
    fn around(&self, pos: usize) -> Vec<usize> {
        let mut chain: Vec<usize> = Vec::new();
        for (i, s) in self.symbols.iter().enumerate() {
            if s.from > pos {
                break;
            }
            if s.to >= pos {
                // Two that touch: the one that starts here.
                chain.retain(|&c| self.symbols[c].depth < s.depth);
                chain.push(i);
            }
        }
        chain
    }
}

fn flatten(
    symbols: Vec<DocumentSymbol>,
    depth: usize,
    char: &dyn Fn(lsp_types::Position) -> usize,
    out: &mut Vec<Symbol>,
) {
    for s in symbols {
        let Some(kind) = Kind::from_lsp(s.kind) else {
            continue;
        };
        out.push(Symbol {
            name: s.name,
            kind,
            depth,
            at: char(s.selection_range.start),
            from: char(s.range.start),
            to: char(s.range.end),
        });
        // Not what is local to a function.
        if kind != Kind::Function {
            flatten(s.children.unwrap_or_default(), depth + 1, char, out);
        }
    }
}

impl App {
    fn outline_key(&self) -> Key {
        let doc = self.ws.active_id();
        let server = self.lsp.manager().is_some_and(|m| {
            let provider = m
                .server_of(doc)
                .and_then(|s| s.capabilities.as_ref())
                .and_then(|c| c.document_symbol_provider.as_ref());
            provider.is_some_and(|p| !matches!(p, OneOf::Left(false))) && m.target(doc).is_some()
        });
        let syntax = self.syntaxes.get(&doc).and_then(|s| s.syntax.as_ref());
        Key {
            doc,
            revision: self.doc().revision(),
            server,
            parsed: syntax.is_some_and(|s| s.tree().is_some() && !s.is_dirty()),
        }
    }

    /// After every message: asks for the symbols if something changed.
    pub(crate) fn sync_outline(&mut self) -> Task<Message> {
        let key = self.outline_key();
        let other = self.outline.doc != Some(key.doc);
        if other {
            self.outline = Outline {
                doc: Some(key.doc),
                collapsed: self.outline.collapsed,
                height: self.outline.height,
                ..Outline::default()
            };
        }
        // Another document: its list starts from the top.
        let top = if other {
            operation::scroll_to(
                SCROLL_ID,
                scrollable::AbsoluteOffset {
                    x: None,
                    y: Some(0.0),
                },
            )
        } else {
            Task::none()
        };
        let scroll = Task::batch([top, self.scroll_outline()]);
        if self.outline.asked == Some(key) || !(key.server || key.parsed) {
            return scroll;
        }
        let edited = self
            .outline
            .asked
            .is_some_and(|asked| asked.revision != key.revision);
        self.outline.asked = Some(key);
        let due = match self.lsp.manager() {
            Some(manager) if edited => Task::perform(manager.sleep(DELAY), move |()| {
                Message::Outline(Msg::Due(key))
            }),
            _ => self.ask_outline(key),
        };
        Task::batch([scroll, due])
    }

    fn ask_outline(&mut self, key: Key) -> Task<Message> {
        if self.outline.asked != Some(key) {
            return Task::none();
        }
        if key.server
            && let Some(target) = self.lsp.manager().and_then(|m| m.target(key.doc))
        {
            let params = DocumentSymbolParams {
                text_document: TextDocumentIdentifier { uri: target.uri },
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            };
            let encoding = target.encoding;
            let (_, result) = target.client.request::<DocumentSymbolRequest>(params);
            return Task::perform(result, move |r| {
                Message::Outline(Msg::Lsp(key, encoding, Box::new(r)))
            });
        }
        self.parse_outline(key)
    }

    fn parse_outline(&self, key: Key) -> Task<Message> {
        let rope = self.doc().rope().clone();
        let syntax = self.syntaxes.get(&key.doc).and_then(|s| s.syntax.as_ref());
        let Some(job) = syntax.and_then(|s| s.outline_job(&rope)) else {
            return Task::none();
        };
        let run = move || {
            let char = |byte: usize| rope.byte_to_char(byte.min(rope.len_bytes()));
            let symbols = job.run().into_iter().take(MAX);
            symbols
                .map(|s| Symbol {
                    name: s.name,
                    kind: s.kind.into(),
                    depth: s.depth,
                    at: char(s.at),
                    from: char(s.range.start),
                    to: char(s.range.end),
                })
                .collect()
        };
        Task::perform(background::run("outline", run), move |symbols| {
            Message::Outline(Msg::Symbols(key, symbols))
        })
    }

    pub(crate) fn outline_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Due(key) => return self.ask_outline(key),
            Msg::Symbols(key, symbols) => {
                if self.outline.asked == Some(key)
                    && let Some(symbols) = symbols
                {
                    self.outline.symbols = symbols;
                }
            }
            Msg::Lsp(key, encoding, result) => {
                if self.outline.asked != Some(key) {
                    return Task::none();
                }
                let symbols = match *result {
                    Ok(Some(DocumentSymbolResponse::Nested(symbols))) => {
                        let rope = self.doc().rope();
                        let mut out = Vec::new();
                        flatten(symbols, 0, &|p| from_lsp(rope, p, encoding), &mut out);
                        out.truncate(MAX);
                        out
                    }
                    // Without names' positions and nesting the parser does
                    // better.
                    Ok(_) => return self.parse_outline(key),
                    Err(e) => {
                        tracing::warn!("simboli del documento: {e}");
                        return self.parse_outline(key);
                    }
                };
                self.outline.symbols = symbols;
            }
            Msg::Jump(at) => return self.go_to(at),
            Msg::Scrolled(top) => self.outline.top = top,
            Msg::Toggle => self.outline.collapsed = !self.outline.collapsed,
            Msg::Resize(height) => self.outline.height = height,
            Msg::Reveal(pane, path) => {
                self.focus_pane(pane);
                self.sidebar.reveal(&path);
                return self.sidebar.scroll_to_selected();
            }
        }
        Task::none()
    }

    /// Keeps the symbol of the cursor in view.
    fn scroll_outline(&mut self) -> Task<Message> {
        let current = self.outline.around(self.primary().head).last().copied();
        if current == self.outline.shown {
            return Task::none();
        }
        self.outline.shown = current;
        let Some(i) = current else {
            return Task::none();
        };
        let y = (i as f32 * ui::ROW - self.outline.view_height() / 2.0).max(0.0);
        self.outline.top = y;
        operation::scroll_to(
            SCROLL_ID,
            scrollable::AbsoluteOffset {
                x: None,
                y: Some(y),
            },
        )
    }

    /// The file tree with STRUTTURA below, which opens and closes.
    pub(crate) fn with_outline<'a>(&'a self, tree: Element<'a, Message>) -> Element<'a, Message> {
        let Some(list) = self.outline_view() else {
            return tree;
        };
        let theme = &self.theme;
        let open = !self.outline.collapsed;
        let title =
            ui::fold_title(t!("Outline"), open, theme).on_press(Message::Outline(Msg::Toggle));
        let title = column![
            ui::divider(theme),
            container(title).padding([GRID, 1.5 * GRID])
        ];
        Fold::below(tree, title, list, open, HEIGHT)
            .resizable(self.outline.height, |height| {
                Message::Outline(Msg::Resize(height))
            })
            .into()
    }

    /// The list of STRUTTURA; nothing for a text without symbols.
    fn outline_view(&self) -> Option<Element<'_, Message>> {
        let theme = &self.theme;
        let symbols = self.outline.of(self.ws.active_id());
        if symbols.is_empty() {
            return None;
        }
        let current = self.outline.around(self.primary().head).last().copied();
        // Thousands of rows cost several ms per frame: only the visible ones,
        // with a margin, between two spaces as tall as the others.
        let height = self.outline.view_height();
        let first = ((self.outline.top / ui::ROW) as usize)
            .saturating_sub(MARGIN)
            .min(symbols.len());
        let last = (first + (height / ui::ROW) as usize + 2 * MARGIN).min(symbols.len());
        let gap = |rows: usize| space().height(rows as f32 * ui::ROW).into();
        let shown = symbols[first..last].iter().zip(first..).map(|(s, i)| {
            let state = if current == Some(i) {
                RowState::Selected
            } else {
                RowState::Normal
            };
            let content = row![
                container(ui::letter(s.kind.letter(), s.kind.color(theme))).width(5.0 * GRID),
                ui::label(s.name.as_str()),
            ]
            .spacing(1.5 * GRID)
            .padding(Padding::ZERO.left(s.depth as f32 * 3.0 * GRID))
            .align_y(Alignment::Center);
            ui::list_row(content, state, theme)
                .on_press(Message::Outline(Msg::Jump(s.at)))
                .into()
        });
        let rows = std::iter::once(gap(first))
            .chain(shown)
            .chain(std::iter::once(gap(symbols.len() - last)));
        let list = scrollable(Column::with_children(rows).padding([0.0, 1.5 * GRID]))
            .id(SCROLL_ID)
            .on_scroll(|v| Message::Outline(Msg::Scrolled(v.absolute_offset().y)))
            .direction(ui::list_bar())
            .style(ui::scroll_style(theme.ui))
            .width(Length::Fill);
        Some(container(list).max_height(height).into())
    }

    /// The path of the document and the symbols around the cursor.
    pub(crate) fn breadcrumb(&self, pane: PaneId, id: DocId) -> Element<'_, Message> {
        let theme = &self.theme;
        let muted = color(theme.ui.muted);
        let mut parts: Vec<Element<'_, Message>> = Vec::new();
        let path = self.ws.get(id).and_then(|d| d.buffer().path());
        match (path, self.ws.root()) {
            (Some(path), root) => {
                let inside = root.and_then(|r| Some((r, path.strip_prefix(r).ok()?)));
                let (mut at, rel) = match inside {
                    Some((root, rel)) => (root.to_path_buf(), rel),
                    None => (PathBuf::new(), path),
                };
                for part in rel.components() {
                    let part: &Path = part.as_ref();
                    at.push(part);
                    let name = part.to_string_lossy().into_owned();
                    let message = inside
                        .is_some()
                        .then(|| Message::Outline(Msg::Reveal(pane, at.clone())));
                    parts.push(ui::crumb(name, muted, message, theme));
                }
            }
            (None, _) => {
                // An old text of a file has its name ("a.rs (HEAD)").
                let doc = self.ws.get(id);
                let name = doc
                    .filter(|d| d.buffer().version_of().is_some())
                    .map_or_else(|| t!("Unnamed").to_owned(), |d| d.buffer().display_name());
                parts.push(ui::crumb(name, muted, None, theme));
            }
        }
        if pane == self.ws.pane() && self.outline.doc == Some(id) {
            for i in self.outline.around(self.primary().head) {
                let s = &self.outline.symbols[i];
                let message = Message::Outline(Msg::Jump(s.at));
                let tint = s.kind.color(theme);
                parts.push(ui::crumb(
                    s.name.trim_start_matches("impl ").to_owned(),
                    tint,
                    Some(message),
                    theme,
                ));
            }
        }
        let mut bar = Row::new().spacing(1.5 * GRID).align_y(Alignment::Center);
        for (i, part) in parts.into_iter().enumerate() {
            if i > 0 {
                bar = bar.push(ui::small("/").color(color(theme.ui.separator)));
            }
            bar = bar.push(part);
        }
        let bar = container(bar)
            .height(7.0 * GRID)
            .padding([0.0, 4.0 * GRID])
            .width(Length::Fill)
            .align_y(Alignment::Center)
            .clip(true);
        column![bar, ui::divider(theme)].into()
    }
}

#[cfg(test)]
mod tests {
    use editor_core::Workspace;
    use iced::keyboard::{Modifiers, key::Named};

    use super::*;
    use crate::ui_test::{TempDir, Ui};

    #[test]
    fn the_outline_follows_the_text_and_jumps() {
        let dir = TempDir::new("outline");
        let path = dir.write(
            "sub/note.md",
            "# Uno\n\ntesto\n\n## Due\n\naltro\n\n# Tre\n\nfine\n",
        );
        let mut ws = Workspace::new(&dir.0);
        ws.open(path).unwrap();
        let mut ui = Ui::new(ws);
        ui.wait("simboli", |app| app.outline.symbols.len() == 3);
        ui.frame();
        ui.shot("outline");
        ui.click_on("Due");
        let line = |app: &App| app.doc().rope().char_to_line(app.primary().head);
        assert_eq!(line(&ui.app), 4);
        let names = |app: &App| {
            let around = app.outline.around(app.primary().head);
            let name = |i: usize| app.outline.symbols[i].name.clone();
            around.into_iter().map(name).collect::<Vec<_>>()
        };
        assert_eq!(names(&ui.app), ["Uno", "Due"]);
        // Typing above moves them at once, before they are read again.
        ui.key(Named::Home, Modifiers::empty());
        ui.key(Named::Enter, Modifiers::empty());
        ui.key(Named::ArrowUp, Modifiers::empty());
        ui.type_text("# Nuovo");
        assert_eq!(names(&ui.app).last().unwrap(), "Uno");
        ui.wait("di nuovo", |app| app.outline.symbols.len() == 4);
        assert!(names(&ui.app).contains(&"Nuovo".to_owned()));
        // The title closes the list: its rows get no clicks, the title does.
        let row = ui.find("Uno").center();
        ui.click_on("STRUTTURA");
        assert!(ui.app.outline.collapsed);
        std::thread::sleep(std::time::Duration::from_millis(300));
        ui.frame();
        ui.shot("outline-collapsed");
        let before = ui.app.primary().head;
        ui.click(row.x, row.y);
        assert_eq!(ui.app.primary().head, before);
        ui.click_on("STRUTTURA");
        assert!(!ui.app.outline.collapsed);
        // Its edge is dragged: 100 pixels up, and never over the whole tree.
        std::thread::sleep(std::time::Duration::from_millis(300));
        ui.frame();
        let title = |ui: &mut Ui| ui.find("STRUTTURA").center();
        let from = title(&mut ui);
        // The divider, above the title.
        let edge = from.y - ui::ROW / 2.0 - GRID;
        ui.move_to(from.x, edge);
        ui.press();
        ui.move_to(from.x, edge - 100.0);
        assert!((title(&mut ui).y - (from.y - 100.0)).abs() <= 1.0);
        ui.shot("outline-taller");
        ui.move_to(from.x, 0.0);
        ui.release();
        let top = title(&mut ui).y;
        assert!(top > 2.0 * ui::ROW);
        let height = ui.app.outline.height;
        assert!(height.is_some());
        // Released: the mouse moves nothing any more.
        ui.move_to(from.x, 300.0);
        assert_eq!(ui.app.outline.height, height);
        // A double click: as before.
        let edge = top - ui::ROW / 2.0 - GRID;
        ui.click(from.x, edge);
        ui.click(from.x, edge);
        assert_eq!(ui.app.outline.height, None);
        assert_eq!(title(&mut ui), from);
        // The folder in the breadcrumb.
        ui.app.sidebar.visible = false;
        ui.frame();
        ui.click_on("sub");
        assert!(ui.app.sidebar.visible);
        assert_eq!(ui.app.sidebar.tree.selected, Some(dir.0.join("sub")));
    }
}
