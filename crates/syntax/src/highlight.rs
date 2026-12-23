//! Nomi degli highlight riconosciuti e risoluzione delle capture delle query.

/// I nomi che un tema può colorare. Una capture si risolve nel nome più
/// lungo che ne è un prefisso per componenti: `function.method.call` →
/// `function.method`, `keyword.control.rust` → `keyword.control`.
pub const NAMES: &[&str] = &[
    "attribute",
    "boolean",
    "comment",
    "comment.documentation",
    "constant",
    "constant.builtin",
    "constructor",
    "constructor.member",
    "embedded",
    "escape",
    "function",
    "function.builtin",
    "function.macro",
    "function.method",
    "keyword",
    "keyword.control",
    "label",
    "number",
    "operator",
    "property",
    "punctuation",
    "punctuation.bracket",
    "punctuation.bracket.1",
    "punctuation.bracket.2",
    "punctuation.bracket.3",
    "punctuation.bracket.unmatched",
    "punctuation.delimiter",
    "punctuation.special",
    "string",
    "string.escape",
    "string.special",
    "string.special.key",
    "tag",
    "text.emphasis",
    "text.literal",
    "text.reference",
    "text.strong",
    "text.title",
    "text.uri",
    "type",
    "type.builtin",
    "type.builtin.keyword",
    "type.enum",
    "type.interface",
    "type.parameter",
    "type.struct",
    "variable",
    "variable.builtin",
    "variable.module",
    "variable.parameter",
];

/// Indice in [`NAMES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Highlight(pub u16);

impl Highlight {
    pub fn name(self) -> &'static str {
        NAMES[usize::from(self.0)]
    }

    /// The highlight for capture `name`, falling back to its parents.
    pub fn resolve(name: &str) -> Option<Self> {
        let mut name = name;
        loop {
            if let Some(i) = NAMES.iter().position(|n| *n == name) {
                return u16::try_from(i).ok().map(Highlight);
            }
            name = &name[..name.rfind('.')?];
        }
    }
}

/// Un tratto evidenziato di una riga, in byte dall'inizio della riga.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub highlight: Highlight,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_to_parents() {
        let name = |s| Highlight::resolve(s).map(Highlight::name);
        assert_eq!(name("function.method"), Some("function.method"));
        assert_eq!(name("function.method.call"), Some("function.method"));
        assert_eq!(name("keyword.control.rust"), Some("keyword.control"));
        assert_eq!(name("keyword.function"), Some("keyword"));
        assert_eq!(name("none"), None);
        assert_eq!(name("_private"), None);
    }
}
