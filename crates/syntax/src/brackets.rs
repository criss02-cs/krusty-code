//! Brackets colored by how deeply they are nested, as VS Code does: the names
//! are `punctuation.bracket.1`, `.2` and `.3`, then from the first again. All
//! the kinds of brackets count together; one without its partner has no level.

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

/// Of a node with more children than twice this, only the first and the last
/// ones are looked at, and those in the range: the brackets of a long list are
/// at its ends.
const EDGE: u32 = 64;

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
    // Not recursive: a tree can be deeper than the stack.
    let mut nodes = vec![(tree.root_node(), 0)];
    while let Some((node, level)) = nodes.pop() {
        let children = children(node, range);
        let pairs = pairs(node, &children, generics);
        let mut inside = level;
        for (child, pair) in children.iter().zip(&pairs) {
            let bracket = match pair {
                Some(Side::Open) => {
                    inside += 1;
                    inside - 1
                }
                Some(Side::Close) => {
                    inside -= 1;
                    inside
                }
                None => {
                    let visible = child.start_byte() < range.end && range.start < child.end_byte();
                    if visible && child.child_count() > 0 {
                        nodes.push((*child, inside));
                    }
                    continue;
                }
            };
            // Only the bracket of `$(`.
            let at = child.end_byte().saturating_sub(1);
            if !child.is_missing() && range.contains(&at) {
                paint[at - range.start] = Some(LEVELS[bracket % LEVELS.len()]);
            }
        }
    }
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
    // The braces in the strings of Python.
    if matches!(parent.kind(), "interpolation" | "format_specifier") {
        return sides;
    }
    let generics = generics && parent.kind().starts_with("type_");
    let mut open: Vec<(usize, &str)> = Vec::new();
    for (i, child) in children.iter().enumerate() {
        if child.is_named() {
            continue;
        }
        let close = match child.kind() {
            "(" | "$(" => ")",
            "[" => "]",
            "{" => "}",
            "<" if generics => ">",
            kind @ (")" | "]" | "}" | ">") => {
                if let Some(at) = open.iter().rposition(|(_, close)| *close == kind) {
                    sides[open[at].0] = Some(Side::Open);
                    sides[i] = Some(Side::Close);
                    open.truncate(at);
                }
                continue;
            }
            _ => continue,
        };
        open.push((i, close));
    }
    sides
}
