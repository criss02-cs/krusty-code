//! Windows: le cartelle recenti nella jump list, il menu che si apre con il
//! tasto destro sull'icona nella barra delle applicazioni. Ogni voce avvia
//! `krustycode.exe <cartella>`.
//!
//! Terza eccezione a `unsafe_code`, decisa con l'utente: è un'API COM
//! (`ICustomDestinationList`) e ogni chiamata del crate `windows` è `unsafe`.
#![allow(unsafe_code)]

use std::mem::ManuallyDrop;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows::Win32::Storage::EnhancedStorage::PKEY_Title;
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PropVariantClear,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize,
};
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::Win32::UI::Shell::Common::{IObjectArray, IObjectCollection};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{
    DestinationList, EnumerableObjectCollection, ICustomDestinationList, IShellLinkW, SHStrDupW,
    ShellLink,
};
use windows::core::{HSTRING, Interface, PCWSTR, Result};

/// At most this many folders, and no more than the shell allows.
const MAX: u32 = 10;
const CATEGORY: &str = n!("Recent folders");

/// Rewrites the list in a thread (COM, a few milliseconds).
pub fn update(folders: Vec<PathBuf>) {
    crate::background::start("jump list", move || match std::env::current_exe() {
        Ok(exe) => {
            if let Err(e) = write(&exe, &folders) {
                tracing::warn!("jump list non scritta: {e}");
            }
        }
        Err(e) => tracing::warn!("jump list non scritta: {e}"),
    });
}

fn write(exe: &Path, folders: &[PathBuf]) -> Result<()> {
    // SAFETY: initializes COM for this thread, which is ours and ends with it.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
    let result = build(exe, folders);
    // SAFETY: pairs with the successful `CoInitializeEx`; the objects of
    // `build` are all released when it returns.
    unsafe { CoUninitialize() };
    result
}

fn build(exe: &Path, folders: &[PathBuf]) -> Result<()> {
    // SAFETY: COM is initialized on this thread; the arguments are valid
    // interfaces and strings that outlive the calls, and `slots` is a valid
    // place for the count.
    unsafe {
        let list: ICustomDestinationList =
            CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)?;
        let mut slots = 0u32;
        let removed: IObjectArray = list.BeginList(&mut slots)?;
        // The ones the user removed must not come back: the shell would
        // refuse the whole category.
        let removed = arguments_of(&removed)?;
        let items: IObjectCollection =
            CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER)?;
        let mut added = 0;
        for folder in folders {
            if added >= MAX.min(slots) {
                break;
            }
            let args = arguments(folder);
            if removed.contains(&args) {
                continue;
            }
            items.AddObject(&link(exe, folder, &args)?)?;
            added += 1;
        }
        if added > 0 {
            list.AppendCategory(
                &HSTRING::from(editor_i18n::text(CATEGORY)),
                &items.cast::<IObjectArray>()?,
            )?;
        }
        list.CommitList()?;
        tracing::debug!("jump list: {added} cartelle ({slots} posti)");
        Ok(())
    }
}

/// The arguments of the links in `array`.
fn arguments_of(array: &IObjectArray) -> Result<Vec<String>> {
    let mut all = Vec::new();
    // SAFETY: `i` is below the count; the buffer is valid for its length.
    unsafe {
        for i in 0..array.GetCount()? {
            let Ok(link) = array.GetAt::<IShellLinkW>(i) else {
                continue;
            };
            let mut buffer = [0u16; 1024];
            link.GetArguments(&mut buffer)?;
            let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
            all.push(String::from_utf16_lossy(&buffer[..end]));
        }
    }
    Ok(all)
}

/// The command line for `folder`: quoted, with a final `\` doubled so that it
/// does not escape the quote.
fn arguments(folder: &Path) -> String {
    let path = folder.display().to_string();
    if path.ends_with('\\') {
        format!("\"{path}\\\"")
    } else {
        format!("\"{path}\"")
    }
}

fn link(exe: &Path, folder: &Path, args: &str) -> Result<IShellLinkW> {
    let name = folder.file_name().unwrap_or(folder.as_os_str());
    let title: Vec<u16> = name.encode_wide().chain([0]).collect();
    // SAFETY: COM is initialized on this thread; `title` ends with a NUL and
    // outlives `SHStrDupW`, whose copy the PROPVARIANT owns until
    // `PropVariantClear` (`SetValue` makes its own).
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(exe))?;
        link.SetArguments(&HSTRING::from(args))?;
        // The tooltip.
        link.SetDescription(&HSTRING::from(folder))?;
        let store: IPropertyStore = link.cast()?;
        // As `InitPropVariantFromString` (an inline function of the SDK):
        // the string is allocated by COM and freed by `PropVariantClear`.
        let mut inner = PROPVARIANT_0_0 {
            vt: VT_LPWSTR,
            ..Default::default()
        };
        inner.Anonymous.pwszVal = SHStrDupW(PCWSTR(title.as_ptr()))?;
        let mut value = PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: ManuallyDrop::new(inner),
            },
        };
        let set = store.SetValue(&PKEY_Title, &value);
        PropVariantClear(&mut value)?;
        set?;
        store.Commit()?;
        Ok(link)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_final_backslash_does_not_escape_the_quote() {
        assert_eq!(arguments(Path::new(r"C:\progetti\x")), r#""C:\progetti\x""#);
        assert_eq!(arguments(Path::new(r"D:\")), r#""D:\\""#);
    }
}
