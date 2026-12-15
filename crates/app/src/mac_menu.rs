//! Il menu che winit crea su macOS ha "Quit" con Cmd+Q, che chiama
//! `terminate:`: l'app finirebbe senza chiedere delle modifiche non salvate
//! e senza spegnere i server. Si toglie la voce, così Cmd+Q arriva all'app
//! come ogni altro tasto (`app.quit`).

use objc2::{MainThreadMarker, sel};
use objc2_app_kit::NSApplication;

/// On the main thread, once the event loop runs (winit makes the menu then).
pub fn remove_quit() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Some(bar) = NSApplication::sharedApplication(mtm).mainMenu() else {
        return;
    };
    for i in 0..bar.numberOfItems() {
        let Some(menu) = bar.itemAtIndex(i).and_then(|item| item.submenu()) else {
            continue;
        };
        // From the end: removing shifts the ones after.
        for j in (0..menu.numberOfItems()).rev() {
            if let Some(item) = menu.itemAtIndex(j)
                && item.action() == Some(sel!(terminate:))
            {
                menu.removeItem(&item);
            }
        }
    }
}
