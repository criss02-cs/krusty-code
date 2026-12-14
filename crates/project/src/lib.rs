//! Il progetto su disco: albero dei file, file watcher, ricerca nei file.
//! Nessuna dipendenza di UI.

#![cfg_attr(test, allow(clippy::unwrap_used))]

pub mod search;
pub mod tree;
pub mod watcher;
