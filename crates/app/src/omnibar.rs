//! L'omnibar (Ctrl+Shift+K): un campo solo per file, comandi, simboli e righe,
//! divisi in ambiti. Lo stesso pannello mostra anche gli elenchi che vengono
//! da un comando: i temi e le posizioni (definizioni, riferimenti).
//!
//! I file arrivano dallo snapshot di nucleo (`picker.rs`), il resto si filtra
//! qui con lo stesso matcher; i simboli del progetto dal server
//! (`workspace/symbol`), quelli del file aperto da `outline.rs`.

use std::path::{Path, PathBuf};

use editor_core::{Command, DocId};
use editor_lsp::lsp_types::request::WorkspaceSymbolRequest;
use editor_lsp::lsp_types::{OneOf, Uri, WorkspaceSymbolParams, WorkspaceSymbolResponse};
use editor_lsp::{Encoding, ServerId, uri};
use iced::widget::pane_grid::Axis;
use iced::widget::{Column, Id, column, container, opaque, operation, row, space};
use iced::{Alignment, Element, Length, Padding, Task};
use nucleo::pattern::{CaseMatching, Normalization, Pattern};
use nucleo::{Config, Matcher, Utf32String};

use crate::commands::{COMMANDS, Cmd};
use crate::goto::Jump;
use crate::keymap::{Global, Keymap};
use crate::outline::{Kind, Symbol};
use crate::picker::Files;
use crate::theme::{AppTheme, color};
use crate::ui::{self, GRID, Icon, RowState};
use crate::{App, Message, widget};

/// The field (to give it the focus).
pub const INPUT_ID: Id = Id::new("omnibar");

const WIDTH: f32 = 160.0 * GRID;
/// Rows on screen; the list scrolls with the selection.
const ROWS: usize = 9;
/// Of each group, when everything is searched.
const GROUP: usize = 3;
/// Rows of a list, at most: to see others the query gets longer.
const MAX_ROWS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    All,
    Files,
    Commands,
    Symbols,
    Line,
}

impl Scope {
    const ALL: [Self; 5] = [
        Self::All,
        Self::Files,
        Self::Commands,
        Self::Symbols,
        Self::Line,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::All => t!("All"),
            Self::Files => t!("Files"),
            Self::Commands => t!("Commands"),
            Self::Symbols => t!("Symbols"),
            Self::Line => t!("Line"),
        }
    }

    /// Typed first, it goes to this scope.
    fn prefix(self) -> Option<char> {
        match self {
            Self::All | Self::Files => None,
            Self::Commands => Some('>'),
            Self::Symbols => Some('@'),
            Self::Line => Some(':'),
        }
    }

    fn placeholder(self) -> &'static str {
        match self {
            Self::All => t!("Search files, commands, symbols…"),
            Self::Files => t!("Search for a file…"),
            Self::Commands => t!("Search for a command…"),
            Self::Symbols => t!("Search for a symbol…"),
            Self::Line => t!("Line number, or line:column"),
        }
    }
}

/// What choosing a row does.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    File(PathBuf),
    Cmd(Cmd),
    /// A char of the document the omnibar was opened on.
    Place(DocId, usize),
    Jump(Jump),
    Theme(String),
    /// None: the current one.
    Branch(Option<editor_git::Switch>),
    /// Changes put aside, branches to rename or delete.
    Git(Box<crate::git::Choice>),
    /// Something to debug.
    Debug(crate::debug::Choice),
}

#[derive(Debug, Clone)]
enum Mark {
    File,
    Symbol(Kind),
    Command,
    None,
}

#[derive(Debug, Clone)]
struct Row {
    /// The title of the group that starts here.
    heading: Option<&'static str>,
    mark: Mark,
    title: String,
    /// The chars of `title` that match.
    hits: Vec<u32>,
    detail: String,
    /// Shortcut.
    keys: String,
    target: Target,
}

/// A row of a fixed list: what is searched besides the title.
#[derive(Debug, Clone)]
pub struct Item {
    pub title: String,
    pub detail: String,
    pub target: Target,
}

#[derive(Debug, Clone)]
struct ProjectSymbol {
    name: String,
    kind: Kind,
    detail: String,
    jump: Jump,
}

pub type SymbolsResult = Result<Option<WorkspaceSymbolResponse>, editor_lsp::Error>;

#[derive(Debug, Clone)]
pub enum Msg {
    Query(String),
    Scope(Scope),
    /// Nucleo has news (new files or new matches).
    Tick,
    /// A click on row `i`.
    Choose(usize),
    Symbols(u64, Encoding, Box<SymbolsResult>),
    Close,
}

/// A list asked by a command, instead of the scopes.
struct Fixed {
    placeholder: String,
    items: Vec<Item>,
    /// For the themes: the one in use before (Esc goes back to it).
    previous_theme: Option<String>,
    typed: Typed,
}

/// What a name that is not in the list does.
enum Typed {
    Nothing,
    /// It makes a new branch.
    NewBranch,
    /// It is the new name of this branch.
    Rename(String),
}

pub struct Omnibar {
    scope: Scope,
    fixed: Option<Fixed>,
    query: String,
    files: Option<Files>,
    commands: Vec<(Cmd, String)>,
    doc: DocId,
    /// Lines of the document.
    lines: usize,
    symbols: Vec<Symbol>,
    project: Vec<ProjectSymbol>,
    /// The request for `project` (server, id, generation).
    request: Option<(ServerId, i64, u64)>,
    rows: Vec<Row>,
    selected: usize,
    /// First visible row.
    offset: usize,
}

impl Omnibar {
    fn new(scope: Scope, doc: DocId, keymap: &Keymap) -> Self {
        Self {
            scope,
            fixed: None,
            query: String::new(),
            files: None,
            commands: COMMANDS
                .iter()
                .filter(|i| i.cmd != Cmd::Omnibar)
                .map(|i| (i.cmd, keymap.shortcut_text(i.cmd)))
                .collect(),
            doc,
            lines: 1,
            symbols: Vec::new(),
            project: Vec::new(),
            request: None,
            rows: Vec::new(),
            selected: 0,
            offset: 0,
        }
    }

    fn list(fixed: Fixed, selected: usize, doc: DocId) -> Self {
        let mut bar = Self::new(Scope::All, doc, &Keymap::default());
        bar.fixed = Some(fixed);
        bar.refresh();
        bar.selected = selected;
        bar.scroll();
        bar
    }

    pub fn is_empty(&self) -> bool {
        self.query.is_empty()
    }

    fn step(&mut self, down: bool) {
        let last = self.rows.len().saturating_sub(1);
        self.selected = if down {
            (self.selected + 1).min(last)
        } else {
            self.selected.saturating_sub(1)
        };
        self.scroll();
    }

    fn scroll(&mut self) {
        if self.selected < self.offset {
            self.offset = self.selected;
        } else if self.selected >= self.offset + ROWS {
            self.offset = self.selected + 1 - ROWS;
        }
    }

    fn set_query(&mut self, query: String) {
        // Only the first char typed: a search for "a:b" stays one.
        let prefix = query.chars().next().filter(|_| self.fixed.is_none());
        let scope = Scope::ALL
            .into_iter()
            .find(|s| s.prefix().is_some() && s.prefix() == prefix);
        self.query = match scope {
            Some(scope) => {
                self.scope = scope;
                query.chars().skip(1).collect()
            }
            None => query,
        };
        if let Some(files) = &mut self.files {
            files.search(&self.query);
        }
        self.reset();
    }

    fn reset(&mut self) {
        (self.selected, self.offset) = (0, 0);
        self.refresh();
    }

    /// Finds the rows again, the selection stays where it is.
    fn refresh(&mut self) {
        self.rows = match (&self.fixed, self.scope) {
            (Some(fixed), _) => self.fixed_rows(fixed),
            (None, Scope::Files) => self.file_rows(MAX_ROWS),
            (None, Scope::Commands) => self.command_rows(),
            (None, Scope::Symbols) => self.symbol_rows(),
            (None, Scope::Line) => self.line_row().into_iter().collect(),
            (None, Scope::All) => {
                let symbols = if self.is_empty() {
                    Vec::new()
                } else {
                    self.symbol_rows()
                };
                let groups = [
                    (t!("Files"), self.file_rows(GROUP)),
                    (t!("Symbols"), symbols),
                    (t!("Commands"), self.command_rows()),
                ];
                let mut all = Vec::new();
                for (title, mut rows) in groups {
                    rows.truncate(GROUP);
                    if let Some(first) = rows.first_mut() {
                        first.heading = Some(title);
                    }
                    all.append(&mut rows);
                }
                all
            }
        };
        self.rows.truncate(MAX_ROWS);
        self.selected = self.selected.min(self.rows.len().saturating_sub(1));
        self.scroll();
    }

    fn file_rows(&self, max: usize) -> Vec<Row> {
        let Some(files) = &self.files else {
            return Vec::new();
        };
        let found = files.rows(max).into_iter().map(|(path, hits)| {
            let (dir, name) = path.rsplit_once('/').unwrap_or(("", &path));
            // The hits are in the path: those of the name move with it.
            let skip = (path.chars().count() - name.chars().count()) as u32;
            Row {
                heading: None,
                mark: Mark::File,
                title: name.to_owned(),
                hits: hits.iter().filter_map(|i| i.checked_sub(skip)).collect(),
                detail: dir.to_owned(),
                keys: String::new(),
                target: Target::File(files.root().join(&*path)),
            }
        });
        found.collect()
    }

    fn command_rows(&self) -> Vec<Row> {
        let mut search = Fuzzy::new(&self.query);
        let rows = self.commands.iter().filter_map(|(cmd, keys)| {
            let info = crate::commands::info(*cmd);
            let (score, hits) = search
                .find(info.label())
                // The id matches: no chars to show in the label.
                .or_else(|| Some((search.find(info.id)?.0 / 2, Vec::new())))?;
            let row = Row {
                heading: None,
                mark: Mark::Command,
                title: info.label().to_owned(),
                hits,
                detail: String::new(),
                keys: keys.clone(),
                target: Target::Cmd(*cmd),
            };
            Some((score, row))
        });
        best_first(rows.collect())
    }

    /// Those of the file, then those of the project with the same name.
    fn symbol_rows(&self) -> Vec<Row> {
        let mut search = Fuzzy::new(&self.query);
        let row = |name: &str, kind: Kind, detail: String, hits, target| Row {
            heading: None,
            mark: Mark::Symbol(kind),
            title: name.to_owned(),
            hits,
            detail,
            keys: String::new(),
            target,
        };
        let mut rows = Vec::new();
        for s in &self.symbols {
            if let Some((score, hits)) = search.find(&s.name) {
                let detail = tf!("{text} · this file", text = s.kind.name());
                let target = Target::Place(self.doc, s.at);
                // A little ahead of the same name elsewhere.
                rows.push((score + 1, row(&s.name, s.kind, detail, hits, target)));
            }
        }
        for s in self.project.iter().filter(|_| !self.is_empty()) {
            if let Some((score, hits)) = search.find(&s.name) {
                let target = Target::Jump(s.jump.clone());
                rows.push((score, row(&s.name, s.kind, s.detail.clone(), hits, target)));
            }
        }
        best_first(rows)
    }

    /// `line` or `line:column`, from 1 (chars are found when chosen).
    fn line_and_column(&self) -> Option<(usize, usize)> {
        let (line, column) = self.query.split_once(':').unwrap_or((&self.query, "1"));
        let line: usize = line.trim().parse().ok()?;
        let column: usize = column.trim().parse().unwrap_or(1);
        Some((line.clamp(1, self.lines), column.max(1)))
    }

    fn line_row(&self) -> Option<Row> {
        let (line, _) = self.line_and_column()?;
        Some(Row {
            heading: None,
            mark: Mark::None,
            title: tf!("Go to line {line}", line),
            hits: Vec::new(),
            detail: format!("di {}", self.lines),
            keys: String::new(),
            // The place is computed by `choose`, which has the text.
            target: Target::Place(self.doc, 0),
        })
    }

    fn fixed_rows(&self, fixed: &Fixed) -> Vec<Row> {
        let mut search = Fuzzy::new(&self.query);
        let rows = fixed.items.iter().filter_map(|item| {
            let (score, hits) = search
                .find(&item.title)
                .or_else(|| Some((search.find(&item.detail)?.0 / 2, Vec::new())))?;
            let mark = match &item.target {
                Target::Jump(_) => Mark::File,
                _ => Mark::None,
            };
            let row = Row {
                heading: None,
                mark,
                title: item.title.clone(),
                hits,
                detail: item.detail.clone(),
                keys: String::new(),
                target: item.target.clone(),
            };
            Some((score, row))
        });
        let mut rows = best_first(rows.collect());
        let name = self.query.trim();
        if name.is_empty() || fixed.items.iter().any(|i| i.title == name) {
            return rows;
        }
        let (title, detail, target) = match &fixed.typed {
            Typed::NewBranch => (
                tf!("Create branch “{name}”", name),
                t!("from the current commit"),
                Target::Branch(Some(editor_git::Switch::New(name.to_owned()))),
            ),
            Typed::Rename(from) if from != name => (
                tf!("Rename “{from}” to “{name}”", from, name),
                t!("on the remote it stays as it is"),
                Target::Git(Box::new(crate::git::Choice::RenameBranch {
                    from: from.clone(),
                    to: name.to_owned(),
                })),
            ),
            Typed::Rename(_) | Typed::Nothing => return rows,
        };
        rows.push(Row {
            heading: None,
            mark: Mark::None,
            title,
            hits: Vec::new(),
            detail: detail.to_owned(),
            keys: String::new(),
            target,
        });
        rows
    }

    fn view(&self, theme: &AppTheme) -> Element<'_, Msg> {
        let ui = &theme.ui;
        let (placeholder, is_list) = match &self.fixed {
            Some(fixed) => (fixed.placeholder.as_str(), true),
            None => (self.scope.placeholder(), false),
        };
        let field = row![
            ui::icon(Icon::Search, ui::ICON, color(ui.accent_bright)),
            ui::bare_field(placeholder, &self.query, theme)
                .id(INPUT_ID)
                .on_input(Msg::Query),
            ui::kbd("Esc", theme),
        ]
        .spacing(3.0 * GRID)
        .padding([0.0, 4.0 * GRID])
        .height(13.0 * GRID)
        .align_y(Alignment::Center);

        let scopes = (!is_list).then(|| {
            let chips = Scope::ALL.into_iter().map(|scope| {
                let active = scope == self.scope;
                let name = match scope.prefix() {
                    Some(prefix) => format!("{} {prefix}", scope.name()),
                    None => scope.name().to_owned(),
                };
                ui::chip(name, active, theme)
                    .on_press(Msg::Scope(scope))
                    .into()
            });
            iced::widget::Row::with_children(chips)
                .spacing(GRID)
                .padding(Padding::from([0.0, 2.5 * GRID]).top(2.0 * GRID))
        });

        let mut list = Column::new();
        let shown = self.rows.iter().enumerate().skip(self.offset).take(ROWS);
        for (i, row) in shown {
            if let Some(heading) = row.heading {
                let top = if i == 0 { 1.0 } else { 3.0 };
                let heading = container(ui::caption(heading, theme));
                list = list.push(heading.padding(Padding {
                    top: top * GRID,
                    bottom: GRID,
                    left: 3.0 * GRID,
                    right: 0.0,
                }));
            }
            list = list.push(self.row_view(i, row, theme));
        }
        if self.rows.is_empty() {
            let words = match self.scope {
                _ if is_list => t!("No results").to_owned(),
                Scope::Line => tf!("Type a number from 1 to {n}", n = self.lines),
                Scope::Files if self.files.is_none() => t!("No folder open").to_owned(),
                Scope::Files | Scope::All if self.files.as_ref().is_some_and(Files::scanning) => {
                    t!("Reading files…").to_owned()
                }
                _ => t!("No results").to_owned(),
            };
            let words = ui::label(words).color(color(ui.muted));
            list = list.push(container(words).padding(3.0 * GRID));
        }
        let list = list.padding([1.5 * GRID, 2.0 * GRID]);

        let hint = |keys: Vec<Element<'static, Msg>>, words: &'static str| {
            let keys = iced::widget::Row::with_children(keys).spacing(GRID);
            row![keys, ui::small(words).color(color(ui.muted))]
                .spacing(1.5 * GRID)
                .align_y(Alignment::Center)
        };
        let key = |which| ui::kbd_icon(which, theme);
        let primary = if cfg!(target_os = "macos") {
            "Cmd"
        } else {
            "Ctrl"
        };
        let footer = row![
            hint(
                vec![key(Icon::ArrowUp), key(Icon::ArrowDown)],
                t!("navigate")
            ),
            hint(
                vec![key(Icon::Enter)],
                if self.is_branches() {
                    t!("switch")
                } else {
                    t!("open")
                }
            ),
            (self.scope != Scope::Commands && !self.is_themes() && !self.is_branches()).then(
                || hint(
                    vec![ui::kbd(primary, theme), key(Icon::Enter)],
                    t!("open to the side")
                )
            ),
            space::horizontal(),
            (!is_list).then(|| hint(vec![ui::kbd("Tab", theme)], t!("change scope"))),
        ]
        .spacing(4.0 * GRID)
        .padding([0.0, 4.0 * GRID])
        .height(9.0 * GRID)
        .align_y(Alignment::Center);

        let content = column![
            field,
            ui::divider(theme),
            scopes,
            list,
            ui::divider(theme),
            footer
        ];
        ui::omnibar(content.width(WIDTH), theme).into()
    }

    fn row_view<'a>(&'a self, i: usize, row: &'a Row, theme: &AppTheme) -> Element<'a, Msg> {
        let ui = &theme.ui;
        let selected = i == self.selected;
        let mark: Element<'a, Msg> = match &row.mark {
            Mark::File => ui::file_mark(
                match &row.target {
                    Target::File(path) => path,
                    Target::Jump(jump) => &jump.path,
                    _ => Path::new(""),
                },
                theme,
            )
            .into(),
            Mark::Symbol(kind) => ui::letter(kind.letter(), kind.color(theme)).into(),
            Mark::Command => ui::icon(Icon::ChevronRight, 12.0, color(ui.muted)).into(),
            Mark::None => space().into(),
        };
        let tint = if selected {
            ui.foreground
        } else {
            ui.secondary
        };
        let detail = ui::small(row.detail.as_str()).color(color(ui.muted));
        let detail = match &row.target {
            // The text of the line.
            Target::Jump(_) if self.fixed.is_some() => detail.font(ui::MONO),
            _ => detail,
        };
        let words = row![
            ui::matched(&row.title, &row.hits, ui::TITLE, color(tint), theme),
            detail
        ]
        .spacing(2.0 * GRID)
        .align_y(Alignment::Center);
        let content = iced::widget::row![
            (!matches!(row.mark, Mark::None)).then(|| container(mark).width(5.0 * GRID)),
            container(words).width(Length::Fill).clip(true),
            (!row.keys.is_empty()).then(|| ui::kbd(&row.keys, theme)),
            (row.keys.is_empty() && selected).then(|| ui::kbd_icon(Icon::Enter, theme)),
        ]
        .spacing(GRID)
        .align_y(Alignment::Center);
        let state = if selected {
            RowState::Selected
        } else {
            RowState::Normal
        };
        ui::list_row(content, state, theme)
            .height(10.0 * GRID)
            .padding([0.0, 3.0 * GRID])
            .on_press(Msg::Choose(i))
            .into()
    }

    fn is_themes(&self) -> bool {
        let previous = self.fixed.as_ref().and_then(|f| f.previous_theme.as_ref());
        previous.is_some()
    }

    fn is_branches(&self) -> bool {
        self.fixed
            .as_ref()
            .is_some_and(|f| !matches!(f.typed, Typed::Nothing))
    }

    #[cfg(test)]
    pub fn titles(&self) -> Vec<&str> {
        self.rows.iter().map(|r| r.title.as_str()).collect()
    }
}

struct Fuzzy {
    pattern: Pattern,
    matcher: Matcher,
}

impl Fuzzy {
    fn new(query: &str) -> Self {
        Self {
            pattern: Pattern::parse(query, CaseMatching::Smart, Normalization::Smart),
            matcher: Matcher::new(Config::DEFAULT),
        }
    }

    /// The score and the chars that match, sorted.
    fn find(&mut self, text: &str) -> Option<(u32, Vec<u32>)> {
        let mut hits = Vec::new();
        let text = Utf32String::from(text);
        let score = self
            .pattern
            .indices(text.slice(..), &mut self.matcher, &mut hits)?;
        hits.sort_unstable();
        hits.dedup();
        Some((score, hits))
    }
}

/// With the same score they stay in order.
fn best_first(mut rows: Vec<(u32, Row)>) -> Vec<Row> {
    rows.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    rows.into_iter().map(|(_, row)| row).collect()
}

impl App {
    /// Opens it on `scope`, or goes there if it is open; asked again for the
    /// scope it is on, it closes.
    pub(crate) fn open_omnibar(&mut self, scope: Scope) -> Task<Message> {
        if let Some(bar) = &mut self.omnibar
            && bar.fixed.is_none()
        {
            if bar.scope == scope {
                return self.close_omnibar();
            }
            bar.scope = scope;
            bar.reset();
            return self.ask_symbols();
        }
        self.close_popups();
        let close = self.close_omnibar_silently();
        let doc = self.doc();
        let mut bar = Omnibar::new(scope, self.ws.active_id(), &self.keymap);
        bar.lines = doc.rope().len_lines();
        bar.symbols = self.outline.of(self.ws.active_id()).to_vec();
        let mut scan = Task::none();
        if let Some(root) = self.ws.root() {
            // The active file is not offered: Ctrl+P, Enter goes back to the
            // previous one.
            let active = doc.buffer().path();
            let recent = self.ws.recent().iter();
            let recent: Vec<PathBuf> = recent
                .filter(|p| Some(p.as_path()) != active)
                .cloned()
                .collect();
            let (files, task) = Files::open(root, &recent);
            bar.files = Some(files);
            scan = task.map(|()| Message::Omnibar(Msg::Tick));
        }
        bar.refresh();
        self.omnibar = Some(Box::new(bar));
        self.terminals.lend_focus();
        Task::batch([close, scan, operation::focus(INPUT_ID)])
    }

    /// The themes, the current one selected.
    pub(crate) fn open_themes(&mut self) -> Task<Message> {
        let current = self.settings.config.theme.clone();
        // The configuration may still have the old name of a theme.
        let current = editor_config::theme::find(&self.settings.themes, &current)
            .map_or(current, |t| t.name.clone());
        let names = self.theme_names();
        let selected = names.iter().position(|n| n.eq_ignore_ascii_case(&current));
        let items = names.into_iter().map(|name| Item {
            detail: if name.eq_ignore_ascii_case(&current) {
                t!("current").to_owned()
            } else {
                String::new()
            },
            title: crate::theme::shown_name(&name).to_owned(),
            target: Target::Theme(name),
        });
        let fixed = Fixed {
            placeholder: t!("Theme…").to_owned(),
            items: items.collect(),
            previous_theme: Some(current),
            typed: Typed::Nothing,
        };
        self.open_list(fixed, selected.unwrap_or(0))
    }

    /// Definitions, references: `title` says how many.
    pub(crate) fn open_locations(&mut self, title: String, items: Vec<Item>) -> Task<Message> {
        let fixed = Fixed {
            placeholder: title,
            items,
            previous_theme: None,
            typed: Typed::Nothing,
        };
        self.open_list(fixed, 0)
    }

    /// The branches; a name typed that is not there makes a new one.
    pub(crate) fn open_branch_list(&mut self, items: Vec<Item>) -> Task<Message> {
        let fixed = Fixed {
            placeholder: t!("Branch… (a new name creates it)").to_owned(),
            items,
            previous_theme: None,
            typed: Typed::NewBranch,
        };
        // The current one is first: the next is where one goes.
        let selected = usize::from(fixed.items.len() > 1);
        self.open_list(fixed, selected)
    }

    /// A new name for `branch`, starting from the one it has.
    pub(crate) fn open_branch_name(&mut self, branch: String) -> Task<Message> {
        let fixed = Fixed {
            placeholder: tf!("New name for “{branch}”…", branch),
            items: Vec::new(),
            previous_theme: None,
            typed: Typed::Rename(branch.clone()),
        };
        let task = self.open_list(fixed, 0);
        if let Some(bar) = &mut self.omnibar {
            bar.query = branch;
        }
        task
    }

    fn open_list(&mut self, fixed: Fixed, selected: usize) -> Task<Message> {
        let close = self.close_omnibar_silently();
        let bar = Omnibar::list(fixed, selected, self.ws.active_id());
        self.omnibar = Some(Box::new(bar));
        self.terminals.lend_focus();
        Task::batch([close, operation::focus(INPUT_ID)])
    }

    /// Closes it without moving the keyboard.
    fn close_omnibar_silently(&mut self) -> Task<Message> {
        let Some(bar) = self.omnibar.take() else {
            return Task::none();
        };
        if let Some((server, id, _)) = bar.request {
            self.lsp.cancel(server, id);
        }
        // The list was previewing: back to the theme in use.
        if let Some(previous) = bar.fixed.and_then(|f| f.previous_theme) {
            self.apply_theme(&previous);
        }
        Task::none()
    }

    pub(crate) fn close_omnibar(&mut self) -> Task<Message> {
        if self.omnibar.is_none() {
            return Task::none();
        }
        let close = self.close_omnibar_silently();
        Task::batch([close, self.give_focus_back()])
    }

    /// A key while it is open; `None`: not one of its own.
    pub(crate) fn omnibar_key(&mut self, key: Global) -> Option<Task<Message>> {
        let bar = self.omnibar.as_mut()?;
        Some(match key {
            Global::Escape => self.close_omnibar(),
            Global::Arrow { down } => {
                bar.step(down);
                self.preview_theme();
                Task::none()
            }
            Global::Enter { .. } => self.choose(false),
            Global::EnterAside => self.choose(true),
            Global::Tab { back } if bar.fixed.is_none() => {
                let n = Scope::ALL.len();
                let i = Scope::ALL.iter().position(|s| *s == bar.scope).unwrap_or(0);
                let next = Scope::ALL[if back { i + n - 1 } else { i + 1 } % n];
                self.omnibar_message(Msg::Scope(next))
            }
            _ => return None,
        })
    }

    pub(crate) fn omnibar_message(&mut self, msg: Msg) -> Task<Message> {
        let Some(bar) = &mut self.omnibar else {
            return Task::none();
        };
        match msg {
            Msg::Query(query) => {
                bar.set_query(query);
                self.preview_theme();
                self.ask_symbols()
            }
            Msg::Scope(scope) => {
                bar.scope = scope;
                bar.reset();
                Task::batch([self.ask_symbols(), operation::focus(INPUT_ID)])
            }
            Msg::Tick => {
                if let Some(files) = &mut bar.files {
                    files.tick();
                }
                bar.refresh();
                Task::none()
            }
            Msg::Choose(i) => {
                bar.selected = i;
                self.choose(false)
            }
            Msg::Symbols(generation, encoding, result) => {
                if bar.request.is_none_or(|(_, _, g)| g != generation) {
                    return Task::none();
                }
                bar.request = None;
                match *result {
                    Ok(answer) => {
                        let found = answer.map(|a| self.project_symbols(a, encoding));
                        if let Some(bar) = &mut self.omnibar {
                            bar.project = found.unwrap_or_default();
                            bar.refresh();
                        }
                    }
                    Err(e) => tracing::warn!("simboli del progetto: {e}"),
                }
                Task::none()
            }
            Msg::Close => self.close_omnibar(),
        }
    }

    /// The theme list previews the selected theme.
    fn preview_theme(&mut self) {
        if let Some(bar) = &self.omnibar
            && let Some(Target::Theme(name)) = bar.rows.get(bar.selected).map(|r| &r.target)
        {
            let name = name.clone();
            self.apply_theme(&name);
        }
    }

    fn ask_symbols(&mut self) -> Task<Message> {
        self.generation += 1;
        let generation = self.generation;
        let doc = self.ws.active_id();
        let Some(bar) = &mut self.omnibar else {
            return Task::none();
        };
        if let Some((server, id, _)) = bar.request.take() {
            self.lsp.cancel(server, id);
        }
        let wanted = matches!(bar.scope, Scope::All | Scope::Symbols) && bar.fixed.is_none();
        let Some(manager) = self.lsp.manager().filter(|_| wanted && !bar.is_empty()) else {
            return Task::none();
        };
        let Some((server, target)) = manager.server_of(doc).zip(manager.target(doc)) else {
            return Task::none();
        };
        let provider = server
            .capabilities
            .as_ref()
            .and_then(|c| c.workspace_symbol_provider.as_ref());
        if provider.is_none_or(|p| matches!(p, OneOf::Left(false))) {
            return Task::none();
        }
        let params = WorkspaceSymbolParams {
            query: bar.query.clone(),
            ..Default::default()
        };
        let (id, result) = target.client.request::<WorkspaceSymbolRequest>(params);
        let encoding = target.encoding;
        bar.request = Some((server.id, id, generation));
        Task::perform(result, move |r| {
            Message::Omnibar(Msg::Symbols(generation, encoding, Box::new(r)))
        })
    }

    fn project_symbols(
        &self,
        answer: WorkspaceSymbolResponse,
        encoding: Encoding,
    ) -> Vec<ProjectSymbol> {
        let mut out = Vec::new();
        let here = self.doc().buffer().path();
        let mut add = |name: String, kind, inside: Option<String>, uri: Uri, position| {
            let (Some(kind), Some(path)) = (Kind::from_lsp(kind), uri::to_path(&uri)) else {
                return;
            };
            // Those of this file are already there.
            if Some(path.as_path()) == here {
                return;
            }
            let inside = inside.filter(|s| !s.is_empty());
            let place = inside.unwrap_or_else(|| self.label(&path));
            out.push(ProjectSymbol {
                name,
                kind,
                detail: format!("{} · {place}", kind.name()),
                jump: Jump {
                    path,
                    position,
                    encoding,
                },
            });
        };
        match answer {
            WorkspaceSymbolResponse::Flat(symbols) => {
                for s in symbols.into_iter().take(MAX_ROWS) {
                    let at = s.location;
                    add(s.name, s.kind, s.container_name, at.uri, at.range.start);
                }
            }
            WorkspaceSymbolResponse::Nested(symbols) => {
                for s in symbols.into_iter().take(MAX_ROWS) {
                    let (uri, start) = match s.location {
                        OneOf::Left(at) => (at.uri, at.range.start),
                        OneOf::Right(at) => (at.uri, Default::default()),
                    };
                    add(s.name, s.kind, s.container_name, uri, start);
                }
            }
        }
        out
    }

    /// The selected row: `aside`, in another pane.
    fn choose(&mut self, aside: bool) -> Task<Message> {
        let Some(bar) = &self.omnibar else {
            return Task::none();
        };
        let Some(row) = bar.rows.get(bar.selected) else {
            return Task::none();
        };
        let target = match (&row.target, bar.scope) {
            (Target::Place(doc, _), Scope::Line) => {
                match (bar.line_and_column(), self.ws.get(*doc)) {
                    (Some((line, column)), Some(d)) => {
                        let rope = d.rope();
                        let start = rope.line_to_char(line.min(rope.len_lines()) - 1);
                        let end = editor_core::grapheme::line_end(rope, rope.char_to_line(start));
                        Target::Place(*doc, (start + column - 1).min(end))
                    }
                    _ => return Task::none(),
                }
            }
            (target, _) => target.clone(),
        };
        if let Target::Theme(name) = target {
            // Closed without going back to the previous theme.
            self.omnibar = None;
            self.apply_theme(&name);
            self.save_theme(&name);
            return self.give_focus_back();
        }
        let close = self.close_omnibar_silently();
        if let Target::Branch(to) = target {
            let focus = self.give_focus_back();
            let switch = to.map_or_else(Task::none, |to| self.switch_branch(to));
            return Task::batch([close, focus, switch]);
        }
        if let Target::Git(choice) = target {
            let focus = self.give_focus_back();
            return Task::batch([close, focus, self.git_choice(*choice)]);
        }
        if let Target::Debug(choice) = target {
            let focus = self.give_focus_back();
            return Task::batch([close, focus, self.debug_start(choice)]);
        }
        if let Target::Cmd(cmd) = target {
            let focus = self.give_focus_back();
            return Task::batch([close, focus, self.run(cmd)]);
        }
        let shown = aside.then(|| self.go_aside());
        let task = match target {
            Target::File(path) => self.open(path),
            Target::Jump(jump) => self.jump(jump),
            Target::Place(doc, pos) => {
                self.ws.activate(doc);
                self.go_to(pos)
            }
            Target::Cmd(_)
            | Target::Theme(_)
            | Target::Branch(_)
            | Target::Git(_)
            | Target::Debug(_) => Task::none(),
        };
        // The new pane was born with the tab of the old one.
        if let Some(Some(doc)) = shown
            && self.ws.active_id() != doc
        {
            self.close_tab(self.ws.pane(), doc);
        }
        Task::batch([close, task])
    }

    /// Another pane, a new one if there is none: returns the document a new
    /// one shows.
    fn go_aside(&mut self) -> Option<DocId> {
        let order = self.panes.order();
        if let [_, _, ..] = order.as_slice() {
            let i = order.iter().position(|p| *p == self.ws.pane());
            self.focus_pane(order[(i.unwrap_or(0) + 1) % order.len()]);
            return None;
        }
        let doc = self.ws.active_id();
        // Only its focus on the editor is lost: the caller gives it again.
        let _ = self.split(Axis::Vertical);
        Some(doc)
    }

    /// The cursor at `pos` of the active document, in the middle.
    pub(crate) fn go_to(&mut self, pos: usize) -> Task<Message> {
        self.nav.push(self.place());
        let pos = pos.min(self.doc().rope().len_chars());
        self.execute(Command::SetCursor { pos, extend: false });
        self.center += 1;
        operation::focus(widget::EDITOR_ID)
    }

    pub(crate) fn omnibar_view(&self) -> Element<'_, Message> {
        let Some(bar) = &self.omnibar else {
            return space().into();
        };
        let panel = opaque(bar.view(&self.theme).map(Message::Omnibar));
        let panel = container(panel)
            .center_x(Length::Fill)
            .padding(Padding::ZERO.top(GRID));
        ui::scrim(panel, Some(Message::Omnibar(Msg::Close)), &self.theme)
    }
}

impl Msg {
    /// What the user did, not an answer.
    pub fn is_input(&self) -> bool {
        !matches!(self, Self::Tick | Self::Symbols(..))
    }
}

#[cfg(test)]
mod tests {
    use editor_core::Workspace;
    use iced::keyboard::{Modifiers, key::Named};

    use super::*;
    use crate::ui_test::{MOD, TempDir, Ui};

    fn titles(ui: &Ui) -> Vec<&str> {
        ui.app.omnibar.as_ref().unwrap().titles()
    }

    fn scope(ui: &Ui) -> Scope {
        ui.app.omnibar.as_ref().unwrap().scope
    }

    fn setup(name: &str) -> (TempDir, Ui) {
        let dir = TempDir::new(name);
        let a = dir.write("note.md", "# Uno\n\ntesto\n\n## Due\n\naltro\n");
        dir.write("sub/altro.txt", "ciao\n");
        let mut ws = Workspace::new(&dir.0);
        ws.open(a).unwrap();
        let mut ui = Ui::new(ws);
        ui.wait("simboli", |app| {
            app.outline.of(app.ws.active_id()).len() == 2
        });
        (dir, ui)
    }

    #[test]
    fn a_theme_with_its_old_name_is_the_current_one() {
        use crate::ui_test::{TempDir, Ui};
        let dir = TempDir::new("tema-vecchio");
        let mut ui = Ui::new(editor_core::Workspace::new(&dir.0));
        ui.app.settings.themes = editor_config::theme::builtin();
        ui.app.settings.config.theme = "Chiaro".to_owned();
        let _ = ui.app.open_themes();
        let omnibar = ui.app.omnibar.as_ref().unwrap();
        let fixed = omnibar.fixed.as_ref().unwrap();
        let current: Vec<_> = fixed
            .items
            .iter()
            .filter(|i| !i.detail.is_empty())
            .collect();
        assert_eq!(current.len(), 1);
        assert!(matches!(&current[0].target, Target::Theme(name) if name == "Light"));
    }

    #[test]
    fn scopes_prefixes_and_tab() {
        let (_dir, mut ui) = setup("omnibar");
        ui.chord("k", MOD | Modifiers::SHIFT);
        assert_eq!(scope(&ui), Scope::All);
        ui.type_text(">salva");
        assert_eq!(scope(&ui), Scope::Commands);
        assert_eq!(titles(&ui)[0], "File: salva");
        ui.key(Named::Tab, Modifiers::empty());
        assert_eq!(scope(&ui), Scope::Symbols);
        ui.key(Named::Tab, Modifiers::SHIFT);
        assert_eq!(scope(&ui), Scope::Commands);
        // The text is still there, and the field still has the keyboard.
        ui.type_text("x");
        assert_eq!(ui.app.omnibar.as_ref().unwrap().query, "salvax");
        // By id.
        ui.chord("p", MOD);
        assert_eq!(scope(&ui), Scope::Files);
        ui.chord("p", MOD);
        assert!(ui.app.omnibar.is_none());
        ui.chord("k", MOD | Modifiers::SHIFT);
        ui.type_text(">quick_open");
        assert_eq!(titles(&ui), ["Vai al file…"]);
        ui.key(Named::Escape, Modifiers::empty());
        assert!(ui.app.omnibar.is_none());
        ui.type_text("x");
        assert!(ui.app.doc().rope().to_string().starts_with("x# Uno"));
    }

    #[test]
    fn lines_symbols_and_files_to_the_side() {
        let (dir, mut ui) = setup("omnibar-open");
        let line = |app: &App| app.doc().rope().char_to_line(app.primary().head);
        ui.chord("k", MOD | Modifiers::SHIFT);
        ui.type_text(":3:2");
        ui.key(Named::Enter, Modifiers::empty());
        assert!(ui.app.omnibar.is_none());
        assert_eq!((line(&ui.app), ui.app.primary().head), (2, 8));
        ui.chord("k", MOD | Modifiers::SHIFT);
        ui.type_text("@due");
        assert_eq!(titles(&ui), ["Due"]);
        ui.key(Named::Enter, Modifiers::empty());
        assert_eq!(line(&ui.app), 4);
        // Everything, in groups.
        ui.chord("k", MOD | Modifiers::SHIFT);
        ui.type_text("altro");
        ui.wait("file", |app| {
            app.omnibar
                .as_ref()
                .is_some_and(|o| o.titles().first() == Some(&"altro.txt"))
        });
        ui.shot("omnibar");
        ui.key(Named::Enter, MOD);
        assert_eq!(ui.app.ws.panes().count(), 2);
        let path = ui.app.doc().buffer().path().unwrap().to_path_buf();
        assert!(path.ends_with("sub/altro.txt"), "{path:?}");
        assert_eq!(ui.app.ws.tabs(ui.app.ws.pane()).len(), 1);
        drop(dir);
    }

    #[test]
    fn ctrl_k_only_starts_chords() {
        let (_dir, mut ui) = setup("omnibar-chord");
        ui.app.settings.themes = editor_config::theme::builtin();
        // Ctrl+K opens nothing: it waits for the second key.
        ui.chord("k", MOD);
        assert!(ui.app.omnibar.is_none());
        assert!(ui.app.chord.is_some());
        ui.chord("t", MOD);
        let bar = ui.app.omnibar.as_ref().unwrap();
        assert!(bar.is_themes());
        // On the theme in use; moving previews, Esc goes back.
        let current = ui.app.settings.config.theme.clone();
        assert_eq!(bar.rows[bar.selected].title, current);
        ui.key(Named::ArrowDown, Modifiers::empty());
        ui.key(Named::Escape, Modifiers::empty());
        assert!(ui.app.omnibar.is_none());
        // Another key after it is nothing, not text.
        let text = ui.app.doc().rope().to_string();
        ui.chord("k", MOD);
        ui.type_text("x");
        assert_eq!(ui.app.doc().rope().to_string(), text);
        assert!(ui.app.chord.is_none());
        // The omnibar has its own shortcut, which also closes it.
        ui.chord("k", MOD | Modifiers::SHIFT);
        assert!(ui.app.omnibar.is_some());
        ui.chord("k", MOD | Modifiers::SHIFT);
        assert!(ui.app.omnibar.is_none());
    }
}
