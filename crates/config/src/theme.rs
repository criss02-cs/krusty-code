//! Temi in TOML: colori dell'interfaccia (`[ui]`), delle capture di
//! tree-sitter (`[syntax]`) e delle gravità delle diagnostiche
//! (`[diagnostics]`), i colori del terminale (`[terminal]`) e di git
//! (`[git]`), delle icone dei file (`[icons]`). Quattro temi integrati; quelli dell'utente stanno nella cartella `themes` della configurazione e possono partire da un altro
//! (`inherits`, di default "Carapace"): le chiavi mancanti vengono da lì.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer};

use crate::ConfigError;

/// A color: `#rrggbb` or `#rrggbbaa`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba(pub [u8; 4]);

impl Rgba {
    pub fn parse(text: &str) -> Option<Self> {
        let hex = text.strip_prefix('#')?;
        if !matches!(hex.len(), 6 | 8) || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        let alpha = if hex.len() == 8 { byte(6)? } else { 255 };
        Some(Self([byte(0)?, byte(2)?, byte(4)?, alpha]))
    }
}

impl fmt::Display for Rgba {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [r, g, b, a] = self.0;
        write!(f, "#{r:02x}{g:02x}{b:02x}")?;
        if a != 255 {
            write!(f, "{a:02x}")?;
        }
        Ok(())
    }
}

impl<'de> Deserialize<'de> for Rgba {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        Self::parse(&text).ok_or_else(|| {
            serde::de::Error::custom(tf!(
                "invalid color \"{text}\": expected #rrggbb or #rrggbbaa",
                text
            ))
        })
    }
}

/// A struct of colors and its partial twin (every field optional, as in a
/// file), from one list of fields.
macro_rules! colors {
    ($(#[$doc:meta])* $name:ident, $partial:ident {
        $($(#[$fdoc:meta])* $field:ident),* $(,)?
    } $(, no longer used: $($old:ident),*)?) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct $name {
            $($(#[$fdoc])* pub $field: Rgba,)*
        }

        #[derive(Debug, Clone, Default, Deserialize)]
        #[serde(default, deny_unknown_fields)]
        struct $partial {
            $($field: Option<Rgba>,)*
            $($($old: Option<Rgba>,)*)?
        }

        impl $partial {
            /// The fields set here, the others from `base`.
            fn over(&self, base: &$name) -> $name {
                $name { $($field: self.$field.unwrap_or(base.$field),)* }
            }

            /// All fields, or the first missing one.
            fn complete(&self) -> Result<$name, &'static str> {
                Ok($name { $($field: self.$field.ok_or(stringify!($field))?,)* })
            }

            $(/// Keys of older themes: accepted, without effect.
            fn unused(&self) -> Vec<&'static str> {
                let mut found = Vec::new();
                $(if self.$old.is_some() {
                    found.push(stringify!($old));
                })*
                found
            })?
        }
    };
}

colors! {
    /// Colors of the interface.
    Ui, PartialUi {
        /// Behind everything: what shows between the panes.
        window,
        /// The editor's pane.
        background,
        /// The other panes (sidebar, terminal).
        panel,
        /// What floats: popups, omnibar, menus, dialogs.
        popup,
        /// The active tab or segment.
        tab_active,
        /// Over the surface below, under the mouse.
        row_hover,
        row_selected,
        border,
        pane_border,
        popup_border,
        /// Over the whole window, under the omnibar and the dialogs.
        scrim,
        shadow,
        /// Normal text.
        foreground,
        /// Text of lists and buttons.
        secondary,
        /// Details, hints, inactive tabs.
        muted,
        /// Decorative: the `/` of the breadcrumb.
        separator,
        /// Solid, under `on_accent`.
        accent,
        /// Text, icons and the focus ring.
        accent_bright,
        /// Never under text (contrast).
        accent_deep,
        /// Background of what is active.
        accent_veil,
        /// Halo of the omnibar.
        accent_glow,
        on_accent,
        line_number,
        line_number_active,
        current_line,
        selection,
        search_match,
        /// Behind the occurrences of the symbol at the cursor.
        occurrence,
        cursor,
        bracket,
        /// Text under the mouse with Ctrl held that has a definition.
        link,
    }, no longer used: tab_bar, tab_inactive, status_bar, status_bar_foreground, gutter
}

colors! {
    /// Colors of the diagnostics by severity (squiggles, gutter, popups).
    Diagnostics, PartialDiagnostics { error, warning, info, hint, success }
}

colors! {
    /// Colors of what changed since the last commit (gutter, files, tabs).
    Git, PartialGit {
        added, modified, removed, conflict,
        /// Files of `.gitignore` in the tree.
        ignored,
    }
}

colors! {
    /// Colors of the icons of the files, by hue: which file has which is
    /// decided by the app.
    Icons, PartialIcons {
        white, grey, blue, green, yellow, orange, red, pink, purple,
    }
}

colors! {
    /// Colors of the terminal: the 16 of the ANSI palette are in order.
    Terminal, PartialTerminal {
        background, foreground, cursor, selection,
        black, red, green, yellow, blue, magenta, cyan, white,
        bright_black, bright_red, bright_green, bright_yellow,
        bright_blue, bright_magenta, bright_cyan, bright_white,
    }
}

impl Terminal {
    pub fn ansi(&self) -> [Rgba; 16] {
        [
            self.black,
            self.red,
            self.green,
            self.yellow,
            self.blue,
            self.magenta,
            self.cyan,
            self.white,
            self.bright_black,
            self.bright_red,
            self.bright_green,
            self.bright_yellow,
            self.bright_blue,
            self.bright_magenta,
            self.bright_cyan,
            self.bright_white,
        ]
    }
}

/// How a capture is drawn: in a file, a color or `{ color, italic }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(from = "StyleFile")]
pub struct SyntaxStyle {
    pub color: Rgba,
    pub italic: bool,
}

#[derive(Deserialize)]
#[serde(
    untagged,
    expecting = "expected a color or { color = \"#rrggbb\", italic = true }"
)]
enum StyleFile {
    Color(Rgba),
    Full {
        color: Rgba,
        #[serde(default)]
        italic: bool,
    },
}

impl From<StyleFile> for SyntaxStyle {
    fn from(file: StyleFile) -> Self {
        let (color, italic) = match file {
            StyleFile::Color(color) => (color, false),
            StyleFile::Full { color, italic } => (color, italic),
        };
        Self { color, italic }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    pub name: String,
    pub ui: Ui,
    /// Capture name → style; a missing name falls back to its parent
    /// (`function.method` → `function`).
    pub syntax: BTreeMap<String, SyntaxStyle>,
    pub diagnostics: Diagnostics,
    pub terminal: Terminal,
    pub git: Git,
    pub icons: Icons,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ThemeFile {
    name: Option<String>,
    inherits: Option<String>,
    ui: PartialUi,
    syntax: BTreeMap<String, SyntaxStyle>,
    diagnostics: PartialDiagnostics,
    terminal: PartialTerminal,
    git: PartialGit,
    icons: PartialIcons,
}

const DARK: &str = include_str!("../themes/carapace.toml");
const LIGHT: &str = include_str!("../themes/light.toml");
const VSCODE: &str = include_str!("../themes/vscode.toml");
const VISUAL_STUDIO: &str = include_str!("../themes/visualstudio.toml");

/// The built-in themes (complete: every color is set).
pub fn builtin() -> Vec<Theme> {
    [DARK, LIGHT, VSCODE, VISUAL_STUDIO]
        .iter()
        .filter_map(|text| match parse_complete(text) {
            Ok(theme) => Some(theme),
            Err(e) => {
                // A test makes sure this never happens.
                tracing::error!("tema integrato non valido: {e}");
                None
            }
        })
        .collect()
}

fn parse_complete(text: &str) -> Result<Theme, String> {
    let file: ThemeFile = toml::from_str(text).map_err(|e| e.message().to_owned())?;
    Ok(Theme {
        name: file.name.ok_or(t!("missing name"))?,
        ui: file.ui.complete().map_err(|f| tf!("missing ui.{f}", f))?,
        diagnostics: file
            .diagnostics
            .complete()
            .map_err(|f| tf!("missing diagnostics.{f}", f))?,
        terminal: file
            .terminal
            .complete()
            .map_err(|f| tf!("missing terminal.{f}", f))?,
        git: file.git.complete().map_err(|f| tf!("missing git.{f}", f))?,
        icons: file
            .icons
            .complete()
            .map_err(|f| tf!("missing icons.{f}", f))?,
        syntax: file.syntax,
    })
}

/// A user's theme from its file; `themes` are those it may inherit from.
pub fn parse(path: &Path, text: &str, themes: &[Theme]) -> Result<Theme, ConfigError> {
    let file: ThemeFile = toml::from_str(text).map_err(|e| ConfigError::toml(path, text, &e))?;
    let error = |message: String| ConfigError {
        path: path.to_path_buf(),
        line: None,
        column: None,
        snippet: None,
        message,
    };
    let base_name = file.inherits.as_deref().unwrap_or(crate::DEFAULT_THEME);
    let base = find(themes, base_name)
        .ok_or_else(|| error(tf!("inherits: unknown theme \"{base_name}\"", base_name)))?;
    let name = match file.name {
        Some(name) => name,
        None => path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .ok_or_else(|| error(t!("missing name").to_owned()))?,
    };
    let unused = file.ui.unused();
    if !unused.is_empty() {
        tracing::warn!(
            "tema {}: chiavi di [ui] non più usate: {}",
            path.display(),
            unused.join(", ")
        );
    }
    let mut syntax = base.syntax.clone();
    syntax.extend(file.syntax);
    Ok(Theme {
        name,
        ui: file.ui.over(&base.ui),
        syntax,
        diagnostics: file.diagnostics.over(&base.diagnostics),
        terminal: file.terminal.over(&base.terminal),
        git: file.git.over(&base.git),
        icons: file.icons.over(&base.icons),
    })
}

/// The old names of the built-in themes, still valid in configurations.
const OLD_NAMES: [(&str, &str); 2] = [("Scuro", crate::DEFAULT_THEME), ("Chiaro", "Light")];

/// The theme named `name`, case ignored.
pub fn find<'a>(themes: &'a [Theme], name: &str) -> Option<&'a Theme> {
    let named = |name: &str| themes.iter().find(|t| t.name.eq_ignore_ascii_case(name));
    named(name).or_else(|| {
        let (_, new) = OLD_NAMES
            .iter()
            .find(|(old, _)| name.eq_ignore_ascii_case(old))?;
        named(new)
    })
}

/// The folder of the user's themes.
pub fn user_dir() -> Option<PathBuf> {
    crate::global_dir().map(|d| d.join("themes"))
}

/// The built-in themes, then the `*.toml` of `dir` in name order (a theme
/// may inherit from those before it). A user's theme with the name of a
/// built-in replaces it.
pub fn load_all(dir: Option<&Path>) -> (Vec<Theme>, Vec<ConfigError>) {
    let mut themes = builtin();
    let mut errors = Vec::new();
    let mut files: Vec<PathBuf> = dir
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .collect();
    files.sort();
    for path in files {
        let theme = std::fs::read_to_string(&path)
            .map_err(|e| ConfigError::io(&path, &e))
            .and_then(|text| parse(&path, &text, &themes));
        match theme {
            Ok(theme) => {
                themes.retain(|t| !t.name.eq_ignore_ascii_case(&theme.name));
                themes.push(theme);
            }
            Err(e) => errors.push(e),
        }
    }
    (themes, errors)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_themes_are_complete() {
        parse_complete(DARK).unwrap();
        parse_complete(LIGHT).unwrap();
        parse_complete(VSCODE).unwrap();
        parse_complete(VISUAL_STUDIO).unwrap();
        let themes = builtin();
        assert_eq!(themes.len(), 4);
        assert!(find(&themes, "carapace").is_some());
        // The name before the restyling.
        assert_eq!(find(&themes, "scuro"), find(&themes, "Carapace"));
        assert!(find(&themes, "Chiaro").is_some());
        assert!(find(&themes, "vs code").is_some());
        assert!(find(&themes, "visual studio 2026").is_some());
    }

    #[test]
    fn colors() {
        assert_eq!(Rgba::parse("#ff8000"), Some(Rgba([255, 128, 0, 255])));
        assert_eq!(Rgba::parse("#ff800080"), Some(Rgba([255, 128, 0, 128])));
        assert_eq!(Rgba::parse("ff8000"), None);
        assert_eq!(Rgba::parse("#ff80"), None);
        assert_eq!(Rgba::parse("#gg8000"), None);
        assert_eq!(Rgba([1, 2, 3, 255]).to_string(), "#010203");
    }

    #[test]
    fn user_themes_inherit() {
        let themes = builtin();
        let text = "name = \"Mio\"\ninherits = \"Chiaro\"\n[ui]\ncursor = \"#ff0000\"\n[syntax]\nkeyword = \"#00ff00\"\n";
        let theme = parse(Path::new("mio.toml"), text, &themes).unwrap();
        let light = find(&themes, "Chiaro").unwrap();
        assert_eq!(theme.name, "Mio");
        assert_eq!(theme.ui.cursor, Rgba([255, 0, 0, 255]));
        assert_eq!(theme.ui.background, light.ui.background);
        assert_eq!(theme.syntax["keyword"].color, Rgba([0, 255, 0, 255]));
        assert_eq!(theme.syntax["string"], light.syntax["string"]);
        // No name: the file's; no inherits: the dark theme.
        let theme = parse(Path::new("x/blu.toml"), "", &themes).unwrap();
        assert_eq!(theme.name, "blu");
        assert_eq!(theme.ui, find(&themes, "Scuro").unwrap().ui);
    }

    #[test]
    fn syntax_styles_and_keys_of_old_themes() {
        let themes = builtin();
        let text = "[ui]\nstatus_bar = \"#000000\"\n[syntax]\nstring = { color = \"#010203\", italic = true }\n";
        let theme = parse(Path::new("t.toml"), text, &themes).unwrap();
        let style = theme.syntax["string"];
        assert_eq!((style.color, style.italic), (Rgba([1, 2, 3, 255]), true));
        assert!(theme.syntax["comment"].italic);
        assert!(parse(Path::new("t.toml"), "[syntax]\nstring = 3\n", &themes).is_err());
    }

    /// Contrast of `text` on `surfaces`, painted one over the other.
    fn contrast(text: Rgba, surfaces: &[Rgba]) -> f64 {
        let over = |below: [f64; 3], c: Rgba| {
            let a = f64::from(c.0[3]) / 255.0;
            std::array::from_fn(|i| f64::from(c.0[i]) / 255.0 * a + below[i] * (1.0 - a))
        };
        let luminance = |c: [f64; 3]| {
            let [r, g, b] = c.map(|v| {
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            });
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        let below = surfaces.iter().fold([0.0; 3], |b, c| over(b, *c));
        let (a, b) = (luminance(over(below, text)), luminance(below));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn text_is_readable() {
        for t in builtin() {
            let ui = t.ui;
            let check = |what: &str, text: Rgba, surfaces: &[Rgba]| {
                let c = contrast(text, surfaces);
                assert!(c >= 4.5, "{}: {what} {text} {c:.2}", t.name);
            };
            for below in [
                ui.window,
                ui.background,
                ui.popup,
                ui.tab_active,
                ui.row_selected,
            ] {
                for text in [ui.foreground, ui.secondary, ui.muted, ui.accent_bright] {
                    check("testo", text, &[below]);
                }
            }
            check("velo", ui.accent_bright, &[ui.panel, ui.accent_veil]);
            check("velo", ui.foreground, &[ui.panel, ui.accent_veil]);
            check("accento", ui.on_accent, &[ui.accent]);
            check("gutter", ui.line_number, &[ui.background, ui.current_line]);
            let d = t.diagnostics;
            for text in [d.error, d.warning, d.info, d.hint, d.success] {
                check("stato", text, &[ui.window]);
                check("stato", text, &[ui.background, ui.current_line]);
                check("stato", text, &[ui.popup]);
            }
            check("ignorati", t.git.ignored, &[ui.panel]);
            for (name, style) in &t.syntax {
                check(name, style.color, &[ui.background, ui.current_line]);
                check(name, style.color, &[ui.popup]);
            }
        }
    }

    #[test]
    fn theme_errors_are_clear() {
        let themes = builtin();
        let e = parse(Path::new("t.toml"), "[ui]\ncursor = \"rosso\"\n", &themes).unwrap_err();
        assert_eq!(e.line, Some(2));
        assert!(e.message.contains("colore non valido \"rosso\""), "{e}");
        let e = parse(
            Path::new("t.toml"),
            "[ui]\ncursore = \"#ffffff\"\n",
            &themes,
        )
        .unwrap_err();
        assert!(e.message.contains("cursore"), "{e}");
        let e = parse(Path::new("t.toml"), "inherits = \"Boh\"\n", &themes).unwrap_err();
        assert!(e.message.contains("\"Boh\" sconosciuto"), "{e}");
    }

    #[test]
    fn user_dir_themes_load_in_order() {
        let dir = std::env::temp_dir().join(format!("editor-themes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("a.toml"),
            "name = \"A\"\n[ui]\ncursor = \"#123456\"\n",
        )
        .unwrap();
        std::fs::write(dir.join("b.toml"), "name = \"B\"\ninherits = \"A\"\n").unwrap();
        std::fs::write(dir.join("c.toml"), "[ui]\nx = 1\n").unwrap();
        std::fs::write(
            dir.join("Scuro.toml"),
            "name = \"Scuro\"\n[ui]\ncursor = \"#000001\"\n",
        )
        .unwrap();
        let (themes, errors) = load_all(Some(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].path.file_name().unwrap(), "c.toml");
        let b = find(&themes, "B").unwrap();
        assert_eq!(b.ui.cursor, Rgba([0x12, 0x34, 0x56, 255]));
        // Same name as a built-in: replaced (and inherits from the original).
        assert_eq!(
            find(&themes, "Scuro").unwrap().ui.cursor,
            Rgba([0, 0, 1, 255])
        );
        assert_eq!(themes.iter().filter(|t| t.name == "Scuro").count(), 1);
    }
}
