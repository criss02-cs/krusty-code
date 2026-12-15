//! Salvare, chiudere, uscire: quello che non deve mai far perdere lavoro.

use std::path::PathBuf;

use editor_core::Workspace;
use editor_project::watcher::FsEvent;
use iced::keyboard::{Modifiers, key::Named};

use crate::Message;
use crate::modal::Modal;
use crate::ui_test::{MOD, TempDir, Ui};

/// The app with `name` open.
fn open(test: &str, name: &str, text: &str) -> (TempDir, PathBuf, Ui) {
    let dir = TempDir::new(test);
    let path = dir.write(name, text);
    let mut ws = Workspace::new(&dir.0);
    ws.open(&path).unwrap();
    (dir, path, Ui::new(ws))
}

#[test]
fn a_modal_waits_for_the_one_shown() {
    let (dir, _path, mut ui) = open("modals", "a.txt", "base\n");
    ui.type_text("x");
    ui.chord("w", MOD);
    let config = dir.write(".krustycode/config.toml", "sbagliato = 1\n");
    // Twice: the same error is reported once.
    ui.send(Message::Fs(vec![FsEvent::Created(config.clone())]));
    ui.send(Message::Fs(vec![FsEvent::Changed(config)]));
    assert!(matches!(ui.app.modal, Some(Modal::ConfirmClose { .. })));
    ui.key(Named::Escape, Modifiers::empty());
    assert!(matches!(ui.app.modal, Some(Modal::Error { .. })));
    ui.key(Named::Enter, Modifiers::empty());
    assert!(ui.app.modal.is_none());
    // The tab can still be closed.
    ui.chord("w", MOD);
    assert!(matches!(ui.app.modal, Some(Modal::ConfirmClose { .. })));
}

#[test]
fn a_deleted_file_is_not_closed_without_asking() {
    let (_dir, path, mut ui) = open("deleted", "a.txt", "unica copia\n");
    std::fs::remove_file(&path).unwrap();
    ui.send(Message::Fs(vec![FsEvent::Removed(path.clone())]));
    let asked = |ui: &Ui| {
        matches!(
            ui.app.modal,
            Some(Modal::ConfirmClose { deleted: true, .. })
        )
    };
    ui.send(Message::CloseWindow);
    assert!(asked(&ui));
    ui.key(Named::Escape, Modifiers::empty());
    ui.chord("w", MOD);
    assert!(asked(&ui));
    // Enter saves it again.
    ui.key(Named::Enter, Modifiers::empty());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "unica copia\n");
    assert!(ui.app.doc().buffer().path().is_none());
}
