//! Nasconde i tre pulsanti nativi: li disegna l'app (`titlebar.rs`).

use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSWindowButton};

/// On the main thread, once the window exists.
pub fn hide_buttons() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    for window in NSApplication::sharedApplication(mtm).windows() {
        for button in [
            NSWindowButton::CloseButton,
            NSWindowButton::MiniaturizeButton,
            NSWindowButton::ZoomButton,
        ] {
            if let Some(button) = window.standardWindowButton(button) {
                button.setHidden(true);
            }
        }
    }
}
