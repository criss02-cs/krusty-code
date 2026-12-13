//! Snippet in stile TextMate (quelli di LSP): `$1`, `${1:default}`,
//! `${1|a,b|}`, `$0`, variabili. Supporto minimo: i segnaposto diventano il
//! loro testo di default (anche nei mirror), le variabili il loro default
//! (o niente), le trasformazioni con regex sono ignorate. Restano le
//! posizioni dei tab stop.

use std::collections::HashMap;

/// A parsed snippet: the text to insert and where its tab stops are, as
/// char offsets in `text`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snippet {
    pub text: String,
    /// Numbered tab stops in order ($1, $2...), each with all its ranges
    /// (a number used twice mirrors the text).
    pub stops: Vec<Vec<(usize, usize)>>,
    /// Where `$0` is: the cursor ends there. `None`: the end of the text.
    pub end: Option<usize>,
}

impl Snippet {
    /// Plain text: no tab stops.
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            stops: Vec::new(),
            end: None,
        }
    }

    /// Parses `source`; malformed parts are kept as text.
    pub fn parse(source: &str) -> Self {
        // A second pass gives mirrors (`$1` after `${1:x}`, or before it)
        // the text of their placeholder.
        let first = Parser::run(source, HashMap::new());
        let mut defaults = HashMap::new();
        for &(n, (s, e)) in &first.stops {
            if s < e {
                let text: String = first.text.chars().skip(s).take(e - s).collect();
                defaults.entry(n).or_insert(text);
            }
        }
        let p = Parser::run(source, defaults);
        let mut numbered: Vec<(u32, Vec<(usize, usize)>)> = Vec::new();
        let mut end = None;
        for (n, range) in p.stops {
            if n == 0 {
                end.get_or_insert(range.0);
                continue;
            }
            match numbered.iter_mut().find(|(m, _)| *m == n) {
                Some((_, ranges)) => ranges.push(range),
                None => numbered.push((n, vec![range])),
            }
        }
        numbered.sort_by_key(|(n, _)| *n);
        Self {
            text: p.text,
            stops: numbered.into_iter().map(|(_, r)| r).collect(),
            end,
        }
    }

    /// The final cursor position: `$0` or the end of the text.
    pub fn end(&self) -> usize {
        self.end.unwrap_or_else(|| self.text.chars().count())
    }

    /// The snippet for a line indented with `indent`: every new line gets
    /// that indentation, and leading tabs of new lines become `tab`.
    pub fn indented(&self, indent: &str, tab: &str) -> Self {
        if !self.text.contains('\n') {
            return self.clone();
        }
        let mut text = String::new();
        // New offset of each old char offset (and of the end).
        let mut map = Vec::with_capacity(self.text.len() + 1);
        let mut len = 0;
        let mut line_start = false;
        for c in self.text.chars() {
            map.push(len);
            if line_start && c == '\t' {
                text.push_str(tab);
                len += tab.chars().count();
                continue;
            }
            line_start = false;
            text.push(c);
            len += 1;
            if c == '\n' {
                text.push_str(indent);
                len += indent.chars().count();
                line_start = true;
            }
        }
        map.push(len);
        let at = |o: usize| map.get(o).copied().unwrap_or(len);
        Self {
            text,
            stops: self
                .stops
                .iter()
                .map(|r| r.iter().map(|&(s, e)| (at(s), at(e))).collect())
                .collect(),
            end: self.end.map(at),
        }
    }
}

struct Parser {
    /// The text of each numbered placeholder, for its mirrors.
    defaults: HashMap<u32, String>,
    chars: Vec<char>,
    i: usize,
    text: String,
    /// Chars in `text`.
    len: usize,
    /// (number, range) in the order they close.
    stops: Vec<(u32, (usize, usize))>,
}

impl Parser {
    fn run(source: &str, defaults: HashMap<u32, String>) -> Self {
        let mut p = Self {
            defaults,
            chars: source.chars().collect(),
            i: 0,
            text: String::new(),
            len: 0,
            stops: Vec::new(),
        };
        p.any(false);
        p
    }

    /// A plain tab stop `$n` / `${n}`: a mirror if `n` has a placeholder.
    fn tab_stop(&mut self, n: u32) {
        let start = self.len;
        if let Some(text) = self.defaults.get(&n).cloned() {
            for c in text.chars() {
                self.push(c);
            }
        }
        self.stops.push((n, (start, self.len)));
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.i).copied()
    }

    fn push(&mut self, c: char) {
        self.text.push(c);
        self.len += 1;
    }

    /// Text and elements up to the end or, `nested`, up to a `}` (not consumed).
    fn any(&mut self, nested: bool) {
        while let Some(c) = self.peek() {
            match c {
                '}' if nested => return,
                '\\' => {
                    self.i += 1;
                    match self.peek() {
                        Some(e @ ('$' | '}' | '\\')) => {
                            self.i += 1;
                            self.push(e);
                        }
                        _ => self.push('\\'),
                    }
                }
                '$' => self.dollar(),
                c => {
                    self.i += 1;
                    self.push(c);
                }
            }
        }
    }

    fn int(&mut self) -> Option<u32> {
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.i += 1;
        }
        let s: String = self.chars[start..self.i].iter().collect();
        s.parse().ok()
    }

    fn name(&mut self) -> bool {
        if !self
            .peek()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        {
            return false;
        }
        while self
            .peek()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            self.i += 1;
        }
        true
    }

    fn eat(&mut self, c: char) -> bool {
        let ok = self.peek() == Some(c);
        if ok {
            self.i += 1;
        }
        ok
    }

    /// An element starting with `$`; if malformed, the `$` is text.
    fn dollar(&mut self) {
        let (start_i, start_text, start_len, start_stops) =
            (self.i, self.text.len(), self.len, self.stops.len());
        self.i += 1;
        if self.element() {
            return;
        }
        self.i = start_i + 1;
        self.text.truncate(start_text);
        self.len = start_len;
        self.stops.truncate(start_stops);
        self.push('$');
    }

    fn element(&mut self) -> bool {
        if let Some(n) = self.int() {
            self.tab_stop(n);
            return true;
        }
        if self.name() {
            // A variable: we know none, it inserts nothing.
            return true;
        }
        if !self.eat('{') {
            return false;
        }
        let start = self.len;
        if let Some(n) = self.int() {
            if self.eat('}') {
                self.tab_stop(n);
                return true;
            }
            if self.eat(':') {
                self.any(true);
                if !self.eat('}') {
                    return false;
                }
                self.stops.push((n, (start, self.len)));
                return true;
            }
            if self.eat('|') {
                return self.choice(n, start);
            }
            return false;
        }
        if !self.name() {
            return false;
        }
        if self.eat('}') {
            return true;
        }
        if self.eat(':') {
            // The default of an unknown variable.
            self.any(true);
            return self.eat('}');
        }
        if self.eat('/') {
            // A transform: regex/format/options, skipped (no text).
            let mut slashes = 1;
            while let Some(c) = self.peek() {
                self.i += 1;
                match c {
                    '\\' => self.i += 1,
                    '/' => slashes += 1,
                    '}' if slashes >= 3 => return true,
                    _ => {}
                }
            }
        }
        false
    }

    /// `${n|a,b|}`: the first choice is inserted.
    fn choice(&mut self, n: u32, start: usize) -> bool {
        let mut first = true;
        while let Some(c) = self.peek() {
            self.i += 1;
            match c {
                '\\' => {
                    if let Some(e) = self.peek() {
                        self.i += 1;
                        if first {
                            self.push(e);
                        }
                    }
                }
                ',' => first = false,
                '|' => {
                    if !self.eat('}') {
                        return false;
                    }
                    self.stops.push((n, (start, self.len)));
                    return true;
                }
                c if first => self.push(c),
                _ => {}
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_become_their_defaults() {
        let s = Snippet::parse("esempio(${1:x}, ${2:y})$0");
        assert_eq!(s.text, "esempio(x, y)");
        assert_eq!(s.stops, vec![vec![(8, 9)], vec![(11, 12)]]);
        assert_eq!(s.end, Some(13));
        let s = Snippet::parse("fn $1() {\n\t$0\n}");
        assert_eq!(s.text, "fn () {\n\t\n}");
        assert_eq!(s.stops, vec![vec![(3, 3)]]);
        assert_eq!(s.end(), 9);
    }

    #[test]
    fn order_mirrors_nesting_and_choices() {
        // $2 before $1 in the text: tab order is by number.
        let s = Snippet::parse("${2:b} ${1:a} $1 ${3:x ${4:y}} ${5|uno,due|}");
        assert_eq!(s.text, "b a a x y uno");
        assert_eq!(
            s.stops,
            vec![
                vec![(2, 3), (4, 5)],
                vec![(0, 1)],
                vec![(6, 9)],
                vec![(8, 9)],
                vec![(10, 13)],
            ]
        );
        assert_eq!(s.end, None);
        assert_eq!(s.end(), 13);
    }

    #[test]
    fn escapes_variables_and_malformed_text() {
        let s = Snippet::parse(r"\$1 \} \\ $TM_SELECTED_TEXT${TM_FILENAME:file}${X/(a)/$1/g}!");
        assert_eq!(s.text, r"$1 } \ file!");
        assert!(s.stops.is_empty());
        // Not elements: kept as they are.
        let s = Snippet::parse("costo: $ 5, ${ } e ${1:aperto");
        assert_eq!(s.text, "costo: $ 5, ${ } e ${1:aperto");
        assert!(s.stops.is_empty());
        let s = Snippet::parse("é😀${1:ü}");
        assert_eq!(s.stops, vec![vec![(2, 3)]]);
    }

    #[test]
    fn indentation_of_new_lines() {
        let s = Snippet::parse("match $1 {\n\t$0\n}").indented("  ", "    ");
        assert_eq!(s.text, "match  {\n      \n  }");
        assert_eq!(s.stops, vec![vec![(6, 6)]]);
        assert_eq!(s.end, Some(15));
        let plain = Snippet::plain("a\nb").indented("\t", "    ");
        assert_eq!(plain.text, "a\n\tb");
    }
}
