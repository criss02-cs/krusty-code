//! Le espressioni dentro l'HTML: `{{ }}`, i blocchi `@if`/`@for` di Angular,
//! i binding (`[x]`, `(x)`, `*x`, quelli di Vue) e gli `onclick`.
//!
//! La grammatica dell'HTML non le conosce: per lei sono testo e stringhe. Qui
//! si trovano scorrendo quei nodi, e ognuna è analizzata da sola come
//! TypeScript. Restano i colori, non gli alberi: sono pezzi piccoli, e quelli
//! che non cambiano vengono dalla cache.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::time::{Duration, Instant};

use editor_core::ropey::Rope;
use tree_sitter::{InputEdit, Node, Parser, Tree};

use crate::brackets;
use crate::highlight::Highlight;
use crate::language::by_name;
use crate::syntax::{paint_captures, runs};

type Mark = (Range<usize>, Highlight);

#[derive(Debug, Clone, Default)]
pub(crate) struct Template {
    /// In bytes, sorted and disjoint.
    marks: Vec<Mark>,
    /// The colors of each expression, from its start.
    cache: HashMap<(bool, String), Vec<Mark>>,
}

/// Longer ones are not expressions, but text with an unclosed `{{`.
const MAX_EXPRESSION: usize = 5000;

/// The blocks of Angular (`else if` before `else`).
const BLOCKS: [&str; 13] = [
    "if",
    "else if",
    "else",
    "for",
    "empty",
    "switch",
    "case",
    "default",
    "defer",
    "placeholder",
    "loading",
    "error",
    "let",
];

/// The words of `*ngFor` and `@for` that are not TypeScript.
const WORDS: [&str; 7] = ["let", "of", "as", "track", "trackBy", "when", "on"];

/// The nodes of the HTML grammar that are not text between the tags.
const NOT_TEXT: [&str; 9] = [
    "start_tag",
    "end_tag",
    "self_closing_tag",
    "element",
    "script_element",
    "style_element",
    "comment",
    "doctype",
    "erroneous_end_tag",
];

/// The bytes of the `<` in the expressions of the text (`@if (a < b)`): for
/// the grammar of HTML they would open a tag. `None`: `budget` was not
/// enough.
pub(crate) fn comparisons(rope: &Rope, budget: Option<Duration>) -> Option<Vec<usize>> {
    let started = Instant::now();
    let mut found = Vec::new();
    let mut base = 0;
    let mut done = 0;
    for chunk in rope.chunks() {
        if budget.is_some_and(|b| started.elapsed() > b) {
            return None;
        }
        let bytes = chunk.as_bytes();
        for (i, b) in bytes.iter().enumerate() {
            let at = base + i;
            if !matches!(b, b'@' | b'{') || at < done {
                continue;
            }
            // Nearly all of them are short, and most are in this chunk.
            let near = chunk.get(i..(i + SHORT_EXPRESSION).min(chunk.len()));
            let mut text = near.map(Cow::Borrowed).unwrap_or_default();
            let mut len = expression_len(&text);
            if len.is_none() && may_start(rope, at) {
                let start = rope.byte_to_char(at);
                let end = rope.len_chars().min(start + MAX_EXPRESSION);
                text = Cow::Owned(rope.slice(start..end).to_string());
                len = expression_len(&text);
            }
            let Some(len) = len else { continue };
            found.extend(text[..len].match_indices('<').map(|(i, _)| at + i));
            done = at + len;
        }
        base += bytes.len();
    }
    Some(found)
}

const SHORT_EXPRESSION: usize = 200;

/// Whether a `{{` or a block with an expression starts at byte `at`.
fn may_start(rope: &Rope, at: usize) -> bool {
    let first: String = rope.byte_slice(at..).chars().take(20).collect();
    let block = |rest: &str| {
        let after = BLOCKS.iter().find_map(|b| Some((b, rest.strip_prefix(b)?)));
        after.is_some_and(|(b, rest)| *b == "let" || rest.trim_start().starts_with('('))
    };
    first.starts_with("{{") || first.strip_prefix('@').is_some_and(block)
}

/// The length of the `{{ }}`, or of the block up to the end of its header,
/// that `text` starts with.
fn expression_len(text: &str) -> Option<usize> {
    if let Some(inside) = text.strip_prefix("{{") {
        let len = inside.find("}}")?;
        // An unclosed one does not reach into the next.
        return (!inside[..len].contains("{{")).then_some(len + 4);
    }
    let block = text.strip_prefix('@')?;
    let block = BLOCKS.iter().find(|b| block.starts_with(**b))?;
    let from = 1 + block.len();
    let rest = &text[from..];
    if *block == "let" {
        return rest
            .starts_with(' ')
            .then(|| rest.find(';'))?
            .map(|i| from + i);
    }
    let open = rest.len() - rest.trim_start().len();
    let close = closing(&rest[open..]).filter(|_| rest[open..].starts_with('('))?;
    Some(from + open + close + 1)
}

impl Template {
    /// `None`: `budget` was not enough.
    pub(crate) fn new(
        rope: &Rope,
        tree: &Tree,
        old: &Self,
        budget: Option<Duration>,
    ) -> Option<Self> {
        let mut scan = Scan {
            rope,
            old,
            new: Self::default(),
            parser: None,
            open: Vec::new(),
            started: Instant::now(),
            budget,
        };
        scan.node(tree.root_node())?;
        scan.new.marks.sort_by_key(|(r, _)| r.start);
        Some(scan.new)
    }

    pub(crate) fn edit(&mut self, e: &InputEdit) {
        self.marks.retain_mut(|(r, _)| {
            if r.start >= e.old_end_byte {
                r.start = r.start - e.old_end_byte + e.new_end_byte;
                r.end = r.end - e.old_end_byte + e.new_end_byte;
                return true;
            }
            r.end <= e.start_byte
        });
    }

    /// The marks that touch `range`.
    pub(crate) fn marks(&self, range: &Range<usize>) -> &[Mark] {
        let from = self.marks.partition_point(|(r, _)| r.end <= range.start);
        let to = self.marks.partition_point(|(r, _)| r.start < range.end);
        &self.marks[from..to.max(from)]
    }
}

struct Scan<'a> {
    rope: &'a Rope,
    old: &'a Template,
    new: Template,
    parser: Option<Parser>,
    /// The open braces: of a block (`@if (...) {`), or just text.
    open: Vec<bool>,
    started: Instant,
    budget: Option<Duration>,
}

impl Scan<'_> {
    fn text(&self, range: Range<usize>) -> String {
        let end = range.end.min(self.rope.len_bytes());
        self.rope.byte_slice(range.start.min(end)..end).to_string()
    }

    fn mark(&mut self, range: Range<usize>, name: &str) {
        if let Some(highlight) = Highlight::resolve(name) {
            self.new.marks.push((range, highlight));
        }
    }

    /// In the order of the text, so that the blocks open before they close.
    fn node(&mut self, root: Node) -> Option<()> {
        let mut cursor = root.walk();
        // The text between two tags may be many nodes (`a && b`: entities
        // and errors): it is read as one.
        let mut text: Option<Range<usize>> = None;
        let mut depth = 0usize;
        if !cursor.goto_first_child() {
            return Some(());
        }
        loop {
            if self.budget.is_some_and(|b| self.started.elapsed() > b) {
                return None;
            }
            let node = cursor.node();
            let kind = node.kind();
            if NOT_TEXT.contains(&kind) {
                if let Some(text) = text.take() {
                    self.content(text);
                }
                if kind == "start_tag" || kind == "self_closing_tag" {
                    self.tag(node);
                } else if kind == "element" && cursor.goto_first_child() {
                    depth += 1;
                    continue;
                }
            } else {
                let start = text.map_or(node.start_byte(), |t| t.start);
                text = Some(start..node.end_byte());
            }
            while !cursor.goto_next_sibling() {
                if let Some(text) = text.take() {
                    self.content(text);
                }
                if depth == 0 || !cursor.goto_parent() {
                    return Some(());
                }
                depth -= 1;
            }
        }
    }

    fn tag(&mut self, tag: Node) {
        let mut cursor = tag.walk();
        for attribute in tag.children(&mut cursor) {
            if attribute.kind() != "attribute" {
                continue;
            }
            let mut cursor = attribute.walk();
            let (mut name, mut value) = (None, None);
            for child in attribute.children(&mut cursor) {
                match child.kind() {
                    "attribute_name" => name = Some(child.byte_range()),
                    "attribute_value" => value = Some(child.byte_range()),
                    "quoted_attribute_value" => {
                        value = child.named_child(0).map(|v| v.byte_range());
                    }
                    _ => {}
                }
            }
            let (Some(name), Some(value)) = (name, value) else {
                continue;
            };
            let name = self.text(name);
            let binding = name.starts_with(['[', '(', '*', ':', '@'])
                || name.starts_with("v-")
                || name
                    .strip_prefix("on")
                    .is_some_and(|n| n.len() > 2 && n.chars().all(|c| c.is_ascii_alphabetic()));
            if binding {
                self.expression(value, name.starts_with('*') || name == "v-for");
            } else {
                let text = self.text(value.clone());
                self.interpolations(&text, value.start);
            }
        }
    }

    /// The `{{ }}` of `text`, which starts at byte `base`.
    fn interpolations(&mut self, text: &str, base: usize) {
        let mut at = 0;
        while let Some(end) = text[at..]
            .find("{{")
            .and_then(|i| self.interpolation(text, at + i, base))
        {
            at = end;
        }
    }

    /// The `{{ }}` at `at`: where it ends.
    fn interpolation(&mut self, text: &str, at: usize, base: usize) -> Option<usize> {
        let start = at + 2;
        let end = start + text[start..].find("}}")?;
        self.mark(base + at..base + start, "punctuation.special");
        self.expression(base + start..base + end, false);
        self.mark(base + end..base + end + 2, "punctuation.special");
        Some(end + 2)
    }

    /// The text between two tags.
    fn content(&mut self, range: Range<usize>) {
        let base = range.start;
        let text = self.text(range);
        let bytes = text.as_bytes();
        let mut at = 0;
        while let Some(i) = text[at..].find(['{', '}', '@']) {
            at += i;
            if text[at..].starts_with("{{") {
                match self.interpolation(&text, at, base) {
                    Some(end) => at = end,
                    None => return,
                }
                continue;
            }
            if bytes[at] == b'{' {
                self.open.push(false);
            } else if bytes[at] == b'}' && self.open.pop() == Some(true) {
                self.mark(base + at..base + at + 1, "punctuation.bracket");
            }
            let alone = at == 0 || bytes[at - 1].is_ascii_whitespace() || bytes[at - 1] == b'}';
            if bytes[at] == b'@' && alone {
                at = self.block(&text, at, base);
            } else {
                at += 1;
            }
        }
    }

    /// The block that may start at `at`, with an `@`: where to go on.
    fn block(&mut self, text: &str, at: usize, base: usize) -> usize {
        let after = &text[at + 1..];
        let word = |b: &&&str| {
            let rest = after.strip_prefix(**b as &str);
            rest.is_some_and(|r| !r.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
        };
        let Some(block) = BLOCKS.iter().find(word) else {
            return at + 1;
        };
        let end = at + 1 + block.len();
        let blanks = |at: usize| at + text[at..].len() - text[at..].trim_start().len();
        let mut next = blanks(end);
        if *block == "let" {
            let Some(len) = text[next..].find(';') else {
                return at + 1;
            };
            self.mark(base + at..base + end, "keyword");
            self.expression(base + next..base + next + len, false);
            return next + len + 1;
        }
        let mut header = None;
        if text[next..].starts_with('(') {
            let Some(close) = closing(&text[next..]) else {
                return at + 1;
            };
            header = Some(next..next + close + 1);
            next = blanks(next + close + 1);
        }
        let opens = text[next..].starts_with('{') && !text[next..].starts_with("{{");
        if !opens {
            return at + 1;
        }
        self.mark(base + at..base + end, "keyword.control");
        if let Some(header) = header {
            self.expression(base + header.start..base + header.end, true);
        }
        self.mark(base + next..base + next + 1, "punctuation.bracket");
        self.open.push(true);
        next + 1
    }

    /// The TypeScript in `range`; `header`: with the words of `*ngFor`.
    fn expression(&mut self, range: Range<usize>, header: bool) {
        if range.is_empty() || range.len() > MAX_EXPRESSION {
            return;
        }
        let key = (header, self.text(range.clone()));
        if !self.new.cache.contains_key(&key) {
            let marks = match self.old.cache.get(&key) {
                Some(marks) => marks.clone(),
                None => self.parse(&key.1, header).unwrap_or_default(),
            };
            self.new.cache.insert(key.clone(), marks);
        }
        if let Some(marks) = self.new.cache.get(&key) {
            let at = range.start;
            let marks = marks.iter().map(|(r, h)| (at + r.start..at + r.end, *h));
            self.new.marks.extend(marks);
        }
    }

    fn parse(&mut self, text: &str, header: bool) -> Option<Vec<Mark>> {
        let lang = by_name("TypeScript")?.load()?;
        if self.parser.is_none() {
            let mut parser = Parser::new();
            parser.set_language(&lang.language).ok()?;
            self.parser = Some(parser);
        }
        let tree = self.parser.as_mut()?.parse(text, None)?;
        let rope = Rope::from_str(text);
        let mut paint = vec![None; text.len()];
        let all = 0..text.len();
        paint_captures(
            &mut paint,
            all.clone(),
            &rope,
            &tree,
            &lang.query,
            &lang.highlights,
        );
        brackets::paint(&mut paint, &all, &tree, lang.name);
        if header {
            let keyword = Highlight::resolve("keyword");
            let string = Highlight::resolve("string");
            let mut at = 0;
            for word in text.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '$') {
                let end = at + word.len();
                let member = text[..at].ends_with('.');
                if WORDS.contains(&word) && !member && paint[at] != string {
                    paint[at..end].fill(keyword);
                }
                at = end + text[end..].chars().next().map_or(0, char::len_utf8);
            }
        }
        let spans = runs(&paint);
        Some(
            spans
                .iter()
                .map(|s| (s.start..s.end, s.highlight))
                .collect(),
        )
    }
}

/// Where the bracket `text` starts with is closed (not in a string).
fn closing(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote = None;
    for (i, c) in text.char_indices() {
        match (quote, c) {
            (Some(q), _) if q == c => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'' | '`') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}
