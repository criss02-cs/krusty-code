//! L'ultima cartella aperta: riaperta quando l'app parte senza una cartella
//! (dal Finder).

use std::io;
use std::path::{Path, PathBuf};

/// Next to the user's data, not in the configuration (it is not a setting).
/// On macOS the two are the same folder.
fn file() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", crate::APP_NAME)
        .map(|d| d.data_local_dir().join("last_folder"))
}

/// Where the sessions and the copies of unsaved documents are.
pub fn backup_dir() -> Option<PathBuf> {
    file().map(|f| f.with_file_name("backup"))
}

/// Where the language servers installed by the editor are (see
/// `editor_lsp::install`).
pub fn servers_dir() -> Option<PathBuf> {
    file().map(|f| f.with_file_name("servers"))
}

/// Where the new versions of the editor are downloaded.
pub fn updates_dir() -> Option<PathBuf> {
    file().map(|f| f.with_file_name("updates"))
}

/// Where the logs are.
pub fn log_dir() -> Option<PathBuf> {
    file().map(|f| f.with_file_name("log"))
}

/// Where the open windows are listed. A debug build has its own list: trying
/// it must not open the files in the editor in use.
pub fn instances_dir() -> Option<PathBuf> {
    let name = if cfg!(debug_assertions) {
        "windows-debug"
    } else {
        "windows"
    };
    file().map(|f| f.with_file_name(name))
}

/// The last folder opened, if it still exists.
pub fn last_folder() -> Option<PathBuf> {
    read(&file()?)
}

/// Remembers `folder` for the next start and among the recent ones.
pub fn save_last_folder(folder: &Path) -> io::Result<()> {
    let Some(file) = file() else {
        return Ok(());
    };
    write(&file, folder)?;
    remember(&file.with_file_name("recent_folders"), folder)
}

const MAX_RECENT: usize = 10;

/// The folders opened, the latest first; those that no longer exist are
/// left out.
pub fn recent_folders() -> Vec<PathBuf> {
    let mut folders = file().map_or_else(Vec::new, |f| recent(&f.with_file_name("recent_folders")));
    folders.retain(|f| f.is_dir());
    folders
}

/// One per line.
fn recent(file: &Path) -> Vec<PathBuf> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    text.lines().map(PathBuf::from).collect()
}

fn remember(file: &Path, folder: &Path) -> io::Result<()> {
    let mut folders = recent(file);
    folders.retain(|f| f != folder);
    folders.insert(0, folder.to_path_buf());
    folders.truncate(MAX_RECENT);
    let lines: Vec<_> = folders.iter().filter_map(|f| f.to_str()).collect();
    std::fs::write(file, lines.join("\n"))
}

fn read(file: &Path) -> Option<PathBuf> {
    let path = PathBuf::from(std::fs::read_to_string(file).ok()?);
    (path.is_absolute() && path.is_dir()).then_some(path)
}

fn write(file: &Path, folder: &Path) -> io::Result<()> {
    let text = folder
        .to_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, t!("path is not UTF-8")))?;
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(file, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_is_read_back_while_it_exists() {
        let dir = std::env::temp_dir().join(format!("krusty-last-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (file, folder) = (dir.join("data/last_folder"), dir.join("progetto"));
        assert_eq!(read(&file), None);
        std::fs::create_dir_all(&folder).unwrap();
        write(&file, &folder).unwrap();
        assert_eq!(read(&file), Some(folder.clone()));
        let list = dir.join("data/recent_folders");
        for name in ["a", "b", "a"] {
            remember(&list, Path::new(name)).unwrap();
        }
        assert_eq!(recent(&list), [Path::new("a"), Path::new("b")]);
        std::fs::remove_dir(&folder).unwrap();
        assert_eq!(read(&file), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
