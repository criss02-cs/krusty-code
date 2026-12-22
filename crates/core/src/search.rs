//! Ricerca sul rope, riga per riga (niente `String` dell'intero file).
//!
//! La regex è applicata a ogni riga senza il suo fine riga, quindi
//! un'occorrenza non attraversa un `\n`, a meno che la query non lo contenga
//! (`\n` in una regex): solo allora si cerca in una copia di tutto il testo. Le occorrenze vuote (`^`, `a*`) sono ignorate.
//! Offset restituiti in char, come nel resto del core.

use std::borrow::Cow;
use std::ops::Range as LineRange;

use regex::{Regex, RegexBuilder};
use ropey::Rope;

/// Ogni quante righe `find_all` controlla se è stato annullato.
const CANCEL_CHECK_LINES: usize = 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchQuery {
    pub text: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
}

impl SearchQuery {
    /// Exact, case-sensitive search for `text` (used by Ctrl+D).
    pub fn literal(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            case_sensitive: true,
            ..Self::default()
        }
    }
}

/// Una query compilata. Clonarla costa poco (la `Regex` è condivisa).
#[derive(Debug, Clone)]
pub struct Searcher {
    query: SearchQuery,
    re: Regex,
    /// The matches may be on several lines.
    multiline: bool,
}

/// Un'occorrenza: offset in char `[from, to)`.
pub type Match = (usize, usize);

impl Searcher {
    pub fn new(query: SearchQuery) -> Result<Self, regex::Error> {
        let pattern = if query.regex {
            Cow::Borrowed(query.text.as_str())
        } else {
            Cow::Owned(regex::escape(&query.text))
        };
        let re = RegexBuilder::new(&pattern)
            .case_insensitive(!query.case_sensitive)
            // On a single line it changes nothing.
            .multi_line(true)
            .build()?;
        let multiline = query.text.contains('\n') || (query.regex && has_newline(&query.text));
        Ok(Self {
            query,
            re,
            multiline,
        })
    }

    pub fn query(&self) -> &SearchQuery {
        &self.query
    }

    /// Whether its matches may be on several lines: the whole text is
    /// copied to look for them.
    pub fn is_multiline(&self) -> bool {
        self.multiline
    }

    /// An empty query matches nothing.
    pub fn is_empty(&self) -> bool {
        self.query.text.is_empty()
    }

    /// The compiled pattern (escaped text or the regex), for other engines
    /// that look for candidate lines (`grep-searcher` in project search).
    pub fn pattern(&self) -> &str {
        self.re.as_str()
    }

    /// Matches in `line` (no `\n`), in chars of the line.
    pub fn find_in_line(&self, line: &str) -> Vec<Match> {
        let mut out = Vec::new();
        let (mut last_byte, mut last_char) = (0, 0);
        self.for_each_in_line(line, |from, to| {
            last_char += line[last_byte..from].chars().count();
            let start = last_char;
            last_char += line[from..to].chars().count();
            last_byte = to;
            out.push((start, last_char));
        });
        out
    }

    /// The matches in a text of several lines, unless `is_cancelled`.
    fn find_in_text(&self, rope: &Rope, is_cancelled: impl Fn() -> bool) -> Option<Vec<Match>> {
        let text = rope.to_string();
        let mut out = Vec::new();
        let (mut last_byte, mut last_char) = (0, 0);
        let mut at = 0;
        while let Some((from, to)) = self.next_in(&text, at) {
            if out.len() % CANCEL_CHECK_LINES == 0 && is_cancelled() {
                return None;
            }
            last_char += text[last_byte..from].chars().count();
            let start = last_char;
            last_char += text[from..to].chars().count();
            last_byte = to;
            out.push((start, last_char));
            at = to;
        }
        Some(out)
    }

    /// Calls `f(byte_from, byte_to)` for each match in `line` (no `\n`).
    fn for_each_in_line(&self, line: &str, mut f: impl FnMut(usize, usize)) {
        let mut at = 0;
        while let Some((from, to)) = self.next_in(line, at) {
            f(from, to);
            at = to;
        }
    }

    /// The first match in `text` from the byte `at`, in bytes.
    fn next_in(&self, text: &str, mut at: usize) -> Option<(usize, usize)> {
        while let Some(m) = self.re.find_at(text, at) {
            if !m.is_empty() && !(self.query.whole_word && !is_whole_word(text, m.start(), m.end()))
            {
                return Some((m.start(), m.end()));
            }
            // Retry one char later: a rejected match may hide a valid one
            // that overlaps it.
            at = m.start() + text[m.start()..].chars().next()?.len_utf8();
        }
        None
    }

    /// Matches on `line` (a line index), with char offsets in the document.
    fn line_matches(&self, rope: &Rope, line: usize, out: &mut Vec<Match>) {
        let text = line_without_newline(rope, line);
        let base = rope.line_to_char(line);
        // Byte offsets grow along the line: count chars incrementally.
        let (mut last_byte, mut last_char) = (0, 0);
        let mut to_char = |byte: usize| {
            last_char += text[last_byte..byte].chars().count();
            last_byte = byte;
            base + last_char
        };
        self.for_each_in_line(&text, |from, to| {
            let from = to_char(from);
            let to = to_char(to);
            out.push((from, to));
        });
    }

    /// Matches on the given lines (e.g. the visible ones); not for a query on
    /// several lines ([`Self::is_multiline`]), which finds none.
    pub fn find_in_lines(&self, rope: &Rope, lines: LineRange<usize>) -> Vec<Match> {
        let mut out = Vec::new();
        if self.is_empty() || self.multiline {
            return out;
        }
        for line in lines.start..lines.end.min(rope.len_lines()) {
            self.line_matches(rope, line, &mut out);
        }
        out
    }

    /// Every match in the document, or `None` if `is_cancelled` returned true
    /// (checked every few lines, for searches running in the background).
    pub fn find_all(&self, rope: &Rope, is_cancelled: impl Fn() -> bool) -> Option<Vec<Match>> {
        let mut out = Vec::new();
        if self.is_empty() {
            return Some(out);
        }
        if self.multiline {
            return self.find_in_text(rope, is_cancelled);
        }
        for line in 0..rope.len_lines() {
            if line % CANCEL_CHECK_LINES == 0 && is_cancelled() {
                return None;
            }
            self.line_matches(rope, line, &mut out);
        }
        Some(out)
    }

    /// The first match starting at or after `pos` (forward) or the last one
    /// starting before `pos` (backward), wrapping around the document.
    pub fn find_next(&self, rope: &Rope, pos: usize, forward: bool) -> Option<Match> {
        if self.is_empty() {
            return None;
        }
        let pos = pos.min(rope.len_chars());
        if self.multiline {
            let all = self.find_in_text(rope, || false)?;
            let after = all.partition_point(|m| m.0 < pos);
            let found = if forward {
                all.get(after).or(all.first())
            } else {
                all[..after].last().or(all.last())
            };
            return found.copied();
        }
        let n = rope.len_lines();
        let start_line = rope.char_to_line(pos);
        let mut buf = Vec::new();
        // The start line is visited twice: once for the part after/before
        // `pos`, once (after wrapping) for the rest.
        for step in 0..=n {
            let line = if forward {
                (start_line + step) % n
            } else {
                (start_line + n - step % n) % n
            };
            buf.clear();
            self.line_matches(rope, line, &mut buf);
            let found = if forward {
                buf.iter().find(|m| step == n || step > 0 || m.0 >= pos)
            } else {
                buf.iter()
                    .rev()
                    .find(|m| step == n || step > 0 || m.0 < pos)
            };
            if let Some(&m) = found {
                return Some(m);
            }
        }
        None
    }

    /// Text that replaces the match `m`: `$1`, `${name}` expanded in regex
    /// mode, `replacement` as is otherwise.
    fn replacement_for(&self, line: &str, from: usize, replacement: &str) -> String {
        if !self.query.regex {
            return replacement.to_owned();
        }
        let mut out = String::new();
        if let Some(caps) = self.re.captures_at(line, from) {
            caps.expand(&unescape(replacement), &mut out);
        }
        out
    }

    /// Edits replacing the given matches (which must be matches of this
    /// searcher), ready for one transaction.
    pub fn replace_edits(
        &self,
        rope: &Rope,
        matches: &[Match],
        replacement: &str,
    ) -> Vec<(usize, usize, String)> {
        let mut edits = Vec::with_capacity(matches.len());
        if self.multiline {
            let text = rope.to_string();
            for &(from, to) in matches {
                let byte = rope.char_to_byte(from);
                edits.push((from, to, self.replacement_for(&text, byte, replacement)));
            }
            return edits;
        }
        let mut cached: Option<(usize, Cow<str>)> = None;
        for &(from, to) in matches {
            let line = rope.char_to_line(from);
            if cached.as_ref().is_none_or(|(l, _)| *l != line) {
                cached = Some((line, line_without_newline(rope, line)));
            }
            let Some((_, text)) = &cached else { continue };
            let byte = rope.char_to_byte(from) - rope.line_to_byte(line);
            edits.push((from, to, self.replacement_for(text, byte, replacement)));
        }
        edits
    }

    /// Edits replacing every match in the document.
    pub fn replace_all_edits(&self, rope: &Rope, replacement: &str) -> Vec<(usize, usize, String)> {
        let matches = self.find_all(rope, || false).unwrap_or_default();
        self.replace_edits(rope, &matches, replacement)
    }

    /// True if `[from, to)` is exactly a match.
    pub fn is_match(&self, rope: &Rope, from: usize, to: usize) -> bool {
        if from >= to || to > rope.len_chars() {
            return false;
        }
        if self.multiline {
            let all = self.find_in_text(rope, || false).unwrap_or_default();
            return all.binary_search(&(from, to)).is_ok();
        }
        let line = rope.char_to_line(from);
        let mut buf = Vec::new();
        self.line_matches(rope, line, &mut buf);
        buf.contains(&(from, to))
    }
}

/// Whether the regex names the end of a line (`\n`, not `\\n`).
fn has_newline(pattern: &str) -> bool {
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.next() == Some('n') {
            return true;
        }
    }
    false
}

/// `\n`, `\t` and `\\` in what replaces a regex.
fn unescape(text: &str) -> Cow<'_, str> {
    if !text.contains('\\') {
        return Cow::Borrowed(text);
    }
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (c, chars.clone().next()) {
            ('\\', Some(next @ ('n' | 't' | '\\'))) => {
                chars.next();
                out.push(match next {
                    'n' => '\n',
                    't' => '\t',
                    c => c,
                });
            }
            _ => out.push(c),
        }
    }
    Cow::Owned(out)
}

/// Line `line` without its trailing `\n`; borrowed when it sits in one chunk.
fn line_without_newline(rope: &Rope, line: usize) -> Cow<'_, str> {
    let slice = rope.line(line);
    let len = slice.len_chars();
    let slice = if len > 0 && slice.char(len - 1) == '\n' {
        slice.slice(..len - 1)
    } else {
        slice
    };
    slice.into()
}

pub(crate) fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// A match is a whole word if it does not continue a word on either side.
fn is_whole_word(line: &str, from: usize, to: usize) -> bool {
    let m = &line[from..to];
    let before = line[..from].chars().next_back();
    let after = line[to..].chars().next();
    let first = m.chars().next();
    let last = m.chars().next_back();
    let joins = |a: Option<char>, b: Option<char>| {
        a.is_some_and(is_word_char) && b.is_some_and(is_word_char)
    };
    !joins(before, first) && !joins(last, after)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn searcher(text: &str, f: impl FnOnce(&mut SearchQuery)) -> Searcher {
        let mut q = SearchQuery::literal(text);
        f(&mut q);
        Searcher::new(q).unwrap()
    }

    fn all(rope: &Rope, s: &Searcher) -> Vec<Match> {
        s.find_all(rope, || false).unwrap()
    }

    #[test]
    fn literal_is_not_a_regex() {
        let rope = Rope::from_str("a.b axb a.b");
        let s = searcher("a.b", |_| {});
        assert_eq!(all(&rope, &s), [(0, 3), (8, 11)]);
    }

    #[test]
    fn emoji_and_unicode_offsets_are_chars() {
        // 😀 = 1 char (4 bytes), é = 1 char, e + U+0301 = 2 chars.
        let rope = Rope::from_str("😀é x\n👨\u{200D}👩 é😀é\ne\u{301}é");
        let s = searcher("é", |_| {});
        assert_eq!(all(&rope, &s), [(1, 2), (9, 10), (11, 12), (15, 16)]);
        let s = searcher("😀", |_| {});
        assert_eq!(all(&rope, &s), [(0, 1), (10, 11)]);
        let s = searcher("👨\u{200D}👩", |_| {});
        assert_eq!(all(&rope, &s), [(5, 8)]);
        for &(from, to) in &all(&rope, &searcher("é😀", |_| {})) {
            assert_eq!(rope.slice(from..to).to_string(), "é😀");
        }
    }

    #[test]
    fn case_insensitive_unicode() {
        let rope = Rope::from_str("Élan élan ÉLAN");
        let s = searcher("élan", |q| q.case_sensitive = false);
        assert_eq!(all(&rope, &s).len(), 3);
        let s = searcher("élan", |_| {});
        assert_eq!(all(&rope, &s), [(5, 9)]);
    }

    #[test]
    fn whole_word() {
        let rope = Rope::from_str("foo food _foo foo. (foo) città");
        let s = searcher("foo", |q| q.whole_word = true);
        assert_eq!(all(&rope, &s), [(0, 3), (14, 17), (20, 23)]);
        // Accented letters are word chars.
        let s = searcher("citt", |q| q.whole_word = true);
        assert!(all(&rope, &s).is_empty());
        // Punctuation at the edge of the query.
        let s = searcher("(foo", |q| q.whole_word = true);
        assert_eq!(all(&rope, &s), [(19, 23)]);
        // A rejected match must not hide an overlapping valid one.
        let rope = Rope::from_str("xa a a");
        let s = searcher("a a", |q| q.whole_word = true);
        assert_eq!(all(&rope, &s), [(3, 6)]);
    }

    #[test]
    fn regex_per_line_and_empty_matches() {
        let rope = Rope::from_str("ab\n\nabab\n");
        let s = searcher("^ab|b*", |q| q.regex = true);
        assert_eq!(all(&rope, &s), [(0, 2), (4, 6), (7, 8)]);
        // `\s` never eats the newline.
        let s = searcher(r"b\s*$", |q| q.regex = true);
        assert_eq!(all(&rope, &s), [(1, 2), (7, 8)]);
        assert!(
            Searcher::new(SearchQuery {
                text: "(".into(),
                regex: true,
                ..SearchQuery::default()
            })
            .is_err()
        );
    }

    #[test]
    fn find_next_wraps() {
        let rope = Rope::from_str("ab\nxx ab ab\nab");
        let s = searcher("ab", |_| {});
        assert_eq!(s.find_next(&rope, 0, true), Some((0, 2)));
        assert_eq!(s.find_next(&rope, 1, true), Some((6, 8)));
        assert_eq!(s.find_next(&rope, 7, true), Some((9, 11)));
        assert_eq!(s.find_next(&rope, 13, true), Some((0, 2)));
        assert_eq!(s.find_next(&rope, 9, false), Some((6, 8)));
        assert_eq!(s.find_next(&rope, 0, false), Some((12, 14)));
        assert_eq!(s.find_next(&rope, 3, false), Some((0, 2)));
        // Only match on the start line, before the position: found after wrapping.
        let rope = Rope::from_str("ab cd");
        assert_eq!(s.find_next(&rope, 3, true), Some((0, 2)));
        assert_eq!(s.find_next(&rope, 0, false), Some((0, 2)));
        assert_eq!(searcher("zz", |_| {}).find_next(&rope, 0, true), None);
    }

    #[test]
    fn replace_with_groups() {
        let rope = Rope::from_str("x = 1; yy = 22;\nz=3;");
        let s = searcher(r"(\w+)\s*=\s*(\d+)", |q| q.regex = true);
        let edits = s.replace_all_edits(&rope, "$2 => ${1}!");
        let mut out = rope.clone();
        crate::Transaction::replace(&rope, edits).apply(&mut out);
        assert_eq!(out.to_string(), "1 => x!; 22 => yy!;\n3 => z!;");
        // Literal mode does not expand `$1`.
        let s = searcher("x", |_| {});
        let edits = s.replace_all_edits(&rope, "$1");
        assert_eq!(edits, [(0, 1, "$1".to_owned())]);
    }

    #[test]
    fn large_document_with_lines_across_chunks() {
        // Long lines make some of them span rope chunks (borrowed vs copied).
        let line = "lorem ipsum dolor sit amet 😀 ".repeat(40);
        let text = format!("{line}\n").repeat(500);
        let rope = Rope::from_str(&text);
        let s = searcher("😀 lorem", |_| {});
        let found = all(&rope, &s);
        assert_eq!(found.len(), 39 * 500);
        for &(from, to) in found.iter().step_by(97) {
            assert_eq!(rope.slice(from..to).to_string(), "😀 lorem");
        }
        assert_eq!(s.find_all(&rope, || true), None);
    }

    #[test]
    fn matches_on_several_lines() {
        let rope = Rope::from_str("à {\n}\nb {\n}\nfine\n");
        let regex = |text: &str| SearchQuery {
            text: text.into(),
            regex: true,
            ..SearchQuery::default()
        };
        let s = Searcher::new(regex(r"(\w) \{\n\}")).unwrap();
        assert!(s.is_multiline());
        let all = s.find_all(&rope, || false).unwrap();
        assert_eq!(all, [(0, 5), (6, 11)]);
        assert_eq!(s.find_all(&rope, || true), None);
        assert_eq!(s.find_next(&rope, 1, true), Some((6, 11)));
        assert_eq!(s.find_next(&rope, 7, true), Some((0, 5)));
        assert_eq!(s.find_next(&rope, 6, false), Some((0, 5)));
        assert_eq!(s.find_next(&rope, 0, false), Some((6, 11)));
        assert!(s.is_match(&rope, 6, 11) && !s.is_match(&rope, 6, 10));
        assert_eq!(
            s.replace_all_edits(&rope, r"$1;\n\\n")[1],
            (6, 11, "b;\n\\n".into())
        );
        // `^` and `$` are those of the lines, as in the other searches.
        let s = Searcher::new(regex(r"^\}\n^b")).unwrap();
        assert_eq!(s.find_all(&rope, || false).unwrap(), [(4, 7)]);
        assert!(!Searcher::new(regex(r"a\\n")).unwrap().is_multiline());
        let s = Searcher::new(SearchQuery::literal("}\nfine")).unwrap();
        assert_eq!(s.find_next(&rope, 0, true), Some((10, 16)));
    }
}
