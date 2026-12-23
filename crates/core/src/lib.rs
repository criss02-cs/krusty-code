//! Modello dell'editor, senza dipendenze di UI: buffer, selezioni,
//! transazioni, undo e comandi.

#![cfg_attr(test, allow(clippy::unwrap_used))]

#[macro_use]
extern crate editor_i18n;

pub mod buffer;
pub mod byte_edit;
pub mod columns;
pub mod command;
pub mod conflict;
pub mod diff;
pub mod document;
pub mod editing;
pub mod editorconfig;
pub mod encoding;
pub mod folding;
pub mod grapheme;
pub mod history;
pub mod indent;
pub mod line_ending;
pub mod movement;
pub mod save;
pub mod search;
pub mod selection;
pub mod snippet;
pub mod transaction;
pub mod workspace;

pub use buffer::Buffer;
pub use byte_edit::{ByteEdit, Point};
pub use command::{Command, Completion, Unit};
pub use document::{Ctx, DiskChange, Document, PaneId};
pub use editing::{Editing, Tags};
pub use encoding::Encoding;
pub use folding::Rows;
pub use history::SavedHistory;
pub use line_ending::LineEnding;
pub use movement::Movement;
pub use ropey::{self, Rope};
pub use search::{SearchQuery, Searcher};
pub use selection::{Range, Selection};
pub use snippet::Snippet;
pub use transaction::{AppliedTxn, Transaction};
pub use workspace::{Close, DocId, Workspace};
