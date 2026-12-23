//! Quello che deve sopravvivere alla chiusura e ai crash: la sessione di ogni
//! cartella (tab, pannelli, cursori) e le copie di sicurezza dei documenti non
//! salvati. Nessuna dipendenza di UI.
//!
//! - [`Session`]: com'è scritta sul disco (`session.json`);
//! - [`Store`]: la cartella di una sessione, usata da un solo editor alla volta;
//! - [`Saver`]: il thread che scrive, dopo un po' di inattività.

#![cfg_attr(test, allow(clippy::unwrap_used))]

#[macro_use]
extern crate editor_i18n;

mod saver;
mod store;

use std::path::PathBuf;

use editor_core::ropey::Rope;
use editor_core::{Encoding, LineEnding, SavedHistory};
use serde::{Deserialize, Serialize};

pub use saver::Saver;
pub use store::{Crash, Loaded, Store};

/// Of `session.json`: another one is not read.
const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub version: u32,
    pub docs: Vec<Doc>,
    pub layout: Layout,
    /// The pane with the focus, in the order of `layout`.
    pub focused: usize,
    pub sidebar: Sidebar,
    pub terminal: Terminal,
    /// By file, the lines (from 0).
    #[serde(default)]
    pub breakpoints: Vec<(PathBuf, Vec<usize>)>,
}

impl Session {
    pub fn new(docs: Vec<Doc>, layout: Layout) -> Self {
        Self {
            version: VERSION,
            docs,
            layout,
            focused: 0,
            sidebar: Sidebar::default(),
            terminal: Terminal::default(),
            breakpoints: Vec::new(),
        }
    }
}

/// An open document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Doc {
    /// None: never saved.
    pub path: Option<PathBuf>,
    /// None: the text is the file's.
    pub backup: Option<Backup>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Backup {
    /// The name of the copy, in the session's folder (given by [`Store`]).
    #[serde(default)]
    pub file: String,
    pub crlf: bool,
    /// See `Encoding::label`; missing in the sessions of older versions.
    #[serde(default)]
    pub encoding: String,
    /// The hash of the file the changes were made on (see
    /// `Buffer::disk_hash`): if it is another one now, it is a conflict.
    pub disk: Option<u64>,
}

impl Backup {
    pub fn new(line_ending: LineEnding, encoding: Encoding, disk: Option<u64>) -> Self {
        Self {
            file: String::new(),
            crlf: line_ending == LineEnding::CrLf,
            encoding: encoding.label().to_owned(),
            disk,
        }
    }

    pub fn encoding(&self) -> Encoding {
        Encoding::from_label(&self.encoding).unwrap_or_default()
    }

    pub fn line_ending(&self) -> LineEnding {
        if self.crlf {
            LineEnding::CrLf
        } else {
            LineEnding::Lf
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Layout {
    Pane(Pane),
    Split {
        /// One next to the other, or one above the other.
        side_by_side: bool,
        ratio: f32,
        a: Box<Layout>,
        b: Box<Layout>,
    },
}

impl Layout {
    /// From left to right and from top to bottom.
    pub fn panes(&self) -> Vec<&Pane> {
        match self {
            Self::Pane(pane) => vec![pane],
            Self::Split { a, b, .. } => {
                let mut panes = a.panes();
                panes.extend(b.panes());
                panes
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Pane {
    pub tabs: Vec<Tab>,
    pub active: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tab {
    /// Index in `Session::docs`.
    pub doc: usize,
    /// Anchor and head of every range, in chars.
    pub ranges: Vec<(usize, usize)>,
    pub primary: usize,
    /// The first line shown (with its fraction), and the pixels on the left.
    pub scroll: (f32, f32),
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Sidebar {
    pub visible: bool,
    pub width: f32,
    pub view: String,
    /// The heights chosen with the mouse; missing in older versions.
    #[serde(default)]
    pub outline_height: Option<f32>,
    #[serde(default)]
    pub files_height: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Terminal {
    pub visible: bool,
    pub height: f32,
}

/// The undo of a document, written when the editor ends.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Undo {
    pub path: Option<PathBuf>,
    /// Of the text it is for (`Document::text_hash`).
    pub hash: u64,
    pub history: SavedHistory,
}

/// The session at one moment, with the texts to copy. Cheap to make: the
/// ropes are clones.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub session: Session,
    /// For the docs with a backup, in the same order.
    pub texts: Vec<Option<Text>>,
}

#[derive(Debug, Clone)]
pub struct Text {
    /// Changes when the text does (document and revision).
    pub key: (u64, u64),
    pub rope: Rope,
}

/// The same content on disk.
impl PartialEq for Snapshot {
    fn eq(&self, other: &Self) -> bool {
        fn keys(s: &Snapshot) -> impl Iterator<Item = Option<(u64, u64)>> + '_ {
            s.texts.iter().map(|t| t.as_ref().map(|t| t.key))
        }
        self.session == other.session && keys(self).eq(keys(other))
    }
}
