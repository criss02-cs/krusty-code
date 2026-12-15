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
