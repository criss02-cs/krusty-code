//! Il lavoro fuori dal thread della UI. Un panic in un thread non chiude
//! l'editor, ma chi aspetta il risultato deve saperlo: qui diventa `None`, e
//! l'utente lo legge nella barra di stato (vedi [`crate::crash`]).

use std::future::Future;
use std::hash::{Hash, Hasher};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{LazyLock, Mutex, PoisonError};

use iced::Subscription;
use iced::futures::StreamExt;
use iced::futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use iced::futures::channel::oneshot;

use crate::Message;

/// Runs `f` in a thread called `name`; `None` if it panics.
pub fn run<T: Send + 'static>(
    name: &'static str,
    f: impl FnOnce() -> T + Send + 'static,
) -> impl Future<Output = Option<T>> + Send + 'static {
    let (tx, rx) = oneshot::channel();
    start(name, move || {
        // The receiver is gone if nobody waits any more. With a panic the
        // sender is dropped instead.
        let _ = tx.send(f());
    });
    async move { rx.await.ok() }
}

/// Starts a thread that reports by itself.
pub fn start(name: &'static str, f: impl FnOnce() + Send + 'static) {
    let thread = std::thread::Builder::new().name(name.to_owned());
    if let Err(e) = thread.spawn(f) {
        report(format!("Impossibile avviare un thread ({name}): {e}"));
    }
}

/// `f`, or `None` if it panics: for threads that must say how they ended.
/// What `f` was changing must not be used afterwards.
pub fn guard<T>(f: impl FnOnce() -> T) -> Option<T> {
    catch_unwind(AssertUnwindSafe(f)).ok()
}

type Reports = (
    UnboundedSender<String>,
    Mutex<Option<UnboundedReceiver<String>>>,
);

static REPORTS: LazyLock<Reports> = LazyLock::new(|| {
    let (tx, rx) = unbounded();
    (tx, Mutex::new(Some(rx)))
});

/// Shows `text` in the status bar, from any thread.
pub fn report(text: String) {
    let _ = REPORTS.0.unbounded_send(text);
}

/// One subscription for the whole life of the app.
struct Reported;

impl Hash for Reported {
    fn hash<H: Hasher>(&self, state: &mut H) {
        "reports".hash(state);
    }
}

pub fn subscription() -> Subscription<Message> {
    Subscription::run_with(Reported, |_| {
        let mut receiver = REPORTS.1.lock().unwrap_or_else(PoisonError::into_inner);
        let receiver = receiver.take();
        iced::futures::stream::iter(receiver)
            .flatten()
            .map(Message::Report)
    })
}

#[cfg(test)]
mod tests {
    use iced::futures::executor::block_on;

    use super::*;

    #[test]
    fn a_panic_is_no_result() {
        assert_eq!(block_on(run("prova", || 3)), Some(3));
        assert_eq!(block_on(run("prova", || -> u8 { panic!("prova") })), None);
        assert_eq!(guard(|| -> u8 { panic!("prova") }), None);
    }
}
