//! Editing di base dalla tastiera e dal mouse, fino al documento.

use std::path::PathBuf;

use editor_core::Workspace;
use iced::keyboard::{Modifiers, key::Named};

use crate::Message;
use crate::modal::Modal;
use crate::ui_test::{MOD, TempDir, Ui};

const NONE: Modifiers = Modifiers::empty();

fn open(test: &str, text: &str) -> (TempDir, PathBuf, Ui) {
    let dir = TempDir::new(test);
    let path = dir.write("a.toml", text);
    let mut ws = Workspace::new(&dir.0);
    ws.open(&path).unwrap();
    (dir, path, Ui::new(ws))
}

fn text(ui: &Ui) -> String {
    ui.app.doc().rope().to_string()
}

fn selected(ui: &Ui) -> String {
    ui.app.doc().copy_text(ui.app.ws.pane()).unwrap_or_default()
}

#[test]
fn typing_knows_the_language() {
    let (_dir, _path, mut ui) = open("typing", "");
    ui.type_text("a = [");
    assert_eq!(text(&ui), "a = []");
    ui.key(Named::Enter, NONE);
    ui.type_text("\"x\"");
    assert_eq!(text(&ui), "a = [\n    \"x\"\n]");
    ui.chord("/", MOD);
    assert_eq!(text(&ui), "a = [\n    # \"x\"\n]");
    ui.chord("7", MOD | Modifiers::SHIFT);
    ui.key(Named::Tab, Modifiers::SHIFT);
    assert_eq!(text(&ui), "a = [\n\"x\"\n]");
    ui.key(Named::ArrowUp, Modifiers::ALT);
    assert_eq!(text(&ui), "\"x\"\na = [\n]");
    ui.key(Named::ArrowDown, Modifiers::ALT | Modifiers::SHIFT);
    assert_eq!(text(&ui), "\"x\"\n\"x\"\na = [\n]");
    ui.chord("a", MOD);
    ui.key(Named::Backspace, NONE);
    assert_eq!(text(&ui), "");
}

#[test]
fn a_page_is_edited_in_the_language_of_the_place() {
    let dir = TempDir::new("page");
    // Not the real server.
    let config = "[languages.html]\nlsp = { command = \"nessun-server\" }\n";
    dir.write(".krustycode/config.toml", config);
    let page = "\n<script>\n  f()\n</script>\n<style>\n  a {}\n</style>\n";
    let mut ws = Workspace::new(&dir.0);
    ws.open(dir.write("a.html", page)).unwrap();
    let mut ui = Ui::new(ws);
    ui.app.load_settings();
    ui.frame();
    ui.type_text("<b>x");
    ui.chord("/", MOD);
    let line = |ui: &Ui, i: usize| text(ui).lines().nth(i).unwrap().to_owned();
    assert_eq!(line(&ui, 0), "<!-- <b>x</b> -->");
    ui.key(Named::ArrowDown, NONE);
    ui.key(Named::ArrowDown, NONE);
    ui.chord("/", MOD);
    assert_eq!(line(&ui, 2), "  // f()");
    // In a script `<b>` is not a tag.
    ui.key(Named::End, NONE);
    ui.type_text("<b>");
    assert_eq!(line(&ui, 2), "  // f()<b>");
    for _ in 0..3 {
        ui.key(Named::ArrowDown, NONE);
    }
    ui.chord("/", MOD);
    assert_eq!(line(&ui, 5), "  /* a {} */");
}

#[test]
fn pairs_can_be_turned_off() {
    let dir = TempDir::new("pairs-off");
    dir.write(
        ".krustycode/config.toml",
        "[editor]\nauto_close_brackets = false\n",
    );
    let mut ws = Workspace::new(&dir.0);
    ws.open(dir.write("a.toml", "")).unwrap();
    let mut ui = Ui::new(ws);
    ui.app.load_settings();
    ui.frame();
    ui.type_text("a[");
    assert_eq!(text(&ui), "a[");
}

#[test]
fn double_and_triple_click() {
    let (_dir, _path, mut ui) = open("clicks", "foo_bar baz\nuno due\n");
    let (x, y, line) = ui.mark_position();
    let (x, y) = (x + 30.0, y + line / 2.0);
    ui.click(x, y);
    assert_eq!(selected(&ui), "");
    ui.move_to(x, y);
    ui.press();
    assert_eq!(selected(&ui), "foo_bar");
    // Dragging goes on by words.
    ui.move_to(x, y + line);
    assert_eq!(selected(&ui), "foo_bar baz\nuno");
    ui.move_to(x, y);
    ui.release();
    ui.press();
    ui.release();
    assert_eq!(selected(&ui), "foo_bar baz\n");
    // A click elsewhere starts again.
    ui.click(x, y + line);
    assert_eq!(selected(&ui), "");
}

#[test]
fn select_all_does_not_scroll() {
    let (_dir, _path, mut ui) = open("select-all", &"riga\n".repeat(500));
    let scroll = |ui: &Ui| {
        let app = &ui.app;
        app.session.scrolls.get(app.ws.pane(), app.ws.active_id())
    };
    ui.frame();
    let before = scroll(&ui);
    ui.chord("a", MOD);
    ui.frame();
    assert_eq!(selected(&ui).lines().count(), 500);
    assert_eq!(scroll(&ui), before);
    // Moving follows the cursor again.
    ui.key(Named::ArrowRight, NONE);
    ui.frame();
    assert_ne!(scroll(&ui), before);
}

#[test]
fn save_as() {
    let (dir, path, mut ui) = open("save-as", "a = 1\n");
    let other = dir.write("b.toml", "b = 1\n");
    ui.app.ws.open(&other).unwrap();
    let id = ui.app.ws.open(&path).unwrap();
    ui.frame();
    let pick = |path: &PathBuf| Message::SavePicked {
        id,
        path: Some(path.clone()),
        closing: false,
    };
    // Not over a file open in another tab.
    ui.send(pick(&other));
    assert!(matches!(ui.app.modal, Some(Modal::Error { .. })));
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "b = 1\n");
    ui.key(Named::Enter, NONE);
    let new = dir.0.join("c.toml");
    ui.send(pick(&new));
    assert_eq!(std::fs::read_to_string(&new).unwrap(), "a = 1\n");
    assert_eq!(ui.app.doc().buffer().path(), Some(new.as_path()));
    assert!(path.exists());
}

#[test]
fn jsx_tags_are_closed_among_code() {
    let dir = TempDir::new("jsx");
    // Not the real server.
    let config = "[languages.javascript]\nlsp = { command = \"nessun-server\" }\n";
    dir.write(".krustycode/config.toml", config);
    let mut ws = Workspace::new(&dir.0);
    ws.open(dir.write("a.js", "")).unwrap();
    let mut ui = Ui::new(ws);
    ui.app.load_settings();
    ui.frame();
    ui.type_text("x = <A b={() => 1}>c");
    assert_eq!(text(&ui), "x = <A b={() => 1}>c</A>");
    ui.key(Named::End, NONE);
    ui.key(Named::Enter, NONE);
    ui.type_text("y = '<b>");
    assert_eq!(text(&ui).lines().last(), Some("y = '<b>'"));
    ui.key(Named::End, NONE);
    ui.type_text(" // <b>");
    assert_eq!(text(&ui).lines().last(), Some("y = '<b>' // <b>"));
}

#[test]
fn lines_are_commented_with_ctrl_k() {
    let (_dir, _path, mut ui) = open("commenti", "a = 1\nb = 2\n");
    let chord = |ui: &mut Ui, c: &str| {
        ui.chord("k", MOD);
        ui.chord(c, MOD);
    };
    ui.chord("a", MOD);
    chord(&mut ui, "c");
    assert_eq!(text(&ui), "# a = 1\n# b = 2\n");
    chord(&mut ui, "u");
    assert_eq!(text(&ui), "a = 1\nb = 2\n");
    // Nothing left to remove.
    chord(&mut ui, "u");
    assert_eq!(text(&ui), "a = 1\nb = 2\n");
    // Alone they do not comment.
    ui.chord("u", MOD);
    assert_eq!(text(&ui), "a = 1\nb = 2\n");
}

#[test]
fn alt_and_drag_select_columns() {
    let (_dir, _path, mut ui) = open("columns", "abcdef\nx\nabcdef\n");
    let (x, y, line) = ui.mark_position();
    let y = y + line / 2.0;
    // From column 2 or so: the line in the middle is shorter.
    let alt = |ui: &mut Ui, m| {
        ui.event(iced::Event::Keyboard(
            iced::keyboard::Event::ModifiersChanged(m),
        ));
    };
    alt(&mut ui, Modifiers::ALT);
    ui.move_to(x + 36.0, y);
    ui.press();
    ui.move_to(x + 56.0, y + line);
    ui.move_to(x + 56.0, y + 2.0 * line);
    ui.release();
    alt(&mut ui, Modifiers::empty());
    // Moving on after the button is released changes nothing.
    ui.move_to(x + 300.0, y);
    let ranges = ui.app.ws.selection().ranges().to_vec();
    assert_eq!(ranges.len(), 2, "{ranges:?}");
    assert!(!ranges[0].is_empty());
    assert_eq!(ranges[1].from(), ranges[0].from() + 9);
    assert_eq!(ranges[1].to(), ranges[0].to() + 9);
    ui.type_text("-");
    let text = ui.app.doc().rope().to_string();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[1], "x");
    assert_eq!(lines[0], lines[2]);
    assert!(lines[0].contains('-'));
}

#[test]
fn the_other_occurrences_of_a_word_are_shown() {
    let dir = TempDir::new("occurrences");
    let file = dir.write("a.txt", "nome = 1\nnomi = nome\nNome nome {\n}\n");
    let mut ws = Workspace::new(&dir.0);
    ws.open(&file).unwrap();
    let mut ui = Ui::new(ws);
    let shown = |ui: &Ui| ui.app.occurrences_in(ui.app.ws.pane()).is_some();
    ui.wait("le occorrenze", |app| {
        app.occurrences_in(app.ws.pane()).is_some()
    });
    ui.shot("occurrences");
    // Not on a word, not while the text changes.
    ui.key(Named::End, Modifiers::empty());
    ui.type_text(" +");
    assert!(!shown(&ui));
}

#[test]
fn blocks_are_folded_from_the_gutter_and_the_keyboard() {
    let mut code = String::from("prima {\n    if x {\n        uno\n    }\n    due\n}\n");
    for i in 0..200 {
        code += &format!("[t{i}]\n");
    }
    code += "fine {\n    dentro\n}\n";
    let (_dir, _path, mut ui) = open("fold", &code);
    let rows = |ui: &Ui| ui.app.doc().rows(ui.app.ws.pane());
    let line = |ui: &Ui| {
        let doc = ui.app.doc();
        let head = doc.selection(ui.app.ws.pane()).primary().head;
        doc.rope().char_to_line(head)
    };
    // The arrow beside the number of the first line.
    let (arrow, text_x, first, height) = (325.0, 400.0, 137.0, 22.0);
    ui.move_to(arrow, first + height);
    ui.shot("fold-open");
    ui.click(arrow, first);
    assert_eq!(rows(&ui).folded_under(0), Some(1..5));
    assert_eq!(line(&ui), 0);
    ui.shot("fold-closed");
    // What is below moved up: a click goes to the line that is seen.
    ui.click(text_x, first + height);
    assert_eq!(line(&ui), 5);
    ui.key(Named::ArrowDown, NONE);
    assert_eq!(line(&ui), 6);
    // The `…` opens it again.
    let end = 346.0 + 7.0 * 8.1;
    ui.click(end + 14.0, first);
    assert!(rows(&ui).is_empty());

    ui.click(text_x, first + 2.0 * height);
    ui.chord("k", MOD);
    ui.chord("l", MOD);
    assert_eq!(rows(&ui).folded_under(1), Some(2..3));
    ui.chord("k", MOD);
    ui.chord("l", MOD);
    assert!(rows(&ui).is_empty());
    ui.chord("k", MOD);
    ui.chord("0", MOD);
    assert_eq!(rows(&ui).folded_under(0), Some(1..5));
    // At the end of the text, with everything folded, the view follows.
    ui.key(Named::End, MOD);
    ui.key(Named::ArrowUp, NONE);
    ui.key(Named::ArrowUp, NONE);
    assert_eq!(line(&ui), 206);
    ui.shot("fold-end");
    ui.chord("k", MOD);
    ui.chord("j", MOD);
    assert!(rows(&ui).is_empty());
}

/// iced ignores `Wrapping::None` in `fill_text`: a long message went on over
/// the lines around.
#[test]
fn a_long_message_stays_on_its_line() {
    use crate::diagnostics::{Diagnostic, Severity};

    let (_dir, path, mut ui) = open("message", "a = 1\nb = 2\nc = 3\nd = 4\n");
    let id = ui.app.ws.active_id();
    let mut shot = |name: &str, message: String| {
        let diagnostic = Diagnostic {
            start: 12,
            end: 13,
            severity: Severity::Error,
            message,
            source: None,
            code: None,
            raw: editor_lsp::lsp_types::Diagnostic::default(),
            server: 0,
        };
        let list = vec![diagnostic];
        ui.frame();
        // Just before drawing: there is no server, and the next message would
        // take it away.
        ui.app.diagnostics.set_for_tests(id, path.clone(), list);
        ui.shot(name)
    };
    let short = shot("message-short", "parola".into());
    let long = shot("message-long", "parola ".repeat(60));
    // 1000 logical pixels, twice as large, 4 bytes each.
    let row = 1000 * 2 * 4;
    let changed: Vec<usize> = (short.chunks(row).zip(long.chunks(row)).enumerate())
        // Only the right half: on the left the cursor blinks.
        .filter(|(_, (a, b))| a[row / 2..] != b[row / 2..])
        .map(|(y, _)| y)
        .collect();
    let (Some(first), Some(last)) = (changed.first(), changed.last()) else {
        panic!("the message is not drawn");
    };
    assert!(last - first < 22 * 2, "rows {first}..={last}");
}
