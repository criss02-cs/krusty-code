//! Dialoghi di sistema (`rfd`), asincroni (il ciclo degli eventi non si
//! ferma) e modali: legati alla finestra, che intanto non riceve input.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use iced::{Task, window};
use rfd::{AsyncFileDialog, AsyncMessageDialog, MessageButtons, MessageDialogResult, MessageLevel};

/// Risposta a "salvare le modifiche?".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Save,
    Discard,
    Cancel,
}

type Pending<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// Shows a dialog made by `make` with the app window as its parent.
fn modal<T: Send + 'static>(
    make: impl FnOnce(&dyn window::Window) -> Pending<T> + Send + 'static,
) -> Task<T> {
    // `then` takes an `FnMut`; it is called once (`latest` yields one value).
    let mut make = Some(make);
    window::latest().then(move |id| match (id, make.take()) {
        (Some(id), Some(make)) => window::run(id, make).then(Task::future),
        _ => Task::none(),
    })
}

pub fn pick_file(dir: &Path) -> Task<Option<PathBuf>> {
    let dir = dir.to_path_buf();
    modal(move |parent| {
        let dialog = AsyncFileDialog::new()
            .set_title("Apri file")
            .set_directory(dir)
            .set_parent(&parent)
            .pick_file();
        Box::pin(async move { dialog.await.map(|f| f.path().to_path_buf()) })
    })
}

pub fn save_file(dir: &Path) -> Task<Option<PathBuf>> {
    let dir = dir.to_path_buf();
    modal(move |parent| {
        let dialog = AsyncFileDialog::new()
            .set_title("Salva con nome")
            .set_directory(dir)
            .set_parent(&parent)
            .save_file();
        Box::pin(async move { dialog.await.map(|f| f.path().to_path_buf()) })
    })
}

/// Asks whether to save `name` before closing it. Custom button labels need
/// comctl32 v6 on Windows (an application manifest): the standard
/// Yes/No/Cancel buttons are used, explained by the text.
pub fn confirm_close(name: &str) -> Task<Answer> {
    let description = format!(
        "Salvare le modifiche a {name} prima di chiudere?\n\n\
         Sì: salva · No: non salvare · Annulla: non chiudere"
    );
    modal(move |parent| {
        let dialog = AsyncMessageDialog::new()
            .set_level(MessageLevel::Warning)
            .set_title("Modifiche non salvate")
            .set_description(description)
            .set_buttons(MessageButtons::YesNoCancel)
            .set_parent(&parent)
            .show();
        Box::pin(async move {
            match dialog.await {
                MessageDialogResult::Yes | MessageDialogResult::Ok => Answer::Save,
                MessageDialogResult::No => Answer::Discard,
                MessageDialogResult::Cancel | MessageDialogResult::Custom(_) => Answer::Cancel,
            }
        })
    })
}

pub fn error(message: String) -> Task<()> {
    modal(move |parent| {
        let dialog = AsyncMessageDialog::new()
            .set_level(MessageLevel::Error)
            .set_title("editor")
            .set_description(message)
            .set_buttons(MessageButtons::Ok)
            .set_parent(&parent)
            .show();
        Box::pin(async move {
            dialog.await;
        })
    })
}
