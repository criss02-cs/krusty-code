//! Quello che la digitazione deve sapere del linguaggio di un documento:
//! commenti, rientro dopo i due punti, virgolette. Lo decide chi conosce il
//! linguaggio (l'app); il default non chiude niente da solo.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Editing {
    /// What starts a comment and what ends it (`""`: the end of the line).
    pub comment: Option<(&'static str, &'static str)>,
    /// A line ending with `:` opens a block (Python).
    pub colon_indents: bool,
    /// The quotes that come in pairs.
    pub quotes: &'static str,
    /// Typing the `>` of an opening tag also inserts the closing one (if
    /// `auto_close`), and what is inside a tag is indented.
    pub tags: Tags,
    /// Pasted lines take the indentation of the place they go to.
    pub paste_indent: bool,
    /// Typing an opening bracket or quote also inserts the closing one.
    pub auto_close: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tags {
    #[default]
    None,
    Html,
    /// Among code: `<` is also a comparison, or a type.
    Jsx,
}

/// The bracket closing `c`.
pub fn closing(c: char) -> Option<char> {
    Some(match c {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        _ => return None,
    })
}

/// The bracket opened by the one that `c` closes.
pub fn opening(c: char) -> Option<char> {
    Some(match c {
        ')' => '(',
        ']' => '[',
        '}' => '{',
        _ => return None,
    })
}
