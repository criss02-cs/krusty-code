//! Il progetto su disco: albero dei file, file watcher, ricerca nei file,
//! tipo di progetto.
//! Nessuna dipendenza di UI.

#![cfg_attr(test, allow(clippy::unwrap_used))]

#[macro_use]
extern crate editor_i18n;

pub mod kind;
mod nest;
pub mod search;
pub mod tree;
pub mod watcher;
