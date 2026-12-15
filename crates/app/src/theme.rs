//! Il tema dell'app, da un tema di `editor-config`: la palette di iced (che
//! colora i widget normali: popup, picker, menu, modale), i colori
//! dell'editor e della sintassi. Un nome non presente in `[syntax]` ricade
//! sul genitore: `function.method` → `function`; senza colore il testo usa
//! quello normale.

use std::collections::BTreeMap;

use editor_config::theme::{self as config_theme, Diagnostics, Git, Rgba, Terminal, Ui};
use editor_syntax::{Highlight, NAMES};
use iced::advanced::graphics::text::cosmic_text as ct;
use iced::theme::{Palette, palette};
use iced::{Color, Theme};

use crate::diagnostics::Severity;

/// The theme in use.
#[derive(Debug, Clone)]
pub struct AppTheme {
    /// For iced's widgets.
    pub iced: Theme,
    pub ui: Ui,
    pub diagnostics: Diagnostics,
    pub terminal: Terminal,
    pub git: Git,
    pub syntax: SyntaxTheme,
    /// Bumped at every change: the editor's cached layouts carry colors.
    pub generation: u64,
}

pub fn color(c: Rgba) -> Color {
    let [r, g, b, a] = c.0;
    Color::from_rgba8(r, g, b, f32::from(a) / 255.0)
}

impl AppTheme {
    pub fn new(theme: &config_theme::Theme, generation: u64) -> Self {
        let ui = theme.ui;
        let d = theme.diagnostics;
        let palette = Palette {
            background: color(ui.background),
            text: color(ui.foreground),
            primary: color(ui.accent),
            success: color(d.info),
            warning: color(d.warning),
            danger: color(d.error),
        };
        // iced derives the shades from the palette; the ones our views use
        // come from the theme instead.
        let iced = Theme::custom_with_fn(theme.name.clone(), palette, move |p| {
            let mut extended = palette::Extended::generate(p);
            let text = color(ui.foreground);
            extended.background.weak = palette::Pair::new(color(ui.popup), text);
            extended.background.weakest = palette::Pair::new(color(ui.panel), text);
            extended.background.strong = palette::Pair::new(color(ui.border), text);
            extended
        });
        Self {
            iced,
            ui,
            diagnostics: d,
            terminal: theme.terminal,
            git: theme.git,
            syntax: SyntaxTheme {
                link: {
                    let Rgba([r, g, b, a]) = ui.link;
                    Some(ct::Color::rgba(r, g, b, a))
                },
                ..SyntaxTheme::new(&theme.syntax)
            },
            generation,
        }
    }

    /// The built-in dark theme (also when nothing else can be loaded).
    pub fn dark() -> Self {
        let themes = config_theme::builtin();
        match config_theme::find(&themes, editor_config::DEFAULT_THEME) {
            Some(theme) => Self::new(theme, 0),
            None => Self::new(&fallback(), 0),
        }
    }

    pub fn severity(&self, severity: Severity) -> Color {
        let d = &self.diagnostics;
        color(match severity {
            Severity::Error => d.error,
            Severity::Warning => d.warning,
            Severity::Info => d.info,
            Severity::Hint => d.hint,
        })
    }

    /// A syntax color as an iced color (lists, popups).
    pub fn syntax_color(&self, name: &str) -> Color {
        Highlight::resolve(name)
            .and_then(|h| self.syntax.color(h))
            .map_or_else(
                || color(self.ui.foreground),
                |c| Color::from_rgba8(c.r(), c.g(), c.b(), f32::from(c.a()) / 255.0),
            )
    }
}

/// Never used in practice: a test checks the built-in themes.
fn fallback() -> config_theme::Theme {
    let gray = Rgba([128, 128, 128, 255]);
    let ui = Ui {
        background: Rgba([30, 30, 30, 255]),
        foreground: Rgba([220, 220, 220, 255]),
        muted: gray,
        accent: gray,
        popup: gray,
        panel: gray,
        border: gray,
        tab_bar: gray,
        tab_active: gray,
        tab_inactive: gray,
        status_bar: gray,
        status_bar_foreground: Rgba([220, 220, 220, 255]),
        gutter: gray,
        line_number: gray,
        line_number_active: gray,
        current_line: gray,
        selection: gray,
        search_match: gray,
        cursor: gray,
        bracket: gray,
        link: gray,
    };
    config_theme::Theme {
        name: editor_config::DEFAULT_THEME.to_owned(),
        ui,
        syntax: BTreeMap::new(),
        diagnostics: Diagnostics {
            error: gray,
            warning: gray,
            info: gray,
            hint: gray,
        },
        git: Git {
            added: gray,
            modified: gray,
            removed: gray,
            conflict: gray,
        },
        terminal: Terminal {
            background: ui.background,
            foreground: ui.foreground,
            cursor: gray,
            selection: gray,
            black: gray,
            red: gray,
            green: gray,
            yellow: gray,
            blue: gray,
            magenta: gray,
            cyan: gray,
            white: gray,
            bright_black: gray,
            bright_red: gray,
            bright_green: gray,
            bright_yellow: gray,
            bright_blue: gray,
            bright_magenta: gray,
            bright_cyan: gray,
            bright_white: gray,
        },
    }
}

/// Colore di ogni [`Highlight`], risolto una volta sola.
#[derive(Debug, Clone)]
pub struct SyntaxTheme {
    colors: Vec<Option<ct::Color>>,
    /// The color of [`LINK`] (Ctrl over a symbol).
    link: Option<ct::Color>,
}

/// Not a capture: the text under the mouse with Ctrl held that has a
/// definition, colored with the theme's `ui.link`.
pub const LINK: Highlight = Highlight(u16::MAX);

impl SyntaxTheme {
    pub fn new(syntax: &BTreeMap<String, Rgba>) -> Self {
        let colors = NAMES.iter().map(|name| resolve(syntax, name)).collect();
        Self { colors, link: None }
    }

    /// The built-in dark theme's (tests, previews).
    #[cfg(test)]
    pub fn dark() -> Self {
        AppTheme::dark().syntax
    }

    pub fn color(&self, h: Highlight) -> Option<ct::Color> {
        if h == LINK {
            return self.link;
        }
        self.colors.get(usize::from(h.0)).copied().flatten()
    }
}

/// The color of `name` or of its closest parent.
fn resolve(theme: &BTreeMap<String, Rgba>, name: &str) -> Option<ct::Color> {
    let mut name = name;
    loop {
        if let Some(Rgba([r, g, b, a])) = theme.get(name) {
            return Some(ct::Color::rgba(*r, *g, *b, *a));
        }
        name = &name[..name.rfind('.')?];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_to_parent() {
        let theme = SyntaxTheme::dark();
        let color = |name| theme.color(Highlight::resolve(name).expect("known name"));
        assert_eq!(color("function.method"), color("function"));
        assert_eq!(color("type.builtin"), color("type"));
        assert_ne!(color("function.macro"), color("function"));
        assert!(color("keyword").is_some());
        // Plain variables keep the normal text color.
        assert_eq!(color("variable"), None);
    }

    #[test]
    fn the_palette_follows_the_theme() {
        let themes = config_theme::builtin();
        let light = AppTheme::new(config_theme::find(&themes, "Chiaro").unwrap(), 1);
        let p = light.iced.extended_palette();
        assert!(!p.is_dark);
        assert_eq!(p.background.base.color, color(light.ui.background));
        assert_eq!(p.background.weak.color, color(light.ui.popup));
        assert!(AppTheme::dark().iced.extended_palette().is_dark);
    }
}
