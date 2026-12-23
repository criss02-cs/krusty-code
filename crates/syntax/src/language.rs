//! Registro dei linguaggi: estensioni, grammatica e query di highlighting.
//! Per aggiungere un linguaggio basta una voce in [`LANGUAGES`].

use std::path::Path;
use std::sync::OnceLock;

use editor_core::ropey::Rope;
use editor_core::{Editing, Tags};
use tree_sitter::{Language, Query};

use crate::highlight::Highlight;
use crate::outline;

/// Un linguaggio noto, caricato (query compilata) solo al primo uso.
pub struct LanguageConfig {
    pub name: &'static str,
    /// Estensioni senza punto, minuscole.
    pub extensions: &'static [&'static str],
    /// Nomi di file esatti (es. `Cargo.lock`).
    pub file_names: &'static [&'static str],
    language: fn() -> Language,
    /// Query di highlighting, concatenate in quest'ordine (TypeScript usa
    /// le sue regole più quelle di JavaScript).
    highlights: &'static [&'static str],
    /// The query of the symbols (see `outline.rs`).
    outline: &'static [&'static str],
    /// Other languages inside this one.
    layers: &'static [LayerConfig],
    /// The nodes that can hold those of the layers; empty: any.
    containers: &'static [&'static str],
    /// Expressions in its text (see `template.rs`).
    template: bool,
    loaded: OnceLock<Option<Loaded>>,
}

/// Another language inside some nodes: Markdown's emphasis and links in its
/// paragraphs, the scripts of an HTML page.
struct LayerConfig {
    /// The kind of the nodes, and of their parent (`None`: any).
    node: &'static str,
    parent: Option<&'static str>,
    language: fn() -> Option<&'static LanguageConfig>,
}

/// A layer, ready.
pub(crate) struct Layer {
    pub node: &'static str,
    pub parent: Option<&'static str>,
    pub lang: &'static Loaded,
}

/// Grammatica e query pronte all'uso.
pub struct Loaded {
    pub name: &'static str,
    pub language: Language,
    pub query: Query,
    /// Per ogni capture della query, l'highlight corrispondente.
    pub highlights: Vec<Option<Highlight>>,
    pub outline: Option<Query>,
    pub(crate) layers: Vec<Layer>,
    pub(crate) containers: &'static [&'static str],
    pub(crate) template: bool,
}

impl LanguageConfig {
    const fn new(
        name: &'static str,
        extensions: &'static [&'static str],
        file_names: &'static [&'static str],
        language: fn() -> Language,
        highlights: &'static [&'static str],
        outline: &'static [&'static str],
    ) -> Self {
        Self {
            name,
            extensions,
            file_names,
            language,
            highlights,
            outline,
            layers: &[],
            containers: &[],
            template: false,
            loaded: OnceLock::new(),
        }
    }

    const fn with_layers(
        mut self,
        layers: &'static [LayerConfig],
        containers: &'static [&'static str],
    ) -> Self {
        self.layers = layers;
        self.containers = containers;
        self
    }

    const fn with_template(mut self) -> Self {
        self.template = true;
        self
    }

    /// Grammar and compiled query; `None` (reported once on stderr) if the
    /// query does not compile against the grammar.
    pub fn load(&self) -> Option<&Loaded> {
        self.loaded
            .get_or_init(|| {
                let language = (self.language)();
                let source = self.highlights.concat();
                match Query::new(&language, &source) {
                    Ok(query) => {
                        let highlights = query
                            .capture_names()
                            .iter()
                            .map(|name| Highlight::resolve(name))
                            .collect();
                        let outline = Query::new(&language, &self.outline.concat())
                            .inspect_err(|e| {
                                tracing::error!("query dei simboli di {}: {e}", self.name);
                            })
                            .ok();
                        let layers = self.layers.iter().filter_map(|l| {
                            Some(Layer {
                                node: l.node,
                                parent: l.parent,
                                lang: (l.language)()?.load()?,
                            })
                        });
                        Some(Loaded {
                            name: self.name,
                            language,
                            query,
                            highlights,
                            outline,
                            layers: layers.collect(),
                            containers: self.containers,
                            template: self.template,
                        })
                    }
                    Err(e) => {
                        tracing::error!("query di highlighting di {} non valida: {e}", self.name);
                        None
                    }
                }
            })
            .as_ref()
    }
}

/// I linguaggi noti. Le grammatiche dipendono solo da `tree-sitter-language`:
/// vanno bene se la loro ABI (14 o 15) è tra quelle accettate da tree-sitter
/// (`MIN_COMPATIBLE_LANGUAGE_VERSION..=LANGUAGE_VERSION`, 13..=15 nella 0.27).
pub static LANGUAGES: [LanguageConfig; 14] = [
    LanguageConfig::new(
        "Rust",
        &["rs"],
        &[],
        || tree_sitter_rust::LANGUAGE.into(),
        &[RUST_FIRST, tree_sitter_rust::HIGHLIGHTS_QUERY],
        &[outline::RUST],
    ),
    LanguageConfig::new(
        "TOML",
        &["toml"],
        &["Cargo.lock", "Pipfile", "poetry.lock", "uv.lock"],
        || tree_sitter_toml_ng::LANGUAGE.into(),
        &[tree_sitter_toml_ng::HIGHLIGHTS_QUERY],
        &[outline::TOML],
    ),
    LanguageConfig::new(
        "JSON",
        &["json", "jsonc"],
        &[".babelrc", ".eslintrc", ".prettierrc", "flake.lock"],
        || tree_sitter_json::LANGUAGE.into(),
        &[tree_sitter_json::HIGHLIGHTS_QUERY],
        &[outline::JSON],
    ),
    // The block grammar, and the inline one (emphasis, code spans, links)
    // in each paragraph.
    LanguageConfig::new(
        "Markdown",
        &["md", "markdown", "mdown", "mkd"],
        &[],
        || tree_sitter_md::LANGUAGE.into(),
        &[tree_sitter_md::HIGHLIGHT_QUERY_BLOCK],
        &[outline::MARKDOWN],
    )
    .with_layers(
        &[LayerConfig {
            node: "inline",
            parent: None,
            language: || Some(&MARKDOWN_INLINE),
        }],
        &[],
    ),
    LanguageConfig::new(
        "Python",
        &["py", "pyi"],
        &[],
        || tree_sitter_python::LANGUAGE.into(),
        &[PYTHON_CONTROL, tree_sitter_python::HIGHLIGHTS_QUERY],
        &[outline::PYTHON],
    ),
    LanguageConfig::new(
        "JavaScript",
        &["js", "mjs", "cjs", "jsx"],
        &[],
        || tree_sitter_javascript::LANGUAGE.into(),
        &[
            JAVASCRIPT_CONTROL,
            tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
            JAVASCRIPT_FIRST,
            tree_sitter_javascript::HIGHLIGHT_QUERY,
        ],
        &[outline::JAVASCRIPT],
    ),
    // TypeScript's own rules come first: earlier patterns win.
    LanguageConfig::new(
        "TypeScript",
        &["ts", "mts", "cts"],
        &[],
        || tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        &[
            JAVASCRIPT_CONTROL,
            TYPESCRIPT_CONTROL,
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
            JAVASCRIPT_FIRST,
            tree_sitter_javascript::HIGHLIGHT_QUERY,
        ],
        &[outline::JAVASCRIPT, outline::TYPESCRIPT],
    ),
    LanguageConfig::new(
        "TSX",
        &["tsx"],
        &[],
        || tree_sitter_typescript::LANGUAGE_TSX.into(),
        &[
            JAVASCRIPT_CONTROL,
            TYPESCRIPT_CONTROL,
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
            "\n",
            tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
            JAVASCRIPT_FIRST,
            tree_sitter_javascript::HIGHLIGHT_QUERY,
        ],
        &[outline::JAVASCRIPT, outline::TYPESCRIPT],
    ),
    LanguageConfig::new(
        "C#",
        &["cs", "csx"],
        &[],
        || tree_sitter_c_sharp::LANGUAGE.into(),
        &[
            C_SHARP_CONTROL,
            C_SHARP_FIRST,
            tree_sitter_c_sharp::HIGHLIGHTS_QUERY,
        ],
        &[outline::C_SHARP],
    ),
    LanguageConfig::new(
        "HTML",
        &["html", "htm", "xhtml"],
        &[],
        || tree_sitter_html::LANGUAGE.into(),
        &[tree_sitter_html::HIGHLIGHTS_QUERY],
        &[outline::HTML],
    )
    .with_layers(
        &[
            LayerConfig {
                node: "raw_text",
                parent: Some("script_element"),
                language: || by_name("JavaScript"),
            },
            LayerConfig {
                node: "raw_text",
                parent: Some("style_element"),
                language: || by_name("CSS"),
            },
        ],
        &["document", "element", "script_element", "style_element"],
    )
    .with_template(),
    LanguageConfig::new(
        "CSS",
        &["css"],
        &[],
        || tree_sitter_css::LANGUAGE.into(),
        &[CSS_CONTROL, CSS_FIRST, tree_sitter_css::HIGHLIGHTS_QUERY],
        &[outline::CSS],
    ),
    // Its grammar extends that of CSS, and so does its query.
    LanguageConfig::new(
        "SCSS",
        &["scss"],
        &[],
        tree_sitter_scss::language,
        &[
            CSS_CONTROL,
            SCSS_CONTROL,
            CSS_FIRST,
            SCSS_FIRST,
            tree_sitter_scss::HIGHLIGHTS_QUERY,
            "\n",
            tree_sitter_css::HIGHLIGHTS_QUERY,
        ],
        &[outline::CSS, outline::SCSS],
    ),
    LanguageConfig::new(
        "YAML",
        &["yaml", "yml"],
        &[".clang-format", ".clangd", ".clang-tidy"],
        || tree_sitter_yaml::LANGUAGE.into(),
        &[YAML_KEYS, tree_sitter_yaml::HIGHLIGHTS_QUERY],
        &[outline::YAML],
    ),
    // The grammar of bash, good enough for the others too.
    LanguageConfig::new(
        "Shell",
        &["sh", "bash", "zsh", "ksh"],
        &[
            ".bashrc",
            ".bash_profile",
            ".bash_aliases",
            ".profile",
            ".zshrc",
            ".zshenv",
            ".zprofile",
            ".env",
        ],
        || tree_sitter_bash::LANGUAGE.into(),
        &[SHELL_FIRST, tree_sitter_bash::HIGHLIGHT_QUERY],
        &[outline::SHELL],
    ),
];

/// Not in [`LANGUAGES`]: only a layer of Markdown.
static MARKDOWN_INLINE: LanguageConfig = LanguageConfig::new(
    "Markdown inline",
    &[],
    &[],
    || tree_sitter_md::INLINE_LANGUAGE.into(),
    &[tree_sitter_md::HIGHLIGHT_QUERY_INLINE],
    &[],
);

/// Numbers, which the query of the grammar gives the name of `true`, and the
/// words that decide what runs next (`keyword.control`: a theme can give them
/// a color of their own). Here and in the `*_CONTROL` below the words are
/// those of VS Code; `for` in `impl A for B` is not one.
const RUST_FIRST: &str = r#"
[(integer_literal) (float_literal)] @number
["await" "break" "continue" "else" "if" "loop" "match" "return" "try" "while"
  "yield"] @keyword.control
(for_expression ["for" "in"] @keyword.control)
"#;

const PYTHON_CONTROL: &str = r#"
["as" "assert" "await" "break" "case" "continue" "del" "elif" "else" "except"
  "finally" "for" "from" "if" "import" "match" "pass" "raise" "return" "try"
  "while" "with" "yield"] @keyword.control
"#;

const JAVASCRIPT_CONTROL: &str = r#"
["as" "await" "break" "case" "catch" "continue" "default" "do" "else" "export"
  "finally" "for" "from" "if" "import" "new" "return" "switch" "throw" "try"
  "while" "with" "yield"] @keyword.control
"#;

const TYPESCRIPT_CONTROL: &str = r#"
"satisfies" @keyword.control
"#;

/// Not the `if` of the preprocessor, nor `default(T)`.
const C_SHARP_CONTROL: &str = r#"
(preproc_if "if" @keyword)
["await" "break" "case" "catch" "continue" "do" "else" "finally" "for" "foreach"
  "goto" "if" "return" "switch" "throw" "try" "when" "while" "yield"] @keyword.control
(foreach_statement "in" @keyword.control)
(switch_section "default" @keyword.control)
(goto_statement "default" @keyword.control)
"#;

/// The rules of the grammar begin with "every name is a variable", which would
/// win over the others: these are what a name is by where it stands.
const C_SHARP_FIRST: &str = r#"
(predefined_type) @type.builtin.keyword
((identifier) @keyword (#eq? @keyword "dynamic"))
(invocation_expression
  function: (identifier) @keyword (#eq? @keyword "nameof"))
(discard) @keyword
["and" "fixed" "not" "or"] @keyword

(using_directive name: (identifier) @type)
(using_directive (identifier) @variable.module)
(using_directive (qualified_name name: (identifier) @variable.module))
(namespace_declaration name: (identifier) @variable.module)
(namespace_declaration
  name: (qualified_name name: (identifier) @variable.module))
(file_scoped_namespace_declaration name: (identifier) @variable.module)
(file_scoped_namespace_declaration
  name: (qualified_name name: (identifier) @variable.module))
(qualified_name qualifier: (identifier) @variable.module)
(qualified_name
  qualifier: (qualified_name name: (identifier) @variable.module))
(qualified_name name: (identifier) @type)

; Before the generic types.
(invocation_expression
  function: (generic_name (identifier) @function))
(invocation_expression
  function: (member_access_expression
    name: (generic_name (identifier) @function.method)))

(interface_declaration name: (identifier) @type.interface)
(class_declaration name: (identifier) @type)
(enum_declaration name: (identifier) @type.enum)
(struct_declaration name: (identifier) @type.struct)
(record_declaration name: (identifier) @type)
(delegate_declaration name: (identifier) @type)
(constructor_declaration name: (identifier) @constructor)
(destructor_declaration name: (identifier) @constructor)
(attribute name: (identifier) @type)
(generic_name (identifier) @type)
(type_parameter name: (identifier) @type.parameter)
(type_argument_list (identifier) @type)
(type_parameter_constraints_clause (identifier) @type)
(as_expression right: (identifier) @type)
(is_expression right: (identifier) @type)
(base_list (identifier) @type)
(_ type: (identifier) @type)
(_ returns: (identifier) @type)

(method_declaration name: (identifier) @function.method)
(local_function_statement name: (identifier) @function)
(invocation_expression function: (identifier) @function)
(invocation_expression
  function: (member_access_expression name: (identifier) @function.method))
(invocation_expression
  function: (member_binding_expression name: (identifier) @function.method))

(enum_member_declaration name: (identifier) @constructor.member)
(field_declaration
  (modifier) @_const
  (variable_declaration (variable_declarator name: (identifier) @constant))
  (#eq? @_const "const"))
(local_declaration_statement
  (modifier) @_const
  (variable_declaration (variable_declarator name: (identifier) @constant))
  (#eq? @_const "const"))
(labeled_statement (identifier) @label)
(goto_statement (identifier) @label)
(parameter name: (identifier) @variable.parameter)
(implicit_parameter) @variable.parameter
(preproc_region content: (preproc_arg) @string)
"#;

const CSS_CONTROL: &str = r#"
["@media" "@import" "@charset" "@namespace" "@supports" "@keyframes"
  (at_keyword)] @keyword.control
"#;

const SCSS_CONTROL: &str = r#"
["@at-root" "@debug" "@each" "@else" "@error" "@extend" "@for" "@forward"
  "@function" "@if" "@include" "@mixin" "@return" "@use" "@warn" "@while"
  "from" "through" "in"] @keyword.control
"#;

/// The rules of the grammar begin with "every name is a variable", which here
/// would win over those for functions and classes.
const JAVASCRIPT_FIRST: &str = r#"
(function_expression name: (identifier) @function)
(function_declaration name: (identifier) @function)
(generator_function_declaration name: (identifier) @function)
(method_definition name: (property_identifier) @function.method)
(pair
  key: (property_identifier) @function.method
  value: [(function_expression) (arrow_function)])
(variable_declarator
  name: (identifier) @function
  value: [(function_expression) (arrow_function)])
(call_expression function: (identifier) @function)
(call_expression
  function: (member_expression property: (property_identifier) @function.method))
((identifier) @constant (#match? @constant "^[A-Z_][A-Z0-9_]+$"))
((identifier) @constructor (#match? @constructor "^[A-Z]"))
((identifier) @variable.builtin
  (#match? @variable.builtin "^(arguments|module|console|window|document)$"))
"#;

/// Before the rules of the grammar, which give selectors and properties the
/// same color, and none to the values.
const CSS_FIRST: &str = r##"
(class_selector (class_name) @type)
(id_selector (id_name) @type)
(pseudo_class_selector (class_name) @attribute)
(attribute_selector (plain_value) @string)
((plain_value) @variable (#match? @variable "^--"))
((property_name) @variable (#match? @variable "^([$]|--)"))
(color_value "#" @string.special)
(plain_value) @constant.builtin
"##;

/// Before the generic rules for names and arguments.
const SCSS_FIRST: &str = r"
(include_statement (identifier) @function)
[(integer_value) (float_value)] @number
";

/// What the rules of the grammar leave out (for which `return` is a command),
/// and the words of `keyword.control`.
const SHELL_FIRST: &str = r#"
["case" "do" "done" "elif" "else" "esac" "fi" "for" "if" "in" "select" "then"
  "until" "while"] @keyword.control
((command_name) @keyword.control
  (#match? @keyword.control "^(break|continue|return)$"))
["local" "declare" "readonly" "typeset"] @keyword
(number) @number
(test_operator) @operator
"#;

/// Keys like those of JSON; the rules of the grammar would take the quoted
/// ones for strings.
const YAML_KEYS: &str = r"
(block_mapping_pair key: (flow_node [(double_quote_scalar) (single_quote_scalar)] @string.special.key))
(block_mapping_pair key: (flow_node (plain_scalar (_) @string.special.key)))
(flow_mapping (_ key: (flow_node [(double_quote_scalar) (single_quote_scalar)] @string.special.key)))
(flow_mapping (_ key: (flow_node (plain_scalar (_) @string.special.key))))
";

/// Comments, blocks and quotes of the language `name` (`auto_close` is a
/// setting: off here). Without a language there are no comments.
pub fn editing(name: Option<&str>) -> Editing {
    let (comment, quotes) = match name {
        Some("Rust" | "JSON") => (Some(("//", "")), "\""),
        Some("C#") => (Some(("//", "")), "\"'"),
        Some("JavaScript" | "TypeScript" | "TSX") => (Some(("//", "")), "\"'`"),
        Some("CSS") => (Some(("/*", "*/")), "\"'"),
        Some("SCSS") => (Some(("//", "")), "\"'"),
        Some("Shell") => (Some(("#", "")), "\"'`"),
        Some("HTML") => (Some(("<!--", "-->")), "\"'"),
        Some("Python" | "TOML" | "YAML") => (Some(("#", "")), "\"'"),
        Some("Markdown") => (Some(("<!--", "-->")), "\"`"),
        _ => (None, "\""),
    };
    Editing {
        comment,
        quotes,
        colon_indents: matches!(name, Some("Python" | "YAML")),
        tags: match name {
            Some("HTML") => Tags::Html,
            Some("JavaScript" | "TSX") => Tags::Jsx,
            _ => Tags::None,
        },
        // In Markdown the indentation is part of the text.
        paste_indent: name.is_some_and(|n| n != "Markdown"),
        auto_close: false,
    }
}

/// The language of `path`, from its file name or extension.
pub fn for_path(path: &Path) -> Option<&'static LanguageConfig> {
    let file_name = path.file_name()?.to_str()?;
    if let Some(config) = LANGUAGES.iter().find(|c| c.file_names.contains(&file_name)) {
        return Some(config);
    }
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    LANGUAGES
        .iter()
        .find(|c| c.extensions.contains(&ext.as_str()))
}

/// The language of a document: its file name or extension, otherwise its
/// content (a shebang on the first line, or a vim or Emacs modeline in the
/// first or last lines). Only the edges of the text are read.
pub fn detect(path: Option<&Path>, rope: &Rope) -> Option<&'static LanguageConfig> {
    path.and_then(for_path).or_else(|| for_content(rope))
}

/// How many lines at each end may hold a modeline (as in vim).
const MODELINE_LINES: usize = 5;
/// The longest prefix of a line looked at.
const LINE_PREFIX: usize = 512;

fn for_content(rope: &Rope) -> Option<&'static LanguageConfig> {
    let line = |i: usize| -> String { rope.line(i).chars().take(LINE_PREFIX).collect() };
    let lines = rope.len_lines();
    let first = line(0);
    if let Some(language) = first.strip_prefix("#!").and_then(shebang) {
        return Some(language);
    }
    let head = 0..lines.min(MODELINE_LINES);
    let tail = lines.saturating_sub(MODELINE_LINES).max(head.end)..lines;
    head.chain(tail).find_map(|i| modeline(&line(i)))
}

/// The interpreter of a shebang (without `#!`): `/usr/bin/python3`,
/// `/usr/bin/env -S node --flag`.
fn shebang(line: &str) -> Option<&'static LanguageConfig> {
    let mut words = line.split_whitespace();
    let mut program = base_name(words.next()?);
    if program == "env" {
        // The first word that is neither an option nor a variable.
        program = base_name(words.find(|w| !w.starts_with('-') && !w.contains('='))?);
    }
    // python3, python3.12, pypy3
    let program = program.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    let name = match program {
        "python" | "pypy" => "Python",
        "node" | "nodejs" | "bun" | "qjs" => "JavaScript",
        "deno" | "ts-node" | "tsx" => "TypeScript",
        "dotnet-script" => "C#",
        "sh" | "bash" | "zsh" | "dash" | "ksh" => "Shell",
        _ => return None,
    };
    by_name(name)
}

fn base_name(word: &str) -> &str {
    word.rsplit(['/', '\\']).next().unwrap_or(word)
}

/// `vim: set ft=python:`, `vi: filetype=rust`, `-*- mode: python -*-`,
/// `-*- python -*-`.
fn modeline(line: &str) -> Option<&'static LanguageConfig> {
    if let Some(start) = line.find("-*-") {
        let rest = &line[start + 3..];
        let inner = &rest[..rest.find("-*-")?];
        let mode = if inner.contains(':') {
            inner.split(';').find_map(|part| {
                let (key, value) = part.split_once(':')?;
                key.trim().eq_ignore_ascii_case("mode").then_some(value)
            })?
        } else {
            inner
        };
        return alias(mode.trim());
    }
    let start = ["vim:", "vi:", "ex:"].iter().find_map(|tag| {
        let at = line.find(tag)?;
        // `vi:` must start the line or follow a blank (not `navi:`).
        let blank = at == 0 || line[..at].ends_with(char::is_whitespace);
        blank.then_some(at + tag.len())
    })?;
    line[start..]
        .split([' ', '\t', ':'])
        .find_map(|option| {
            let (key, value) = option.split_once('=')?;
            matches!(key, "ft" | "filetype" | "syntax").then_some(value)
        })
        .and_then(alias)
}

/// The language a modeline names (vim and Emacs names).
fn alias(name: &str) -> Option<&'static LanguageConfig> {
    let name = name.trim().to_ascii_lowercase();
    let name = name.strip_suffix("-mode").unwrap_or(&name);
    let canonical = match name {
        "rust" | "rs" => "Rust",
        "toml" => "TOML",
        "json" | "jsonc" => "JSON",
        "markdown" | "md" | "gfm" => "Markdown",
        "python" | "py" => "Python",
        "javascript" | "js" | "javascriptreact" | "jsx" | "js2" => "JavaScript",
        "typescript" | "ts" => "TypeScript",
        "typescriptreact" | "tsx" => "TSX",
        "cs" | "csharp" | "c#" => "C#",
        "html" | "xhtml" => "HTML",
        "css" => "CSS",
        "scss" => "SCSS",
        "yaml" | "yml" => "YAML",
        "sh" | "bash" | "zsh" | "ksh" | "shell" | "shell-script" => "Shell",
        _ => return None,
    };
    by_name(canonical)
}

/// The language called `name` (case-insensitive).
pub fn by_name(name: &str) -> Option<&'static LanguageConfig> {
    LANGUAGES.iter().find(|c| c.name.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_comments() {
        for config in &LANGUAGES {
            assert!(
                editing(Some(config.name)).comment.is_some(),
                "{}",
                config.name
            );
        }
    }

    #[test]
    fn every_language_loads() {
        for config in &LANGUAGES {
            let loaded = config.load();
            assert!(loaded.is_some(), "{}", config.name);
            let loaded = loaded.unwrap();
            let mut parser = tree_sitter::Parser::new();
            parser.set_language(&loaded.language).unwrap();
            // Most captures map to a known highlight.
            assert!(loaded.outline.is_some(), "{}", config.name);
            let known = loaded.highlights.iter().filter(|h| h.is_some()).count();
            assert!(known * 2 > loaded.highlights.len(), "{}", config.name);
        }
    }

    #[test]
    fn detection() {
        let name = |p: &str| for_path(Path::new(p)).map(|c| c.name);
        assert_eq!(name("src/main.rs"), Some("Rust"));
        assert_eq!(name("Cargo.toml"), Some("TOML"));
        assert_eq!(name("Cargo.lock"), Some("TOML"));
        assert_eq!(name("README.MD"), Some("Markdown"));
        assert_eq!(name("a.tsx"), Some("TSX"));
        assert_eq!(name("a.d.ts"), Some("TypeScript"));
        assert_eq!(name("app.component.html"), Some("HTML"));
        assert_eq!(name("a.scss"), Some("SCSS"));
        assert_eq!(name(".github/workflows/ci.yml"), Some("YAML"));
        assert_eq!(name(".zshrc"), Some("Shell"));
        assert_eq!(name("Makefile"), None);
        assert_eq!(name("notes.txt"), None);
        assert_eq!(by_name("python").map(|c| c.name), Some("Python"));
    }

    fn detected(path: Option<&str>, text: &str) -> Option<&'static str> {
        detect(path.map(Path::new), &Rope::from_str(text)).map(|c| c.name)
    }

    #[test]
    fn content_names_the_language() {
        let py = Some("Python");
        assert_eq!(
            detected(Some("script"), "#!/usr/bin/python3\nprint(1)\n"),
            py
        );
        assert_eq!(detected(None, "#!/usr/bin/env python3.12\n"), py);
        assert_eq!(
            detected(None, "#!/usr/bin/env -S PYTHONPATH=. python -u\n"),
            py
        );
        assert_eq!(
            detected(None, "#! /usr/local/bin/node\n"),
            Some("JavaScript")
        );
        assert_eq!(
            detected(None, "#!/usr/bin/env -S deno run\n"),
            Some("TypeScript")
        );
        assert_eq!(detected(None, "#!/bin/sh\n"), Some("Shell"));
        assert_eq!(detected(None, "#!/usr/bin/env fish\n"), None);
        assert_eq!(detected(None, "# vim: ft=yaml\n"), Some("YAML"));
        // Modelines, in the first or last lines.
        assert_eq!(
            detected(None, "# -*- mode: python; coding: utf-8 -*-\n"),
            py
        );
        assert_eq!(detected(None, "// -*- rust -*-\n"), Some("Rust"));
        let tail = format!("{}# vim: set ft=toml:\n", "x\n".repeat(50));
        assert_eq!(detected(None, &tail), Some("TOML"));
        assert_eq!(
            detected(None, "/* vi:filetype=typescriptreact */"),
            Some("TSX")
        );
        let middle = format!("{0}// vim: ft=rust\n{0}", "x\n".repeat(20));
        assert_eq!(detected(None, &middle), None);
        assert_eq!(detected(None, "navi: ft=rust\n"), None);
        assert_eq!(detected(None, "plain text"), None);
        assert_eq!(detected(None, ""), None);
    }

    #[test]
    fn the_file_name_wins_over_the_content() {
        assert_eq!(detected(Some("a.rs"), "#!/usr/bin/python\n"), Some("Rust"));
        assert_eq!(
            detected(Some("notes.txt"), "#!/usr/bin/python\n"),
            Some("Python")
        );
        assert_eq!(detected(Some("Pipfile"), ""), Some("TOML"));
        assert_eq!(detected(Some("x.mkd"), ""), Some("Markdown"));
    }
}
