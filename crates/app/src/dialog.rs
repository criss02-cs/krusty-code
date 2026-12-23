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

/// A dialog that starts in `dir`, or where the system wants.
fn new_dialog(dir: Option<PathBuf>) -> AsyncFileDialog {
    let dialog = AsyncFileDialog::new();
    match dir {
        Some(dir) => dialog.set_directory(dir),
        None => dialog,
    }
}

pub fn pick_file(dir: Option<&Path>) -> Task<Option<PathBuf>> {
    let dir = dir.map(Path::to_path_buf);
    modal(move |parent| {
        let dialog = new_dialog(dir)
            .set_title(t!("Open File##dialog"))
            .set_parent(&parent)
            .pick_file();
        Box::pin(async move { dialog.await.map(|f| f.path().to_path_buf()) })
    })
}

pub fn pick_folder(dir: Option<&Path>) -> Task<Option<PathBuf>> {
    let dir = dir.map(Path::to_path_buf);
    modal(move |parent| {
        let dialog = new_dialog(dir)
            .set_title(t!("Open Folder"))
            .set_parent(&parent)
            .pick_folder();
        Box::pin(async move { dialog.await.map(|f| f.path().to_path_buf()) })
    })
}

/// `name`: the one suggested.
pub fn save_file(dir: Option<&Path>, name: Option<String>) -> Task<Option<PathBuf>> {
    let dir = dir.map(Path::to_path_buf);
    modal(move |parent| {
        let mut dialog = new_dialog(dir);
        if let Some(name) = name {
            dialog = dialog.set_file_name(name);
        }
        let dialog = dialog
            .set_title(t!("Save As"))
            .set_parent(&parent)
            .save_file();
        Box::pin(async move { dialog.await.map(|f| f.path().to_path_buf()) })
    })
}
