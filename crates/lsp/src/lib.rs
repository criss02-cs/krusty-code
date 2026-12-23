//! Client LSP generico: processi dei server, JSON-RPC su stdio,
//! sincronizzazione dei documenti, conversione delle posizioni.

#![cfg_attr(test, allow(clippy::unwrap_used))]

#[macro_use]
extern crate editor_i18n;

pub mod client;
pub mod install;
pub mod jsonrpc;
pub mod log;
pub mod manager;
pub mod position;
pub mod servers;
pub mod shell_env;
pub mod sync;
pub mod transport;
pub mod uri;
pub mod watch;

pub use client::{Client, Error, Event, ServerEvent, ServerId};
pub use lsp_types;
pub use manager::{First, Manager, Requests, Server, Start, Status};
pub use position::Encoding;
