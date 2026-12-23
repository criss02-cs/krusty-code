//! Salvataggio sicuro su disco.
//!
//! Di norma: file temporaneo nella stessa cartella, `sync_all`, `rename` sopra
//! l'originale. Un crash non lascia mai un file scritto a metà. In più:
//! - i **symlink** vengono seguiti: si sovrascrive il file a cui puntano e il link
//!   resta un link (un `rename` sul link lo sostituirebbe con un file normale);
//! - i **metadati** dell'originale passano al nuovo file: su Unix permessi,
//!   proprietario e gruppo copiati sul temporaneo; su Windows il rename è
//!   `ReplaceFileW` (vedi `windows.rs`), che conserva ACL, attributi, alternate data
//!   streams e data di creazione;
//! - un file non scrivibile dà errore invece di essere sostituito (su Unix il
//!   `rename` riuscirebbe lo stesso, perché conta solo la cartella);
//! - se il `rename` romperebbe qualcosa che non sappiamo copiare (hard link su
//!   Unix, proprietario diverso che non possiamo ripristinare), si riscrive il
//!   file **sul posto**: non atomico, ma conserva identità e metadati del file.

use std::ffi::OsString;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

#[cfg(windows)]
mod windows;

/// Come il kernel Linux (`MAXSYMLINKS`): oltre, è quasi certamente un ciclo.
const MAX_SYMLINKS: usize = 40;

/// Writes the file at `path` with the bytes produced by `write`.
pub fn save(path: &Path, write: impl Fn(&mut dyn Write) -> io::Result<()>) -> io::Result<()> {
    let target = resolve_symlinks(path)?;
    let original = match fs::metadata(&target) {
        Ok(meta) => Some(meta),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    if let Some(meta) = &original {
        if !meta.is_file() {
            return Err(io::Error::other(tf!(
                "{path} is not a file",
                path = target.display()
            )));
        }
        // Fails with PermissionDenied on read-only files and denying ACLs,
        // without touching the content.
        let writable = || OpenOptions::new().write(true).open(&target).map(drop);
        #[cfg(windows)]
        windows::while_busy(writable)?;
        #[cfg(not(windows))]
        writable()?;
        if needs_in_place(meta) {
            return write_in_place(&target, &write);
        }
    }

    let tmp = temp_path(&target)?;
    let result = write_file(&tmp, &write).and_then(|()| match &original {
        Some(meta) => copy_metadata(&tmp, meta),
        None => Ok(true),
    });
    match result {
        Ok(true) => replace(&tmp, &target, original.is_some()).inspect_err(|_| {
            let _ = fs::remove_file(&tmp);
        }),
        // The temp file cannot get the original's metadata: write in place.
        Ok(false) => {
            let _ = fs::remove_file(&tmp);
            write_in_place(&target, &write)
        }
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// Moves the finished temp file onto `target`.
fn replace(tmp: &Path, target: &Path, target_exists: bool) -> io::Result<()> {
    #[cfg(windows)]
    if target_exists {
        return windows::replace_file(target, tmp);
    }
    let _ = target_exists;
    fs::rename(tmp, target)
}

/// Follows symlinks (relative ones from the link's directory) down to the real
/// path. A dangling link resolves to its missing target, which gets created.
fn resolve_symlinks(path: &Path) -> io::Result<PathBuf> {
    let mut current = path.to_path_buf();
    for _ in 0..MAX_SYMLINKS {
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let link = fs::read_link(&current)?;
                // `join` with an absolute path returns that path unchanged.
                current = match current.parent() {
                    Some(dir) => dir.join(link),
                    None => link,
                };
            }
            Ok(_) => return Ok(current),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(current),
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other(tf!(
        "too many levels of symbolic links: {path}",
        path = path.display()
    )))
}

fn temp_path(target: &Path) -> io::Result<PathBuf> {
    let name = target
        .file_name()
        .ok_or_else(|| io::Error::other(tf!("invalid path: {path}", path = target.display())))?;
    let mut tmp_name = OsString::from(".");
    tmp_name.push(name);
    tmp_name.push(format!(".{}.tmp", std::process::id()));
    Ok(match target.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.join(tmp_name),
        _ => PathBuf::from(tmp_name),
    })
}

fn write_file(path: &Path, write: &impl Fn(&mut dyn Write) -> io::Result<()>) -> io::Result<()> {
    finish(File::create(path)?, write)
}

/// Non-atomic fallback: truncates and rewrites the existing file, keeping its
/// inode/identity, links and metadata. A copy of the old content stands next
/// to it meanwhile: it is put back if writing fails, and a crash leaves it.
fn write_in_place(
    path: &Path,
    write: &impl Fn(&mut dyn Write) -> io::Result<()>,
) -> io::Result<()> {
    let copy = safety_copy(path)?;
    let truncate = || OpenOptions::new().write(true).truncate(true).open(path);
    let Err(e) = truncate().and_then(|file| finish(file, write)) else {
        let _ = fs::remove_file(&copy);
        return Ok(());
    };
    let restored = File::open(&copy).and_then(|mut old| {
        let mut file = truncate()?;
        io::copy(&mut old, &mut file)?;
        file.sync_all()
    });
    if restored.is_ok() {
        let _ = fs::remove_file(&copy);
        return Err(e);
    }
    Err(io::Error::new(
        e.kind(),
        tf!(
            "{e}. The previous content is in {path}",
            e,
            path = copy.display()
        ),
    ))
}

/// Copies `path` next to itself or, if the folder is not writable, in the
/// temporary folder. Without a copy the file must not be touched.
fn safety_copy(path: &Path) -> io::Result<PathBuf> {
    let near = temp_path(path)?;
    let far = near
        .file_name()
        .map(|name| std::env::temp_dir().join(name))
        .unwrap_or_else(|| near.clone());
    let copy = |to: &Path| {
        fs::copy(path, to)
            .and_then(|_| OpenOptions::new().write(true).open(to)?.sync_all())
            .inspect_err(|_| {
                let _ = fs::remove_file(to);
            })
    };
    match copy(&near) {
        Ok(()) => Ok(near),
        Err(_) => copy(&far).map(|()| far),
    }
}

fn finish(file: File, write: &impl Fn(&mut dyn Write) -> io::Result<()>) -> io::Result<()> {
    let mut writer = BufWriter::new(file);
    write(&mut writer)?;
    let file = writer.into_inner().map_err(|e| e.into_error())?;
    file.sync_all()
}

#[cfg(unix)]
fn needs_in_place(meta: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    // A rename would detach this name from the other hard links.
    meta.nlink() > 1
}

#[cfg(not(unix))]
fn needs_in_place(_meta: &Metadata) -> bool {
    false
}

#[cfg(unix)]
/// Returns false if the metadata cannot be reproduced on `tmp`.
fn copy_metadata(tmp: &Path, original: &Metadata) -> io::Result<bool> {
    use std::os::unix::fs::{MetadataExt, chown};
    let current = fs::metadata(tmp)?;
    if (current.uid(), current.gid()) != (original.uid(), original.gid())
        && chown(tmp, Some(original.uid()), Some(original.gid())).is_err()
    {
        // E.g. saving someone else's file in a shared, writable directory.
        return Ok(false);
    }
    // After chown, which may clear setuid/setgid bits.
    fs::set_permissions(tmp, original.permissions())?;
    Ok(true)
}

#[cfg(not(unix))]
/// Returns false if the metadata cannot be reproduced on `tmp`.
fn copy_metadata(tmp: &Path, original: &Metadata) -> io::Result<bool> {
    // Only the read-only attribute, already known to be off (read-only files
    // are refused above). On Windows the rest is carried by `ReplaceFileW`.
    fs::set_permissions(tmp, original.permissions())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("editor-core-save-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
        fn entries(&self) -> usize {
            fs::read_dir(&self.0).unwrap().count()
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn save_str(path: &Path, text: &str) -> io::Result<()> {
        save(path, |w| w.write_all(text.as_bytes()))
    }

    #[cfg(unix)]
    fn symlink(target: &Path, link: &Path) -> bool {
        std::os::unix::fs::symlink(target, link).is_ok()
    }

    /// Creating symlinks on Windows needs Developer Mode or admin rights:
    /// tests that need one are skipped when it fails.
    #[cfg(windows)]
    fn symlink(target: &Path, link: &Path) -> bool {
        std::os::windows::fs::symlink_file(target, link).is_ok()
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_write_in_place_puts_the_old_content_back() {
        let dir = TempDir::new("in-place");
        let (a, b) = (dir.path("a.txt"), dir.path("b.txt"));
        fs::write(&a, "originale").unwrap();
        fs::hard_link(&a, &b).unwrap();
        let failed = save(&a, |w| {
            // More than the buffer: part of it reaches the file.
            w.write_all(&[b'x'; 100_000])?;
            Err(io::Error::other("disco pieno"))
        });
        assert_eq!(failed.unwrap_err().to_string(), "disco pieno");
        assert_eq!(fs::read_to_string(&b).unwrap(), "originale");
        assert_eq!(dir.entries(), 2, "copy left behind");
        // A folder where nothing can be created: the copy goes elsewhere.
        use std::os::unix::fs::PermissionsExt;
        let mode = |m| fs::set_permissions(&dir.0, fs::Permissions::from_mode(m)).unwrap();
        mode(0o555);
        let saved = save_str(&a, "nuovo");
        mode(0o755);
        saved.unwrap();
        assert_eq!(fs::read_to_string(&b).unwrap(), "nuovo");
    }

    #[test]
    fn creates_and_overwrites() {
        let dir = TempDir::new("basic");
        let path = dir.path("a.txt");
        save_str(&path, "one").unwrap();
        save_str(&path, "two").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "two");
        assert_eq!(dir.entries(), 1, "temp file left behind");
    }

    #[test]
    fn symlink_is_followed_and_kept() {
        let dir = TempDir::new("symlink");
        let target = dir.path("real.txt");
        let link = dir.path("link.txt");
        fs::write(&target, "old").unwrap();
        // Relative target, resolved from the link's directory.
        if !symlink(Path::new("real.txt"), &link) {
            eprintln!("symlinks not available: test skipped");
            return;
        }
        save_str(&link, "new").unwrap();
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), "new");
        assert_eq!(dir.entries(), 2);
    }

    #[test]
    fn dangling_symlink_creates_target() {
        let dir = TempDir::new("dangling");
        let link = dir.path("link.txt");
        if !symlink(&dir.path("missing.txt"), &link) {
            eprintln!("symlinks not available: test skipped");
            return;
        }
        save_str(&link, "hi").unwrap();
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_to_string(dir.path("missing.txt")).unwrap(), "hi");
    }

    #[test]
    fn symlink_cycle_is_an_error() {
        let dir = TempDir::new("cycle");
        let (a, b) = (dir.path("a"), dir.path("b"));
        if !symlink(&b, &a) || !symlink(&a, &b) {
            eprintln!("symlinks not available: test skipped");
            return;
        }
        assert!(save_str(&a, "x").is_err());
    }

    #[test]
    fn read_only_file_is_refused_and_untouched() {
        let dir = TempDir::new("readonly");
        let path = dir.path("ro.txt");
        fs::write(&path, "keep").unwrap();
        let mut perms = fs::metadata(&path).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&path, perms.clone()).unwrap();

        let err = save_str(&path, "changed").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read_to_string(&path).unwrap(), "keep");
        assert_eq!(dir.entries(), 1);

        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        fs::set_permissions(&path, perms).unwrap();
    }

    #[test]
    fn directory_is_refused() {
        let dir = TempDir::new("isdir");
        fs::create_dir(dir.path("sub")).unwrap();
        assert!(save_str(&dir.path("sub"), "x").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn unix_mode_is_preserved() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("mode");
        let path = dir.path("script.sh");
        fs::write(&path, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o750)).unwrap();
        save_str(&path, "#!/bin/sh\necho hi\n").unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode, 0o750);
    }

    #[cfg(unix)]
    #[test]
    fn hard_links_stay_linked() {
        let dir = TempDir::new("hardlink");
        let (a, b) = (dir.path("a.txt"), dir.path("b.txt"));
        fs::write(&a, "old").unwrap();
        fs::hard_link(&a, &b).unwrap();
        save_str(&a, "new").unwrap();
        assert_eq!(fs::read_to_string(&b).unwrap(), "new");
    }

    #[cfg(windows)]
    fn icacls(path: &Path, args: &[&str]) -> Option<String> {
        let out = std::process::Command::new("icacls")
            .arg(path)
            .args(args)
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    #[cfg(windows)]
    #[test]
    fn windows_metadata_survives_save() {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        const FILE_ATTRIBUTE_HIDDEN: u32 = 2;

        let dir = TempDir::new("winmeta");
        let path = dir.path("meta.txt");
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .attributes(FILE_ATTRIBUTE_HIDDEN)
            .open(&path)
            .unwrap();
        // Alternate data stream (NTFS).
        let stream = dir.path("meta.txt:extra");
        fs::write(&stream, "stream data").unwrap();
        // Explicit ACE for BUILTIN\Users, by SID so the output is comparable
        // whatever the system language.
        let acl_before = icacls(&path, &["/grant", "*S-1-5-32-545:(R)"])
            .and_then(|_| icacls(&path, &[]))
            .expect("icacls");
        let before = fs::metadata(&path).unwrap();

        save_str(&path, "new content").unwrap();

        let after = fs::metadata(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new content");
        assert_ne!(
            after.file_attributes() & FILE_ATTRIBUTE_HIDDEN,
            0,
            "hidden lost"
        );
        assert_eq!(fs::read_to_string(&stream).unwrap(), "stream data");
        assert_eq!(before.created().unwrap(), after.created().unwrap());
        assert_eq!(icacls(&path, &[]).expect("icacls"), acl_before);
        assert_eq!(dir.entries(), 1, "temp file left behind");
    }

    /// Another program reads the original or the new file for a moment.
    #[cfg(windows)]
    #[test]
    fn a_file_in_use_for_a_moment_is_saved() {
        use std::os::windows::fs::OpenOptionsExt;
        use std::sync::mpsc::channel;
        use std::time::Duration;

        let dir = TempDir::new("busy");
        let path = dir.path("a.txt");
        // Not shared at all; shared, but not for deleting.
        for share in [0, 3] {
            save_str(&path, "prima").unwrap();
            let held = OpenOptions::new().read(true).share_mode(share).open(&path);
            let held = held.unwrap();
            let other = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(120));
                drop(held);
            });
            save_str(&path, "dopo").unwrap();
            other.join().unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), "dopo");
        }
        // The temporary file, as an antivirus does once it is closed.
        let (target, new) = (dir.path("b.txt"), dir.path("b.tmp"));
        fs::write(&target, "prima").unwrap();
        fs::write(&new, "dopo").unwrap();
        let (opened, ready) = channel();
        let scanned = new.clone();
        let other = std::thread::spawn(move || {
            let held = File::open(scanned).unwrap();
            opened.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(120));
            drop(held);
        });
        ready.recv().unwrap();
        replace(&new, &target, true).unwrap();
        other.join().unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "dopo");
    }

    #[cfg(windows)]
    #[test]
    fn windows_new_file_inherits_folder_acl() {
        // No original to replace: plain rename, the file gets the folder's ACL.
        let dir = TempDir::new("winnew");
        let path = dir.path("new.txt");
        save_str(&path, "x").unwrap();
        let reference = dir.path("ref.txt");
        fs::write(&reference, "y").unwrap();
        let strip = |s: String, p: &Path| s.replace(&p.display().to_string(), "");
        assert_eq!(
            strip(icacls(&path, &[]).expect("icacls"), &path),
            strip(icacls(&reference, &[]).expect("icacls"), &reference)
        );
    }
}
