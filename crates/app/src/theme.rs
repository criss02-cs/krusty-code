//! Il tema dell'app, da un tema di `editor-config`: la palette di iced (che
//! colora i widget normali: popup, picker, menu, modale), i colori
//! dell'editor e della sintassi. Un nome non presente in `[syntax]` ricade
//! sul genitore: `function.method` → `function`; senza colore il testo usa
//! quello normale.

use std::collections::BTreeMap;

use editor_config::theme::{
    self as config_theme, Diagnostics, Git, Icons, Rgba, SyntaxStyle, Terminal, Ui,
};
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
    pub icons: Icons,
    pub syntax: SyntaxTheme,
    /// Bumped at every change: the editor's cached layouts carry colors.
    pub generation: u64,
}

pub fn color(c: Rgba) -> Color {
    let [r, g, b, a] = c.0;
    Color::from_rgba8(r, g, b, f32::from(a) / 255.0)
}

/// The color of a syntax style, for the texts of iced.
pub fn from_glyph(c: ct::Color) -> Color {
    Color::from_rgba8(c.r(), c.g(), c.b(), f32::from(c.a()) / 255.0)
}

/// A color a program asked the terminal for.
pub fn from_rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgb8(r, g, b)
}

impl AppTheme {
    pub fn new(theme: &config_theme::Theme, generation: u64) -> Self {
        let ui = theme.ui;
        let d = theme.diagnostics;
        let palette = Palette {
            background: color(ui.background),
            text: color(ui.foreground),
            primary: color(ui.accent),
            success: color(d.success),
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
            icons: theme.icons,
            syntax: SyntaxTheme {
                link: Some(glyph(ui.link)),
                inlay: Some(glyph(ui.muted)),
                ..SyntaxTheme::new(&theme.syntax)
            },
            generation,
        }
    }

    /// The built-in dark theme (also when nothing else can be loaded).
    pub fn dark() -> Self {
        let themes = config_theme::builtin();
        #[expect(clippy::expect_used, reason = "built in: a test loads it")]
        let theme = config_theme::find(&themes, editor_config::DEFAULT_THEME)
            .expect("the built-in theme is valid");
        Self::new(theme, 0)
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
            .map_or_else(|| color(self.ui.foreground), from_glyph)
    }
}

/// Colore di ogni [`Highlight`], risolto una volta sola.
#[derive(Debug, Clone)]
pub struct SyntaxTheme {
    colors: Vec<Option<(ct::Color, bool)>>,
    /// The color of [`LINK`] (Ctrl over a symbol).
    link: Option<ct::Color>,
    /// The color of [`INLAY`].
    inlay: Option<ct::Color>,
}

/// Not a capture: the text under the mouse with Ctrl held that has a
/// definition, colored with the theme's `ui.link`.
pub const LINK: Highlight = Highlight(u16::MAX);
/// Not a capture either: an inlay hint, which is not in the text.
pub const INLAY: Highlight = Highlight(u16::MAX - 1);

fn glyph(Rgba([r, g, b, a]): Rgba) -> ct::Color {
    ct::Color::rgba(r, g, b, a)
}

impl SyntaxTheme {
    pub fn new(syntax: &BTreeMap<String, SyntaxStyle>) -> Self {
        let colors = NAMES.iter().map(|name| resolve(syntax, name)).collect();
        Self {
            colors,
            link: None,
            inlay: None,
        }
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
        if h == INLAY {
            return self.inlay;
        }
        self.style(h).map(|(color, _)| color)
    }

    pub fn italic(&self, h: Highlight) -> bool {
        self.style(h).is_some_and(|(_, italic)| italic)
    }

    fn style(&self, h: Highlight) -> Option<(ct::Color, bool)> {
        self.colors.get(usize::from(h.0)).copied().flatten()
    }
}

/// The color of `name` or of its closest parent, and if it is in italics.
fn resolve(theme: &BTreeMap<String, SyntaxStyle>, name: &str) -> Option<(ct::Color, bool)> {
    let mut name = name;
    loop {
        if let Some(style) = theme.get(name) {
            let Rgba([r, g, b, a]) = style.color;
            return Some((ct::Color::rgba(r, g, b, a), style.italic));
        }
        name = &name[..name.rfind('.')?];
    }
}

/// The name of a theme for the user; in the configuration it is always the same.
pub fn shown_name(name: &str) -> &str {
    if name.eq_ignore_ascii_case("Light") || name.eq_ignore_ascii_case("Chiaro") {
        t!("Light##theme")
    } else {
        name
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
        let comment = Highlight::resolve("comment.documentation").expect("known name");
        assert!(theme.italic(comment));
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

    /// The views take their colors from the theme, by way of this file.
    #[test]
    fn no_color_is_written_by_hand() {
        fn visit(dir: &std::path::Path, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    visit(&path, found);
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                if path.ends_with("src/theme.rs") {
                    continue;
                }
                for (i, line) in text.lines().enumerate() {
                    let by_hand = [
                        "Color::from_",
                        "Color::new(",
                        "Color::BLACK",
                        "Color::WHITE",
                        "color!(",
                        "extended_palette",
                    ];
                    if by_hand.iter().any(|w| line.contains(w)) {
                        found.push(format!("{}:{}", path.display(), i + 1));
                    }
                }
            }
        }
        let mut found = Vec::new();
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        visit(&src, &mut found);
        assert!(found.is_empty(), "colori fuori dal tema: {found:?}");
    }
}
