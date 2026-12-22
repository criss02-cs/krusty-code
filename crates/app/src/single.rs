//! Una finestra sola: `krustycode <percorso>` ("Apri con", il menu di Esplora
//! file, il terminale) passa il percorso a una finestra già aperta e finisce.
//! Un file va nella finestra della cartella che lo contiene, altrimenti
//! nell'ultima usata; una cartella solo nella finestra che la mostra già.
//!
//! Ogni finestra è un processo. Ha un file in `editor_config::instances_dir()`
//! con la sua cartella, una porta su 127.0.0.1 e un token: chi non può leggere
//! il file non può chiederle niente. Il processo nuovo finisce solo se la
//! finestra ha risposto di sì; in ogni altro caso ne apre una sua.
//!
//! Per la stessa strada un aggiornamento chiude le altre finestre ([`Other`]).

use std::fs::{self, File};
use std::hash::{BuildHasher, Hash, Hasher};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use iced::futures::StreamExt;
use iced::futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use iced::{Subscription, Task, window};
use serde_json::{Value, json};

use crate::{App, Message};

/// How long the window may take to answer: it may still be starting.
const ANSWER: Duration = Duration::from_secs(5);
/// To connect: on Windows a closed port takes two seconds to say so.
const CONNECT: Duration = Duration::from_millis(300);
const MAX_REQUEST: u64 = 64 * 1024;
/// Held from the search of a window to the registration of a new one: many
/// files opened together from Explorer find the first.
const STARTING: &str = "starting.lock";

/// A window, as its file describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Window {
    port: u16,
    token: String,
    root: Option<PathBuf>,
    /// When it last had the focus (ms from the Unix epoch).
    focused: u64,
}

impl Window {
    fn to_json(&self) -> Value {
        json!({
            "port": self.port,
            "token": self.token,
            "root": self.root.as_deref().and_then(Path::to_str),
            "focused": self.focused,
        })
    }

    fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            port: value["port"].as_u64()?.try_into().ok()?,
            token: value["token"].as_str()?.to_owned(),
            root: value["root"].as_str().map(PathBuf::from),
            focused: value["focused"].as_u64()?,
        })
    }
}

/// This window and its file, once registered.
static MINE: Mutex<Option<(PathBuf, Window)>> = Mutex::new(None);

type Requests = (
    UnboundedSender<Request>,
    Mutex<Option<UnboundedReceiver<Request>>>,
);

static REQUESTS: LazyLock<Requests> = LazyLock::new(|| {
    let (tx, rx) = unbounded();
    (tx, Mutex::new(Some(rx)))
});

#[derive(Debug, Clone, PartialEq, Eq)]
enum What {
    Open(PathBuf),
    /// Whether [`What::Close`] would be fine: nothing lost, nothing to ask.
    CanClose,
    Close,
}

/// From another process, which waits for the answer.
#[derive(Debug, Clone)]
pub struct Request {
    what: What,
    at: Instant,
    answer: Arc<Mutex<Option<Sender<bool>>>>,
}

impl Request {
    fn new(what: What, answer: Sender<bool>) -> Self {
        Self {
            what,
            at: Instant::now(),
            answer: Arc::new(Mutex::new(Some(answer))),
        }
    }

    fn answer(&self, yes: bool) {
        let mut answer = self.answer.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(answer) = answer.take() {
            let _ = answer.send(yes);
        }
    }
}

/// What an update asks of the other windows.
#[cfg(test)]
pub fn close_request(now: bool) -> (Request, std::sync::mpsc::Receiver<bool>) {
    let (tx, rx) = channel();
    let what = if now { What::Close } else { What::CanClose };
    (Request::new(what, tx), rx)
}

/// Keeps the other starting processes out; `None` if it cannot (no harm: at
/// worst there is one more window).
pub fn starting(dir: &Path) -> Option<File> {
    fs::create_dir_all(dir).ok()?;
    let file = File::create(dir.join(STARTING)).ok()?;
    file.lock().ok()?;
    Some(file)
}

/// Gives `path` to an open window; `false` if this process must open its own.
pub fn hand_over(dir: &Path, path: &Path) -> bool {
    let Ok(path) = std::path::absolute(path) else {
        return false;
    };
    let mut windows = windows(dir);
    while let Some(i) = choose(&windows, &path) {
        let (file, window) = windows.swap_remove(i);
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, window.port));
        match TcpStream::connect_timeout(&address, CONNECT) {
            Ok(stream) => {
                let what = What::Open(path);
                return ask(stream, &window.token, &what).unwrap_or(false);
            }
            // It did not end well (a crash, a `kill`): its file stayed.
            Err(_) => {
                let _ = fs::remove_file(file);
            }
        }
    }
    false
}

/// Another window that is open now.
#[derive(Debug)]
pub struct Other {
    file: PathBuf,
    window: Window,
}

/// Forgets those that did not end well.
pub fn others(dir: &Path) -> Vec<Other> {
    let mine = mine().as_ref().map(|(file, _)| file.clone());
    windows(dir)
        .into_iter()
        .filter(|(file, _)| Some(file) != mine.as_ref())
        .map(|(file, window)| Other { file, window })
        .filter(|other| {
            let open = other.connect().is_ok();
            if !open {
                let _ = fs::remove_file(&other.file);
            }
            open
        })
        .collect()
}

impl Other {
    pub fn root(&self) -> Option<&Path> {
        self.window.root.as_deref()
    }

    pub fn can_close(&self) -> bool {
        self.ask(&What::CanClose)
    }

    /// True: it is closing, with its session safe.
    pub fn close(&self) -> bool {
        self.ask(&What::Close)
    }

    pub fn is_gone(&self) -> bool {
        !self.file.exists() || self.connect().is_err()
    }

    fn ask(&self, what: &What) -> bool {
        let stream = self.connect();
        stream.is_ok_and(|s| ask(s, &self.window.token, what).unwrap_or(false))
    }

    fn connect(&self) -> io::Result<TcpStream> {
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, self.window.port));
        TcpStream::connect_timeout(&address, CONNECT)
    }
}

fn windows(dir: &Path) -> Vec<(PathBuf, Window)> {
    let files = fs::read_dir(dir).into_iter().flatten().flatten();
    files
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter_map(|p| {
            let value = serde_json::from_slice(&fs::read(&p).ok()?).ok()?;
            Some((p, Window::from_json(&value)?))
        })
        .collect()
}

/// The window for `path`.
fn choose(windows: &[(PathBuf, Window)], path: &Path) -> Option<usize> {
    let folder = path.is_dir();
    let path = real(path);
    let candidates = windows.iter().enumerate().filter_map(|(i, (_, w))| {
        let root = w.root.as_deref().map(real);
        // How much of the path the folder of the window covers.
        let depth = match &root {
            Some(root) if folder => (*root == path).then_some(0)?,
            None if folder => return None,
            Some(root) if path.starts_with(root) => root.components().count(),
            _ => 0,
        };
        Some((depth, w.focused, i))
    });
    candidates.max().map(|(_, _, i)| i)
}

/// `path` without links and in one spelling, also if the file does not exist
/// yet.
fn real(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| {
        let parent = path.parent().and_then(|p| p.canonicalize().ok());
        match (parent, path.file_name()) {
            (Some(parent), Some(name)) => parent.join(name),
            _ => path.to_path_buf(),
        }
    })
}

fn ask(mut stream: TcpStream, token: &str, what: &What) -> io::Result<bool> {
    let request = match what {
        What::Open(path) => {
            let Some(path) = path.to_str() else {
                return Ok(false);
            };
            json!({ "token": token, "path": path })
        }
        What::CanClose => json!({ "token": token, "close": "ask" }),
        What::Close => json!({ "token": token, "close": "now" }),
    };
    // A little more than the window waits for its own answer.
    stream.set_read_timeout(Some(ANSWER + Duration::from_secs(1)))?;
    stream.set_write_timeout(Some(ANSWER))?;
    writeln!(stream, "{request}")?;
    let mut answer = String::new();
    BufReader::new(stream.take(16)).read_line(&mut answer)?;
    Ok(answer.trim_end() == "ok")
}

/// Makes this window known to the processes that start from now on. The file
/// is removed when the result is dropped.
pub fn register(dir: &Path, root: Option<&Path>) -> io::Result<Registered> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let window = Window {
        port: listener.local_addr()?.port(),
        token: token(),
        root: root.map(Path::to_path_buf),
        focused: now(),
    };
    private_dir(dir)?;
    let file = dir.join(format!("{}.json", std::process::id()));
    write(&file, &window)?;
    let token = window.token.clone();
    *mine() = Some((file, window));
    let requests = REQUESTS.0.clone();
    crate::background::start("istanza", move || serve(&listener, &token, &requests));
    Ok(Registered)
}

#[derive(Debug)]
pub struct Registered;

impl Drop for Registered {
    fn drop(&mut self) {
        if let Some((file, _)) = mine().take() {
            let _ = fs::remove_file(file);
        }
    }
}

fn mine() -> std::sync::MutexGuard<'static, Option<(PathBuf, Window)>> {
    MINE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The window has the focus: it is the last one used.
pub fn focused() {
    update(|w| w.focused = now());
}

/// "Open folder".
pub fn folder_changed(root: Option<&Path>) {
    update(|w| w.root = root.map(Path::to_path_buf));
}

fn update(change: impl FnOnce(&mut Window)) {
    if let Some((file, window)) = &mut *mine() {
        change(window);
        if let Err(e) = write(file, window) {
            tracing::warn!("finestra non registrata: {e}");
        }
    }
}

/// In one step: another process may be reading it.
fn write(file: &Path, window: &Window) -> io::Result<()> {
    let tmp = file.with_extension("tmp");
    fs::write(&tmp, window.to_json().to_string())?;
    fs::rename(&tmp, file)
}

/// The tokens are here: only for the user (on Windows the folder already is).
fn private_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn now() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// 128 bits from the keys of the standard hash maps, which come from the
/// random numbers of the system.
fn token() -> String {
    let part = || std::hash::RandomState::new().hash_one((now(), std::process::id()));
    format!("{:016x}{:016x}", part(), part())
}

/// One request at a time: whoever starts waits for the one before anyway.
fn serve(listener: &TcpListener, token: &str, requests: &UnboundedSender<Request>) {
    for stream in listener.incoming() {
        let result = stream.and_then(|stream| reply(stream, token, requests));
        if let Err(e) = result {
            tracing::warn!("richiesta di un altro processo: {e}");
        }
    }
}

fn reply(
    mut stream: TcpStream,
    token: &str,
    requests: &UnboundedSender<Request>,
) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(1)))?;
    stream.set_write_timeout(Some(Duration::from_secs(1)))?;
    let mut line = String::new();
    BufReader::new((&stream).take(MAX_REQUEST)).read_line(&mut line)?;
    if line.is_empty() {
        // Only to know that the window is there (`Other::connect`).
        return Ok(());
    }
    let request: Value = serde_json::from_str(&line)?;
    if request["token"] != token {
        return Err(io::Error::other("token sbagliato"));
    }
    let path = request["path"].as_str().map(PathBuf::from);
    let what = match (path, request["close"].as_str()) {
        (Some(path), _) if path.is_absolute() => What::Open(path),
        (None, Some("ask")) => What::CanClose,
        (None, Some("now")) => What::Close,
        _ => return Err(io::Error::other("richiesta non valida")),
    };
    let (tx, rx) = channel();
    let sent = requests.unbounded_send(Request::new(what, tx)).is_ok();
    let yes = sent && rx.recv_timeout(ANSWER).unwrap_or(false);
    stream.write_all(if yes { b"ok\n" } else { b"no\n" })
}

/// One subscription for the whole life of the app.
struct Requested;

impl Hash for Requested {
    fn hash<H: Hasher>(&self, state: &mut H) {
        "istanza".hash(state);
    }
}

pub fn subscription() -> Subscription<Message> {
    Subscription::run_with(Requested, |_| {
        let mut receiver = REQUESTS.1.lock().unwrap_or_else(PoisonError::into_inner);
        let receiver = receiver.take();
        iced::futures::stream::iter(receiver)
            .flatten()
            .map(Message::HandedOver)
    })
}

impl App {
    /// Something from another process. Not while the window waits
    /// for an answer or is closing: a process that just started
    /// opens its own.
    pub(crate) fn handed_over(&mut self, request: &Request) -> Task<Message> {
        let busy = self.modal.is_some() || self.dialogs > 0 || self.quitting;
        // Too late: the other process has given up.
        if busy || request.at.elapsed() >= ANSWER {
            request.answer(false);
            return Task::none();
        }
        let path = match &request.what {
            What::Open(path) => path,
            What::CanClose => {
                request.answer(self.can_restart());
                return Task::none();
            }
            What::Close => {
                let yes = self.can_restart();
                request.answer(yes);
                return if yes { self.quit() } else { Task::none() };
            }
        };
        tracing::info!("da un altro processo: {}", path.display());
        // A folder is the one already shown here.
        let open = if path.is_dir() {
            Task::none()
        } else {
            self.open(path.clone())
        };
        request.answer(true);
        let front = window::latest().then(|id| match id {
            // Windows does not bring a minimized window to the front.
            Some(id) => window::minimize(id, false).chain(window::gain_focus(id)),
            None => Task::none(),
        });
        Task::batch([open, front])
    }
}

#[cfg(test)]
mod tests {
    use iced::futures::executor::block_on;

    use super::*;
    use crate::ui_test::{TempDir, Ui};
    use editor_core::Workspace;

    fn window(root: Option<&Path>, focused: u64) -> (PathBuf, Window) {
        let window = Window {
            port: 1,
            token: "t".into(),
            root: root.map(Path::to_path_buf),
            focused,
        };
        (PathBuf::new(), window)
    }

    #[test]
    fn a_path_goes_to_its_window() {
        let dir = TempDir::new("single-choose");
        let inner = dir.write("a/b/x.txt", "");
        let (a, b) = (dir.0.join("a"), dir.0.join("a/b"));
        let outside = dir.write("fuori.txt", "");
        let all = [
            window(Some(&a), 3),
            window(Some(&b), 1),
            window(None, 9),
            window(Some(&a), 2),
        ];
        // The closest folder, then the last used.
        assert_eq!(choose(&all, &inner), Some(1));
        assert_eq!(choose(&all, &a.join("nuovo.txt")), Some(0));
        assert_eq!(choose(&all, &outside), Some(2));
        // A folder only where it is open.
        assert_eq!(choose(&all, &a), Some(0));
        assert_eq!(choose(&all, &dir.0), None);
        assert_eq!(choose(&[], &inner), None);
    }

    #[test]
    fn a_window_answers_and_a_dead_one_is_forgotten() {
        let dir = TempDir::new("single-serve");
        let path = dir.write("a.txt", "");
        let registry = dir.0.join("windows");
        fs::create_dir_all(&registry).unwrap();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let closed = {
            let gone = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            gone.local_addr().unwrap().port()
        };
        let save = |name: &str, port, token: &str, focused| {
            let window = Window {
                port,
                token: token.into(),
                root: None,
                focused,
            };
            write(&registry.join(name), &window).unwrap();
        };
        save("1.json", port, "giusto", 1);
        // Asked first, being the last used.
        save("2.json", closed, "x", 2);
        let (tx, mut rx) = unbounded();
        std::thread::spawn(move || serve(&listener, "giusto", &tx));
        let ui = std::thread::spawn(move || {
            for (what, yes) in [(What::CanClose, true), (What::Close, false)] {
                let request = block_on(rx.next()).unwrap();
                assert_eq!(request.what, what);
                request.answer(yes);
            }
            for yes in [true, false] {
                let request = block_on(rx.next()).unwrap();
                assert!(matches!(&request.what, What::Open(p) if p.ends_with("a.txt")));
                request.answer(yes);
            }
            rx
        });
        // Before an update; the dead one does not count.
        let listed = others(&registry);
        assert_eq!(listed.len(), 1);
        assert!(listed[0].can_close() && !listed[0].close() && !listed[0].is_gone());
        assert!(hand_over(&registry, &path));
        assert!(!registry.join("2.json").exists());
        assert!(!hand_over(&registry, &path), "the window said no");
        let mut rx = ui.join().unwrap();
        // Without the token nothing gets to the window.
        save("1.json", port, "sbagliato", 1);
        assert!(!hand_over(&registry, &path));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn the_window_opens_the_file_unless_it_is_busy() {
        let dir = TempDir::new("single-open");
        let path = dir.write("a.txt", "ciao\n");
        let mut ui = Ui::new(Workspace::new(&dir.0));
        let ask = |ui: &mut Ui, path: &Path| {
            let (tx, rx) = channel();
            let what = What::Open(path.into());
            ui.send(Message::HandedOver(Request::new(what, tx)));
            rx.try_recv().unwrap()
        };
        assert!(ask(&mut ui, &path));
        assert_eq!(ui.app.doc().rope(), "ciao\n");
        assert!(ask(&mut ui, &dir.0));
        assert_eq!(ui.app.ws.root(), Some(dir.0.as_path()));
        ui.app.show_modal(crate::modal::Modal::Error {
            title: "x".into(),
            details: "y".into(),
        });
        assert!(!ask(&mut ui, &path));
    }
}
