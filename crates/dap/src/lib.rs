//! Client DAP (Debug Adapter Protocol), senza UI: trova l'adattatore di un
//! linguaggio, compila il programma, lo avvia e segue la sessione.
//!
//! - [`adapters`]: gli adattatori noti, dove trovarli, cosa mandargli;
//! - [`targets`] (Cargo) e [`dotnet`]: cosa si può avviare in un progetto
//!   senza configurarlo;
//! - [`Session`]: una sessione, dalla compilazione alla fine.

#![cfg_attr(test, allow(clippy::unwrap_used))]

#[macro_use]
extern crate editor_i18n;

pub mod adapters;
mod build;
mod client;
pub mod dotnet;
mod session;
pub mod targets;
pub mod types;

pub use adapters::{Adapter, Kind};
pub use build::Build;
pub use session::{Event, Launch, Options, Output, Session, Step, Stop};
