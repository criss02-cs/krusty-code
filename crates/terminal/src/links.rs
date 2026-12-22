//! Indirizzi e percorsi di file nel testo del terminale, sotto il mouse.

use crate::frame::Span;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Url(String),
    /// Perhaps a file, with line and column from 1: `src/a.rs:12:5`,
    /// `src/a.ts(12,5)`.
    File {
        path: String,
        line: Option<usize>,
        column: Option<usize>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub target: Target,
    /// The visible cells it takes.
    pub spans: Vec<Span>,
}

const SCHEMES: [&str; 3] = ["https://", "http://", "mailto:"];

/// Not in an address nor (usually) in a path.
fn ends_word(c: char) -> bool {
    c.is_whitespace() || c.is_control() || "\"'`<>|│┃║".contains(c)
}

/// The link at char `at` of a line, and its chars.
pub fn find(text: &[char], at: usize) -> Option<(Target, std::ops::Range<usize>)> {
    if ends_word(*text.get(at)?) {
        return None;
    }
    let back = text[..at].iter().rposition(|&c| ends_word(c));
    let mut from = back.map_or(0, |i| i + 1);
    let ahead = text[at..].iter().position(|&c| ends_word(c));
    let mut to = ahead.map_or(text.len(), |i| at + i);

    // An address may come after something: `(https://...`, `url=https://...`.
    let word: String = text[from..to].iter().collect();
    let scheme = SCHEMES.iter().filter_map(|s| word.find(s)).min();
    if let Some(byte) = scheme {
        from += word[..byte].chars().count();
    } else {
        while from < to && "([{".contains(text[from]) {
            from += 1;
        }
    }
    // What closes the sentence is not part of it; a bracket is if it was
    // opened inside: `https://it.wikipedia.org/wiki/Rust_(linguaggio)`.
    while let Some(&last) = text[from..to].last() {
        let open = match last {
            ')' => '(',
            ']' => '[',
            '}' => '{',
            '.' | ',' | ';' | ':' | '!' | '?' => '\0',
            _ => break,
        };
        let count = |c| text[from..to].iter().filter(|&&x| x == c).count();
        if open != '\0' && count(open) >= count(last) {
            break;
        }
        to -= 1;
    }
    if !(from..to).contains(&at) {
        return None;
    }
    let word: String = text[from..to].iter().collect();
    let target = if scheme.is_some() {
        Target::Url(word)
    } else {
        file(&word)
    };
    Some((target, from..to))
}

/// `path`, `path:line`, `path:line:column` or `path(line,column)`.
fn file(word: &str) -> Target {
    let number = |s: &str| s.parse::<usize>().ok().filter(|&n| n > 0);
    let whole = |path: &str, line, column| Target::File {
        path: path.to_owned(),
        line,
        column,
    };
    if let Some((path, place)) = word.strip_suffix(')').and_then(|w| w.rsplit_once('(')) {
        let mut parts = place.split(',').map(number);
        if let Some(Some(line)) = parts.next() {
            return whole(path, Some(line), parts.next().flatten());
        }
    }
    // From the end: a drive (`C:\a.rs:3`) has a colon too.
    if let Some((rest, last)) = word.rsplit_once(':')
        && let Some(last) = number(last)
    {
        return match rest.rsplit_once(':').map(|(p, l)| (p, number(l))) {
            Some((path, Some(line))) => whole(path, Some(line), Some(last)),
            _ => whole(rest, Some(last), None),
        };
    }
    whole(word, None, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The link under the `^` of the text, and its chars.
    fn at(text: &str) -> Option<(Target, String)> {
        let at = text.chars().position(|c| c == '^').unwrap();
        let text: Vec<char> = text.chars().filter(|&c| c != '^').collect();
        find(&text, at).map(|(target, range)| (target, text[range].iter().collect()))
    }

    #[test]
    fn addresses_lose_what_is_around_them() {
        for (text, want) in [
            ("vedi https://^a.it/b?c=1.", "https://a.it/b?c=1"),
            ("(^https://a.it)", "https://a.it"),
            ("Local: http://localhost:^4200/", "http://localhost:4200/"),
            ("https://a.it/Rust_(x^)", "https://a.it/Rust_(x)"),
            ("url=https://^a.it, poi", "https://a.it"),
        ] {
            let url = Target::Url(want.to_owned());
            assert_eq!(at(text), Some((url, want.to_owned())), "{text}");
        }
        assert_eq!(at("uno^ due"), None);
        assert_eq!(at("https://a.it^."), None);
    }

    #[test]
    fn files_have_a_line_and_a_column() {
        let file = |path: &str, line, column| Target::File {
            path: path.to_owned(),
            line,
            column,
        };
        for (text, want) in [
            (
                "  --> src\\^main.rs:12:5",
                file("src\\main.rs", Some(12), Some(5)),
            ),
            ("C:\\a\\^b.rs:3", file("C:\\a\\b.rs", Some(3), None)),
            ("C:\\a\\^b.rs", file("C:\\a\\b.rs", None, None)),
            ("src/^a.ts(3,7): error", file("src/a.ts", Some(3), Some(7))),
            ("(/tmp/^a.py:9)", file("/tmp/a.py", Some(9), None)),
            ("^Cargo.toml.", file("Cargo.toml", None, None)),
        ] {
            assert_eq!(at(text).map(|l| l.0), Some(want), "{text}");
        }
    }
}
