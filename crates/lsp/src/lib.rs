//! Client LSP generico: processi dei server, JSON-RPC su stdio,
//! sincronizzazione dei documenti, conversione delle posizioni.

#![cfg_attr(test, allow(clippy::unwrap_used))]

pub mod position;
pub mod transport;
pub mod uri;

pub use lsp_types;
pub use position::Encoding;
