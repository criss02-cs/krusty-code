//! macOS: le cartelle recenti nel menu del Dock (tasto destro sull'icona). Una
//! voce apre la cartella in questa finestra, come "Apri cartella". Anche i file
//! e le cartelle aperti dal Finder ("Apri con", trascinati sull'icona): AppKit
//! li manda al delegate con `application:openURLs:`, non come argomenti.
//!
//! winit non gestisce né l'uno né l'altro: tre metodi si aggiungono alla classe
//! del suo delegate (`applicationDockMenu:`, l'azione delle voci e
//! `application:openURLs:`) con il runtime di Objective-C. Quarta eccezione a
//! `unsafe_code`, decisa con l'utente.
#![allow(unsafe_code)]

use std::cell::RefCell;
use std::path::PathBuf;
use std::ptr::null_mut;

use iced::futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::{NSApplication, NSMenu, NSMenuItem};
use objc2_foundation::{NSArray, NSString, NSURL};

type DockMenu = unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> *mut NSMenu;
type OpenFolder = unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut NSMenuItem);
type OpenUrls =
    unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut NSApplication, *mut NSArray<NSURL>);

/// At most this many folders.
const MAX: usize = 10;

#[derive(Default)]
struct State {
    tx: Option<UnboundedSender<PathBuf>>,
    /// The folders of the menu last shown, by tag.
    folders: Vec<PathBuf>,
    /// AppKit does not own the menu it asks for: it stays alive here.
    menu: Option<Retained<NSMenu>>,
}

thread_local! {
    // Only the main thread: the methods are called there.
    static STATE: RefCell<State> = RefCell::default();
}

/// Adds the menu and the files opened from the Finder, for the whole life of
/// the app: the folders chosen and the paths opened come from the stream. To be
/// called on the main thread once winit has set its delegate (it does when the
/// event loop is created) and before AppKit finishes launching, which is when
/// the files the app was launched with arrive: in `boot`, which iced calls
/// before running the event loop. Elsewhere the stream is empty.
pub fn listen() -> UnboundedReceiver<PathBuf> {
    let (tx, rx) = unbounded();
    let Some(mtm) = MainThreadMarker::new() else {
        return rx;
    };
    let Some(delegate) = NSApplication::sharedApplication(mtm).delegate() else {
        return rx;
    };
    let object: &AnyObject = (*delegate).as_ref();
    let class = object.class();
    // SAFETY: the functions have the signatures of the type encodings
    // (object, selector, object argument; returning an object or nothing),
    // and the selectors are the ones AppKit and the menu items call.
    let added = unsafe {
        add_method(
            class,
            sel!(applicationDockMenu:),
            std::mem::transmute::<DockMenu, Imp>(dock_menu),
            c"@@:@",
        ) && add_method(
            class,
            sel!(krustyOpenFolder:),
            std::mem::transmute::<OpenFolder, Imp>(open_folder),
            c"v@:@",
        ) && add_method(
            class,
            sel!(application:openURLs:),
            std::mem::transmute::<OpenUrls, Imp>(open_urls),
            c"v@:@@",
        )
    };
    if added {
        STATE.with_borrow_mut(|state| state.tx = Some(tx));
    } else {
        tracing::warn!("menu del Dock non aggiunto: il delegate ha già quei metodi");
    }
    rx
}

/// SAFETY: `imp` must match `types` and be called with that selector.
unsafe fn add_method(class: &AnyClass, sel: Sel, imp: Imp, types: &std::ffi::CStr) -> bool {
    let class = std::ptr::from_ref(class).cast_mut();
    // SAFETY: a live class; see the function.
    unsafe { objc2::ffi::class_addMethod(class, sel, imp, types.as_ptr()) }.as_bool()
}

/// `applicationDockMenu:` of the delegate.
unsafe extern "C-unwind" fn dock_menu(
    _this: *mut AnyObject,
    _cmd: Sel,
    _sender: *mut AnyObject,
) -> *mut NSMenu {
    let Some(mtm) = MainThreadMarker::new() else {
        return null_mut();
    };
    let app = NSApplication::sharedApplication(mtm);
    let delegate = app.delegate();
    let target: Option<&AnyObject> = delegate.as_deref().map(AsRef::as_ref);
    let mut folders = editor_config::recent_folders();
    folders.truncate(MAX);
    let menu = NSMenu::new(mtm);
    for (tag, folder) in (0..).zip(&folders) {
        let name = folder.file_name().unwrap_or(folder.as_os_str());
        let title = NSString::from_str(&name.to_string_lossy());
        // SAFETY: the action is a method of the target, added in `listen`
        // with the signature of an action (`v@:@`).
        let item = unsafe {
            let item = NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &title,
                Some(sel!(krustyOpenFolder:)),
                &NSString::new(),
            );
            item.setTarget(target);
            item
        };
        item.setTag(tag);
        item.setToolTip(Some(&NSString::from_str(&folder.display().to_string())));
        menu.addItem(&item);
    }
    let ptr = Retained::as_ptr(&menu).cast_mut();
    STATE.with_borrow_mut(|state| {
        state.folders = folders;
        state.menu = Some(menu);
    });
    ptr
}

/// The action of the items.
unsafe extern "C-unwind" fn open_folder(_this: *mut AnyObject, _cmd: Sel, sender: *mut NSMenuItem) {
    // SAFETY: AppKit passes the chosen item, alive during the call.
    let Some(item) = (unsafe { sender.as_ref() }) else {
        return;
    };
    let tag = item.tag();
    STATE.with_borrow(|state| {
        let folder = usize::try_from(tag).ok().and_then(|i| state.folders.get(i));
        if let (Some(tx), Some(folder)) = (&state.tx, folder) {
            let _ = tx.unbounded_send(folder.clone());
        }
    });
}

/// `application:openURLs:` of the delegate: the files and folders opened from
/// the Finder.
unsafe extern "C-unwind" fn open_urls(
    _this: *mut AnyObject,
    _cmd: Sel,
    _app: *mut NSApplication,
    urls: *mut NSArray<NSURL>,
) {
    // SAFETY: AppKit passes the array of the URLs, alive during the call.
    let Some(urls) = (unsafe { urls.as_ref() }) else {
        return;
    };
    let paths: Vec<PathBuf> = urls
        .to_vec()
        .iter()
        .filter(|url| url.isFileURL())
        .filter_map(|url| url.path())
        .map(|path| PathBuf::from(path.to_string()))
        .collect();
    STATE.with_borrow(|state| {
        if let Some(tx) = &state.tx {
            for path in paths {
                let _ = tx.unbounded_send(path);
            }
        }
    });
}
