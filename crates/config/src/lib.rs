//! Configurazione dell'editor: file TOML globale e di progetto, temi,
//! combinazioni di tasti. Nessuna dipendenza di UI.

#![cfg_attr(test, allow(clippy::unwrap_used))]

mod config;
pub mod keys;
mod load;
pub mod theme;

use std::path::{Path, PathBuf};

pub use config::{Config, DEFAULT_THEME, Editor, Files, Ignored, Language, Lsp};
pub use load::{ConfigError, Loaded, from_sources, load};

/// The application's name, for its folders (one place to rename it).
pub const APP_NAME: &str = "editor";

/// Name of the configuration file, global and per project.
pub const FILE_NAME: &str = "config.toml";

/// The folder of the global configuration: `~/.config/editor` on Linux,
/// `%APPDATA%\editor\config` on Windows, `~/Library/Application
/// Support/editor` on macOS. None without a home folder.
pub fn global_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", APP_NAME).map(|d| d.config_dir().to_path_buf())
}

pub fn global_file() -> Option<PathBuf> {
    global_dir().map(|d| d.join(FILE_NAME))
}

/// `.editor/config.toml` in the workspace root.
pub fn project_file(root: &Path) -> PathBuf {
    root.join(format!(".{APP_NAME}")).join(FILE_NAME)
}

/// Reads the global file and the one of `root`.
pub fn load_for(root: &Path) -> Loaded {
    load(global_file().as_deref(), Some(&project_file(root)))
}
