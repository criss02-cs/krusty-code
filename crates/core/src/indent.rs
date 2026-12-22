//! Rientro di un documento: tabulazioni o spazi, e quanti spazi per livello.
//! Da `.editorconfig` se lo dice, altrimenti ricavato dal testo. Lo usano Tab,
//! gli snippet e la formattazione (le opzioni mandate al server).

use std::path::Path;

use ropey::Rope;

use crate::editorconfig;
use crate::encoding::Encoding;
use crate::grapheme::TAB_WIDTH;
use crate::line_ending::LineEnding;

/// Lines looked at: enough to decide, cheap on huge files.
const MAX_LINES: usize = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Indent {
    Tabs,
    Spaces(u32),
}

/// Used when the text says nothing (no indented lines).
pub const DEFAULT: Indent = Indent::Spaces(4);

impl Indent {
    /// One level, e.g. for the lines of a snippet.
    pub fn unit(self) -> String {
        match self {
            Self::Tabs => "\t".to_owned(),
            Self::Spaces(n) => " ".repeat(n as usize),
        }
    }

    /// What Tab inserts at visual column `col`: a tab, or spaces up to the
    /// next multiple of the level.
    pub fn tab_text(self, col: usize) -> String {
        match self {
            Self::Tabs => "\t".to_owned(),
            Self::Spaces(n) => {
                let n = (n as usize).max(1);
                " ".repeat(n - col % n)
            }
        }
    }
}

/// How a document is indented and formatted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub indent: Indent,
    /// Width of a tab (for the server's formatting).
    pub tab_width: u32,
    /// From `.editorconfig`, for the server's formatting.
    pub trim_trailing_whitespace: Option<bool>,
    pub insert_final_newline: Option<bool>,
    /// From `.editorconfig`: how the file is written from the next save.
    pub line_ending: Option<LineEnding>,
    /// From `.editorconfig`, for the files that do not say theirs.
    pub charset: Option<Encoding>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            indent: DEFAULT,
            tab_width: TAB_WIDTH as u32,
            trim_trailing_whitespace: None,
            insert_final_newline: None,
            line_ending: None,
            charset: None,
        }
    }
}

/// What the user configured, for what neither `.editorconfig` nor (with
/// `detect`) the text say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prefs {
    pub indent: Indent,
    pub tab_width: u32,
    /// The text's indentation wins over `indent`.
    pub detect: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            indent: DEFAULT,
            tab_width: TAB_WIDTH as u32,
            detect: true,
        }
    }
}

impl Prefs {
    /// From the configuration's `tab_size` and `insert_spaces`.
    pub fn new(tab_size: u32, insert_spaces: bool, detect: bool) -> Self {
        let tab_size = tab_size.clamp(1, 16);
        Self {
            indent: if insert_spaces {
                Indent::Spaces(tab_size)
            } else {
                Indent::Tabs
            },
            tab_width: tab_size,
            detect,
        }
    }
}

impl Settings {
    /// For the file at `path` (its `.editorconfig`) with text `rope`:
    /// `.editorconfig`, then the text (if `prefs.detect` and it has
    /// indented lines), then `prefs`.
    pub fn for_file(path: Option<&Path>, rope: &Rope, prefs: &Prefs) -> Self {
        let props = path.map(editorconfig::properties).unwrap_or_default();
        let detected = || {
            prefs
                .detect
                .then(|| detect(rope))
                .flatten()
                .unwrap_or(prefs.indent)
        };
        Self::from_properties(&props, detected, prefs.tab_width)
    }

    /// `.editorconfig` wins; what it does not say comes from `detected`.
    fn from_properties(
        props: &editorconfig::Properties,
        detected: impl FnOnce() -> Indent,
        default_tab_width: u32,
    ) -> Self {
        let number = |key: &str| {
            props
                .get(key)
                .and_then(|v| v.parse::<u32>().ok())
                .filter(|n| (1..=16).contains(n))
        };
        let flag = |key: &str| match props.get(key).map(String::as_str) {
            Some("true") => Some(true),
            Some("false") => Some(false),
            _ => None,
        };
        let size_is_tab = props.get("indent_size").is_some_and(|v| v == "tab");
        let tab_width = number("tab_width")
            .or(number("indent_size"))
            .unwrap_or(default_tab_width);
        let size = number("indent_size").or(size_is_tab.then_some(tab_width));
        let style = props.get("indent_style").map(String::as_str);
        let indent = match (style, size) {
            (Some("tab"), _) => Indent::Tabs,
            (Some("space"), Some(n)) => Indent::Spaces(n),
            (Some("space"), None) => match detected() {
                Indent::Spaces(n) => Indent::Spaces(n),
                Indent::Tabs => DEFAULT,
            },
            // Only the size: the style comes from the text.
            (_, Some(n)) => match detected() {
                Indent::Tabs => Indent::Tabs,
                Indent::Spaces(_) => Indent::Spaces(n),
            },
            _ => detected(),
        };
        Self {
            indent,
            tab_width,
            trim_trailing_whitespace: flag("trim_trailing_whitespace"),
            insert_final_newline: flag("insert_final_newline"),
            line_ending: match props.get("end_of_line").map(String::as_str) {
                Some("lf") => Some(LineEnding::Lf),
                Some("crlf") => Some(LineEnding::CrLf),
                // `cr`: no line would end.
                _ => None,
            },
            charset: match props.get("charset").map(String::as_str) {
                // A BOM is text: it is neither added nor removed.
                Some("utf-8" | "utf-8-bom") => Some(Encoding::Utf8),
                Some("utf-16le") => Some(Encoding::Utf16Le),
                Some("utf-16be") => Some(Encoding::Utf16Be),
                Some("latin1") => Some(Encoding::Windows1252),
                _ => None,
            },
        }
    }
}

/// The indentation most lines use (None: no indented lines). Spaces: the
/// most frequent change of indentation between consecutive lines (2, 4,
/// 8...), so that alignment (a continuation under an opening parenthesis)
/// counts little.
pub fn detect(rope: &Rope) -> Option<Indent> {
    let mut tabs = 0usize;
    let mut spaced = 0usize;
    // counts[d] = changes of d spaces between consecutive lines (d in 1..=8).
    let mut counts = [0usize; 9];
    let mut previous = 0usize;
    for line in rope.lines().take(MAX_LINES) {
        let mut spaces = 0usize;
        let mut first = None;
        for c in line.chars() {
            match c {
                ' ' => spaces += 1,
                _ => {
                    first = Some(c);
                    break;
                }
            }
        }
        // Blank lines say nothing.
        let Some(first) = first.filter(|c| !matches!(c, '\n' | '\r')) else {
            continue;
        };
        if first == '\t' {
            tabs += 1;
            continue;
        }
        if spaces > 0 {
            spaced += 1;
        }
        let delta = spaces.abs_diff(previous);
        if (1..=8).contains(&delta) {
            counts[delta] += 1;
        }
        previous = spaces;
    }
    if tabs > spaced {
        return Some(Indent::Tabs);
    }
    // Single spaces are alignment (e.g. ` *` in doc comments), not levels.
    let best = (2..=8)
        .filter(|&d| counts[d] > 0)
        .max_by_key(|&d| (counts[d], usize::from(d == 4)));
    best.map(|d| Indent::Spaces(d as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detect_str(text: &str) -> Indent {
        detect(&Rope::from_str(text)).unwrap_or(DEFAULT)
    }

    fn props(pairs: &[(&str, &str)]) -> editorconfig::Properties {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn editorconfig_wins_over_the_text() {
        let s = Settings::from_properties(
            &props(&[("indent_style", "space"), ("indent_size", "2")]),
            || Indent::Spaces(4),
            4,
        );
        assert_eq!(s.indent, Indent::Spaces(2));
        let s =
            Settings::from_properties(&props(&[("indent_style", "tab")]), || Indent::Spaces(2), 4);
        assert_eq!(s.indent, Indent::Tabs);
        assert_eq!(s.tab_width, 4);
        let s = Settings::from_properties(
            &props(&[
                ("indent_style", "tab"),
                ("indent_size", "tab"),
                ("tab_width", "8"),
            ]),
            || Indent::Spaces(2),
            4,
        );
        assert_eq!((s.indent, s.tab_width), (Indent::Tabs, 8));
    }

    #[test]
    fn what_editorconfig_does_not_say_comes_from_the_text() {
        // Only the size: tabs stay tabs, spaces take the size.
        let size = props(&[("indent_size", "3")]);
        assert_eq!(
            Settings::from_properties(&size, || Indent::Tabs, 4).indent,
            Indent::Tabs
        );
        assert_eq!(
            Settings::from_properties(&size, || Indent::Spaces(2), 4).indent,
            Indent::Spaces(3)
        );
        // Only the style.
        let spaces = props(&[("indent_style", "space")]);
        assert_eq!(
            Settings::from_properties(&spaces, || Indent::Spaces(2), 4).indent,
            Indent::Spaces(2)
        );
        assert_eq!(
            Settings::from_properties(&spaces, || Indent::Tabs, 4).indent,
            DEFAULT
        );
        // Nothing: the text; bad numbers are ignored.
        let none = props(&[("indent_size", "0"), ("trim_trailing_whitespace", "true")]);
        let s = Settings::from_properties(&none, || Indent::Spaces(2), 4);
        assert_eq!(s.indent, Indent::Spaces(2));
        assert_eq!(s.trim_trailing_whitespace, Some(true));
        assert_eq!(s.insert_final_newline, None);
    }

    #[test]
    fn prefs_apply_where_the_text_says_nothing() {
        let rope = |t: &str| Rope::from_str(t);
        let tabs = Prefs::new(8, false, true);
        let flat = rope("a\nb\n");
        let s = Settings::for_file(None, &flat, &tabs);
        assert_eq!((s.indent, s.tab_width), (Indent::Tabs, 8));
        // The text wins when detecting...
        let two = rope("a {\n  b\n}\n");
        let s = Settings::for_file(None, &two, &tabs);
        assert_eq!(s.indent, Indent::Spaces(2));
        // ...and not otherwise.
        let s = Settings::for_file(None, &two, &Prefs::new(3, true, false));
        assert_eq!(s.indent, Indent::Spaces(3));
    }

    #[test]
    fn tab_text_reaches_the_next_level() {
        assert_eq!(Indent::Spaces(2).tab_text(0), "  ");
        assert_eq!(Indent::Spaces(2).tab_text(3), " ");
        assert_eq!(Indent::Spaces(4).tab_text(6), "  ");
        assert_eq!(Indent::Tabs.tab_text(5), "\t");
        assert_eq!(Indent::Spaces(4).unit(), "    ");
    }

    #[test]
    fn two_spaces() {
        let text = "class A {\n  f() {\n    if (x) {\n      y();\n    }\n  }\n}\n";
        assert_eq!(detect_str(text), Indent::Spaces(2));
    }

    #[test]
    fn four_spaces_with_alignment() {
        let text = "fn main() {\n    let x = f(a,\n              b);\n    if x {\n        y();\n    }\n}\n";
        assert_eq!(detect_str(text), Indent::Spaces(4));
    }

    #[test]
    fn tabs() {
        let text = "func main() {\n\tif x {\n\t\ty()\n\t}\n}\n";
        assert_eq!(detect_str(text), Indent::Tabs);
    }

    #[test]
    fn no_indentation_is_the_default() {
        assert_eq!(detect_str(""), DEFAULT);
        assert_eq!(detect_str("a\nb\n\n   \nc"), DEFAULT);
    }

    #[test]
    fn doc_comments_do_not_count_as_one_space() {
        let text = "/**\n * doc\n */\nclass A {\n  b() {}\n  c() {}\n}\n";
        assert_eq!(detect_str(text), Indent::Spaces(2));
    }
}
