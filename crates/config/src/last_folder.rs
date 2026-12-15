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

/// Where the logs are.
pub fn log_dir() -> Option<PathBuf> {
    file().map(|f| f.with_file_name("log"))
}

/// The last folder opened, if it still exists.
pub fn last_folder() -> Option<PathBuf> {
    read(&file()?)
}

/// Remembers `folder` for the next start.
pub fn save_last_folder(folder: &Path) -> io::Result<()> {
    file().map_or(Ok(()), |f| write(&f, folder))
}

fn read(file: &Path) -> Option<PathBuf> {
    let path = PathBuf::from(std::fs::read_to_string(file).ok()?);
    (path.is_absolute() && path.is_dir()).then_some(path)
}

fn write(file: &Path, folder: &Path) -> io::Result<()> {
    let text = folder
        .to_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "percorso non UTF-8"))?;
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
        std::fs::remove_dir(&folder).unwrap();
        assert_eq!(read(&file), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
