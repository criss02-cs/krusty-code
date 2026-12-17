//! Registro dei linguaggi: estensioni, grammatica e query di highlighting.
//! Per aggiungere un linguaggio basta una voce in [`LANGUAGES`].

use std::path::Path;
use std::sync::OnceLock;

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
pub static LANGUAGES: [LanguageConfig; 8] = [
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
        &["Cargo.lock"],
        || tree_sitter_toml_ng::LANGUAGE.into(),
        &[tree_sitter_toml_ng::HIGHLIGHTS_QUERY],
        &[outline::TOML],
    ),
    LanguageConfig::new(
        "JSON",
        &["json"],
        &[],
        || tree_sitter_json::LANGUAGE.into(),
        &[tree_sitter_json::HIGHLIGHTS_QUERY],
        &[outline::JSON],
    ),
    // The block grammar, and the inline one (emphasis, code spans, links)
    // in each paragraph.
    LanguageConfig::new(
        "Markdown",
        &["md", "markdown"],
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
];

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

/// The language called `name` (case-insensitive).
pub fn by_name(name: &str) -> Option<&'static LanguageConfig> {
    LANGUAGES.iter().find(|c| c.name.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
