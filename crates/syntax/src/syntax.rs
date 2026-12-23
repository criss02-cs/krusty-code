//! Albero sintattico di un documento: parsing incrementale e highlighting.
//!
//! Le modifiche arrivano come [`ByteEdit`] (vedi `editor_core::byte_edit`) e
//! sono applicate subito all'albero con `Tree::edit`: finché un nuovo parse
//! non è pronto si evidenzia quell'albero "interpolato", le cui posizioni sono
//! già spostate sul testo nuovo.
//!
//! Un linguaggio che ne contiene altri (Markdown, HTML) ha un albero in più per
//! ogni strato, analizzato solo in certi nodi del primo (`set_included_ranges`)
//! dopo ogni suo parse, e modificato con le stesse modifiche.

use std::cmp::Reverse;
use std::ops::{ControlFlow, Range};
use std::sync::LazyLock;
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use editor_core::ByteEdit;
use editor_core::ropey::{Rope, iter::Chunks};
use tree_sitter::{
    InputEdit, Node, ParseOptions, Parser, Point, Query, QueryCursor, StreamingIterator,
    TextProvider, Tree,
};

use crate::brackets;
use crate::highlight::{Highlight, Span};
use crate::language::{LanguageConfig, Loaded, by_name};
use crate::template::{Template, comparisons};

/// What is inside the first tree.
#[derive(Clone, Default)]
struct Layers {
    /// The tree of each layer of the language (`None`: no nodes for it).
    trees: Vec<Option<Tree>>,
    template: Template,
}

impl Layers {
    fn trees(&self) -> impl Iterator<Item = &Tree> {
        self.trees.iter().flatten()
    }

    fn edit(&mut self, edit: &InputEdit) {
        for tree in self.trees.iter_mut().flatten() {
            tree.edit(edit);
        }
        self.template.edit(edit);
    }
}

pub struct Syntax {
    lang: &'static Loaded,
    parser: Parser,
    /// L'ultimo albero, modificato con le modifiche successive al suo parse.
    tree: Option<Tree>,
    /// The trees of the layers, for the same text as `tree`.
    layers: Layers,
    /// L'albero non corrisponde al testo: serve un nuovo parse.
    dirty: bool,
    /// Cambia a ogni modifica dell'albero (per le cache dell'highlighting).
    generation: u64,
    /// Un parse è in corso in un altro thread.
    in_flight: bool,
    /// Le modifiche arrivate dopo l'avvio del parse in corso: vanno
    /// applicate anche al suo albero.
    since_job: Vec<InputEdit>,
}

/// Un parse da fare in un altro thread: testo (clone O(1) del rope) e albero
/// precedente.
pub struct ParseJob {
    lang: &'static Loaded,
    rope: Rope,
    old_tree: Option<Tree>,
    old_layers: Layers,
}

/// Risultato di [`ParseJob::run`].
pub struct Parsed {
    tree: Option<Tree>,
    layers: Layers,
    pub elapsed: Duration,
}

/// Frees a tree on another thread: with a big file it takes 20–100 ms.
fn discard(tree: Tree) {
    static BIN: LazyLock<Sender<Tree>> = LazyLock::new(|| {
        let (tx, rx) = channel();
        // Without the thread `send` gives the tree back: freed right there.
        let _ = std::thread::Builder::new()
            .name("syntax-free".to_owned())
            .spawn(move || rx.into_iter().for_each(drop));
        tx
    });
    let _ = BIN.send(tree);
}

impl Drop for Syntax {
    fn drop(&mut self) {
        let layers = self.layers.trees.drain(..).flatten();
        for tree in self.tree.take().into_iter().chain(layers) {
            discard(tree);
        }
    }
}

/// The tree of `lang` for `rope`: in a page, without the `<` of the
/// expressions.
fn parse_first(
    parser: &mut Parser,
    lang: &Loaded,
    rope: &Rope,
    old: Option<&Tree>,
    budget: Option<Duration>,
) -> Option<Tree> {
    if lang.template {
        let started = Instant::now();
        let point = |byte: usize| {
            let row = rope.byte_to_line(byte);
            Point::new(row, byte - rope.line_to_byte(row))
        };
        let mut ranges = Vec::new();
        let mut start = 0;
        let holes = comparisons(rope, budget)?;
        // Nothing to leave out: no ranges, that is the whole text.
        let ends = holes.iter().map(|at| (*at, at + 1));
        for (end, next) in ends.chain((!holes.is_empty()).then_some((rope.len_bytes(), 0))) {
            if start < end {
                ranges.push(tree_sitter::Range {
                    start_byte: start,
                    end_byte: end,
                    start_point: point(start),
                    end_point: point(end),
                });
            }
            start = next;
        }
        parser.set_included_ranges(&ranges).ok()?;
        let left = budget.map(|b| b.saturating_sub(started.elapsed()));
        return parse_rope(parser, rope, old, left);
    }
    parse_rope(parser, rope, old, budget)
}

/// The trees of the layers of `lang`, whose own is `tree` (from `old`, edited
/// like the text). `None`: `budget` was not enough.
fn parse_layers(
    lang: &Loaded,
    rope: &Rope,
    tree: &Tree,
    old: &Layers,
    budget: Option<Duration>,
) -> Option<Layers> {
    let started = Instant::now();
    let template = if lang.template {
        Template::new(rope, tree, &old.template, budget)?
    } else {
        Template::default()
    };
    if lang.layers.is_empty() {
        return Some(Layers::default());
    }
    let mut ranges = vec![Vec::new(); lang.layers.len()];
    let mut cursor = tree.walk();
    'walk: loop {
        let node = cursor.node();
        let kind = node.kind();
        let layer = lang.layers.iter().position(|l| {
            let parent = || node.parent().map(|p| p.kind());
            l.node == kind && (l.parent.is_none() || l.parent == parent())
        });
        if let Some(i) = layer {
            ranges[i].push(node.range());
        } else if (lang.containers.is_empty() || lang.containers.contains(&kind))
            && cursor.goto_first_child()
        {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                break 'walk;
            }
        }
    }
    let mut trees = Vec::new();
    for (i, (layer, ranges)) in lang.layers.iter().zip(&ranges).enumerate() {
        // No ranges would mean the whole text.
        if ranges.is_empty() {
            trees.push(None);
            continue;
        }
        let mut parser = Parser::new();
        let ready = parser.set_language(&layer.lang.language).is_ok()
            && parser.set_included_ranges(ranges).is_ok();
        if !ready {
            trees.push(None);
            continue;
        }
        let left = budget.map(|b| b.saturating_sub(started.elapsed()));
        let old = old.trees.get(i).and_then(Option::as_ref);
        trees.push(Some(parse_rope(&mut parser, rope, old, left)?));
    }
    Some(Layers { trees, template })
}

impl Syntax {
    /// `None` if the language's query does not compile.
    pub fn new(config: &'static LanguageConfig) -> Option<Self> {
        let lang = config.load()?;
        let mut parser = Parser::new();
        parser.set_language(&lang.language).ok()?;
        Some(Self {
            lang,
            parser,
            tree: None,
            layers: Layers::default(),
            dirty: true,
            generation: 0,
            in_flight: false,
            since_job: Vec::new(),
        })
    }

    pub fn language_name(&self) -> &'static str {
        self.lang.name
    }

    /// The tree is not the one of the current text.
    pub fn is_dirty(&self) -> bool {
        self.dirty || self.in_flight
    }

    pub(crate) fn language(&self) -> &'static Loaded {
        self.lang
    }

    pub fn tree(&self) -> Option<&Tree> {
        self.tree.as_ref()
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// A parse is needed and none is running.
    pub fn needs_parse(&self) -> bool {
        self.dirty && !self.in_flight
    }

    /// Applies text edits to the tree (and to the one being parsed).
    pub fn edit(&mut self, edits: &[ByteEdit]) {
        if edits.is_empty() {
            return;
        }
        for e in edits {
            let edit = input_edit(e);
            if let Some(tree) = &mut self.tree {
                tree.edit(&edit);
            }
            self.layers.edit(&edit);
            if self.in_flight {
                self.since_job.push(edit);
            }
        }
        self.dirty = true;
        self.generation += 1;
    }

    /// Parses `rope` on this thread, giving up after `budget`. Returns true
    /// if the tree now matches the text.
    pub fn parse(&mut self, rope: &Rope, budget: Option<Duration>) -> bool {
        if !self.dirty {
            return true;
        }
        if self.in_flight {
            return false;
        }
        let started = Instant::now();
        let parsed = parse_first(
            &mut self.parser,
            self.lang,
            rope,
            self.tree.as_ref(),
            budget,
        )
        .and_then(|tree| {
            let left = budget.map(|b| b.saturating_sub(started.elapsed()));
            let layers = parse_layers(self.lang, rope, &tree, &self.layers, left)?;
            Some((tree, layers))
        });
        if let Some((tree, layers)) = parsed {
            self.replace_tree(tree, layers);
            self.dirty = false;
            self.generation += 1;
            true
        } else {
            // Otherwise the next parse resumes this one, from where it
            // stopped and on the old text: every later parse ran out of
            // the budget too.
            self.parser.reset();
            false
        }
    }

    /// A parse of `rope` (the current text) to run on another thread; hand
    /// its result to [`Self::finish_job`].
    pub fn start_job(&mut self, rope: &Rope) -> ParseJob {
        self.in_flight = true;
        self.since_job.clear();
        ParseJob {
            lang: self.lang,
            rope: rope.clone(),
            old_tree: self.tree.clone(),
            old_layers: self.layers.clone(),
        }
    }

    /// Installs the tree of a finished job, updated with the edits made
    /// meanwhile. If there were any, another parse is needed.
    pub fn finish_job(&mut self, parsed: Parsed) {
        self.in_flight = false;
        let edited = !self.since_job.is_empty();
        let edits = std::mem::take(&mut self.since_job);
        let Some(mut tree) = parsed.tree else {
            return;
        };
        let mut layers = parsed.layers;
        for edit in &edits {
            tree.edit(edit);
            layers.edit(edit);
        }
        self.replace_tree(tree, layers);
        self.dirty = edited;
        self.generation += 1;
    }

    fn replace_tree(&mut self, tree: Tree, layers: Layers) {
        if let Some(old) = self.tree.replace(tree) {
            discard(old);
        }
        let old = std::mem::replace(&mut self.layers, layers);
        old.trees.into_iter().flatten().for_each(discard);
    }

    /// The job gave no result (a panic in the grammar): the old tree stays,
    /// and the same text is not tried again, only the next one.
    pub fn abandon_job(&mut self) {
        self.in_flight = false;
        self.dirty = !self.since_job.is_empty();
        self.since_job.clear();
    }

    /// Highlighted spans of each line in `lines`, in bytes from the start of
    /// the line (newline excluded). Only that byte range is queried.
    pub fn highlight_lines(&self, rope: &Rope, lines: Range<usize>) -> Vec<Vec<Span>> {
        let lines = lines.start.min(rope.len_lines())..lines.end.min(rope.len_lines());
        let Some(tree) = &self.tree else {
            return vec![Vec::new(); lines.len()];
        };
        let start = rope.line_to_byte(lines.start);
        let end = rope.line_to_byte(lines.end);
        // Which highlight covers each byte. Outer nodes are painted first, so
        // inner ones win; for the same node, the earliest pattern wins.
        let mut paint: Vec<Option<Highlight>> = vec![None; end - start];
        let (query, highlights) = (&self.lang.query, &self.lang.highlights);
        paint_captures(&mut paint, start..end, rope, tree, query, highlights);
        brackets::paint(&mut paint, &(start..end), tree, self.lang.name);
        // The layers are inside the nodes of the first tree: they win.
        for (tree, layer) in self.layers.trees.iter().zip(&self.lang.layers) {
            if let Some(tree) = tree {
                let (query, highlights) = (&layer.lang.query, &layer.lang.highlights);
                paint_captures(&mut paint, start..end, rope, tree, query, highlights);
                brackets::paint(&mut paint, &(start..end), tree, layer.lang.name);
            }
        }
        for (r, highlight) in self.layers.template.marks(&(start..end)) {
            let (s, e) = (r.start.max(start), r.end.min(end));
            paint[s - start..e - start].fill(Some(*highlight));
        }

        lines
            .map(|line| {
                let from = rope.line_to_byte(line) - start;
                let text_len = editor_core::grapheme::line_end(rope, line);
                let to = rope.char_to_byte(text_len) - start;
                runs(&paint[from..to])
            })
            .collect()
    }
}

impl Syntax {
    /// With the caret at byte `at`: the bracket right after it (or else
    /// right before it) and its partner, as the start bytes of both. The
    /// partner is the matching bracket among the siblings of the same node.
    pub fn bracket_pair(&self, at: usize) -> Option<(usize, usize)> {
        let mut trees = self.tree.iter().chain(self.layers.trees());
        trees.find_map(|tree| bracket_pair(tree, at))
    }
}

impl Syntax {
    /// Other languages may be inside this one.
    pub fn has_layers(&self) -> bool {
        !self.lang.layers.is_empty()
    }

    /// Byte `at` is inside a string or a comment.
    pub fn in_literal(&self, at: usize) -> bool {
        let Some(tree) = &self.tree else {
            return false;
        };
        let mut node = tree
            .root_node()
            .descendant_for_byte_range(at.saturating_sub(1), at);
        while let Some(n) = node {
            let kind = n.kind();
            let string = kind.contains("string") && at < n.end_byte();
            if n.start_byte() < at && (string || kind.contains("comment")) {
                return true;
            }
            // Code again.
            if kind == "template_substitution" {
                return false;
            }
            node = n.parent();
        }
        false
    }

    /// The language of the text around byte `at`: in an HTML page, that of
    /// the script or the style it is in.
    pub fn language_at(&self, at: usize) -> &'static str {
        let layers = self.layers.trees.iter().zip(&self.lang.layers);
        let inside = |tree: &Tree| {
            let ranges = tree.included_ranges();
            ranges
                .iter()
                .any(|r| r.start_byte <= at && at <= r.end_byte)
        };
        layers
            .filter(|(tree, _)| tree.as_ref().is_some_and(inside))
            .find_map(|(_, layer)| by_name(layer.lang.name))
            .map_or(self.lang.name, |l| l.name)
    }
}

fn bracket_pair(tree: &Tree, at: usize) -> Option<(usize, usize)> {
    let root = tree.root_node();
    let after = root.descendant_for_byte_range(at, at + 1);
    let before = at
        .checked_sub(1)
        .and_then(|b| root.descendant_for_byte_range(b, at));
    [after, before]
        .into_iter()
        .flatten()
        .filter(|n| n.child_count() == 0)
        .find_map(|node| {
            let partner = partner(node)?;
            Some((node.start_byte(), partner.start_byte()))
        })
}

const BRACKETS: [(&str, &str); 3] = [("(", ")"), ("[", "]"), ("{", "}")];

fn partner(node: Node) -> Option<Node> {
    let kind = node.kind();
    let parent = node.parent()?;
    let mut cursor = parent.walk();
    let mut siblings = parent.children(&mut cursor);
    if let Some(&(_, close)) = BRACKETS.iter().find(|(open, _)| *open == kind) {
        siblings
            .filter(|s| s.kind() == close && s.start_byte() > node.start_byte())
            .last()
    } else if let Some(&(open, _)) = BRACKETS.iter().find(|(_, close)| *close == kind) {
        siblings.find(|s| s.kind() == open && s.start_byte() < node.start_byte())
    } else {
        None
    }
}

impl ParseJob {
    pub fn run(self) -> Parsed {
        let started = Instant::now();
        let mut parser = Parser::new();
        let tree = parser
            .set_language(&self.lang.language)
            .ok()
            .and_then(|()| {
                parse_first(
                    &mut parser,
                    self.lang,
                    &self.rope,
                    self.old_tree.as_ref(),
                    None,
                )
            });
        let layers = tree
            .as_ref()
            .and_then(|tree| parse_layers(self.lang, &self.rope, tree, &self.old_layers, None));
        Parsed {
            tree,
            layers: layers.unwrap_or_default(),
            elapsed: started.elapsed(),
        }
    }
}

/// Parses reading the rope's chunks directly (no `String` of the file).
fn parse_rope(
    parser: &mut Parser,
    rope: &Rope,
    old_tree: Option<&Tree>,
    budget: Option<Duration>,
) -> Option<Tree> {
    let mut read = |byte: usize, _: Point| -> &[u8] {
        if byte >= rope.len_bytes() {
            return &[];
        }
        let (chunk, chunk_start, _, _) = rope.chunk_at_byte(byte);
        &chunk.as_bytes()[byte - chunk_start..]
    };
    let started = Instant::now();
    let mut give_up = |_: &tree_sitter::ParseState| match budget {
        Some(budget) if started.elapsed() > budget => ControlFlow::Break(()),
        _ => ControlFlow::Continue(()),
    };
    let options = ParseOptions::new().progress_callback(&mut give_up);
    parser.parse_with_options(&mut read, old_tree, Some(options))
}

/// Paints the captures of `query` over `range` (bytes) on `paint`. Outer
/// nodes are painted first, so inner ones win; for the same node, the
/// earliest pattern wins.
pub(crate) fn paint_captures(
    paint: &mut [Option<Highlight>],
    range: Range<usize>,
    rope: &Rope,
    tree: &Tree,
    query: &Query,
    highlights: &[Option<Highlight>],
) {
    let (start, end) = (range.start, range.end);
    let mut captures: Vec<(usize, usize, usize, Highlight)> = Vec::new();
    let mut cursor = QueryCursor::new();
    cursor.set_byte_range(range);
    let mut matches = cursor.captures(query, tree.root_node(), RopeText(rope));
    while let Some((m, i)) = matches.next() {
        let capture = m.captures()[*i];
        let Some(Some(h)) = highlights.get(capture.index as usize) else {
            continue;
        };
        let r = capture.node.byte_range();
        captures.push((r.start, r.end, m.pattern_index, *h));
    }
    captures.sort_by_key(|&(s, e, pattern, _)| (s, Reverse(e), pattern));
    captures.dedup_by(|later, earlier| later.0 == earlier.0 && later.1 == earlier.1);
    for (s, e, _, h) in captures {
        let (s, e) = (s.clamp(start, end), e.clamp(start, end));
        paint[s - start..e - start].fill(Some(h));
    }
}

fn input_edit(e: &ByteEdit) -> InputEdit {
    let point = |p: editor_core::Point| Point::new(p.row, p.col);
    InputEdit {
        start_byte: e.start_byte,
        old_end_byte: e.old_end_byte,
        new_end_byte: e.new_end_byte,
        start_position: point(e.start_point),
        old_end_position: point(e.old_end_point),
        new_end_position: point(e.new_end_point),
    }
}

/// Consecutive bytes with the same highlight, as spans.
pub(crate) fn runs(paint: &[Option<Highlight>]) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut i = 0;
    while i < paint.len() {
        let current = paint[i];
        let start = i;
        while i < paint.len() && paint[i] == current {
            i += 1;
        }
        if let Some(highlight) = current {
            spans.push(Span {
                start,
                end: i,
                highlight,
            });
        }
    }
    spans
}

/// Text of a node for the query predicates (`#match?`, `#eq?`), read from
/// the rope's chunks.
pub(crate) struct RopeText<'a>(pub(crate) &'a Rope);

impl<'a> TextProvider<&'a [u8]> for RopeText<'a> {
    type I = std::iter::Map<Chunks<'a>, fn(&'a str) -> &'a [u8]>;

    fn text(&mut self, node: Node) -> Self::I {
        let rope = self.0;
        let r = node.byte_range();
        let end = r.end.min(rope.len_bytes());
        // An interpolated tree keeps node edges on char boundaries, but
        // converting through chars never splits a char anyway.
        let (from, to) = (rope.byte_to_char(r.start.min(end)), rope.byte_to_char(end));
        rope.slice(from..to)
            .chunks()
            .map(str::as_bytes as fn(&'a str) -> &'a [u8])
    }
}
