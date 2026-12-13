//! Syntax highlighting con tree-sitter: registro dei linguaggi, parsing
//! incrementale sul rope del core e highlight delle righe visibili.

#![cfg_attr(test, allow(clippy::unwrap_used))]

pub mod highlight;
pub mod language;
pub mod syntax;

#[cfg(test)]
mod tests;

pub use highlight::{Highlight, NAMES, Span};
pub use language::{LANGUAGES, LanguageConfig};
pub use syntax::{ParseJob, Parsed, Syntax};
