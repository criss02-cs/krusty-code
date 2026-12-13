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

use windows_sys::Win32::Foundation::{ERROR_INVALID_FUNCTION, ERROR_NOT_SUPPORTED};
use windows_sys::Win32::Storage::FileSystem::{REPLACEFILE_WRITE_THROUGH, ReplaceFileW};

/// NUL-terminated UTF-16 path for the Win32 API.
fn wide(path: &Path) -> io::Result<Vec<u16>> {
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "il percorso contiene un carattere NUL",
        ));
    }
    wide.push(0);
    Ok(wide)
}

/// Replaces the existing file `target` with `replacement`, keeping the
/// target's metadata. `replacement` no longer exists on success.
pub(super) fn replace_file(target: &Path, replacement: &Path) -> io::Result<()> {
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
    match err.raw_os_error().and_then(|code| u32::try_from(code).ok()) {
        // File systems without ReplaceFile (FAT, some network shares): plain
        // rename, losing the extended metadata rather than failing the save.
        Some(ERROR_INVALID_FUNCTION | ERROR_NOT_SUPPORTED) => std::fs::rename(replacement, target),
        _ => Err(err),
    }
}
