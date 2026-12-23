//! Le impostazioni con dei controlli (Ctrl+,): una finestra di dialogo sopra
//! l'editor, che resta visibile dietro al velo. Ogni scelta scrive una chiave nel file della configurazione
//! globale o del progetto con `toml_edit` (commenti e resto del file restano),
//! dopo aver controllato che il file risultante sia valido; il resto
//! (linguaggi, scorciatoie) si scrive ancora nel file.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use editor_config::{AUTO_LANGUAGE, Config, Ignored, LogLevel, UpdateMode};
use iced::widget::{Column, Id, column, container, opaque, operation, row, scrollable, space};
use iced::{Alignment, Element, Length, Task};
use toml_edit::{DocumentMut, Value};

use crate::theme::color;
use crate::ui::{self, GRID, Icon, Kind, PillTone};
use crate::{App, Message};

/// A setting with a control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    Language,
    FontFamily,
    FontSize,
    LineHeight,
    InlineDiagnostics,
    InlayHints,
    Lightbulb,
    Occurrences,
    Blame,
    SemanticTokens,
    TabSize,
    InsertSpaces,
    DetectIndentation,
    AutoClose,
    PasteIndent,
    FixOnSave,
    ImportsOnSave,
    FormatOnSave,
    Ignored,
    Nest,
    FetchEvery,
    Shell,
    Scrollback,
    ConfirmClose,
    LogLevel,
    LspMessages,
    Updates,
}

impl Key {
    const ALL: [Self; 27] = [
        Self::Language,
        Self::FontFamily,
        Self::FontSize,
        Self::LineHeight,
        Self::InlineDiagnostics,
        Self::InlayHints,
        Self::Lightbulb,
        Self::Occurrences,
        Self::Blame,
        Self::SemanticTokens,
        Self::TabSize,
        Self::InsertSpaces,
        Self::DetectIndentation,
        Self::AutoClose,
        Self::PasteIndent,
        Self::FormatOnSave,
        Self::FixOnSave,
        Self::ImportsOnSave,
        Self::Ignored,
        Self::Nest,
        Self::FetchEvery,
        Self::Shell,
        Self::Scrollback,
        Self::ConfirmClose,
        Self::LogLevel,
        Self::LspMessages,
        Self::Updates,
    ];

    /// Its table (none: the top of the file) and name in the file.
    fn path(self) -> (&'static str, &'static str) {
        match self {
            Self::Language => ("", "language"),
            Self::FontFamily => ("editor", "font_family"),
            Self::FontSize => ("editor", "font_size"),
            Self::LineHeight => ("editor", "line_height"),
            Self::InlineDiagnostics => ("editor", "inline_diagnostics"),
            Self::InlayHints => ("editor", "inlay_hints"),
            Self::Lightbulb => ("editor", "lightbulb"),
            Self::Occurrences => ("editor", "occurrences"),
            Self::Blame => ("editor", "blame"),
            Self::SemanticTokens => ("editor", "semantic_tokens"),
            Self::TabSize => ("editor", "tab_size"),
            Self::InsertSpaces => ("editor", "insert_spaces"),
            Self::DetectIndentation => ("editor", "detect_indentation"),
            Self::AutoClose => ("editor", "auto_close_brackets"),
            Self::PasteIndent => ("editor", "indent_on_paste"),
            Self::FormatOnSave => ("editor", "format_on_save"),
            Self::FixOnSave => ("editor", "fix_on_save"),
            Self::ImportsOnSave => ("editor", "organize_imports_on_save"),
            Self::Ignored => ("files", "ignored"),
            Self::Nest => ("files", "nest"),
            Self::FetchEvery => ("git", "fetch_every"),
            Self::Shell => ("terminal", "shell"),
            Self::Scrollback => ("terminal", "scrollback"),
            Self::ConfirmClose => ("terminal", "confirm_close"),
            Self::LogLevel => ("log", "level"),
            Self::LspMessages => ("log", "lsp_messages"),
            Self::Updates => ("updates", "mode"),
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Language => t!("Language"),
            Self::FontFamily => t!("Editor font"),
            Self::FontSize => t!("Font size"),
            Self::LineHeight => t!("Line height"),
            Self::InlineDiagnostics => t!("Messages at the end of the line"),
            Self::InlayHints => t!("Inlay hints"),
            Self::Lightbulb => t!("Lightbulb"),
            Self::Occurrences => t!("Symbol occurrences"),
            Self::Blame => t!("Line author"),
            Self::SemanticTokens => t!("Colors from the server"),
            Self::TabSize => t!("Indent width"),
            Self::InsertSpaces => t!("Indent with"),
            Self::DetectIndentation => t!("Indentation from the text"),
            Self::AutoClose => t!("Bracket pairs"),
            Self::PasteIndent => t!("Indent pasted text"),
            Self::FormatOnSave => t!("Format on save"),
            Self::FixOnSave => t!("Fix on save"),
            Self::ImportsOnSave => t!("Imports on save"),
            Self::Ignored => t!("Ignored files"),
            Self::Nest => t!("Nested files"),
            Self::FetchEvery => t!("Remote check"),
            Self::Shell => t!("Shell"),
            Self::Scrollback => t!("History"),
            Self::ConfirmClose => t!("Confirm on close"),
            Self::LogLevel => t!("Log level"),
            Self::LspMessages => t!("Server messages"),
            Self::Updates => t!("New versions"),
        }
    }

    fn help(self) -> &'static str {
        match self {
            Self::Language => t!("Automatic: the installer's, or the system's"),
            Self::FontFamily => t!("An installed family; empty: JetBrains Mono, included"),
            Self::FontSize => t!("In points, from 6 to 72"),
            Self::LineHeight => t!("In pixels; empty: in proportion to the font"),
            Self::InlineDiagnostics => t!("Errors and warnings next to their line"),
            Self::InlayHints => t!("Types and parameter names, if the server gives them"),
            Self::Occurrences => t!("Highlights the others of the one under the cursor"),
            Self::Lightbulb => {
                t!("Next to the cursor's line, when there is a fix or a refactoring")
            }
            Self::Blame => t!("Who changed it last, in the status bar"),
            Self::SemanticTokens => t!("Names colored by what they are for the server"),
            Self::TabSize => t!("Columns per level, unless the file says otherwise"),
            Self::InsertSpaces => t!("What Tab inserts"),
            Self::DetectIndentation => t!("The indentation already used in the file wins"),
            Self::AutoClose => t!("Typing an opening bracket or quote also writes the closing one"),
            Self::PasteIndent => t!("Lines take the indentation of the place they end up in"),
            Self::FormatOnSave => t!("For all languages, or only for those turned on below"),
            Self::FixOnSave => t!("The fixes the server is sure about"),
            Self::ImportsOnSave => {
                t!("Sorted and without the unused ones, if the server can do it")
            }
            Self::Ignored => t!("Those of .gitignore, in the file tree"),
            Self::Nest => {
                t!("package-lock.json under package.json, the files of a component together")
            }
            Self::FetchEvery => t!("How many minutes between automatic fetches"),
            Self::Shell if cfg!(windows) => {
                t!("For new terminals: cmd, powershell, pwsh or the path of a program")
            }
            Self::Shell => t!("For new terminals; empty: the system's"),
            Self::Scrollback => t!("Terminal lines you can scroll back to"),
            Self::ConfirmClose => t!("If a program is running in the terminal"),
            Self::LogLevel => t!("How much the editor writes in its log"),
            Self::LspMessages => t!("All the messages in the LSP log, with the text of the files"),
            Self::Updates => {
                t!("Installed at the next start, or only announced where that is not possible")
            }
        }
    }

    /// A field: what to show when empty.
    fn placeholder(self) -> Option<&'static str> {
        Some(match self {
            Self::FontFamily => "JetBrains Mono",
            Self::FontSize => "13.5",
            Self::LineHeight => t!("automatic"),
            Self::TabSize => "4",
            Self::Shell if cfg!(windows) => "PowerShell",
            Self::Shell => t!("the system's"),
            Self::Scrollback => "10000",
            _ => return None,
        })
    }

    /// The text of a field for `config`.
    fn text(self, config: &Config) -> String {
        let e = &config.editor;
        match self {
            Self::FontFamily => e.font_family.clone().unwrap_or_default(),
            Self::FontSize => e.font_size.to_string(),
            Self::LineHeight => e.line_height.map(|h| h.to_string()).unwrap_or_default(),
            Self::TabSize => e.tab_size.to_string(),
            Self::Shell => config.terminal.shell.clone().unwrap_or_default(),
            Self::Scrollback => config.terminal.scrollback.to_string(),
            _ => String::new(),
        }
    }

    /// The value of a field's text; `None` for empty (the default).
    fn parse(self, text: &str) -> Result<Option<Value>, String> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(None);
        }
        let number = || text.replace(',', ".");
        match self {
            Self::FontFamily | Self::Shell => Ok(Some(text.into())),
            Self::FontSize | Self::LineHeight => number()
                .parse::<f64>()
                .map(|n| Some(n.into()))
                .map_err(|_| t!("A number is needed").to_owned()),
            _ => text
                .parse::<i64>()
                .map(|n| Some(n.into()))
                .map_err(|_| t!("A whole number is needed").to_owned()),
        }
    }

    /// A choice: the options, with the value written for each and whether it
    /// is the current one. `None` among the values: the key is removed.
    fn choices(self, config: &Config) -> Option<Vec<(&'static str, Option<Value>, bool)>> {
        let e = &config.editor;
        let yes_no = |on: bool| {
            vec![
                (t!("Yes"), Some(true.into()), on),
                (t!("No"), Some(false.into()), !on),
            ]
        };
        Some(match self {
            Self::Language => {
                let named = editor_i18n::LANGUAGES.iter().map(|l| (l.name, l.code));
                std::iter::once((t!("Automatic"), AUTO_LANGUAGE))
                    .chain(named)
                    .map(|(words, code)| (words, Some(code.into()), config.language == code))
                    .collect()
            }
            Self::InlineDiagnostics => yes_no(e.inline_diagnostics),
            Self::InlayHints => yes_no(e.inlay_hints),
            Self::Lightbulb => yes_no(e.lightbulb),
            Self::Occurrences => yes_no(e.occurrences),
            Self::Blame => yes_no(e.blame),
            Self::SemanticTokens => yes_no(e.semantic_tokens),
            Self::DetectIndentation => yes_no(e.detect_indentation),
            Self::AutoClose => yes_no(e.auto_close_brackets),
            Self::PasteIndent => yes_no(e.indent_on_paste),
            Self::FixOnSave => yes_no(e.fix_on_save),
            Self::ImportsOnSave => yes_no(e.organize_imports_on_save),
            Self::Nest => yes_no(config.files.nest),
            Self::ConfirmClose => yes_no(config.terminal.confirm_close),
            Self::LspMessages => yes_no(config.log.lsp_messages),
            Self::InsertSpaces => vec![
                (t!("Spaces"), Some(true.into()), e.insert_spaces),
                ("Tab", Some(false.into()), !e.insert_spaces),
            ],
            Self::FormatOnSave => vec![
                (t!("Default"), None, e.format_on_save.is_none()),
                (
                    t!("Always"),
                    Some(true.into()),
                    e.format_on_save == Some(true),
                ),
                (
                    t!("Never"),
                    Some(false.into()),
                    e.format_on_save == Some(false),
                ),
            ],
            Self::Ignored => vec![
                (
                    t!("Dimmed"),
                    Some("dim".into()),
                    config.files.ignored == Ignored::Dim,
                ),
                (
                    t!("Hidden"),
                    Some("hide".into()),
                    config.files.ignored == Ignored::Hide,
                ),
            ],
            Self::FetchEvery => [(t!("Never"), 0), ("5", 5), ("15", 15), ("60", 60)]
                .into_iter()
                .map(|(words, every)| {
                    let current = config.git.fetch_every == every;
                    (words, Some(i64::from(every).into()), current)
                })
                .collect(),
            Self::Updates => [
                (t!("Install"), "auto", UpdateMode::Auto),
                (t!("Notify"), "notify", UpdateMode::Notify),
                (t!("None"), "off", UpdateMode::Off),
            ]
            .into_iter()
            .map(|(words, value, mode)| (words, Some(value.into()), config.updates.mode == mode))
            .collect(),
            Self::LogLevel => [
                (t!("None"), "off", LogLevel::Off),
                (t!("Errors"), "error", LogLevel::Error),
                (t!("Warnings"), "warn", LogLevel::Warn),
                (t!("Info"), "info", LogLevel::Info),
                ("Debug", "debug", LogLevel::Debug),
            ]
            .into_iter()
            .map(|(words, value, level)| (words, Some(value.into()), config.log.level == level))
            .collect(),
            _ => return None,
        })
    }
}

/// The sections, in order.
const SECTIONS: [(&str, &[Key]); 7] = [
    (
        n!("Appearance"),
        &[
            Key::Language,
            Key::FontFamily,
            Key::FontSize,
            Key::LineHeight,
            Key::InlineDiagnostics,
            Key::InlayHints,
            Key::Lightbulb,
            Key::Occurrences,
            Key::Blame,
            Key::SemanticTokens,
        ],
    ),
    (
        n!("Editor"),
        &[
            Key::TabSize,
            Key::InsertSpaces,
            Key::DetectIndentation,
            Key::AutoClose,
            Key::PasteIndent,
            Key::FormatOnSave,
            Key::FixOnSave,
            Key::ImportsOnSave,
        ],
    ),
    (n!("Files"), &[Key::Ignored, Key::Nest]),
    ("Git", &[Key::FetchEvery]),
    (
        n!("Terminal"),
        &[Key::Shell, Key::Scrollback, Key::ConfirmClose],
    ),
    (n!("Log"), &[Key::LogLevel, Key::LspMessages]),
    (n!("Updates"), &[Key::Updates]),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Global,
    Project,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Close,
    Filter(String),
    Scope(Scope),
    /// A choice: the value to write (`None`: remove the key).
    Set(Key, Option<Value>),
    /// Formats this language on save, or not.
    Language(&'static str, bool),
    Draft(Key, String),
    /// Enter in a field.
    Submit(Key),
    /// Back to what the other files (or the default) say.
    Reset(Key),
    OpenFile,
    Theme,
}

/// The field that filters: it has the keyboard when the dialog opens.
const FILTER_ID: Id = Id::new("settings-filter");
const LIST_ID: Id = Id::new("settings-list");
/// The largest size of the dialog, and what stays free around it.
const DIALOG: iced::Size = iced::Size::new(860.0, 680.0);
const MARGIN: f32 = 8.0 * GRID;

/// The dialog, while it is open.
pub struct SettingsUi {
    scope: Scope,
    filter: String,
    /// The text typed in the fields, not applied yet.
    drafts: HashMap<Key, String>,
    errors: HashMap<Key, String>,
    /// What applies in the scope: the global file alone, or with the
    /// project's.
    shown: Config,
    /// Keys the scope's file sets (they can be reset).
    set: HashSet<Key>,
    /// In the global scope, keys the project sets: changing them here does
    /// nothing in this folder.
    overridden: HashSet<Key>,
}

/// The files of the two scopes.
fn file(scope: Scope, root: Option<&Path>) -> Option<PathBuf> {
    match scope {
        Scope::Global => editor_config::global_file(),
        Scope::Project => root.map(editor_config::project_file),
    }
}

fn read(path: Option<&Path>) -> Option<(PathBuf, String)> {
    let path = path?;
    Some((path.to_path_buf(), std::fs::read_to_string(path).ok()?))
}

/// The keys `text` sets.
fn keys_in(text: Option<&str>) -> HashSet<Key> {
    let Some(doc) = text.and_then(|t| t.parse::<DocumentMut>().ok()) else {
        return HashSet::new();
    };
    Key::ALL
        .into_iter()
        .filter(|k| {
            let (table, name) = k.path();
            if table.is_empty() {
                return doc.contains_key(name);
            }
            doc.get(table)
                .and_then(|t| t.as_table_like())
                .is_some_and(|t| t.contains_key(name))
        })
        .collect()
}

/// `text` with `key` set to `value`, or removed.
pub(crate) fn set_key(text: &str, key: Key, value: Option<Value>) -> Result<String, String> {
    let mut doc: DocumentMut = text.parse().map_err(|e| format!("{e}"))?;
    let (table, name) = key.path();
    if table.is_empty() {
        match value {
            Some(value) => doc[name] = toml_edit::Item::Value(value),
            None => {
                doc.remove(name);
            }
        }
        return Ok(doc.to_string());
    }
    match value {
        Some(value) => {
            if doc.get(table).is_none() {
                doc[table] = toml_edit::table();
            }
            let Some(t) = doc[table].as_table_like_mut() else {
                return Err(tf!("[{table}] is not a table", table));
            };
            t.insert(name, toml_edit::Item::Value(value));
        }
        None => {
            if let Some(t) = doc.get_mut(table).and_then(|t| t.as_table_like_mut()) {
                t.remove(name);
            }
        }
    }
    Ok(doc.to_string())
}

/// `text` with `format_on_save` of `language` set to `value`, or removed.
fn set_language(text: &str, language: &str, value: Option<bool>) -> Result<String, String> {
    const KEY: &str = "format_on_save";
    let mut doc: DocumentMut = text.parse().map_err(|e| format!("{e}"))?;
    // As `Config::language` reads it.
    let plain = |s: &str| s.to_ascii_lowercase().replace('#', "sharp");
    let known = doc.get("languages").and_then(|t| t.as_table_like());
    let known = known.and_then(|t| {
        let mut names = t.iter().map(|(name, _)| name.to_owned());
        names.find(|name| plain(name) == plain(language))
    });
    let Some(value) = value else {
        if let Some(name) = known
            && let Some(t) = doc["languages"][&name].as_table_like_mut()
        {
            t.remove(KEY);
        }
        return Ok(doc.to_string());
    };
    if doc.get("languages").is_none() {
        let mut table = toml_edit::Table::new();
        table.set_implicit(true);
        doc["languages"] = toml_edit::Item::Table(table);
    }
    let name = known.unwrap_or_else(|| plain(language));
    let Some(languages) = doc["languages"].as_table_like_mut() else {
        return Err(t!("[languages] is not a table").into());
    };
    if !languages.contains_key(&name) {
        languages.insert(&name, toml_edit::table());
    }
    let table = languages.get_mut(&name).and_then(|t| t.as_table_like_mut());
    let Some(table) = table else {
        return Err(tf!("[languages.{name}] is not a table", name));
    };
    table.insert(KEY, toml_edit::value(value));
    Ok(doc.to_string())
}

/// The languages with a server.
fn languages() -> Vec<&'static str> {
    let mut names = Vec::new();
    for server in editor_lsp::servers::defaults() {
        for (language, _) in &server.languages {
            let known = editor_syntax::language::by_name(language);
            if let Some(name) = known.map(|l| l.name)
                && !names.contains(&name)
            {
                names.push(name);
            }
        }
    }
    names
}

/// Whether every word of `filter` is in one of `texts`, case ignored.
fn matches(filter: &str, texts: &[&str]) -> bool {
    let texts: Vec<_> = texts.iter().map(|t| t.to_lowercase()).collect();
    let filter = filter.to_lowercase();
    let mut words = filter.split_whitespace();
    words.all(|word| texts.iter().any(|t| t.contains(word)))
}

impl SettingsUi {
    /// The theme is not a `Key`: its list is the omnibar's.
    fn shows_theme(&self) -> bool {
        matches(
            &self.filter,
            &[
                t!("Theme"),
                t!("Always global; ↑/↓ show it before you choose it"),
            ],
        )
    }

    /// The settings to show, by section: those of the scope that the filter
    /// finds in their words, in their choices or in their name in the file.
    fn sections(&self) -> Vec<(&'static str, Vec<Key>)> {
        let shown = |section: &str, key: Key| {
            // Only in the global settings.
            if self.scope == Scope::Project && matches!(key, Key::Language | Key::Updates) {
                return false;
            }
            let (table, name) = key.path();
            let mut texts = vec![section, key.title(), key.help(), table, name];
            let choices = key.choices(&self.shown).unwrap_or_default();
            texts.extend(choices.iter().map(|(words, ..)| *words));
            if key == Key::FormatOnSave {
                texts.extend(languages());
            }
            matches(&self.filter, &texts)
        };
        SECTIONS
            .iter()
            .map(|(title, keys)| {
                let title = editor_i18n::text(title);
                let keys = keys.iter().copied().filter(|&k| shown(title, k));
                (title, keys.collect::<Vec<_>>())
            })
            .filter(|(_, keys)| !keys.is_empty())
            .collect()
    }

    fn new(root: Option<&Path>) -> Self {
        let mut this = Self {
            scope: Scope::Global,
            filter: String::new(),
            drafts: HashMap::new(),
            errors: HashMap::new(),
            shown: Config::default(),
            set: HashSet::new(),
            overridden: HashSet::new(),
        };
        this.refresh(root);
        this
    }

    /// Reads the files again (after a write, or a change on disk).
    pub fn refresh(&mut self, root: Option<&Path>) {
        let global = read(editor_config::global_file().as_deref());
        let project = read(root.map(editor_config::project_file).as_deref());
        let sources: Vec<_> = match self.scope {
            Scope::Global => global.iter().cloned().collect(),
            Scope::Project => global.iter().chain(&project).cloned().collect(),
        };
        self.shown = editor_config::from_sources(&sources).config;
        let text = |f: &Option<(PathBuf, String)>| f.as_ref().map(|(_, t)| t.clone());
        let (mine, other) = match self.scope {
            Scope::Global => (text(&global), text(&project)),
            Scope::Project => (text(&project), None),
        };
        self.set = keys_in(mine.as_deref());
        self.overridden = keys_in(other.as_deref());
    }
}

impl App {
    /// Ctrl+,: opens the dialog, or closes it.
    pub(crate) fn toggle_settings_ui(&mut self) -> Task<Message> {
        if self.settings_ui.is_some() {
            return self.close_settings_ui();
        }
        self.close_popups();
        self.settings_ui = Some(SettingsUi::new(self.ws.root()));
        self.sidebar.focused = false;
        self.terminals.lend_focus();
        operation::focus(FILTER_ID)
    }

    pub(crate) fn close_settings_ui(&mut self) -> Task<Message> {
        self.settings_ui = None;
        self.give_focus_back()
    }

    /// The omnibar or the dialog has closed: the keyboard goes back to who had
    /// it, unless the dialog is still there.
    pub(crate) fn give_focus_back(&mut self) -> Task<Message> {
        if self.settings_ui.is_some() {
            return operation::focus(FILTER_ID);
        }
        self.terminals.take_back()
    }

    pub(crate) fn settings_ui_message(&mut self, msg: Msg) -> Task<Message> {
        let root = self.ws.root().map(Path::to_path_buf);
        let Some(view) = &mut self.settings_ui else {
            return Task::none();
        };
        match msg {
            Msg::Close => return self.close_settings_ui(),
            Msg::Filter(text) => {
                view.filter = text;
                let top = scrollable::AbsoluteOffset { x: 0.0, y: 0.0 };
                return operation::scroll_to(LIST_ID, top);
            }
            Msg::Scope(Scope::Project) if root.is_none() => return self.no_folder(),
            Msg::Scope(scope) => {
                view.scope = scope;
                view.drafts.clear();
                view.errors.clear();
                view.refresh(root.as_deref());
            }
            Msg::Draft(key, text) => {
                view.errors.remove(&key);
                view.drafts.insert(key, text);
            }
            Msg::Submit(key) => {
                let Some(text) = view.drafts.get(&key) else {
                    return Task::none();
                };
                match key.parse(text) {
                    Ok(value) => self.write_setting(key, value),
                    Err(e) => {
                        view.errors.insert(key, e);
                    }
                }
            }
            Msg::Set(key, value) => self.write_setting(key, value),
            Msg::Language(name, on) => {
                // The global file, under the project's.
                let below = (view.scope == Scope::Project)
                    .then(|| read(editor_config::global_file().as_deref()))
                    .flatten();
                self.write_file(Key::FormatOnSave, |text| {
                    let bare = set_language(text, name, None)?;
                    let file = (PathBuf::new(), bare.clone());
                    let sources: Vec<_> = below.into_iter().chain([file]).collect();
                    let config = editor_config::from_sources(&sources).config;
                    // Written only if it is not so already.
                    if config.format_on_save(name) == on {
                        Ok(bare)
                    } else {
                        set_language(&bare, name, Some(on))
                    }
                });
            }
            Msg::Reset(key) => self.write_setting(key, None),
            Msg::OpenFile => {
                let project = view.scope == Scope::Project;
                let focus = self.close_settings_ui();
                return Task::batch([focus, self.open_settings(project)]);
            }
            Msg::Theme => return self.open_themes(),
        }
        Task::none()
    }

    /// Writes `key` in the file of the view's scope, if the result is valid;
    /// then the configuration is loaded again.
    fn write_setting(&mut self, key: Key, value: Option<Value>) {
        self.write_file(key, |text| set_key(text, key, value));
    }

    /// The same with any `change` of the text; an error is shown under `key`.
    fn write_file(&mut self, key: Key, change: impl FnOnce(&str) -> Result<String, String>) {
        let root = self.ws.root().map(Path::to_path_buf);
        let Some(view) = &mut self.settings_ui else {
            return;
        };
        let Some(path) = file(view.scope, root.as_deref()) else {
            return;
        };
        let result = (|| {
            let text = match std::fs::read_to_string(&path) {
                Ok(text) => text,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    crate::settings::example().to_owned()
                }
                Err(e) => return Err(e.to_string()),
            };
            let text = change(&text)?;
            let loaded = editor_config::from_sources(&[(path.clone(), text.clone())]);
            if let Some(e) = loaded.errors.first() {
                return Err(e.message.clone());
            }
            crate::settings::write_config(&path, &text).map_err(|e| e.to_string())
        })();
        match result {
            Ok(()) => {
                view.drafts.remove(&key);
                view.errors.remove(&key);
                self.watch_global_dir();
                self.load_settings();
            }
            Err(e) => {
                view.errors.insert(key, e);
            }
        }
    }

    /// Always a child of the window's stack (nothing when closed).
    pub(crate) fn settings_ui_view(&self) -> Element<'_, Message> {
        let Some(view) = &self.settings_ui else {
            return space().into();
        };
        let theme = &self.theme;
        let ui = theme.ui;
        let muted = color(ui.muted);
        let has_project = self.ws.root().is_some();
        let scope = ui::segmented(
            [
                (Scope::Global, t!("Global")),
                (Scope::Project, t!("Project")),
            ]
            .map(|(s, words)| {
                let color = if has_project || s == Scope::Global {
                    ui.foreground
                } else {
                    ui.muted
                };
                (
                    ui::label(words).color(crate::theme::color(color)).into(),
                    view.scope == s,
                    Msg::Scope(s),
                )
            }),
            theme,
        );
        let header = row![
            ui::label(t!("Settings"))
                .size(ui::TITLE)
                .font(ui::SEMIBOLD)
                .color(color(ui.foreground)),
            space().width(Length::Fill),
            container(scope).width(220),
            ui::action(t!("Open File"), Kind::Secondary, theme).on_press(Msg::OpenFile),
            ui::small_icon_button(Icon::Close, false, theme).on_press(Msg::Close),
        ]
        .spacing(2.0 * GRID)
        .align_y(Alignment::Center);

        let where_ = match (view.scope, file(view.scope, self.ws.root())) {
            (_, Some(path)) => path.display().to_string(),
            (Scope::Global, None) => t!("Home folder not found").to_owned(),
            (Scope::Project, None) => t!("No folder open").to_owned(),
        };
        let mut list = Column::new().spacing(3.0 * GRID);
        list = list.push(ui::small(where_).color(muted));
        let sections = view.sections();
        let shows_theme = view.shows_theme();
        if sections.is_empty() && !shows_theme {
            list = list.push(ui::label(t!("No setting found")).color(muted));
        }
        if shows_theme {
            list = list.push(section_title(t!("Theme"), theme));
            let theme_row = row![
                describe(
                    t!("Theme"),
                    t!("Always global; ↑/↓ show it before you choose it"),
                    theme
                ),
                container(ui::pill(
                    ui::label(crate::theme::shown_name(&self.settings.config.theme).to_owned()),
                    PillTone::Normal,
                    Some(Msg::Theme),
                    theme
                ))
                .width(CONTROL)
                .align_x(Alignment::End),
                space().width(RESET),
            ]
            .spacing(3.0 * GRID)
            .align_y(Alignment::Center);
            list = list.push(theme_row);
        }
        for (title, keys) in sections {
            list = list.push(section_title(title, theme));
            for key in keys {
                list = list.push(self.setting_row(view, key));
                if key == Key::FormatOnSave {
                    list = list.push(self.language_row(view));
                }
            }
        }
        list = list.push(space().height(2.0 * GRID));
        list = list
            .push(ui::small(t!("Languages, servers and shortcuts: \"Open File\".")).color(muted));
        let body = scrollable(container(list).padding([0.0, 5.0 * GRID]))
            .id(LIST_ID)
            .direction(ui::list_bar())
            .style(ui::scroll_style(ui))
            .height(Length::Fill);
        let filter = ui::field(t!("Search settings"), &view.filter, theme)
            .id(FILTER_ID)
            .on_input(Msg::Filter);
        let content = column![
            container(header).padding([3.0 * GRID, 5.0 * GRID]),
            container(filter).padding(iced::Padding::from([0.0, 5.0 * GRID]).bottom(3.0 * GRID)),
            ui::divider(theme),
            container(body).padding([2.0 * GRID, 0.0]),
        ];
        let card = ui::popover(content, theme)
            .max_width(DIALOG.width)
            .max_height(DIALOG.height);
        let card = container(opaque(card)).center(Length::Fill).padding(MARGIN);
        ui::scrim(card, Some(Msg::Close), theme).map(Message::SettingsUi)
    }

    /// The languages formatted on save, to turn on and off one by one.
    fn language_row<'a>(&'a self, view: &'a SettingsUi) -> Element<'a, Msg> {
        let pills = languages().into_iter().map(|name| {
            let on = view.shown.format_on_save(name);
            let tone = if on {
                PillTone::Accent
            } else {
                PillTone::Normal
            };
            let press = Some(Msg::Language(name, !on));
            ui::pill(ui::small(name), tone, press, &self.theme)
        });
        row(pills)
            .spacing(1.5 * GRID)
            .wrap()
            .vertical_spacing(1.5 * GRID)
            .into()
    }

    fn setting_row<'a>(&'a self, view: &'a SettingsUi, key: Key) -> Element<'a, Msg> {
        let theme = &self.theme;
        let ui = theme.ui;
        let control: Element<'a, Msg> = match key.choices(&view.shown) {
            Some(choices) => ui::segmented(
                choices.into_iter().map(|(words, value, active)| {
                    (ui::small(words).into(), active, Msg::Set(key, value))
                }),
                theme,
            ),
            None => {
                let value = view
                    .drafts
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| key.text(&view.shown));
                ui::field(key.placeholder().unwrap_or_default(), &value, theme)
                    .on_input(move |t| Msg::Draft(key, t))
                    .on_submit(Msg::Submit(key))
                    .into()
            }
        };
        let reset: Element<'a, Msg> = if view.set.contains(&key) {
            ui::small_icon_button(Icon::Reset, false, theme)
                .on_press(Msg::Reset(key))
                .into()
        } else {
            space().width(RESET).into()
        };
        // Under the control: an error, a reminder, or a note.
        let note = if let Some(e) = view.errors.get(&key) {
            Some((e.clone(), theme.diagnostics.error))
        } else if view.drafts.contains_key(&key) {
            Some((t!("Enter to apply").to_owned(), ui.accent_bright))
        } else if view.overridden.contains(&key) {
            Some((
                t!("The project changes it: this applies to other folders").to_owned(),
                ui.muted,
            ))
        } else {
            None
        };
        let control = match note {
            Some((words, tint)) => column![control, ui::small(words).color(color(tint))]
                .spacing(GRID)
                .into(),
            None => control,
        };
        row![
            describe(key.title(), key.help(), theme),
            container(control).width(CONTROL),
            reset,
        ]
        .spacing(3.0 * GRID)
        .align_y(Alignment::Center)
        .into()
    }
}

/// The width of the controls, and of the reset button's column.
const CONTROL: f32 = 320.0;
const RESET: f32 = 24.0;

fn section_title<'a>(title: &str, theme: &crate::theme::AppTheme) -> Element<'a, Msg> {
    container(ui::caption(title, theme))
        .padding(iced::Padding::ZERO.top(3.0 * GRID))
        .into()
}

fn describe<'a>(title: &'a str, help: &'a str, theme: &crate::theme::AppTheme) -> Element<'a, Msg> {
    let ui = theme.ui;
    column![
        ui::label(title).color(color(ui.foreground)),
        ui::small(help).color(color(ui.muted)),
    ]
    .spacing(GRID / 2.0)
    .width(Length::Fill)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_are_formatted_one_by_one() {
        let format = |text: &str, name: &str| {
            let loaded = editor_config::from_sources(&[(PathBuf::from("x"), text.to_owned())]);
            assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
            loaded.config.format_on_save(name)
        };
        let text = set_language(crate::settings::example(), "C#", Some(true)).unwrap();
        assert!(text.contains("[languages.csharp]"), "{text}");
        assert!(format(&text, "C#") && !format(&text, "Python"));
        // The name as the user wrote it, and what is beside it.
        let mine = "[languages.\"C#\"]\ntab_size = 2 # due\n";
        let text = set_language(mine, "C#", Some(true)).unwrap();
        assert!(format(&text, "C#") && text.contains("tab_size = 2 # due"));
        assert_eq!(set_language(&text, "C#", None).unwrap(), mine);
        assert_eq!(set_language("", "Rust", None).unwrap(), "");
        assert!(languages().contains(&"TypeScript"));
    }

    #[test]
    fn a_key_is_written_and_removed_keeping_the_rest() {
        let text = "# mio\ntheme = \"Chiaro\"\n\n[editor]\n# commento\ntab_size = 2\n";
        let text = set_key(text, Key::FontSize, Some(15.0.into())).unwrap();
        assert!(text.contains("# commento"), "{text}");
        let config = editor_config::from_sources(&[(PathBuf::from("x"), text.clone())]);
        assert!(config.errors.is_empty());
        assert_eq!(config.config.editor.font_size, 15.0);
        assert_eq!(config.config.editor.tab_size, 2);
        // A table that is not there yet.
        let text = set_key(&text, Key::LogLevel, Some("debug".into())).unwrap();
        let text = set_key(&text, Key::TabSize, None).unwrap();
        let config = editor_config::from_sources(&[(PathBuf::from("x"), text.clone())]).config;
        assert_eq!(config.log.level, LogLevel::Debug);
        assert_eq!(config.editor.tab_size, 4);
        assert_eq!(
            keys_in(Some(&text)),
            HashSet::from([Key::FontSize, Key::LogLevel])
        );
        // The example, all commented: the key goes in a new table.
        let text = set_key(
            crate::settings::example(),
            Key::Ignored,
            Some("hide".into()),
        )
        .unwrap();
        let config = editor_config::from_sources(&[(PathBuf::from("x"), text)]).config;
        assert_eq!(config.files.ignored, Ignored::Hide);
    }

    #[test]
    fn the_settings_are_filtered() {
        use iced::keyboard::{Modifiers, key::Named};

        use crate::ui_test::{MOD, TempDir, Ui};
        let dir = TempDir::new("settings-filter");
        let mut ui = Ui::new(editor_core::Workspace::new(&dir.0));
        ui.chord(",", MOD);
        let keys = |ui: &Ui| -> Vec<Key> {
            let sections = ui.app.settings_ui.as_ref().unwrap().sections();
            sections.into_iter().flat_map(|(_, keys)| keys).collect()
        };
        assert_eq!(keys(&ui).len(), Key::ALL.len());
        // The field has the keyboard at once; words in any order and case.
        ui.type_text("SALVATAGGIO formatta");
        assert_eq!(keys(&ui), [Key::FormatOnSave]);
        ui.shot("settings-filter");
        ui.find("Formatta al salvataggio");
        assert!(ui.find_all("Tema").is_empty());
        let filter = |ui: &mut Ui, text: &str| {
            ui.send(Message::SettingsUi(Msg::Filter(text.to_owned())));
            keys(ui)
        };
        // The name in the file, a section, a choice, a language.
        assert_eq!(filter(&mut ui, "tab_size"), [Key::TabSize]);
        assert!(filter(&mut ui, "terminale").contains(&Key::Scrollback));
        assert_eq!(filter(&mut ui, "italiano"), [Key::Language]);
        assert_eq!(filter(&mut ui, "typescript"), [Key::FormatOnSave]);
        // The language is only global.
        ui.send(Message::SettingsUi(Msg::Scope(Scope::Project)));
        assert!(filter(&mut ui, "italiano").is_empty());
        ui.find("Nessuna impostazione trovata");
        assert!(filter(&mut ui, "tema").is_empty());
        ui.find("Tema");
        ui.key(Named::Escape, Modifiers::empty());
        assert!(ui.app.settings_ui.is_none());
        // Opened again, it starts from all of them.
        ui.chord(",", MOD);
        assert_eq!(keys(&ui).len(), Key::ALL.len());
    }

    #[test]
    fn the_language_is_written_at_the_top_of_the_file() {
        for text in [crate::settings::example(), "[editor]\ntab_size = 2\n", ""] {
            let set = set_key(text, Key::Language, Some("en".into())).unwrap();
            assert!(keys_in(Some(&set)).contains(&Key::Language));
            let sources = [(PathBuf::from("x"), set.clone())];
            assert_eq!(editor_config::from_sources(&sources).config.language, "en");
            let unset = set_key(&set, Key::Language, None).unwrap();
            assert!(!keys_in(Some(&unset)).contains(&Key::Language));
        }
        // All of them, and the automatic one in use.
        let choices = Key::Language.choices(&Config::default()).unwrap();
        assert_eq!(choices.len(), editor_i18n::LANGUAGES.len() + 1);
        assert!(choices[0].2 && !choices[1].2);
    }

    #[test]
    fn settings_are_chosen_and_written_in_the_project() {
        use iced::keyboard::{Modifiers, key::Named};

        use crate::ui_test::{MOD, TempDir, Ui};
        let dir = TempDir::new("settings-ui");
        let path = dir.write("a.txt", "testo\n");
        let mut ws = editor_core::Workspace::new(&dir.0);
        ws.open(&path).unwrap();
        let mut ui = Ui::new(ws);
        ui.chord(",", MOD);
        assert!(ui.app.settings_ui.is_some());
        ui.shot("settings");
        // Only the project's file: the test must not touch the global one.
        ui.click_on("Progetto");
        // Below, out of the test's screen: the message the click sends.
        ui.send(Message::SettingsUi(Msg::Set(
            Key::Ignored,
            Some("hide".into()),
        )));
        let file = editor_config::project_file(&dir.0);
        // The file starts from the commented example: only lines in effect.
        let has = |start: &str| {
            std::fs::read_to_string(&file)
                .unwrap()
                .lines()
                .any(|l| l.starts_with(start))
        };
        assert!(has("ignored = \"hide\""));
        assert_eq!(ui.app.settings.config.files.ignored, Ignored::Hide);
        assert!(ui.app.sidebar.tree.hides_ignored());
        // A field applies with Enter; a value out of range is not written.
        let set = |ui: &mut Ui, key, text: &str| {
            ui.send(Message::SettingsUi(Msg::Draft(key, text.to_owned())));
            ui.send(Message::SettingsUi(Msg::Submit(key)));
        };
        set(&mut ui, Key::TabSize, "2");
        let errors = &ui.app.settings_ui.as_ref().unwrap().errors;
        assert!(errors.is_empty(), "{errors:?}");
        assert!(has("tab_size = 2"));
        assert_eq!(ui.app.settings.config.editor.tab_size, 2);
        set(&mut ui, Key::TabSize, "0");
        let view = ui.app.settings_ui.as_ref().unwrap();
        assert!(view.errors.contains_key(&Key::TabSize));
        assert!(has("tab_size = 2"));
        set(&mut ui, Key::FontSize, "grande");
        assert!(!has("font_size"));
        // Reset: the key leaves the file.
        ui.send(Message::SettingsUi(Msg::Reset(Key::TabSize)));
        assert!(!has("tab_size"));
        // The editor underneath takes no typing; Esc closes.
        ui.type_text("x");
        assert_eq!(ui.app.doc().rope().to_string(), "testo\n");
        ui.key(Named::Escape, Modifiers::empty());
        assert!(ui.app.settings_ui.is_none());
        ui.type_text("x");
        assert_eq!(ui.app.doc().rope().to_string(), "xtesto\n");
    }

    #[test]
    fn the_popups_of_the_editor_close_under_what_opens_with_the_mouse() {
        use crate::{Cmd, Message, menu, status_bar, ui_test};
        let dir = ui_test::TempDir::new("popup-sotto");
        let mut ws = editor_core::Workspace::new(&dir.0);
        ws.open(dir.write("a.txt", "s\n")).unwrap();
        let mut ui = ui_test::Ui::new(ws);
        ui.app.execute(editor_core::Command::SetCursor {
            pos: 1,
            extend: false,
        });
        for opens in [
            Message::OpenMenu(menu::Which::App),
            Message::Menu(menu::Msg::Pick(Cmd::Settings)),
            Message::Status(status_bar::Msg::Run(Cmd::Omnibar)),
        ] {
            crate::completion::tests::open(&mut ui.app, 0);
            ui.send(Message::Fs(Vec::new()));
            assert!(ui.app.completion.is_some());
            ui.send(opens.clone());
            assert!(ui.app.completion.is_none(), "{opens:?}");
        }
        // A command leaves the dialog: what it does would be hidden behind.
        assert!(ui.app.settings_ui.is_none() && ui.app.omnibar.is_some());
    }

    #[test]
    fn the_dialog_takes_the_keyboard_until_it_closes() {
        use iced::keyboard::{Modifiers, key::Named};

        use crate::ui_test::{MOD, TempDir, Ui};
        let dir = TempDir::new("settings-dialog");
        let path = dir.write("a.txt", "testo\n");
        let mut ws = editor_core::Workspace::new(&dir.0);
        ws.open(&path).unwrap();
        let mut ui = Ui::new(ws);
        // From the tree: its keys must not reach the file behind.
        let row = ui.find("a.txt");
        ui.click(row.center_x(), row.center_y());
        ui.chord(",", MOD);
        ui.shot("settings-dialog");
        assert!(!ui.app.sidebar.focused);
        ui.key(Named::Delete, Modifiers::empty());
        ui.key(Named::Enter, Modifiers::empty());
        ui.type_text("x");
        assert!(path.exists() && ui.app.settings_ui.is_some());
        assert_eq!(ui.app.doc().rope().to_string(), "testo\n");
        // The themes open above; Esc closes only them.
        ui.send(Message::SettingsUi(Msg::Theme));
        assert!(ui.app.omnibar.is_some());
        ui.key(Named::Escape, Modifiers::empty());
        assert!(ui.app.omnibar.is_none() && ui.app.settings_ui.is_some());
        ui.type_text("x");
        assert_eq!(ui.app.doc().rope().to_string(), "testo\n");
        // A click inside stays, one on the veil closes; the editor types again.
        let title = ui.find("Impostazioni");
        ui.click(title.center_x(), title.center_y());
        assert!(ui.app.settings_ui.is_some());
        ui.click(6.0, 300.0);
        assert!(ui.app.settings_ui.is_none());
        ui.type_text("x");
        assert!(ui.app.doc().is_modified());
    }

    #[test]
    fn fields_parse_their_values() {
        assert_eq!(
            Key::FontSize.parse(" 14,5 ").unwrap().unwrap().as_float(),
            Some(14.5)
        );
        assert_eq!(
            Key::TabSize.parse("2").unwrap().unwrap().as_integer(),
            Some(2)
        );
        assert!(Key::TabSize.parse("due").is_err());
        assert!(Key::FontFamily.parse("  ").unwrap().is_none());
        // Every key has either a field or a choice.
        let config = Config::default();
        for key in Key::ALL {
            assert!(
                key.choices(&config).is_some() != key.placeholder().is_some(),
                "{key:?}"
            );
        }
    }
}
