//! Tema scuro di default per la sintassi (i temi configurabili arriveranno nel
//! M5). Un nome non presente ricade sul genitore: `function.method` →
//! `function`; senza colore il testo usa quello normale.

use editor_syntax::{Highlight, NAMES};
use iced::advanced::graphics::text::cosmic_text as ct;

/// Colori per nome di capture, ispirati a One Dark.
const DARK: &[(&str, u32)] = &[
    ("attribute", 0xd7ba7d),
    ("boolean", 0xd19a66),
    ("comment", 0x7f848e),
    ("comment.documentation", 0x8b95a7),
    ("constant", 0xd19a66),
    ("constructor", 0xe5c07b),
    ("escape", 0x56b6c2),
    ("function", 0x61afef),
    ("function.macro", 0x56b6c2),
    ("keyword", 0xc678dd),
    ("label", 0xe06c75),
    ("number", 0xd19a66),
    ("operator", 0x56b6c2),
    ("property", 0xe06c75),
    ("punctuation", 0x9da5b4),
    ("punctuation.special", 0x56b6c2),
    ("string", 0x98c379),
    ("string.escape", 0x56b6c2),
    ("string.special.key", 0xe06c75),
    ("tag", 0xe06c75),
    ("text.literal", 0x98c379),
    ("text.reference", 0x61afef),
    ("text.title", 0xe06c75),
    ("text.uri", 0x61afef),
    ("type", 0xe5c07b),
    ("variable.builtin", 0xe06c75),
    ("variable.parameter", 0xd7a0a6),
];

/// Colore di ogni [`Highlight`], risolto una volta sola.
#[derive(Debug, Clone)]
pub struct SyntaxTheme {
    colors: Vec<Option<ct::Color>>,
}

impl SyntaxTheme {
    pub fn dark() -> Self {
        let colors = NAMES.iter().map(|name| resolve(DARK, name)).collect();
        Self { colors }
    }

    pub fn color(&self, h: Highlight) -> Option<ct::Color> {
        self.colors.get(usize::from(h.0)).copied().flatten()
    }
}

/// The color of `name` or of its closest parent.
fn resolve(theme: &[(&str, u32)], name: &str) -> Option<ct::Color> {
    let mut name = name;
    loop {
        if let Some(&(_, rgb)) = theme.iter().find(|(n, _)| *n == name) {
            let [_, r, g, b] = rgb.to_be_bytes();
            return Some(ct::Color::rgb(r, g, b));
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
        // Plain variables keep the normal text color.
        assert_eq!(color("variable"), None);
    }
}
