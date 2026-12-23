//! Una finestra senza finestra per i test della UI: l'`App` vera, con il
//! ciclo di iced ridotto all'osso (eventi → messaggi → `update` → `view`),
//! le operazioni di focus, i `Task` in background e, con
//! `KRUSTY_SHOTS=<cartella>`, gli screenshot di quello che si vedrebbe
//! (`<nome>.<larghezza>x<altezza>.rgba`). Non tocca gli appunti di sistema
//! né la configurazione dell'utente; i file di prova non devono avere un
//! server LSP (usare .txt o .toml).

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use editor_core::Workspace;
use iced::advanced::renderer::{Headless, Style};
use iced::advanced::widget::operation::{Focusable, Outcome};
use iced::advanced::widget::{Id, Operation};
use iced::futures::StreamExt;
use iced::keyboard::{self, Key, Modifiers, key::Named, key::Physical};
use iced::{Event, Pixels, Point, Rectangle, Size, Task, event, mouse, window};
use iced_runtime::user_interface::{Cache, UserInterface};
use iced_runtime::{Action, task};

use crate::{App, Message, global_event};

const SIZE: Size = Size::new(1000.0, 700.0);

pub struct Ui {
    pub app: App,
    size: Size,
    cache: Option<Cache>,
    renderer: iced::Renderer,
    cursor: mouse::Cursor,
    modifiers: Modifiers,
    actions: (Sender<Action<Message>>, Receiver<Action<Message>>),
}

/// A folder for the files of one test, removed at the end.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("krusty-ui-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Without links (/var on macOS), as the watcher and git see it.
        Self(dir.canonicalize().unwrap())
    }

    pub fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Ui {
    pub fn new(ws: Workspace) -> Self {
        Self::sized(ws, SIZE)
    }

    pub fn sized(ws: Workspace, size: Size) -> Self {
        crate::ui::load_fonts();
        // To look at the pictures; the tests expect Italian.
        if let Ok(code) = std::env::var("KRUSTY_LANG") {
            editor_i18n::set(&code);
        }
        let mut app = App::new(ws);
        app.clipboard = None;
        let renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
            crate::ui::SANS,
            Pixels(crate::ui::TEXT),
            Some("tiny-skia"),
        ))
        .unwrap();
        let mut ui = Self {
            app,
            size,
            cache: Some(Cache::new()),
            renderer,
            cursor: mouse::Cursor::Unavailable,
            modifiers: Modifiers::empty(),
            actions: channel(),
        };
        ui.send(Message::Window(crate::titlebar::Msg::Resized(
            window::Id::unique(),
            size,
        )));
        let task = ui.app.sync_docs();
        ui.spawn(task);
        ui.settle();
        ui
    }

    /// What a task does at once (focus, messages) is ready before `settle`,
    /// however slow the machine is; the rest comes from its own thread.
    pub fn spawn(&self, task: Task<Message>) {
        let Some(mut stream) = task::into_stream(task) else {
            return;
        };
        let tx = self.actions.0.clone();
        let mut now = Context::from_waker(Waker::noop());
        loop {
            match stream.poll_next_unpin(&mut now) {
                Poll::Ready(Some(action)) => {
                    let _ = tx.send(action);
                }
                Poll::Ready(None) => return,
                Poll::Pending => break,
            }
        }
        std::thread::spawn(move || {
            iced::futures::executor::block_on(async {
                while let Some(action) = stream.next().await {
                    if tx.send(action).is_err() {
                        break;
                    }
                }
            });
        });
    }

    pub fn send(&mut self, message: Message) {
        let task = self.app.timed_update(message);
        self.spawn(task);
    }

    /// Runs `f` on the user interface as the last messages left it.
    fn with<T>(
        &mut self,
        f: impl FnOnce(
            &mut UserInterface<'_, Message, iced::Theme, iced::Renderer>,
            &mut iced::Renderer,
            mouse::Cursor,
        ) -> T,
    ) -> T {
        let cache = self.cache.take().unwrap_or_default();
        let mut ui =
            UserInterface::build(self.app.timed_view(), self.size, cache, &mut self.renderer);
        let out = f(&mut ui, &mut self.renderer, self.cursor);
        self.cache = Some(ui.into_cache());
        out
    }

    /// One event, then a frame: like iced's loop.
    pub fn event(&mut self, event: Event) {
        let frame = Event::Window(window::Event::RedrawRequested(Instant::now()));
        for event in [event, frame] {
            let mut messages = Vec::new();
            let statuses = self.with(|ui, renderer, cursor| {
                let mut clipboard = iced::advanced::clipboard::Null;
                let events = [event.clone()];
                ui.update(&events, cursor, renderer, &mut clipboard, &mut messages)
                    .1
            });
            let status = statuses.first().copied().unwrap_or(event::Status::Ignored);
            messages.extend(global_event(event, status, window::Id::unique()));
            for message in messages {
                self.send(message);
            }
        }
        self.settle();
    }

    /// Applies what the tasks have produced so far.
    pub fn settle(&mut self) {
        let mut focus_moved = false;
        // A little time for those on another thread.
        while let Ok(action) = self.actions.1.recv_timeout(Duration::from_millis(15)) {
            match action {
                Action::Output(message) => self.send(message),
                Action::Widget(operation) => {
                    focus_moved = true;
                    let mut current = Some(operation);
                    while let Some(mut operation) = current.take() {
                        self.with(|ui, renderer, _| ui.operate(renderer, operation.as_mut()));
                        if let Outcome::Chain(next) = operation.finish() {
                            current = Some(next);
                        }
                    }
                }
                _ => {}
            }
        }
        if focus_moved {
            // iced draws again after an operation.
            self.frame();
        }
    }

    /// Waits for background work, frame after frame, until `done`.
    pub fn wait(&mut self, what: &str, mut done: impl FnMut(&App) -> bool) {
        let start = Instant::now();
        while !done(&self.app) {
            assert!(start.elapsed() < Duration::from_secs(30), "mai: {what}");
            self.frame();
        }
        self.frame();
    }

    pub fn frame(&mut self) {
        self.event(Event::Window(
            window::Event::RedrawRequested(Instant::now()),
        ));
    }

    pub fn move_to(&mut self, x: f32, y: f32) {
        let position = Point::new(x, y);
        self.cursor = mouse::Cursor::Available(position);
        self.event(Event::Mouse(mouse::Event::CursorMoved { position }));
    }

    pub fn press(&mut self) {
        let button = mouse::Button::Left;
        self.event(Event::Mouse(mouse::Event::ButtonPressed(button)));
    }

    pub fn release(&mut self) {
        let button = mouse::Button::Left;
        self.event(Event::Mouse(mouse::Event::ButtonReleased(button)));
    }

    pub fn click(&mut self, x: f32, y: f32) {
        self.move_to(x, y);
        self.press();
        self.release();
    }

    /// Where the text `what`, or one containing it, is drawn (the first).
    pub fn find(&mut self, what: &str) -> Rectangle {
        self.find_all(what)
            .first()
            .copied()
            .unwrap_or_else(|| panic!("non si vede: {what}"))
    }

    pub fn find_all(&mut self, what: &str) -> Vec<Rectangle> {
        self.with(|ui, renderer, _| {
            let mut texts = Texts(what.to_owned(), Vec::new());
            ui.operate(renderer, &mut texts);
            texts.1.sort_by_key(|(_, exact)| !exact);
            texts.1.into_iter().map(|(bounds, _)| bounds).collect()
        })
    }

    pub fn click_on(&mut self, what: &str) {
        let at = self.find(what).center();
        self.click(at.x, at.y);
    }

    /// Where the (focusable) widget `id` is.
    pub fn bounds(&mut self, id: Id) -> Rectangle {
        self.with(|ui, renderer, _| {
            let mut found = Find(id, None);
            ui.operate(renderer, &mut found);
            found.1.unwrap()
        })
    }

    /// How far the scrollable `id` is scrolled to the right.
    pub fn scroll_x(&mut self, id: Id) -> f32 {
        self.with(|ui, renderer, _| {
            let mut found = ScrollX(id, 0.0);
            ui.operate(renderer, &mut found);
            found.1
        })
    }

    /// How many widgets think they have the keyboard.
    pub fn focused(&mut self) -> usize {
        self.with(|ui, renderer, _| {
            let mut count = Focused(0);
            ui.operate(renderer, &mut count);
            count.0
        })
    }

    /// Where the gutter's marks of the (only) editor are: x, top of the
    /// first line, line height.
    pub fn mark_position(&mut self) -> (f32, f32, f32) {
        let bounds = self.bounds(crate::widget::EDITOR_ID);
        let (gutter, line_height) = crate::widget::gutter_size();
        (bounds.x + gutter - 3.0, bounds.y, line_height)
    }

    pub fn wheel(&mut self, lines: f32) {
        let delta = mouse::ScrollDelta::Lines { x: 0.0, y: lines };
        self.event(Event::Mouse(mouse::Event::WheelScrolled { delta }));
    }

    fn key_event(&mut self, key: Key, modifiers: Modifiers, text: Option<&str>) {
        if modifiers != self.modifiers {
            self.modifiers = modifiers;
            self.event(Event::Keyboard(keyboard::Event::ModifiersChanged(
                modifiers,
            )));
        }
        self.event(Event::Keyboard(keyboard::Event::KeyPressed {
            modified_key: key.clone(),
            key,
            physical_key: Physical::Unidentified(keyboard::key::NativeCode::Unidentified),
            location: keyboard::Location::Standard,
            modifiers,
            text: text.map(Into::into),
            repeat: false,
        }));
    }

    pub fn key(&mut self, named: Named, modifiers: Modifiers) {
        let text = match named {
            Named::Enter => Some("\r"),
            Named::Tab => Some("\t"),
            Named::Space => Some(" "),
            _ => None,
        };
        self.key_event(Key::Named(named), modifiers, text);
    }

    /// A shortcut on a character, such as `mod+p`.
    pub fn chord(&mut self, c: &str, modifiers: Modifiers) {
        self.key_event(Key::Character(c.into()), modifiers, None);
    }

    pub fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            let c = c.to_string();
            self.key_event(
                Key::Character(c.as_str().into()),
                Modifiers::empty(),
                Some(&c),
            );
        }
    }

    /// The pixels on screen (RGBA), also saved if asked (see above).
    pub fn shot(&mut self, name: &str) -> Vec<u8> {
        let theme = self.app.theme.iced.clone();
        let text_color = theme.palette().text;
        self.with(|ui, renderer, cursor| {
            // Overlays (the editor's popups) get their place here.
            let frame = Event::Window(window::Event::RedrawRequested(Instant::now()));
            let mut clipboard = iced::advanced::clipboard::Null;
            let _ = ui.update(&[frame], cursor, renderer, &mut clipboard, &mut Vec::new());
            ui.draw(renderer, &theme, &Style { text_color }, cursor);
        });
        // Twice as large: readable when looked at.
        let size = Size::new(self.size.width as u32 * 2, self.size.height as u32 * 2);
        let pixels =
            self.renderer
                .screenshot(size, 2.0, crate::theme::color(self.app.theme.ui.window));
        if let Some(dir) = std::env::var_os("KRUSTY_SHOTS") {
            let file = format!("{name}.{}x{}.rgba", size.width, size.height);
            std::fs::write(PathBuf::from(dir).join(file), &pixels).unwrap();
        }
        pixels
    }
}

struct ScrollX(Id, f32);

impl Operation for ScrollX {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        _bounds: Rectangle,
        _content: Rectangle,
        translation: iced::Vector,
        _state: &mut dyn iced::advanced::widget::operation::Scrollable,
    ) {
        if id == Some(&self.0) {
            self.1 = translation.x;
        }
    }
}

struct Find(Id, Option<Rectangle>);

impl Operation for Find {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if id == Some(&self.0) {
            self.1 = Some(bounds);
        }
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        _content: Rectangle,
        _translation: iced::Vector,
        _state: &mut dyn iced::advanced::widget::operation::Scrollable,
    ) {
        self.container(id, bounds);
    }

    fn focusable(&mut self, id: Option<&Id>, bounds: Rectangle, _: &mut dyn Focusable) {
        if id == Some(&self.0) {
            self.1 = Some(bounds);
        }
    }
}

struct Focused(usize);

impl Operation for Focused {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn focusable(&mut self, _: Option<&Id>, _: Rectangle, state: &mut dyn Focusable) {
        self.0 += usize::from(state.is_focused());
    }
}

struct Texts(String, Vec<(Rectangle, bool)>);

impl Operation for Texts {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn text(&mut self, _: Option<&Id>, bounds: Rectangle, text: &str) {
        if text.contains(&self.0) {
            self.1.push((bounds, text == self.0));
        }
    }
}

/// Ctrl, or Cmd on macOS.
pub const MOD: Modifiers = Modifiers::COMMAND;

/// To compare with `docs/design/` (`KRUSTY_SHOTS`): this repository, as in
/// the main picture.
#[test]
#[ignore = "da guardare"]
fn look() {
    use editor_core::Command;

    use crate::diagnostics::{Diagnostic, Severity};

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let root = root.canonicalize().unwrap();
    let mut ws = Workspace::new(&root);
    for file in [
        "Cargo.toml",
        "crates/core/src/buffer.rs",
        "crates/core/src/transaction.rs",
    ] {
        ws.open(root.join(file)).unwrap();
    }
    let mut ui = Ui::sized(ws, Size::new(1440.0, 900.0));
    ui.wait("branch", |app| app.git.branch().is_some());
    let pos = ui.app.doc().rope().line_to_char(60) + 8;
    ui.app.execute(Command::SetCursor { pos, extend: false });
    ui.app.execute(Command::InsertText("x".into()));
    ui.app.center += 1;
    ui.send(Message::Fs(Vec::new()));
    ui.frame();
    ui.shot("main");

    // A diagnostic and the popups, as the servers would fill them.
    let rope = ui.app.doc().rope().clone();
    let at = |line: usize, col: usize| rope.line_to_char(line) + col;
    let diagnostic = |from, to, severity| Diagnostic {
        start: from,
        end: to,
        severity,
        message: "len() conta i byte: usa chars().count()".into(),
        source: Some("clippy".into()),
        code: Some("needless_borrow".into()),
        raw: editor_lsp::lsp_types::Diagnostic::default(),
        server: 0,
    };
    let id = ui.app.ws.active_id();
    let list = vec![
        diagnostic(at(52, 12), at(52, 19), Severity::Warning),
        diagnostic(at(63, 16), at(63, 24), Severity::Error),
    ];
    let path = ui
        .app
        .ws
        .active_doc()
        .buffer()
        .path()
        .map(Path::to_path_buf);
    let path = path.unwrap_or_default();
    ui.app.diagnostics.set_for_tests(id, path, list.clone());
    let hover = "```rust\nropey::rope::Rope\n```\n```rust\npub fn slice<R>(&self, char_range: R) \
                 -> RopeSlice<'_>\n```\n---\nRestituisce una slice immutabile del rope, con \
                 indici in `char`.";
    ui.app.popup = Some(crate::popup::Popup {
        doc: id,
        anchor: at(60, 12),
        diagnostics: vec![list[0].clone()],
        hover: crate::markdown::parse(hover, &ui.app.theme.syntax),
        hover_ticket: None,
        value: None,
        value_ticket: None,
    });
    ui.frame();
    ui.shot("hover");

    ui.app.popup = None;
    crate::completion::tests::open(&mut ui.app, at(60, 12));
    ui.shot("completion");
    ui.app.completion = None;
    crate::signature::tests::open(&mut ui.app, at(60, 24));
    ui.app.rename_for_tests(at(60, 12));
    ui.shot("signature");
    (ui.app.signature, ui.app.rename) = (None, None);

    ui.chord("k", MOD | iced::keyboard::Modifiers::SHIFT);
    ui.type_text("trans");
    ui.wait("file", |app| {
        app.omnibar.as_ref().is_some_and(|o| o.titles().len() > 4)
    });
    ui.frame();
    ui.shot("omnibar");
    ui.key(Named::Escape, iced::keyboard::Modifiers::empty());

    ui.app.settings.themes = editor_config::theme::builtin();
    assert!(ui.app.apply_theme("Chiaro"));
    ui.frame();
    ui.shot("light");
    assert!(ui.app.apply_theme("VS Code"));
    ui.frame();
    ui.shot("vscode");
    assert!(ui.app.apply_theme("Visual Studio 2026"));
    ui.frame();
    ui.shot("visualstudio");
    ui.app.apply_theme("Carapace");

    ui.app.settings.config.terminal.shell = Some("/bin/sh".into());
    ui.chord("`", iced::keyboard::Modifiers::CTRL);
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        ui.frame();
    }
    ui.shot("terminal");
}

/// The hover stays while the mouse goes into it, scrolls there, and closes
/// when it leaves.
#[test]
fn the_hover_scrolls() {
    let dir = TempDir::new("hover-scroll");
    let file = dir.write("a.txt", &"parola parola\n".repeat(60));
    let mut ws = Workspace::new(&dir.0);
    ws.open(&file).unwrap();
    let mut ui = Ui::new(ws);
    let id = ui.app.ws.active_id();
    let editor = ui.bounds(crate::widget::EDITOR_ID);
    let from = (editor.x + 120.0, editor.y + 30.0);
    ui.move_to(from.0, from.1);
    let text: Vec<_> = (0..60).map(|i| format!("riga {i}")).collect();
    let open = |ui: &mut Ui| {
        ui.app.popup = Some(crate::popup::Popup {
            doc: id,
            anchor: 0,
            diagnostics: Vec::new(),
            hover: crate::markdown::parse(&text.join("\n\n"), &ui.app.theme.syntax),
            hover_ticket: None,
            value: None,
            value_ticket: None,
        });
        ui.frame();
    };
    // The mouse rests, then the popup opens.
    std::thread::sleep(std::time::Duration::from_millis(600));
    ui.frame();
    open(&mut ui);
    let before = ui.shot("hover-long");
    ui.move_to(from.0 + 5.0, from.1 + 30.0);
    ui.move_to(from.0 + 10.0, from.1 + 150.0);
    assert!(ui.app.popup.is_some(), "on the way, and inside");
    ui.wheel(-5.0);
    ui.frame();
    assert!(ui.app.popup.is_some());
    assert!(ui.shot("hover-scrolled") != before);
    // Out of it, on the text below.
    ui.move_to(from.0, editor.y + editor.height - 20.0);
    assert!(ui.app.popup.is_none());
}
