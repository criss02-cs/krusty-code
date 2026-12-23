//! `ReplaceFileW`: l'unico codice `unsafe` del progetto.
//!
//! Un semplice `rename` del file temporaneo sopra l'originale gli fa perdere
//! l'identità: ACL esplicite, attributi (nascosto, sistema...), alternate data
//! streams, data di creazione. `ReplaceFileW` sostituisce il contenuto e
//! trasferisce questi metadati dall'originale al nuovo file.

#![allow(unsafe_code)]

use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr;
use std::time::Duration;

use windows_sys::Win32::Foundation::{
    ERROR_INVALID_FUNCTION, ERROR_NOT_SUPPORTED, ERROR_SHARING_VIOLATION,
    ERROR_UNABLE_TO_MOVE_REPLACEMENT, ERROR_UNABLE_TO_MOVE_REPLACEMENT_2,
    ERROR_UNABLE_TO_REMOVE_REPLACED,
};
use windows_sys::Win32::Storage::FileSystem::{REPLACEFILE_WRITE_THROUGH, ReplaceFileW};

/// NUL-terminated UTF-16 path for the Win32 API.
fn wide(path: &Path) -> io::Result<Vec<u16>> {
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            t!("the path contains a NUL character"),
        ));
    }
    wide.push(0);
    Ok(wide)
}

/// How many times, and how far apart, a file that another program holds open
/// is tried again.
const RETRIES: u32 = 10;
const RETRY_DELAY: Duration = Duration::from_millis(50);

/// Replaces the existing file `target` with `replacement`, keeping the
/// target's metadata. `replacement` no longer exists on success.
pub(super) fn replace_file(target: &Path, replacement: &Path) -> io::Result<()> {
    while_busy(|| replace_once(target, replacement))
}

/// Tries `action` again while another program (antivirus, indexer, sync) has
/// one of its files open for a moment, often right after it was written: the
/// files are intact.
pub(super) fn while_busy<T>(mut action: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let busy = [ERROR_SHARING_VIOLATION, ERROR_UNABLE_TO_REMOVE_REPLACED];
    let mut attempt = 0;
    loop {
        match action() {
            Err(e) if code(&e).is_some_and(|c| busy.contains(&c)) && attempt < RETRIES => {
                attempt += 1;
                std::thread::sleep(RETRY_DELAY);
            }
            result => return result,
        }
    }
}

fn code(err: &io::Error) -> Option<u32> {
    err.raw_os_error().and_then(|code| u32::try_from(code).ok())
}

fn replace_once(target: &Path, replacement: &Path) -> io::Result<()> {
    let target_w = wide(target)?;
    let replacement_w = wide(replacement)?;
    // SAFETY: both buffers are NUL-terminated UTF-16 strings that outlive the
    // call; the backup name, `lpExclude` and `lpReserved` are optional and
    // documented to accept null.
    let ok = unsafe {
        ReplaceFileW(
            target_w.as_ptr(),
            replacement_w.as_ptr(),
            ptr::null(),
            REPLACEFILE_WRITE_THROUGH,
            ptr::null(),
            ptr::null(),
        )
    };
    if ok != 0 {
        return Ok(());
    }
    let err = io::Error::last_os_error();
    match code(&err) {
        // File systems without ReplaceFile (FAT, some network shares): plain
        // rename, losing the extended metadata rather than failing the save.
        Some(ERROR_INVALID_FUNCTION | ERROR_NOT_SUPPORTED) => std::fs::rename(replacement, target),
        // Halfway: the original is gone (or under another name, without a
        // backup name we cannot know which) and the new text is only in
        // `replacement`, which the caller would delete. In its place, without
        // the metadata, rather than losing both.
        Some(ERROR_UNABLE_TO_MOVE_REPLACEMENT | ERROR_UNABLE_TO_MOVE_REPLACEMENT_2) => {
            std::fs::rename(replacement, target)
        }
        _ => Err(err),
    }
}
