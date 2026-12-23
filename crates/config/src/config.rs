//! Le impostazioni, tipizzate e con i valori di default. Ogni campo è
//! facoltativo nel file; un campo sconosciuto è un errore (un nome scritto
//! male non deve passare inosservato).

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer};

use crate::keys::Bindings;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Name of the theme (built-in or in the themes folder).
    pub theme: String,
    /// A code of `editor_i18n::LANGUAGES`, or `auto`: that of the installer or of
    /// the system. Only of the global file.
    pub language: String,
    pub editor: Editor,
    /// By language: the key is the language's name, case ignored
    /// (`rust`, `typescript`, `tsx`...).
    pub languages: BTreeMap<String, Language>,
    /// What the language servers receive, by server name.
    pub lsp: BTreeMap<String, Server>,
    /// What can be debugged, by the name shown.
    pub debug: BTreeMap<String, Debug>,
    /// The programs of the debug adapters, by adapter name.
    pub dap: BTreeMap<String, Lsp>,
    pub files: Files,
    pub terminal: Terminal,
    pub log: Log,
    pub git: Git,
    /// Only of the global file: a project has no say in it.
    pub updates: Updates,
    /// Command id → shortcuts, replacing the command's defaults.
    pub keys: BTreeMap<String, Bindings>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            theme: DEFAULT_THEME.to_owned(),
            language: AUTO_LANGUAGE.to_owned(),
            editor: Editor::default(),
            languages: BTreeMap::new(),
            lsp: BTreeMap::new(),
            debug: BTreeMap::new(),
            dap: BTreeMap::new(),
            files: Files::default(),
            terminal: Terminal::default(),
            log: Log::default(),
            git: Git::default(),
            updates: Updates::default(),
            keys: BTreeMap::new(),
        }
    }
}

pub const DEFAULT_THEME: &str = "Carapace";
pub const AUTO_LANGUAGE: &str = "auto";

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Editor {
    /// None: JetBrains Mono, included in the app.
    pub font_family: Option<String>,
    #[serde(deserialize_with = "font_size")]
    pub font_size: f32,
    /// None: in proportion to the size (22 for 13.5).
    #[serde(deserialize_with = "line_height")]
    pub line_height: Option<f32>,
    /// The message of a diagnostic at the end of its line.
    pub inline_diagnostics: bool,
    /// Types and names of parameters the server adds between the text.
    pub inlay_hints: bool,
    /// A mark in the gutter where the server has fixes or refactorings.
    pub lightbulb: bool,
    /// The other occurrences of the symbol under the cursor are highlighted.
    pub occurrences: bool,
    /// Who changed the line of the cursor last, in the status bar.
    pub blame: bool,
    /// Names colored by what they are for the server.
    pub semantic_tokens: bool,
    #[serde(deserialize_with = "tab_size")]
    pub tab_size: u32,
    pub insert_spaces: bool,
    /// The indentation of the text wins over `tab_size`/`insert_spaces`
    /// (`.editorconfig` wins over both).
    pub detect_indentation: bool,
    /// Typing an opening bracket or quote also inserts the closing one.
    pub auto_close_brackets: bool,
    /// Pasted lines take the indentation of the place they go to.
    pub indent_on_paste: bool,
    /// None: each language's default (on for Rust).
    pub format_on_save: Option<bool>,
    /// The fixes the server is sure about (`source.fixAll`).
    pub fix_on_save: bool,
    pub organize_imports_on_save: bool,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            font_family: None,
            font_size: 13.5,
            line_height: None,
            inline_diagnostics: true,
            inlay_hints: true,
            lightbulb: true,
            occurrences: true,
            blame: true,
            semantic_tokens: true,
            tab_size: 4,
            insert_spaces: true,
            detect_indentation: true,
            auto_close_brackets: true,
            indent_on_paste: true,
            format_on_save: None,
            fix_on_save: false,
            organize_imports_on_save: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Language {
    #[serde(deserialize_with = "opt_tab_size")]
    pub tab_size: Option<u32>,
    pub insert_spaces: Option<bool>,
    pub format_on_save: Option<bool>,
    pub fix_on_save: Option<bool>,
    pub organize_imports_on_save: Option<bool>,
    pub lsp: Option<Lsp>,
}

/// The language server of a language.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lsp {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
}

/// A program to debug.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Debug {
    /// None: the one for what `cargo` builds or for `program`.
    pub adapter: Option<String>,
    /// The arguments of cargo that build the program (`["build", "--bin", "x"]`).
    pub cargo: Option<Vec<String>>,
    /// The same for `dotnet` (`["build", "src/App/App.csproj"]`).
    pub dotnet: Option<Vec<String>>,
    /// Without `cargo` and `dotnet`: relative to the project; `${file}` is the active file.
    pub program: Option<String>,
    pub args: Vec<String>,
    /// Relative to the project, which is the default.
    pub cwd: Option<String>,
    pub env: BTreeMap<String, String>,
    /// To a program already running, which `options` says how to find.
    pub attach: bool,
    /// Other arguments for the adapter, as in the `launch.json` of VS Code.
    pub options: toml::Table,
}

/// The settings of a language server, whatever they are: only the server
/// knows them.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Server {
    /// By section, as in the settings of VS Code
    /// (`settings.rust-analyzer.check.command`).
    pub settings: toml::Table,
    /// `initializationOptions`: read by the server only when it starts.
    pub init_options: Option<toml::Table>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Files {
    pub ignored: Ignored,
    /// `package-lock.json` under `package.json`, and the like.
    pub nest: bool,
}

impl Default for Files {
    fn default() -> Self {
        Self {
            ignored: Ignored::default(),
            nest: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Git {
    /// Minutes between a `git fetch` and the next; 0: only when asked.
    pub fetch_every: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Updates {
    pub mode: UpdateMode,
}

/// What to do about new versions of the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateMode {
    /// Downloads them, and installs them at the next start.
    #[default]
    Auto,
    /// Only tells.
    Notify,
    Off,
}

/// How the file tree shows files ignored by `.gitignore`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Ignored {
    /// In gray.
    #[default]
    Dim,
    Hide,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Terminal {
    /// None: the shell of the system (PowerShell on Windows).
    pub shell: Option<String>,
    pub args: Vec<String>,
    #[serde(deserialize_with = "scrollback")]
    pub scrollback: usize,
    /// Ids of the commands whose shortcuts work in the terminal too,
    /// instead of going to the shell.
    pub app_keys: Vec<String>,
    /// Asks before closing a terminal where a program is running.
    pub confirm_close: bool,
}

const APP_KEYS: &[&str] = &[
    "terminal.toggle",
    "omnibar.open",
    "file.quick_open",
    "palette.open",
    "settings.open",
];

impl Default for Terminal {
    fn default() -> Self {
        Self {
            shell: None,
            args: Vec::new(),
            scrollback: 10_000,
            app_keys: APP_KEYS.iter().map(ToString::to_string).collect(),
            confirm_close: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Log {
    pub level: LogLevel,
    /// Every message exchanged with the language servers, in their log.
    pub lsp_messages: bool,
}

/// From the least to the most talkative.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Off,
    Error,
    Warn,
    #[default]
    Info,
    Debug,
    Trace,
}

/// Languages formatted on save when nothing says otherwise.
const FORMAT_ON_SAVE: &[&str] = &["rust"];

impl Config {
    /// The settings of `language` (a name of `editor-syntax`, any case).
    /// The table of `language` in `[languages]`: case is ignored, and `#`
    /// may be written `sharp` (`[languages.csharp]` for C#).
    pub fn language(&self, language: &str) -> Option<&Language> {
        let key = |s: &str| s.to_ascii_lowercase().replace('#', "sharp");
        let language = key(language);
        self.languages
            .iter()
            .find(|(name, _)| key(name) == language)
            .map(|(_, l)| l)
    }

    /// The language's setting, then the editor's, then the default.
    pub fn format_on_save(&self, language: &str) -> bool {
        self.language(language)
            .and_then(|l| l.format_on_save)
            .or(self.editor.format_on_save)
            .unwrap_or_else(|| {
                FORMAT_ON_SAVE
                    .iter()
                    .any(|l| l.eq_ignore_ascii_case(language))
            })
    }

    pub fn fix_on_save(&self, language: &str) -> bool {
        self.language(language)
            .and_then(|l| l.fix_on_save)
            .unwrap_or(self.editor.fix_on_save)
    }

    pub fn organize_imports_on_save(&self, language: &str) -> bool {
        self.language(language)
            .and_then(|l| l.organize_imports_on_save)
            .unwrap_or(self.editor.organize_imports_on_save)
    }

    /// `(tab size, spaces)` for `language` (None: no language).
    pub fn indent(&self, language: Option<&str>) -> (u32, bool) {
        let lang = language.and_then(|l| self.language(l));
        (
            lang.and_then(|l| l.tab_size)
                .unwrap_or(self.editor.tab_size),
            lang.and_then(|l| l.insert_spaces)
                .unwrap_or(self.editor.insert_spaces),
        )
    }
}

fn font_size<'de, D: Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    let size = f32::deserialize(d)?;
    if (6.0..=72.0).contains(&size) {
        Ok(size)
    } else {
        Err(serde::de::Error::custom(tf!(
            "font_size must be between 6 and 72, not {size}",
            size
        )))
    }
}

fn line_height<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f32>, D::Error> {
    let height = f32::deserialize(d)?;
    if (8.0..=144.0).contains(&height) {
        Ok(Some(height))
    } else {
        Err(serde::de::Error::custom(tf!(
            "line_height must be between 8 and 144, not {height}",
            height
        )))
    }
}

fn scrollback<'de, D: Deserializer<'de>>(d: D) -> Result<usize, D::Error> {
    let lines = usize::deserialize(d)?;
    if lines <= 100_000 {
        Ok(lines)
    } else {
        Err(serde::de::Error::custom(tf!(
            "scrollback must be at most 100000, not {lines}",
            lines
        )))
    }
}

fn tab_size<'de, D: Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    let size = u32::deserialize(d)?;
    if (1..=16).contains(&size) {
        Ok(size)
    } else {
        Err(serde::de::Error::custom(tf!(
            "tab_size must be between 1 and 16, not {size}",
            size
        )))
    }
}

fn opt_tab_size<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    tab_size(d).map(Some)
}
