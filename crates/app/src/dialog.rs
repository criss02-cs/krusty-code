//! Dialoghi di file di sistema (`rfd`), asincroni (il ciclo degli eventi non si
//! ferma) e modali: legati alla finestra, che intanto non riceve input.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use iced::{Task, window};
use rfd::AsyncFileDialog;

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

pub fn pick_folder(dir: &Path) -> Task<Option<PathBuf>> {
    let dir = dir.to_path_buf();
    modal(move |parent| {
        let dialog = AsyncFileDialog::new()
            .set_title("Apri cartella")
            .set_directory(dir)
            .set_parent(&parent)
            .pick_folder();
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
