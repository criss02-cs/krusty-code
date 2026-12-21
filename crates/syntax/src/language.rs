//! Registro dei linguaggi: estensioni, grammatica e query di highlighting.
//! Per aggiungere un linguaggio basta una voce in [`LANGUAGES`].

use std::path::Path;
use std::sync::OnceLock;

use editor_core::Editing;
use editor_core::ropey::Rope;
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
    /// A second grammar for the nodes named `INLINE` (Markdown: emphasis,
    /// code spans and links inside the blocks), with its query.
    inline: Option<InlineConfig>,
    loaded: OnceLock<Option<Loaded>>,
}

/// The inline grammar and its highlight query.
type InlineConfig = (fn() -> Language, &'static str);

/// The nodes of the first grammar that the inline one parses.
pub(crate) const INLINE: &str = "inline";

/// The inline grammar, ready.
pub struct Inline {
    pub language: Language,
    pub query: Query,
    pub highlights: Vec<Option<Highlight>>,
}

/// Grammatica e query pronte all'uso.
pub struct Loaded {
    pub name: &'static str,
    pub language: Language,
    pub query: Query,
    /// Per ogni capture della query, l'highlight corrispondente.
    pub highlights: Vec<Option<Highlight>>,
    pub outline: Option<Query>,
    pub inline: Option<Inline>,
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
            inline: None,
            loaded: OnceLock::new(),
        }
    }

    const fn with_inline(mut self, language: fn() -> Language, query: &'static str) -> Self {
        self.inline = Some((language, query));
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
                        let inline = self.inline.and_then(|(language, source)| {
                            let language = language();
                            let query = Query::new(&language, source)
                                .inspect_err(|e| {
                                    tracing::error!("query inline di {}: {e}", self.name);
                                })
                                .ok()?;
                            let highlights = query
                                .capture_names()
                                .iter()
                                .map(|name| Highlight::resolve(name))
                                .collect();
                            Some(Inline {
                                language,
                                query,
                                highlights,
                            })
                        });
                        Some(Loaded {
                            name: self.name,
                            language,
                            query,
                            highlights,
                            outline,
                            inline,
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
pub static LANGUAGES: [LanguageConfig; 9] = [
    LanguageConfig::new(
        "Rust",
        &["rs"],
        &[],
        || tree_sitter_rust::LANGUAGE.into(),
        &[tree_sitter_rust::HIGHLIGHTS_QUERY],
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
    .with_inline(
        || tree_sitter_md::INLINE_LANGUAGE.into(),
        tree_sitter_md::HIGHLIGHT_QUERY_INLINE,
    ),
    LanguageConfig::new(
        "Python",
        &["py", "pyi"],
        &[],
        || tree_sitter_python::LANGUAGE.into(),
        &[tree_sitter_python::HIGHLIGHTS_QUERY],
        &[outline::PYTHON],
    ),
    LanguageConfig::new(
        "JavaScript",
        &["js", "mjs", "cjs", "jsx"],
        &[],
        || tree_sitter_javascript::LANGUAGE.into(),
        &[
            tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
            "\n",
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
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
            "\n",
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
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
            "\n",
            tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
            "\n",
            tree_sitter_javascript::HIGHLIGHT_QUERY,
        ],
        &[outline::JAVASCRIPT, outline::TYPESCRIPT],
    ),
    LanguageConfig::new(
        "C#",
        &["cs", "csx"],
        &[],
        || tree_sitter_c_sharp::LANGUAGE.into(),
        &[tree_sitter_c_sharp::HIGHLIGHTS_QUERY],
        &[outline::C_SHARP],
    ),
];

/// Comments, blocks and quotes of the language `name` (`auto_close` is a
/// setting: off here). Without a language there are no comments.
pub fn editing(name: Option<&str>) -> Editing {
    let (comment, quotes) = match name {
        Some("Rust" | "JSON") => (Some(("//", "")), "\""),
        Some("C#") => (Some(("//", "")), "\"'"),
        Some("JavaScript" | "TypeScript" | "TSX") => (Some(("//", "")), "\"'`"),
        Some("Python" | "TOML") => (Some(("#", "")), "\"'"),
        Some("Markdown") => (Some(("<!--", "-->")), "\"`"),
        _ => (None, "\""),
    };
    Editing {
        comment,
        quotes,
        colon_indents: name == Some("Python"),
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
        assert_eq!(detected(None, "#!/bin/sh\n"), None);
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
