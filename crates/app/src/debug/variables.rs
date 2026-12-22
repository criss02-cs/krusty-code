//! Le variabili del frame scelto, come albero: i figli si chiedono quando un
//! nodo si apre. Quello che è aperto resta aperto da un passo all'altro.

use std::collections::HashSet;

use editor_dap::types::{Scope, Variable};

/// What to ask the adapter: the children of the node with this path.
pub type Wanted = (String, i64);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Node {
    /// The names down to it, which is how it is known after a step.
    pub path: String,
    pub name: String,
    pub value: String,
    pub kind: Option<String>,
    /// Not zero: there are others inside.
    pub reference: i64,
    children: Option<Vec<Node>>,
}

#[derive(Debug, Default)]
pub struct Tree {
    scopes: Vec<Node>,
    open: HashSet<String>,
    /// Closed by the user: the first scope opens by itself.
    closed: HashSet<String>,
}

/// A row of the list: how deep, the node, whether it is open.
pub type Row<'a> = (usize, &'a Node, bool);

impl Tree {
    /// Another frame, or the program goes on: only what is open is kept.
    pub fn clear(&mut self) {
        self.scopes.clear();
    }

    pub fn set_scopes(&mut self, scopes: Vec<Scope>) -> Vec<Wanted> {
        let nodes = scopes.into_iter().enumerate().map(|(i, scope)| {
            let node = Node {
                path: scope.name.clone(),
                name: scope.name,
                reference: scope.variables_reference,
                ..Node::default()
            };
            if i == 0 && !scope.expensive && !self.closed.contains(&node.path) {
                self.open.insert(node.path.clone());
            }
            node
        });
        self.scopes = nodes.collect();
        wanted(&self.scopes, &self.open)
    }

    /// The answer for the node `path`; what to ask next.
    pub fn set_children(
        &mut self,
        path: &str,
        answer: Result<Vec<Variable>, String>,
    ) -> Vec<Wanted> {
        let Some(node) = find(&mut self.scopes, path) else {
            return Vec::new();
        };
        let variables = answer.unwrap_or_else(|e| {
            vec![Variable {
                value: e,
                ..Variable::default()
            }]
        });
        let mut names = HashSet::new();
        let nodes = variables.into_iter().enumerate().map(|(i, v)| {
            let mut path = format!("{path}\n{}", v.name);
            // One that hides another with the same name.
            if !names.insert(v.name.clone()) {
                path = format!("{path}\t{i}");
            }
            Node {
                path,
                name: v.name,
                value: v.value,
                kind: v.kind,
                reference: v.variables_reference,
                children: None,
            }
        });
        let nodes: Vec<Node> = nodes.collect();
        let next = wanted(&nodes, &self.open);
        node.children = Some(nodes);
        next
    }

    pub fn toggle(&mut self, path: &str) -> Option<Wanted> {
        if self.open.remove(path) {
            self.closed.insert(path.to_owned());
            return None;
        }
        self.closed.remove(path);
        self.open.insert(path.to_owned());
        let node = find(&mut self.scopes, path)?;
        node.children
            .is_none()
            .then(|| (path.to_owned(), node.reference))
    }

    pub fn rows(&self) -> Vec<Row<'_>> {
        fn add<'a>(nodes: &'a [Node], depth: usize, tree: &Tree, rows: &mut Vec<Row<'a>>) {
            for node in nodes {
                let open = node.reference != 0 && tree.open.contains(&node.path);
                rows.push((depth, node, open));
                if let (true, Some(children)) = (open, &node.children) {
                    add(children, depth + 1, tree, rows);
                }
            }
        }
        let mut rows = Vec::new();
        add(&self.scopes, 0, self, &mut rows);
        rows
    }
}

fn wanted(nodes: &[Node], open: &HashSet<String>) -> Vec<Wanted> {
    let open = nodes
        .iter()
        .filter(|n| n.reference != 0 && open.contains(&n.path));
    open.map(|n| (n.path.clone(), n.reference)).collect()
}

fn find<'a>(nodes: &'a mut [Node], path: &str) -> Option<&'a mut Node> {
    for node in nodes {
        if node.path == path {
            return Some(node);
        }
        let inside = path.strip_prefix(&node.path);
        if inside.is_some_and(|rest| rest.starts_with(['\n', '\t']))
            && let Some(children) = &mut node.children
            && let Some(found) = find(children, path)
        {
            return Some(found);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variable(name: &str, value: &str, reference: i64) -> Variable {
        Variable {
            name: name.into(),
            value: value.into(),
            kind: None,
            variables_reference: reference,
        }
    }

    fn scopes() -> Vec<Scope> {
        let scope = |name: &str, reference| Scope {
            name: name.into(),
            variables_reference: reference,
            expensive: false,
        };
        vec![scope("Locali", 1), scope("Globali", 2)]
    }

    fn shown(tree: &Tree) -> Vec<(usize, String)> {
        let rows = tree.rows().into_iter();
        rows.map(|(d, n, _)| (d, format!("{}={}", n.name, n.value)))
            .collect()
    }

    #[test]
    fn what_is_open_stays_open_after_a_step() {
        let mut tree = Tree::default();
        let locals = "Locali".to_owned();
        assert_eq!(tree.set_scopes(scopes()), [(locals.clone(), 1)]);
        let point = || vec![variable("n", "1", 0), variable("punto", "{…}", 5)];
        assert!(tree.set_children(&locals, Ok(point())).is_empty());
        let path = tree.rows()[2].1.path.clone();
        assert_eq!(tree.toggle(&path), Some((path.clone(), 5)));
        tree.set_children(&path, Ok(vec![variable("x", "7", 0)]));
        let names = |t: &Tree| shown(t).into_iter().map(|r| r.1).collect::<Vec<_>>();
        assert_eq!(
            names(&tree),
            ["Locali=", "n=1", "punto={…}", "x=7", "Globali="]
        );
        assert_eq!(shown(&tree)[3].0, 2);
        // The next stop: the same names, other references.
        tree.clear();
        tree.set_scopes(scopes());
        assert_eq!(tree.set_children(&locals, Ok(point())), [(path.clone(), 5)]);
        // Closed by hand, the first scope does not open again.
        tree.toggle(&locals);
        assert!(tree.set_scopes(scopes()).is_empty());
        assert_eq!(names(&tree), ["Locali=", "Globali="]);
    }

    #[test]
    fn homonyms_and_errors_have_their_row() {
        let mut tree = Tree::default();
        tree.set_scopes(scopes());
        let same = vec![variable("a", "1", 8), variable("a", "2", 9)];
        tree.set_children("Locali", Ok(same));
        let second = tree.rows()[2].1.path.clone();
        assert_eq!(tree.toggle(&second), Some((second.clone(), 9)));
        tree.set_children(&second, Err("non leggibile".into()));
        assert_eq!(shown(&tree)[3], (2, "=non leggibile".to_owned()));
        assert_eq!(shown(&tree)[1].1, "a=1");
    }
}
