//! Configurazione dell'editor: file TOML globale e di progetto, temi,
//! combinazioni di tasti. Nessuna dipendenza di UI.

#![cfg_attr(test, allow(clippy::unwrap_used))]

#[macro_use]
extern crate editor_i18n;

mod config;
pub mod keys;
mod last_folder;
mod load;
pub mod theme;

use std::io;
use std::path::{Path, PathBuf};

pub use config::{
    AUTO_LANGUAGE, Config, DEFAULT_THEME, Debug, Editor, Files, Ignored, Language, Log, LogLevel,
    Lsp, Terminal, UpdateMode,
};
pub use last_folder::{
    backup_dir, instances_dir, last_folder, log_dir, recent_folders, save_last_folder, servers_dir,
    updates_dir,
};
pub use load::{ConfigError, Loaded, from_sources, load};

/// The application's name, for its folders (one place to rename it).
pub const APP_NAME: &str = "krustycode";

/// The name before KrustyCode: its folders are moved to the new name.
const OLD_APP_NAME: &str = "editor";

/// Name of the configuration file, global and per project.
pub const FILE_NAME: &str = "config.toml";

/// The folder of the global configuration: `~/.config/krustycode` on Linux,
/// `%APPDATA%\krustycode\config` on Windows, `~/Library/Application
/// Support/krustycode` on macOS. None without a home folder.
pub fn global_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", APP_NAME).map(|d| d.config_dir().to_path_buf())
}

pub fn global_file() -> Option<PathBuf> {
    global_dir().map(|d| d.join(FILE_NAME))
}

/// `.krustycode/config.toml` in the workspace root.
pub fn project_file(root: &Path) -> PathBuf {
    root.join(format!(".{APP_NAME}")).join(FILE_NAME)
}

/// Moves the folders of the old name, `editor`, to the new one: the global
/// configuration (with its themes) and `.editor/` in `root`. Only folders
/// holding a `config.toml` or `themes/` (ours, not another program's), and
/// only if the new folder does not exist yet. Without a `root` only the
/// global one. Returns the folders moved.
pub fn migrate(root: Option<&Path>) -> io::Result<Vec<PathBuf>> {
    let mut moved = Vec::new();
    if let (Some(old), Some(new)) = (
        directories::ProjectDirs::from("", "", OLD_APP_NAME),
        directories::ProjectDirs::from("", "", APP_NAME),
    ) && move_dir(old.config_dir(), new.config_dir())?
    {
        // On Windows the configuration is `%APPDATA%\editor\config`: the
        // emptied `editor` folder goes too (it stays if anything is left).
        if let Some(parent) = old.config_dir().parent()
            && parent.file_name().is_some_and(|n| n == OLD_APP_NAME)
        {
            let _ = std::fs::remove_dir(parent);
        }
        moved.push(new.config_dir().to_path_buf());
    }
    if let Some(root) = root {
        moved.extend(migrate_project(root)?);
    }
    Ok(moved)
}

/// `.editor/` of `root` → `.krustycode/`: the new folder, if moved.
fn migrate_project(root: &Path) -> io::Result<Option<PathBuf>> {
    let new = root.join(format!(".{APP_NAME}"));
    Ok(move_dir(&root.join(format!(".{OLD_APP_NAME}")), &new)?.then_some(new))
}

/// Renames `old` to `new` if `old` is a configuration folder and `new` does
/// not exist.
fn move_dir(old: &Path, new: &Path) -> io::Result<bool> {
    let ours = old.join(FILE_NAME).is_file() || old.join("themes").is_dir();
    if !ours || new.exists() {
        return Ok(false);
    }
    if let Some(parent) = new.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::rename(old, new)?;
    Ok(true)
}

/// Reads the global file and the one of `root`, if any.
pub fn load_for(root: Option<&Path>) -> Loaded {
    load(global_file().as_deref(), root.map(project_file).as_deref())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn old_project_folders_are_moved() {
        let root = std::env::temp_dir().join(format!("krusty-migrate-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (old, new) = (root.join(".editor"), root.join(".krustycode"));
        // Not ours (no config.toml): left alone.
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("altro.txt"), "x").unwrap();
        assert!(migrate_project(&root).unwrap().is_none());
        assert!(old.exists() && !new.exists());
        // Ours: moved with everything in it.
        fs::write(old.join(FILE_NAME), "[editor]\n").unwrap();
        assert!(migrate_project(&root).unwrap() == Some(new.clone()));
        assert!(!old.exists());
        assert_eq!(
            fs::read_to_string(new.join(FILE_NAME)).unwrap(),
            "[editor]\n"
        );
        assert!(new.join("altro.txt").exists());
        assert_eq!(project_file(&root), new.join(FILE_NAME));
        // The new one exists: an old one that comes back stays where it is.
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join(FILE_NAME), "").unwrap();
        assert!(migrate_project(&root).unwrap().is_none());
        assert!(old.exists());
        fs::remove_dir_all(&root).unwrap();
    }
}
