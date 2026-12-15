//! Pulsanti laterali del mouse come li manda Logi Options+ su macOS: non un
//! clic dei pulsanti 4 e 5 ma uno swipe orizzontale (lo stesso del trackpad
//! per "scorri tra le pagine"), che winit ignora. Si ascolta con un monitor
//! degli eventi di AppKit, solo per la nostra app.
//!
//! Seconda eccezione a `unsafe_code`, decisa con l'utente.
#![allow(unsafe_code)]

use std::ptr::NonNull;

use block2::RcBlock;
use iced::futures::channel::mpsc::{UnboundedReceiver, unbounded};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSEvent, NSEventMask, NSEventType};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Swipe {
    Back,
    Forward,
}

/// Starts listening, for the whole life of the app. To be called on the main
/// thread, once the event loop exists; elsewhere it gives an empty stream.
pub fn listen() -> UnboundedReceiver<Swipe> {
    let (tx, rx) = unbounded();
    if MainThreadMarker::new().is_none() {
        return rx;
    }
    let handler = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
        // SAFETY: AppKit passes a valid event, alive during the call.
        let e = unsafe { event.as_ref() };
        if e.r#type() == NSEventType::Swipe
            && let Some(swipe) = direction(e.deltaX())
        {
            let _ = tx.unbounded_send(swipe);
        }
        event.as_ptr()
    });
    // SAFETY: the block must return a valid event or null: it returns the one
    // it received. AppKit copies the block and keeps the monitor until it is
    // removed (never).
    let monitor = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::Swipe, &handler)
    };
    if monitor.is_none() {
        eprintln!("krustycode: swipe del mouse non disponibili");
    }
    rx
}

/// Left (positive) is back, like in the browsers. Each swipe starts with an
/// event of 0, which is not a direction.
fn direction(delta_x: f64) -> Option<Swipe> {
    if delta_x > 0.0 {
        Some(Swipe::Back)
    } else if delta_x < 0.0 {
        Some(Swipe::Forward)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directions() {
        // What Logi Options+ sends for the two buttons.
        assert_eq!(direction(1.0), Some(Swipe::Back));
        assert_eq!(direction(-1.0), Some(Swipe::Forward));
        assert_eq!(direction(0.0), None);
    }
}
