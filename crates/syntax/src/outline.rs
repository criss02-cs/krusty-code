//! I simboli di un documento (funzioni, tipi, sezioni...) dall'albero di
//! tree-sitter: quello che mostra la struttura quando non c'è un server LSP.

use std::cmp::Reverse;
use std::ops::Range;

use editor_core::ropey::Rope;
use tree_sitter::{QueryCursor, StreamingIterator, Tree};

use crate::language::Loaded;
use crate::syntax::{RopeText, Syntax};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolKind {
    Function,
    Struct,
    Enum,
    Interface,
    /// An `impl` block.
    Object,
    Module,
    Constant,
    /// A heading, a table of settings.
    Section,
}

impl SymbolKind {
    /// The capture of the queries.
    fn by_capture(name: &str) -> Option<Self> {
        Some(match name {
            "function" => Self::Function,
            "struct" => Self::Struct,
            "enum" => Self::Enum,
            "interface" => Self::Interface,
            "object" => Self::Object,
            "module" => Self::Module,
            "constant" => Self::Constant,
            "section" => Self::Section,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub kind: SymbolKind,
    /// How many symbols it is inside of.
    pub depth: usize,
    /// In bytes: where the name starts, and the whole symbol.
    pub at: usize,
    pub range: Range<usize>,
}

/// The search of the symbols, for another thread.
pub struct OutlineJob {
    lang: &'static Loaded,
    rope: Rope,
    tree: Tree,
}

impl Syntax {
    /// None: not parsed yet, or the language has no symbols.
    pub fn outline_job(&self, rope: &Rope) -> Option<OutlineJob> {
        let lang = self.language();
        lang.outline.as_ref()?;
        Some(OutlineJob {
            lang,
            rope: rope.clone(),
            tree: self.tree()?.clone(),
        })
    }
}

impl OutlineJob {
    /// The symbols, in the order of the text.
    pub fn run(self) -> Vec<Symbol> {
        let Some(query) = &self.lang.outline else {
            return Vec::new();
        };
        let names = query.capture_names();
        let text = |range: Range<usize>| {
            let end = range.end.min(self.rope.len_bytes());
            let slice = self.rope.byte_slice(range.start.min(end)..end);
            let words: String = slice.chars().take(200).collect();
            words.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        let mut out: Vec<Symbol> = Vec::new();
        let mut cursor = QueryCursor::new();
        let mut matches = cursor.matches(query, self.tree.root_node(), RopeText(&self.rope));
        while let Some(m) = matches.next() {
            let (mut name, mut interface, mut whole) = (None, None, None);
            for capture in m.captures() {
                let range = capture.node.byte_range();
                match names[capture.index as usize] {
                    "name" => name = Some(range),
                    "trait" => interface = Some(range),
                    // `_x`: only for a predicate.
                    kind if kind.starts_with('_') => {}
                    kind => whole = SymbolKind::by_capture(kind).map(|k| (k, range)),
                }
            }
            let (Some(name), Some((kind, range))) = (name, whole) else {
                continue;
            };
            let at = name.start;
            let name = match interface {
                Some(interface) => format!("{} for {}", text(interface), text(name)),
                None => text(name).trim_matches('"').to_owned(),
            };
            out.push(Symbol {
                name,
                kind,
                depth: 0,
                at,
                range,
            });
        }
        out.sort_by_key(|s| (s.range.start, Reverse(s.range.end)));
        // An impl of a trait matches with and without it.
        out.dedup_by(|b, a| {
            let same = a.range == b.range;
            if same && b.name.len() > a.name.len() {
                std::mem::swap(a, b);
            }
            same
        });
        let mut open: Vec<usize> = Vec::new();
        for symbol in &mut out {
            while open.last().is_some_and(|&end| end <= symbol.range.start) {
                open.pop();
            }
            symbol.depth = open.len();
            open.push(symbol.range.end);
        }
        out
    }
}

pub const RUST: &str = r"
(function_item name: (_) @name) @function
(function_signature_item name: (_) @name) @function
(macro_definition name: (_) @name) @function
(struct_item name: (_) @name) @struct
(union_item name: (_) @name) @struct
(type_item name: (_) @name) @struct
(enum_item name: (_) @name) @enum
(trait_item name: (_) @name) @interface
(impl_item type: (_) @name) @object
(impl_item trait: (_) @trait type: (_) @name) @object
(mod_item name: (_) @name) @module
(source_file (const_item name: (_) @name) @constant)
(source_file (static_item name: (_) @name) @constant)
";

pub const TOML: &str = r"
(table . [(bare_key) (dotted_key) (quoted_key)] @name) @section
(table_array_element . [(bare_key) (dotted_key) (quoted_key)] @name) @section
";

pub const JSON: &str = r"
(document (object (pair key: (_) @name) @section))
";

pub const MARKDOWN: &str = r"
(section . (atx_heading heading_content: (_) @name)) @section
";

pub const PYTHON: &str = r"
(function_definition name: (_) @name) @function
(class_definition name: (_) @name) @struct
";

pub const JAVASCRIPT: &str = r"
(function_declaration name: (_) @name) @function
(generator_function_declaration name: (_) @name) @function
(method_definition name: (_) @name) @function
(class_declaration name: (_) @name) @struct
(variable_declarator name: (identifier) @name value: [(arrow_function) (function_expression)]) @function
";

pub const C_SHARP: &str = r"
(namespace_declaration name: (_) @name) @module
(file_scoped_namespace_declaration name: (_) @name) @module
(class_declaration name: (_) @name) @struct
(struct_declaration name: (_) @name) @struct
(record_declaration name: (_) @name) @struct
(interface_declaration name: (_) @name) @interface
(enum_declaration name: (_) @name) @enum
(delegate_declaration name: (_) @name) @function
(method_declaration name: (_) @name) @function
(constructor_declaration name: (_) @name) @function
(local_function_statement name: (_) @name) @function
";

/// The elements with an id, and the headings.
pub const HTML: &str = r#"
((element (start_tag (attribute (attribute_name) @_attribute
    [(attribute_value) @name (quoted_attribute_value (attribute_value) @name)]))) @object
  (#eq? @_attribute "id"))
((element (start_tag (tag_name) @_tag) . (text) @name) @section
  (#match? @_tag "^[hH][1-6]$"))
"#;

pub const CSS: &str = r"
(rule_set (selectors) @name) @section
(keyframes_statement (keyframes_name) @name) @function
(media_statement . (_) @name) @module
";

/// Besides those of CSS.
pub const SCSS: &str = r"
(mixin_statement name: (_) @name) @function
(function_statement name: (_) @name) @function
";

/// The first two levels of keys.
pub const YAML: &str = r"
(document (block_node (block_mapping (block_mapping_pair key: (_) @name) @section)))
(document (block_node (block_mapping (block_mapping_pair
  value: (block_node (block_mapping (block_mapping_pair key: (_) @name) @section))))))
";

pub const SHELL: &str = r"
(function_definition name: (_) @name) @function
";

/// Besides those of JavaScript.
pub const TYPESCRIPT: &str = r"
(abstract_class_declaration name: (_) @name) @struct
(interface_declaration name: (_) @name) @interface
(type_alias_declaration name: (_) @name) @struct
(enum_declaration name: (_) @name) @enum
(internal_module name: (_) @name) @module
";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::language::by_name;

    fn outline(language: &str, text: &str) -> Vec<String> {
        let rope = Rope::from_str(text);
        let mut syntax = Syntax::new(by_name(language).unwrap()).unwrap();
        assert!(syntax.parse(&rope, None));
        let symbols = syntax.outline_job(&rope).unwrap().run();
        for s in &symbols {
            assert!(s.range.contains(&s.at), "{s:?}");
        }
        let line = |s: &Symbol| format!("{}{:?} {}", "  ".repeat(s.depth), s.kind, s.name);
        symbols.iter().map(line).collect()
    }

    #[test]
    fn symbols_of_rust() {
        let text = "const N: u8 = 1;\nstruct Perché;\nimpl Perché {\n    fn a(&self) {}\n}\n\
                    impl fmt::Display for Perché {\n    fn fmt() {}\n}\nmod m { enum E { A } }\n";
        assert_eq!(
            outline("Rust", text),
            [
                "Constant N",
                "Struct Perché",
                "Object Perché",
                "  Function a",
                "Object fmt::Display for Perché",
                "  Function fmt",
                "Module m",
                "  Enum E",
            ]
        );
    }

    #[test]
    fn symbols_of_the_other_languages() {
        assert_eq!(
            outline("TOML", "a = 1\n[uno]\nb = 2\n[[due.tre]]\nc = 3\n"),
            ["Section uno", "Section due.tre"]
        );
        assert_eq!(
            outline("JSON", r#"{"a": {"b": 1}, "c": 2}"#),
            ["Section a", "Section c"]
        );
        assert_eq!(
            outline("Markdown", "# Uno\n\ntesto\n\n## Due\n\n# Tre\n"),
            ["Section Uno", "  Section Due", "Section Tre"]
        );
        assert_eq!(
            outline("Python", "class A:\n    def f(self):\n        pass\n"),
            ["Struct A", "  Function f"]
        );
        let js = "class A { m() {} }\nconst f = () => 1;\nfunction g() {}\n";
        let expected = ["Struct A", "  Function m", "Function f", "Function g"];
        assert_eq!(outline("JavaScript", js), expected);
        assert_eq!(outline("TypeScript", js), expected);
        assert_eq!(
            outline("TSX", "interface I {}\nenum E { A }\n"),
            ["Interface I", "Enum E"]
        );
        assert_eq!(
            outline(
                "HTML",
                "<main id=\"app\"><h1>Uno due</h1><p class=\"x\">a</p></main>\n<br id=b>"
            ),
            ["Object app", "  Section Uno due", "Object b"]
        );
        let css = ".a > b, #c { d: e }\n@media (min-width: 1px) { p { q: r } }\n@keyframes k { from { a: b } }\n";
        let expected = [
            "Section .a > b, #c",
            "Module (min-width: 1px)",
            "  Section p",
            "Function k",
        ];
        assert_eq!(outline("CSS", css), expected);
        assert_eq!(
            outline("SCSS", "@mixin m($a) { b: $a; }\n.x { .y { c: d; } }\n"),
            ["Function m", "Section .x", "  Section .y"]
        );
        assert_eq!(
            outline(
                "YAML",
                "name: ci\n\"on\": push\njobs:\n  build:\n    steps: 1\n"
            ),
            [
                "Section name",
                "Section on",
                "Section jobs",
                "  Section build"
            ]
        );
        assert_eq!(
            outline("Shell", "f() {\n  echo\n}\nfunction g { :; }\n"),
            ["Function f", "Function g"]
        );
        let cs = "namespace N;\npublic class A {\n    public A() {}\n    int F(int x) => x;\n}\ninterface I {}\nenum E { X }\nrecord R(int X);\n";
        assert_eq!(
            outline("C#", cs),
            [
                "Module N",
                "  Struct A",
                "    Function A",
                "    Function F",
                "  Interface I",
                "  Enum E",
                "  Struct R"
            ]
        );
    }
}
