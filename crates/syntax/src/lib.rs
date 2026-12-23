//! Syntax highlighting con tree-sitter: registro dei linguaggi, parsing
//! incrementale sul rope del core e highlight delle righe visibili.

#![cfg_attr(test, allow(clippy::unwrap_used))]

mod brackets;
pub mod highlight;
pub mod language;
pub mod outline;
pub mod syntax;
mod template;

#[cfg(test)]
mod tests;

pub use highlight::{Highlight, NAMES, Span};
pub use language::{LANGUAGES, LanguageConfig};
pub use outline::{OutlineJob, Symbol, SymbolKind};
pub use syntax::{ParseJob, Parsed, Syntax};
