//! Cosa succede dopo un panic. Su un altro thread l'editor continua: il
//! messaggio va nella barra di stato.

use std::panic::PanicHookInfo;
use std::thread;

use crate::background;

/// From now on every panic is also reported. To be called on the UI thread.
pub fn install() {
    let default = std::panic::take_hook();
    let ui = thread::current().id();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        let current = thread::current();
        if current.id() != ui {
            let name = current.name().unwrap_or("senza nome");
            background::report(format!("Errore interno ({name}): {}", message(info)));
        }
    }));
}

fn message(info: &PanicHookInfo<'_>) -> String {
    let text = info.payload_as_str().unwrap_or("panic");
    match info.location() {
        Some(at) => format!("{text} [{}:{}]", at.file(), at.line()),
        None => text.to_owned(),
    }
}
