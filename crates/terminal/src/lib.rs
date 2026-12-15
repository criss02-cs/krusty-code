//! Terminale: una shell in uno pseudo-terminale (`portable-pty`) e la sua
//! griglia (`alacritty_terminal`). Nessuna dipendenza di UI.
//!
//! Thread: uno legge dal PTY, uno interpreta quello che arriva (e decide
//! quando avvisare la UI), uno scrive, uno aspetta la fine del processo.
//! La UI riceve al più un [`Notice::Redraw`] ogni [`FRAME`], e il
//! successivo solo dopo aver preso l'istantanea con [`Terminal::frame`]:
//! così `cat` di un file enorme non accumula lavoro.

#![cfg_attr(test, allow(clippy::unwrap_used))]

mod frame;
mod keys;

use std::io::{self, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, channel, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Term, viewport_to_point};
use alacritty_terminal::vte::ansi::Processor;
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};

pub use alacritty_terminal::term::TermMode;
pub use alacritty_terminal::vte::ansi::{CursorShape, Rgb};
pub use frame::{Cursor, Fill, Frame, Palette, Run, Span, Style};
pub use keys::{Key, Mods, Mouse};

/// The shortest time between two redraws asked to the UI.
pub const FRAME: Duration = Duration::from_millis(16);
/// After the end of the shell, how long its last output is waited for.
const DRAIN: Duration = Duration::from_millis(300);
/// Chunks read and not yet interpreted: with more, the shell waits.
const BACKLOG: usize = 16;

#[derive(Debug, Clone, Default)]
pub struct Options {
    /// `None`: the shell of the system, as a login shell.
    pub shell: Option<String>,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    /// Lines kept above the screen.
    pub scrollback: usize,
    pub palette: Palette,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Size {
    pub cols: usize,
    pub rows: usize,
    /// In pixels, for the programs that ask.
    pub cell: (u16, u16),
}

impl Size {
    fn pty(self) -> PtySize {
        let (cols, rows) = (self.cols as u16, self.rows as u16);
        PtySize {
            rows,
            cols,
            pixel_width: cols.saturating_mul(self.cell.0),
            pixel_height: rows.saturating_mul(self.cell.1),
        }
    }
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

/// What the terminal tells the UI, from its threads.
#[derive(Debug, Clone, PartialEq)]
pub enum Notice {
    /// Something changed: call [`Terminal::frame`].
    Redraw,
    /// `None`: back to the default one.
    Title(Option<String>),
    /// A program asked to copy a text (OSC 52).
    Copy(String),
    /// The shell ended, with this exit code.
    Exit(u32),
    /// The interpreter panicked: the terminal is not usable any more.
    Failed,
}

type Notify = Arc<dyn Fn(Notice) + Send + Sync>;

/// The answers of the emulator to the programs, and its notices.
struct Proxy {
    notify: Notify,
    input: Sender<Vec<u8>>,
    shared: Arc<Mutex<Shared>>,
}

struct Shared {
    palette: Palette,
    size: Size,
}

fn lock(shared: &Mutex<Shared>) -> std::sync::MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl EventListener for Proxy {
    fn send_event(&self, event: Event) {
        let reply = match event {
            Event::PtyWrite(text) => text,
            Event::ColorRequest(index, format) => format(lock(&self.shared).palette.indexed(index)),
            Event::TextAreaSizeRequest(format) => {
                let size = lock(&self.shared).size;
                format(WindowSize {
                    num_lines: size.rows as u16,
                    num_cols: size.cols as u16,
                    cell_width: size.cell.0,
                    cell_height: size.cell.1,
                })
            }
            Event::Title(title) => return (self.notify)(Notice::Title(Some(title))),
            Event::ResetTitle => return (self.notify)(Notice::Title(None)),
            Event::ClipboardStore(_, text) => return (self.notify)(Notice::Copy(text)),
            // Reading the clipboard is not allowed to programs.
            _ => return,
        };
        let _ = self.input.send(reply.into_bytes());
    }
}

enum Output {
    Data(Vec<u8>),
    Eof,
    Exit(u32),
    /// The UI has taken the last frame.
    Taken,
}

pub struct Terminal {
    term: Arc<FairMutex<Term<Proxy>>>,
    master: Box<dyn MasterPty + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    #[cfg_attr(not(unix), allow(dead_code))]
    shell: Option<u32>,
    input: Sender<Vec<u8>>,
    shared: Arc<Mutex<Shared>>,
    /// A `Redraw` is on its way to the UI.
    pending: Arc<AtomicBool>,
    /// Wakes the interpreter.
    wake: SyncSender<Output>,
}

impl Terminal {
    pub fn spawn(
        options: Options,
        size: Size,
        notify: impl Fn(Notice) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let pair = native_pty_system()
            .openpty(size.pty())
            .map_err(io::Error::other)?;
        let mut child = pair
            .slave
            .spawn_command(command(&options))
            .map_err(io::Error::other)?;
        // Otherwise the end of the shell would not be the end of the output.
        drop(pair.slave);
        let killer = child.clone_killer();
        let shell = child.process_id();
        let mut reader = pair.master.try_clone_reader().map_err(io::Error::other)?;
        let mut writer = pair.master.take_writer().map_err(io::Error::other)?;

        let notify: Notify = Arc::new(notify);
        let (input, typed) = channel::<Vec<u8>>();
        let shared = Arc::new(Mutex::new(Shared {
            palette: options.palette,
            size,
        }));
        let config = Config {
            scrolling_history: options.scrollback,
            ..Config::default()
        };
        let proxy = Proxy {
            notify: notify.clone(),
            input: input.clone(),
            shared: shared.clone(),
        };
        let term = Arc::new(FairMutex::new(Term::new(config, &size, proxy)));
        let pending = Arc::new(AtomicBool::new(false));

        let (tx, output) = sync_channel(BACKLOG);
        let (exit, wake) = (tx.clone(), tx.clone());
        spawn("terminal-read", move || read(reader.as_mut(), &tx))?;
        spawn("terminal-wait", move || {
            let code = child.wait().map_or(1, |status| status.exit_code());
            let _ = exit.send(Output::Exit(code));
        })?;
        spawn("terminal-write", move || {
            while let Ok(bytes) = typed.recv() {
                if writer
                    .write_all(&bytes)
                    .and_then(|()| writer.flush())
                    .is_err()
                {
                    break;
                }
            }
        })?;
        spawn("terminal-parse", {
            let (term, pending) = (term.clone(), pending.clone());
            move || {
                let run = || parse(&term, &output, &pending, &notify);
                if catch_unwind(AssertUnwindSafe(run)).is_err() {
                    notify(Notice::Failed);
                }
            }
        })?;

        Ok(Self {
            term,
            master: pair.master,
            killer,
            shell,
            input,
            shared,
            pending,
            wake,
        })
    }

    /// What is on screen now. The next `Redraw` may arrive from here on.
    pub fn frame(&self) -> Frame {
        if self.pending.swap(false, Ordering::AcqRel) {
            // Full: the interpreter is awake anyway.
            let _ = self.wake.try_send(Output::Taken);
        }
        let palette = lock(&self.shared).palette;
        Frame::new(&self.term.lock(), &palette)
    }

    pub fn set_palette(&self, palette: Palette) {
        lock(&self.shared).palette = palette;
    }

    pub fn size(&self) -> Size {
        lock(&self.shared).size
    }

    pub fn resize(&self, size: Size) {
        if std::mem::replace(&mut lock(&self.shared).size, size) == size {
            return;
        }
        self.term.lock().resize(size);
        // Fails only if the shell is gone.
        let _ = self.master.resize(size.pty());
    }

    /// A program started from the shell is running; unknown on Windows.
    pub fn busy(&self) -> bool {
        #[cfg(unix)]
        if let (Some(group), Some(shell)) = (self.master.process_group_leader(), self.shell) {
            return u32::try_from(group).is_ok_and(|group| group != shell);
        }
        false
    }

    pub fn mode(&self) -> TermMode {
        *self.term.lock().mode()
    }

    /// What the user typed: back to the last line, without a selection.
    pub fn input(&self, bytes: impl Into<Vec<u8>>) {
        {
            let mut term = self.term.lock();
            term.selection = None;
            term.scroll_display(Scroll::Bottom);
        }
        self.send(bytes.into());
    }

    fn send(&self, bytes: Vec<u8>) {
        let _ = self.input.send(bytes);
    }

    /// False if the key means nothing to a terminal.
    pub fn key(&self, key: Key, mods: Mods) -> bool {
        let bytes = keys::encode(key, mods, self.mode());
        let known = bytes.is_some();
        if let Some(bytes) = bytes {
            self.input(bytes);
        }
        known
    }

    pub fn paste(&self, text: &str) {
        self.input(keys::paste(text, self.mode()));
    }

    /// The mouse, for the programs that use it; `cell` is (column, row).
    /// False if the current one does not, and the mouse is for the UI.
    pub fn mouse(&self, mouse: Mouse, cell: (usize, usize), mods: Mods) -> bool {
        let mode = self.mode();
        if let Some(bytes) = keys::mouse(mouse, cell, mods, mode) {
            self.send(bytes);
        }
        mode.intersects(TermMode::MOUSE_MODE)
    }

    /// The wheel, `lines` up if positive: to the program if it wants it
    /// (as arrow keys in full screen, e.g. `less`), else in the history.
    pub fn wheel(&self, lines: i32, cell: (usize, usize), mods: Mods) {
        let mode = self.mode();
        let times = lines.unsigned_abs() as usize;
        if mode.intersects(TermMode::MOUSE_MODE) && !mods.shift {
            let wheel = Mouse::Wheel { up: lines > 0 };
            if let Some(bytes) = keys::mouse(wheel, cell, mods, mode) {
                self.send(bytes.repeat(times));
            }
        } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
            let key = if lines > 0 { Key::Up } else { Key::Down };
            if let Some(bytes) = keys::encode(key, Mods::default(), mode) {
                self.send(bytes.repeat(times));
            }
        } else {
            self.scroll(lines);
        }
    }

    /// Moves in the history, up if positive.
    pub fn scroll(&self, lines: i32) {
        self.term.lock().scroll_display(Scroll::Delta(lines));
    }

    /// Tells the programs that ask for it that the focus has changed.
    pub fn focus(&self, focused: bool) {
        if self.mode().contains(TermMode::FOCUS_IN_OUT) {
            self.send(if focused { b"\x1b[I" } else { b"\x1b[O" }.to_vec());
        }
    }

    /// Starts a selection; `clicks`: 1 characters, 2 words, 3 lines.
    /// `right`: the mouse is in the right half of the cell.
    pub fn select(&self, cell: (usize, usize), right: bool, clicks: usize) {
        let kind = match clicks {
            0 | 1 => SelectionType::Simple,
            2 => SelectionType::Semantic,
            _ => SelectionType::Lines,
        };
        let mut term = self.term.lock();
        let point = at(&term, cell);
        term.selection = Some(Selection::new(kind, point, side(right)));
    }

    pub fn extend_selection(&self, cell: (usize, usize), right: bool) {
        let mut term = self.term.lock();
        let point = at(&term, cell);
        if let Some(selection) = &mut term.selection {
            selection.update(point, side(right));
        }
    }

    pub fn selected_text(&self) -> Option<String> {
        self.term
            .lock()
            .selection_to_string()
            .filter(|text| !text.is_empty())
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        // Its programs get the hangup from the system.
        let _ = self.killer.kill();
    }
}

fn at(term: &Term<Proxy>, (col, row): (usize, usize)) -> Point {
    let col = Column(col.min(term.columns() - 1));
    let row = row.min(term.screen_lines() - 1);
    viewport_to_point(term.grid().display_offset(), Point::new(row, col))
}

fn side(right: bool) -> Side {
    if right { Side::Right } else { Side::Left }
}

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) -> io::Result<()> {
    thread::Builder::new().name(name.into()).spawn(f).map(drop)
}

fn command(options: &Options) -> CommandBuilder {
    let mut command = match &options.shell {
        Some(shell) => {
            let mut command = CommandBuilder::new(shell);
            command.args(&options.args);
            command
        }
        None => CommandBuilder::new_default_prog(),
    };
    if let Some(cwd) = &options.cwd {
        command.cwd(cwd);
    }
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    // Not those of the terminal the editor was started from.
    command.env("TERM_PROGRAM", "KrustyCode");
    for name in ["TERM_PROGRAM_VERSION", "TERM_SESSION_ID"] {
        command.env_remove(name);
    }
    // An app started from the Finder has no locale: accents would be lost.
    let locale = ["LC_ALL", "LC_CTYPE", "LANG"];
    if cfg!(target_os = "macos") && locale.iter().all(|name| command.get_env(name).is_none()) {
        command.env("LC_CTYPE", "UTF-8");
    }
    command
}

fn read(reader: &mut dyn Read, tx: &SyncSender<Output>) {
    let mut buffer = vec![0; 64 * 1024];
    loop {
        match reader.read(&mut buffer) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            // On Linux a closed pty is an error (EIO).
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if tx.send(Output::Data(buffer[..n].to_vec())).is_err() {
                    return;
                }
            }
        }
    }
    let _ = tx.send(Output::Eof);
}

fn parse(
    term: &FairMutex<Term<Proxy>>,
    output: &Receiver<Output>,
    pending: &AtomicBool,
    notify: &Notify,
) {
    let mut parser: Processor = Processor::new();
    let mut dirty = false;
    let mut last = Instant::now().checked_sub(FRAME);
    // Exit code and when to stop waiting for the last output.
    let mut exit: Option<(u32, Instant)> = None;
    let mut eof = false;
    loop {
        let now = Instant::now();
        // A program that started a synchronized update and never ended it.
        let sync = parser.sync_timeout().sync_timeout();
        if sync.is_some_and(|end| end <= now) {
            parser.stop_sync(&mut *term.lock());
            dirty = true;
        }
        if let Some((code, end)) = exit
            && (eof || end <= now)
        {
            notify(Notice::Redraw);
            notify(Notice::Exit(code));
            return;
        }
        let frame = last.map_or(now, |last| last + FRAME);
        if dirty && frame <= now && !pending.swap(true, Ordering::AcqRel) {
            dirty = false;
            last = Some(now);
            notify(Notice::Redraw);
        }
        let timeouts = [
            parser.sync_timeout().sync_timeout(),
            exit.map(|(_, end)| end),
            // Not before the UI has taken the last one (`Taken`).
            (dirty && !pending.load(Ordering::Acquire)).then_some(frame),
        ];
        let received = match timeouts.into_iter().flatten().min() {
            Some(end) => output.recv_timeout(end.saturating_duration_since(now)),
            None => output.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match received {
            Ok(Output::Data(bytes)) => {
                parser.advance(&mut *term.lock(), &bytes);
                dirty = true;
            }
            Ok(Output::Taken) => {}
            Ok(Output::Eof) => eof = true,
            Ok(Output::Exit(code)) => exit = Some((code, Instant::now() + DRAIN)),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    const SIZE: Size = Size {
        cols: 40,
        rows: 10,
        cell: (8, 16),
    };

    fn run(script: &str) -> (Terminal, Receiver<Notice>) {
        let (tx, rx) = channel();
        let options = Options {
            shell: Some("/bin/sh".into()),
            args: vec!["-c".into(), script.into()],
            scrollback: 1000,
            ..Options::default()
        };
        let terminal = Terminal::spawn(options, SIZE, move |notice| {
            let _ = tx.send(notice);
        })
        .unwrap();
        (terminal, rx)
    }

    /// The notices until the end of the shell, taking every frame.
    fn finish(terminal: &Terminal, rx: &Receiver<Notice>) -> Vec<Notice> {
        let mut all = Vec::new();
        loop {
            let notice = rx.recv_timeout(Duration::from_secs(20)).unwrap();
            if notice == Notice::Redraw {
                terminal.frame();
            }
            all.push(notice.clone());
            if matches!(notice, Notice::Exit(_)) {
                return all;
            }
        }
    }

    /// Until `text` is on screen.
    fn wait_for(terminal: &Terminal, text: &str) {
        let start = Instant::now();
        while !terminal.frame().text().contains(text) {
            let screen = terminal.frame().text();
            assert!(start.elapsed() < Duration::from_secs(10), "{screen}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn output_title_and_exit_code() {
        let (t, rx) = run("printf '\\033]2;prova\\007ciao è'; exit 3");
        let notices = finish(&t, &rx);
        assert_eq!(t.frame().text().trim_end(), "ciao è");
        assert!(notices.contains(&Notice::Title(Some("prova".into()))));
        assert_eq!(notices.last(), Some(&Notice::Exit(3)));
    }

    #[test]
    fn input_size_and_answers() {
        let (t, _rx) = run("stty size; read a; echo \"[$a]\"; stty size; read b");
        wait_for(&t, "10 40");
        t.resize(Size {
            cols: 60,
            rows: 12,
            ..SIZE
        });
        t.input("ciao\r");
        wait_for(&t, "[ciao]");
        wait_for(&t, "12 60");
        assert_eq!(t.frame().rows.len(), 12);
    }

    #[test]
    fn control_d_ends_the_input() {
        let (t, rx) = run("while read a; do echo \"[$a]\"; done");
        t.input("a\r");
        wait_for(&t, "[a]");
        assert!(t.key(
            Key::Char('d'),
            Mods {
                ctrl: true,
                ..Mods::default()
            }
        ));
        assert_eq!(finish(&t, &rx).last(), Some(&Notice::Exit(0)));
    }

    #[test]
    fn a_flood_of_output_asks_few_redraws() {
        let start = Instant::now();
        let (t, rx) = run("yes 0123456789012345678901234567890123456789 | head -c 30000000");
        let notices = finish(&t, &rx);
        let frames = notices.iter().filter(|n| **n == Notice::Redraw).count();
        let most = start.elapsed().as_millis() / FRAME.as_millis() + 2;
        assert!(frames as u128 <= most, "{frames} > {most}");
    }

    #[test]
    fn without_the_ui_no_redraw_piles_up() {
        let (t, rx) = run("yes | head -c 3000000");
        let mut redraws = 0;
        while let Ok(notice) = rx.recv_timeout(Duration::from_secs(20)) {
            match notice {
                Notice::Redraw => redraws += 1,
                Notice::Exit(_) => break,
                _ => {}
            }
        }
        // The first and the one before the exit.
        assert!(redraws <= 2, "{redraws}");
        drop(t);
    }

    #[test]
    fn history_selection_and_copy() {
        let (t, rx) = run("for i in $(seq 1 50); do echo riga $i; done");
        finish(&t, &rx);
        assert!(t.frame().text().starts_with("riga 42\n"));
        t.wheel(3, (0, 0), Mods::default());
        assert!(t.frame().text().starts_with("riga 39\n"));
        assert_eq!(t.frame().offset, 3);
        t.select((5, 0), false, 1);
        t.extend_selection((3, 1), true);
        assert_eq!(t.selected_text().as_deref(), Some("39\nriga"));
        assert_eq!(t.frame().selection.len(), 2);
        t.select((1, 2), false, 2);
        assert_eq!(t.selected_text().as_deref(), Some("riga"));
        // Typing goes back to the end.
        t.input("x");
        assert_eq!(t.frame().offset, 0);
        assert_eq!(t.selected_text(), None);
    }

    #[test]
    fn full_screen_programs() {
        let (t, _rx) = run(
            "echo prima; printf '\\033[?1049h\\033[?1000h\\033[?1006hdentro'; \
             read a; printf '\\033[?1049l\\033[?1000l'; read b",
        );
        wait_for(&t, "dentro");
        assert!(!t.frame().text().contains("prima"));
        assert!(t.mouse(Mouse::Press(0), (2, 1), Mods::default()));
        t.input("\r");
        wait_for(&t, "prima");
        assert!(!t.mouse(Mouse::Press(0), (2, 1), Mods::default()));
    }

    #[test]
    fn dropping_it_ends_the_shell() {
        let (t, rx) = run("echo pronto; sleep 1000");
        wait_for(&t, "pronto");
        drop(t);
        let end = rx.iter().find(|notice| matches!(notice, Notice::Exit(_)));
        assert!(end.is_some());
    }

    #[test]
    fn a_missing_shell_is_an_error() {
        let options = Options {
            shell: Some("/non/esiste".into()),
            ..Options::default()
        };
        assert!(Terminal::spawn(options, SIZE, |_| {}).is_err());
    }
}
