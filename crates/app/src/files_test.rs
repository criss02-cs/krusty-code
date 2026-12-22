//! Salvare, chiudere, uscire: quello che non deve mai far perdere lavoro.

use std::path::PathBuf;

use editor_core::Workspace;
use editor_project::watcher::FsEvent;
use iced::keyboard::{Modifiers, key::Named};

use crate::Message;
use crate::modal::{Choice, Modal};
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

#[test]
fn saving_does_not_overwrite_what_others_wrote() {
    let (_dir, path, mut ui) = open("overwrite", "a.txt", "base\n");
    let disk = || std::fs::read_to_string(&path).unwrap();
    let asked = |ui: &Ui| matches!(ui.app.modal, Some(Modal::SaveConflict { .. }));
    ui.type_text("x");
    std::fs::write(&path, "altri\n").unwrap();
    // The watcher has not said anything yet; it does while the modal is shown.
    ui.chord("s", MOD);
    assert!(asked(&ui));
    ui.send(Message::Fs(vec![FsEvent::Changed(path.clone())]));
    ui.shot("save-conflict");
    ui.key(Named::Escape, Modifiers::empty());
    assert!(ui.app.modal.is_none(), "asked once, not twice");
    assert_eq!(disk(), "altri\n");
    // Still unknown: asked again. Closing stops if the file is reloaded.
    ui.chord("w", MOD);
    ui.key(Named::Enter, Modifiers::empty());
    assert!(asked(&ui));
    ui.key(Named::Enter, Modifiers::empty());
    assert_eq!(ui.app.doc().rope().to_string(), "altri\n");
    assert!(ui.app.closing.is_none() && !ui.app.doc().is_modified());
    ui.chord("z", MOD);
    assert_eq!(ui.app.doc().rope().to_string(), "xbase\n");
    // Overwriting, when chosen.
    std::fs::write(&path, "ancora\n").unwrap();
    ui.chord("s", MOD);
    ui.send(Message::Modal(Choice::Save));
    assert_eq!(disk(), "xbase\n");
    assert!(ui.app.modal.is_none() && !ui.app.doc().is_modified());
}

#[test]
fn renaming_changes_only_the_capitals() {
    let (dir, path, mut ui) = open("capitals", "a.txt", "testo\n");
    let other = dir.write("b.txt", "altro\n");
    let upper = dir.0.join("A.txt");
    ui.app.rename_file(&path, &upper).unwrap();
    let mut names: Vec<_> = std::fs::read_dir(&dir.0)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.ends_with(".txt"))
        .collect();
    names.sort();
    assert_eq!(names, ["A.txt", "b.txt"]);
    assert_eq!(ui.app.doc().buffer().path(), Some(upper.as_path()));
    // Another file is never replaced.
    assert!(ui.app.rename_file(&upper, &other).is_err());
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "altro\n");
}

#[cfg(target_os = "macos")]
#[test]
fn cmd_q_asks_about_unsaved_changes() {
    use editor_config::keys::Chord;
    let (_dir, _path, mut ui) = open("cmd-q", "a.txt", "base\n");
    ui.type_text("x");
    ui.chord("q", Modifiers::LOGO);
    assert!(matches!(ui.app.modal, Some(Modal::ConfirmClose { .. })));
    // Also from the terminal, which keeps the other keys.
    let command = |keys: &str| {
        let binding = editor_config::keys::Binding::parse(keys).unwrap();
        let chord: Chord = binding.0[0];
        ui.app.keymap.terminal_command(&chord, &[])
    };
    assert_eq!(command("cmd+q"), Some(crate::Cmd::Quit));
    assert_eq!(command("ctrl+q"), None);
}

#[test]
fn a_file_that_cannot_be_read_again_is_reported() {
    let (_dir, path, mut ui) = open("reread", "a.txt", "base\n");
    // Not a text any more.
    std::fs::write(&path, b"\xff\0\n").unwrap();
    ui.send(Message::Fs(vec![FsEvent::Changed(path)]));
    assert!(ui.app.notice.as_ref().unwrap().starts_with("a.txt"));
    assert_eq!(ui.app.doc().rope().to_string(), "base\n");
}

#[test]
fn closing_all_tabs_asks_only_for_the_changed_ones() {
    let (dir, first, mut ui) = open("close-all", "a.txt", "a\n");
    let second = dir.write("b.txt", "b\n");
    let third = dir.write("c.txt", "c\n");
    ui.app.ws.open(&second).unwrap();
    ui.type_text("x");
    // Another pane, with the changed document too.
    ui.send(Message::Status(crate::status_bar::Msg::Run(
        crate::commands::Cmd::SplitRight,
    )));
    ui.app.ws.open(&third).unwrap();
    assert_eq!(ui.app.ws.len(), 3);
    ui.chord("k", MOD);
    ui.chord("w", MOD);
    let asked = |ui: &Ui| matches!(&ui.app.modal, Some(Modal::ConfirmClose { name, .. }) if name == "b.txt");
    assert!(asked(&ui));
    // The others are already closed.
    assert_eq!(ui.app.ws.len(), 1);
    ui.send(Message::Modal(Choice::Discard));
    assert!(ui.app.modal.is_none());
    assert_eq!(ui.app.ws.len(), 1);
    assert!(ui.app.doc().buffer().path().is_none());
    assert_eq!(std::fs::read_to_string(&second).unwrap(), "b\n");
    let _ = first;
}
