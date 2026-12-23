//! Brackets colored by how deeply they are nested, as VS Code does: the names
//! are `punctuation.bracket.1`, `.2` and `.3`, then from the first again. All
//! the kinds of brackets count together. One without its partner is
//! `punctuation.bracket.unmatched`.

use std::ops::Range;
use std::sync::LazyLock;

use tree_sitter::{Node, Tree};

use crate::highlight::Highlight;

static LEVELS: LazyLock<Vec<Highlight>> = LazyLock::new(|| {
    let name = |i| format!("punctuation.bracket.{i}");
    (1..=3)
        .filter_map(|i| Highlight::resolve(&name(i)))
        .collect()
});

static UNMATCHED: LazyLock<Option<Highlight>> =
    LazyLock::new(|| Highlight::resolve("punctuation.bracket.unmatched"));

/// Of a node with more children than twice this, only the first and the last
/// ones are looked at, and those in the range: the brackets of a long list are
/// at its ends.
const EDGE: u32 = 64;

/// Past this many nodes the errors are not looked into (~3 ms).
const MAX_NODES: usize = 20_000;

/// Paints the brackets of `tree`, of the language `lang`, in `range` (bytes).
pub(crate) fn paint(
    paint: &mut [Option<Highlight>],
    range: &Range<usize>,
    tree: &Tree,
    lang: &str,
) {
    // Where they are mostly text.
    if lang == "HTML" || lang.starts_with("Markdown") {
        return;
    }
    let generics = matches!(lang, "C#" | "TypeScript" | "TSX");
    let mut set = |at: usize, highlight: Option<Highlight>| {
        if range.contains(&at) {
            paint[at - range.start] = highlight;
        }
    };
    let Some(errors) = Errors::of(tree, range) else {
        return balanced(tree.root_node(), 0, range, generics, &mut set);
    };
    for (node, level) in errors.balanced {
        balanced(node, level, range, generics, &mut set);
    }
    for (at, level) in errors.levels {
        set(at, name(level));
    }
    for at in errors.unmatched {
        set(at, *UNMATCHED);
    }
}

fn name(level: usize) -> Option<Highlight> {
    LEVELS.get(level % LEVELS.len().max(1)).copied()
}

/// The brackets of `node`, which has no errors, inside `level` others.
fn balanced(
    node: Node,
    level: usize,
    range: &Range<usize>,
    generics: bool,
    set: &mut impl FnMut(usize, Option<Highlight>),
) {
    // Not recursive: a tree can be deeper than the stack.
    let mut nodes = vec![(node, level)];
    while let Some((node, level)) = nodes.pop() {
        let children = children(node, range);
        let pairs = pairs(node, &children, generics);
        let mut inside = level;
        for (child, pair) in children.iter().zip(&pairs) {
            let level = match pair {
                Some(Side::Open) => {
                    inside += 1;
                    inside - 1
                }
                Some(Side::Close) => {
                    inside -= 1;
                    inside
                }
                None => {
                    if child.child_count() > 0 && overlaps(*child, range) {
                        nodes.push((*child, inside));
                    }
                    continue;
                }
            };
            if !child.is_missing() {
                set(last_byte(*child), name(level));
            }
        }
    }
}

fn overlaps(node: Node, range: &Range<usize>) -> bool {
    node.start_byte() < range.end && range.start < node.end_byte()
}

/// Where the bracket is: only the last char of `$(`.
fn last_byte(node: Node) -> usize {
    node.end_byte().saturating_sub(1)
}

/// The brackets of a text with errors. There the nodes say little about who
/// closes whom, so they are matched in the order of the text; what has no
/// errors inside is balanced, and is skipped.
#[derive(Default)]
struct Errors<'t> {
    /// Those with a partner: where, and the level.
    levels: Vec<(usize, usize)>,
    unmatched: Vec<usize>,
    /// The nodes without errors in the range, and the level around them.
    balanced: Vec<(Node<'t>, usize)>,
}

struct Open {
    at: usize,
    close: &'static str,
    /// `None`: not only a bracket (`${`).
    level: Option<usize>,
    /// Of what is inside.
    inside: usize,
}

impl<'t> Errors<'t> {
    /// `None`: too many nodes.
    fn of(tree: &'t Tree, range: &Range<usize>) -> Option<Self> {
        let mut found = Self::default();
        let mut open: Vec<Open> = Vec::new();
        let mut cursor = tree.walk();
        for _ in 0..MAX_NODES {
            let node = cursor.node();
            if node.has_error() && !in_string(node) && cursor.goto_first_child() {
                continue;
            }
            let level = open.last().map_or(0, |o| o.inside);
            let kind = node.kind();
            if node.child_count() > 0 {
                if overlaps(node, range) {
                    found.balanced.push((node, level));
                }
            } else if node.is_named() || node.is_missing() {
                // Not a bracket of the text.
            } else if let Some(close) = closed_by(kind) {
                let colored = is_colored(kind);
                open.push(Open {
                    at: last_byte(node),
                    close,
                    level: colored.then_some(level),
                    inside: level + usize::from(colored),
                });
            } else if matches!(kind, ")" | "]" | "}") {
                let at = last_byte(node);
                if let Some(i) = open.iter().rposition(|o| o.close == kind) {
                    let mut closed = open.drain(i..);
                    if let Some((start, level)) = closed.next().and_then(|o| Some((o.at, o.level?)))
                    {
                        found.levels.extend([(start, level), (at, level)]);
                    }
                    found.unmatched.extend(closed.map(|o| o.at));
                } else if node.parent().is_none_or(|p| p.kind() != "case_item") {
                    found.unmatched.push(at);
                }
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    found.unmatched.extend(open.into_iter().map(|o| o.at));
                    return Some(found);
                }
            }
        }
        None
    }
}

/// Not `${` and `#{`.
fn is_colored(kind: &str) -> bool {
    !kind.ends_with('{') || kind == "{"
}

/// What closes the bracket `kind`: `<(` and `${` are too, but not `((`, closed
/// by `))`.
fn closed_by(kind: &str) -> Option<&'static str> {
    match kind.as_bytes() {
        [b'['] => Some("]"),
        [.., b'(', b'('] | [.., b'{', b'{'] => None,
        [.., b'('] => Some(")"),
        [.., b'{'] => Some("}"),
        _ => None,
    }
}

/// The braces in the strings of Python.
fn in_string(node: Node) -> bool {
    matches!(node.kind(), "interpolation" | "format_specifier")
}

#[derive(Clone, Copy)]
enum Side {
    Open,
    Close,
}

/// The children of `node` that can matter for `range`, in order.
fn children<'t>(node: Node<'t>, range: &Range<usize>) -> Vec<Node<'t>> {
    let mut cursor = node.walk();
    let count = node.child_count();
    if count <= 2 * EDGE {
        return node.children(&mut cursor).collect();
    }
    let mut found: Vec<_> = node.children(&mut cursor).take(EDGE as usize).collect();
    let after = |found: &[Node], n: Node| {
        let last = found.last();
        last.is_none_or(|l| (l.start_byte(), l.end_byte()) < (n.start_byte(), n.end_byte()))
    };
    cursor.reset(node);
    let mut more = cursor.goto_first_child_for_byte(range.start).is_some();
    while more && cursor.node().start_byte() < range.end {
        if after(&found, cursor.node()) {
            found.push(cursor.node());
        }
        more = cursor.goto_next_sibling();
    }
    for i in count - EDGE..count {
        let child = node.child(i);
        if let Some(child) = child.filter(|c| after(&found, *c)) {
            found.push(child);
        }
    }
    found
}

/// Which of `children` are brackets with a partner among them.
fn pairs(parent: Node, children: &[Node], generics: bool) -> Vec<Option<Side>> {
    let mut sides = vec![None; children.len()];
    if in_string(parent) {
        return sides;
    }
    let generics = generics && parent.kind().starts_with("type_");
    let mut open: Vec<(usize, &str)> = Vec::new();
    for (i, child) in children.iter().enumerate() {
        if child.is_named() {
            continue;
        }
        let close = match child.kind() {
            "<" if generics => ">",
            kind @ (")" | "]" | "}" | ">") => {
                if let Some(at) = open.iter().rposition(|(_, close)| *close == kind) {
                    let first = open[at].0;
                    if is_colored(children[first].kind()) {
                        sides[first] = Some(Side::Open);
                        sides[i] = Some(Side::Close);
                    }
                    open.truncate(at);
                }
                continue;
            }
            kind => match closed_by(kind) {
                Some(close) => close,
                None => continue,
            },
        };
        open.push((i, close));
    }
    sides
}
