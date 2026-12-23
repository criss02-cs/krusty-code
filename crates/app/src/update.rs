//! Gli aggiornamenti: quando cercarli (poco dopo l'avvio e una volta al
//! giorno), la pillola e la finestra che li propongono, e l'installazione.
//!
//! Un aggiornamento si scarica mentre si lavora e si installa **all'avvio**,
//! prima della finestra ([`at_start`]). "Aggiorna" chiude tutte le finestre e
//! fa partire l'installer; sarà lui a riaprirle. Solo su Windows, installato
//! per l'utente: altrove si apre la pagina della versione nuova.
//!
//! L'installer tiene aperto [`INSTALLING`] finché lavora. Chi parte intanto
//! gli lascia i suoi argomenti e finisce: aprendosi terrebbe occupato l'exe.

use std::ffi::OsString;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use editor_config::UpdateMode;
use editor_update::{Error, Found, Reopen, Source, Store};
use iced::Task;

use crate::modal::Modal;
use crate::{App, Message, background, single};

/// The start has better things to do.
const FIRST: Duration = Duration::from_secs(10);
/// The store asks at most once a day: this is also to notice what the other
/// windows have found.
const AGAIN: Duration = Duration::from_secs(60 * 60);
/// For the installer to start, and for the other windows to close.
const PATIENCE: Duration = Duration::from_secs(20);

const INSTALLING: &str = "installing.lock";
/// How the installer starts the editor again.
const UPDATED: &str = "--updated";
/// Written by the installer next to the program, with its folder inside: a
/// copy elsewhere, or the zip, is not what the installer would change.
const MARK: &str = "self-update.txt";

#[derive(Default)]
pub struct Updates {
    /// Of the global configuration: a project has no say in it.
    pub mode: UpdateMode,
    found: Option<Found>,
    /// Asked by hand, or restarting.
    busy: bool,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Tick,
    Checked {
        by_hand: bool,
        result: Result<Option<Found>, String>,
    },
    /// The pill.
    Open,
    /// The installer waits for this process to end.
    Restarting(Result<(), String>),
}

impl Updates {
    /// The words of the pill.
    pub fn pill(&self) -> Option<String> {
        let found = self.found.as_ref()?;
        (self.mode != UpdateMode::Off).then(|| {
            if found.ready {
                tf!("Update to {version}", version = found.version)
            } else {
                tf!("Version {version} available", version = found.version)
            }
        })
    }
}

impl App {
    /// Only from the real start: never in a test.
    pub(crate) fn start_updates(&self) -> Task<Message> {
        if cfg!(debug_assertions) {
            return Task::none();
        }
        self.tick_after(FIRST)
    }

    fn tick_after(&self, pause: Duration) -> Task<Message> {
        let Some(manager) = self.lsp.manager() else {
            return Task::none();
        };
        Task::perform(manager.sleep(pause), |()| Message::Update(Msg::Tick))
    }

    pub(crate) fn check_updates(&mut self) -> Task<Message> {
        if self.updates.busy {
            return Task::none();
        }
        self.updates.busy = true;
        self.notice = Some(t!("Checking for updates…").to_owned());
        self.check(true)
    }

    fn check(&self, by_hand: bool) -> Task<Message> {
        let download = self.updates.mode == UpdateMode::Auto;
        let work = background::run("aggiornamenti", move || {
            let store = store().ok_or(t!("data folder not found"))?;
            store
                .check(by_hand, download)
                .map_err(|e: Error| e.to_string())
        });
        Task::perform(work, move |result| {
            let result = result.unwrap_or_else(|| Err(t!("internal error").to_owned()));
            Message::Update(Msg::Checked { by_hand, result })
        })
    }

    pub(crate) fn update_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Tick if self.updates.mode == UpdateMode::Off => self.tick_after(AGAIN),
            Msg::Tick => self.check(false),
            Msg::Checked { by_hand, result } => {
                if by_hand {
                    self.updates.busy = false;
                    self.checked_by_hand(result);
                    return Task::none();
                }
                match result {
                    Ok(found) => self.updates.found = found,
                    // Without network there would be one each time.
                    Err(e) => tracing::info!("aggiornamenti non controllati: {e}"),
                }
                self.tick_after(AGAIN)
            }
            Msg::Open => {
                self.show_update();
                Task::none()
            }
            Msg::Restarting(result) => {
                self.updates.busy = false;
                match result {
                    // What was written meanwhile is saved again.
                    Ok(()) => self.quit_now(),
                    Err(details) => {
                        self.cannot_update(details);
                        Task::none()
                    }
                }
            }
        }
    }

    fn checked_by_hand(&mut self, result: Result<Option<Found>, String>) {
        self.notice = None;
        match result {
            Ok(None) => {
                self.updates.found = None;
                self.notice = Some(tf!(
                    "Krusty Code {version} is the latest version",
                    version = editor_update::current()
                ));
            }
            Ok(found) => {
                self.updates.found = found;
                self.show_update();
            }
            Err(e) => self.notice = Some(tf!("Updates not checked: {e}", e)),
        }
    }

    fn show_update(&mut self) {
        if let Some(found) = &self.updates.found {
            let found = found.clone();
            self.show_modal(Modal::Update { found });
        }
    }

    /// "Aggiorna" or "Apri la pagina".
    pub(crate) fn update_confirmed(&mut self, found: &Found) -> Task<Message> {
        if !found.ready {
            self.open_address(&editor_update::page(&found.version));
            return Task::none();
        }
        if self.updates.busy {
            return Task::none();
        }
        if !self.can_restart() {
            self.cannot_update(tf!("This window {reason}", reason = BLOCKED));
            return Task::none();
        }
        self.updates.busy = true;
        self.notice = Some(t!("Closing the windows to update…").to_owned());
        let mine = Reopen {
            args: args_of(self.ws.root()),
            current_dir: None,
        };
        let work = background::run("riavvio", move || restart(mine));
        Task::perform(work, |result| {
            let result = result.unwrap_or_else(|| Err(t!("Internal error").to_owned()));
            Message::Update(Msg::Restarting(result))
        })
    }

    /// Nothing would be lost or stopped, and nothing has to be asked.
    pub(crate) fn can_restart(&mut self) -> bool {
        let free = self.modal.is_none() && self.dialogs == 0 && self.closing.is_none();
        free && !self.quitting && !self.terminals_busy() && self.flush_session()
    }

    fn cannot_update(&mut self, details: String) {
        self.notice = None;
        self.show_modal(Modal::Error {
            title: t!("Update not installed").to_owned(),
            details,
        });
    }
}

const BLOCKED: &str = n!(
    "cannot close now: a question is open, a program is running in the terminal, or the backup copies cannot be written. The update stays ready."
);

fn store() -> Option<Store> {
    let package = automatic().then_some("windows-x64-setup.exe");
    Some(Store::new(
        editor_config::updates_dir()?,
        Source::official(),
        editor_update::current(),
        package,
    ))
}

/// This program can be replaced by its installer, without asking for the
/// permissions of an administrator.
fn automatic() -> bool {
    let exe = std::env::current_exe().ok();
    cfg!(all(windows, not(debug_assertions)))
        && exe.is_some_and(|exe| exe.parent().is_some_and(is_marked))
}

fn is_marked(dir: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(dir.join(MARK)) else {
        return false;
    };
    let written = Path::new(text.trim_start_matches('\u{feff}').trim()).canonicalize();
    written.is_ok_and(|w| dir.canonicalize().is_ok_and(|d| w == d))
}

/// The arguments that open a window like the one of `root`.
fn args_of(root: Option<&Path>) -> Vec<String> {
    let root = root.map(|r| r.to_string_lossy().into_owned());
    vec![root.unwrap_or_else(|| crate::NO_FOLDER.to_owned())]
}

/// Closes the other windows and starts the installer. If one cannot close,
/// none does.
fn restart(mine: Reopen) -> Result<(), String> {
    let (store, instances) = store()
        .zip(editor_config::instances_dir())
        .ok_or(t!("Data folder not found"))?;
    // No window opens meanwhile.
    let _starting = single::starting(&instances);
    let others = single::others(&instances);
    if let Some(other) = others.iter().find(|w| !w.can_close()) {
        let name = other.root().and_then(Path::file_name);
        let name = name.map_or(t!("without a folder").into(), |n| {
            tf!("of “{name}”", name = n.to_string_lossy())
        });
        return Err(tf!(
            "The window {name} {reason}",
            name,
            reason = editor_i18n::text(BLOCKED)
        ));
    }
    let installer = store.installer().map_err(|e| e.to_string())?;
    let installer = installer.ok_or(t!("The downloaded update is no longer there"))?;
    let mut windows = vec![mine];
    let result = close(&others, &mut windows).and_then(|()| {
        let saved = store.save_reopen(&windows).map_err(|e| e.to_string());
        saved.and_then(|()| launch(&installer, store.dir()))
    });
    if result.is_err() {
        // This one is still here.
        reopen(windows.drain(1..));
    }
    result
}

/// Adds to `closed` those that did.
fn close(others: &[single::Other], closed: &mut Vec<Reopen>) -> Result<(), String> {
    for other in others {
        if !other.close() {
            return Err(t!("A window did not close").to_owned());
        }
        closed.push(Reopen {
            args: args_of(other.root()),
            current_dir: None,
        });
    }
    let start = Instant::now();
    while !others.iter().all(single::Other::is_gone) {
        if start.elapsed() > PATIENCE {
            return Err(t!("A window did not close in time").to_owned());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// Starts the installer, which waits for the end of this process, and returns
/// when it has [`INSTALLING`]: from then on nobody opens the old program.
fn launch(installer: &Path, dir: &Path) -> Result<(), String> {
    let words = |e: std::io::Error| tf!("The installer did not start: {e}", e);
    let lock = dir.join(INSTALLING);
    std::fs::write(&lock, "").map_err(words)?;
    let exe = std::env::current_exe().map_err(words)?;
    let param = |name: &str, value: &Path| {
        let mut param = OsString::from(format!("/{name}="));
        param.push(value);
        param
    };
    let mut child = Command::new(installer)
        .args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CURRENTUSER"])
        .arg(format!("/WAITPID={}", std::process::id()))
        .arg(param("LOCK", &lock))
        .arg(param("REOPEN", &exe))
        .arg(param("LOG", &dir.join("install.log")))
        .current_dir(dir)
        .spawn()
        .map_err(words)?;
    let start = Instant::now();
    while !is_installing(dir) {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(tf!("The installer stopped ({status})", status));
        }
        if start.elapsed() > PATIENCE {
            let _ = child.kill();
            return Err(t!("The installer does not respond").to_owned());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    tracing::info!("aggiornamento: {}", installer.display());
    Ok(())
}

/// The installer keeps the file open for itself alone.
fn is_installing(dir: &Path) -> bool {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    let open = OpenOptions::new().write(true).open(dir.join(INSTALLING));
    cfg!(windows) && open.is_err_and(|e| e.raw_os_error() == Some(ERROR_SHARING_VIOLATION))
}

/// Before the window, with the lock of [`single::starting`]: installs what is
/// ready. True: this process must end, the installer will start it again.
pub fn at_start(args: &[OsString], instances: &Path) -> bool {
    if !automatic() {
        return false;
    }
    let args: Option<Vec<String>> = args.iter().map(|a| a.to_str().map(str::to_owned)).collect();
    // It could not be started again in the same way.
    let Some((args, store)) = args.zip(store()) else {
        return false;
    };
    let mine = Reopen {
        args,
        current_dir: std::env::current_dir().ok(),
    };
    if is_installing(store.dir()) {
        return store.add_reopen(mine).is_ok();
    }
    let auto = || editor_config::load_for(None).config.updates.mode == UpdateMode::Auto;
    if store.found().is_none_or(|f| !f.ready) || !auto() || !single::others(instances).is_empty() {
        return false;
    }
    let result = store
        .installer()
        .map_err(|e| e.to_string())
        .and_then(|installer| {
            let Some(installer) = installer else {
                return Ok(false);
            };
            store.save_reopen(&[mine]).map_err(|e| e.to_string())?;
            launch(&installer, store.dir()).map(|()| true)
        });
    result.unwrap_or_else(|e| {
        tracing::error!("aggiornamento non installato: {e}");
        false
    })
}

/// After the installation: `args` become those of the first window to open
/// again, and the others start by themselves.
pub fn after_install(args: &mut Vec<OsString>) {
    if args.first().is_none_or(|a| a != UPDATED) {
        return;
    }
    tracing::info!("riaperto dall'installer");
    args.clear();
    let mut windows = store().map(|s| s.take_reopen()).unwrap_or_default();
    if windows.is_empty() {
        return;
    }
    let first = windows.remove(0);
    if let Some(dir) = first.current_dir
        && let Err(e) = std::env::set_current_dir(&dir)
    {
        tracing::warn!("{}: {e}", dir.display());
    }
    args.extend(first.args.into_iter().map(OsString::from));
    reopen(windows);
}

fn reopen(windows: impl IntoIterator<Item = Reopen>) {
    let exe = std::env::current_exe();
    for window in windows {
        let result = exe.as_ref().map(|exe| {
            let mut command = Command::new(exe);
            let dir = window.current_dir.filter(|d: &PathBuf| d.is_dir());
            if let Some(dir) = dir {
                command.current_dir(dir);
            }
            command.args(window.args).spawn()
        });
        if !matches!(result, Ok(Ok(_))) {
            tracing::error!("finestra non riaperta: {result:?}");
        }
    }
}

/// The notes of a version, written in Markdown on lines of 100 characters, as
/// plain text.
pub fn plain(notes: &str) -> String {
    let mut out = String::new();
    for line in notes.lines() {
        let words = line.trim().replace("**", "").replace('`', "");
        let item = words.strip_prefix("- ");
        if words.is_empty() || item.is_some() {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            if let Some(item) = item {
                out += "• ";
                out += item;
            } else if !out.is_empty() && !out.ends_with("\n\n") {
                out.push('\n');
            }
            continue;
        }
        if !out.is_empty() && !out.ends_with('\n') {
            out.push(' ');
        }
        out += &words;
    }
    out.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use editor_core::Workspace;
    use iced::keyboard::{Modifiers, key::Named};

    use super::*;
    use crate::ui_test::{TempDir, Ui};

    fn found(ready: bool) -> Found {
        Found {
            version: editor_update::Version::new(9, 1, 0),
            notes: "Prima riga\nche continua.\n\n- **Uno** `x`\n  ancora\n- Due\n".to_owned(),
            ready,
        }
    }

    fn checked(ui: &mut Ui, by_hand: bool, found: Option<Found>) {
        ui.send(Message::Update(Msg::Checked {
            by_hand,
            result: Ok(found),
        }));
    }

    #[test]
    fn notes_are_shown_as_text() {
        assert_eq!(
            plain(&found(true).notes),
            "Prima riga che continua.\n\n• Uno x ancora\n• Due"
        );
        assert_eq!(plain(""), "");
    }

    #[test]
    fn a_new_version_is_proposed() {
        let dir = TempDir::new("update-pill");
        let mut ui = Ui::new(Workspace::new(&dir.0));
        assert!(ui.find_all("Versione 9.1.0 disponibile").is_empty());
        // By itself it asks nothing.
        checked(&mut ui, false, Some(found(false)));
        assert_eq!(ui.app.modal, None);
        ui.click_on("Versione 9.1.0 disponibile");
        ui.shot("update-page");
        ui.click_on("Apri la pagina");
        let opened = crate::preview::OPENED.take();
        assert!(opened[0].ends_with("/releases/tag/v9.1.0"), "{opened:?}");
        assert_eq!(ui.app.modal, None);

        checked(&mut ui, false, Some(found(true)));
        ui.click_on("Aggiorna alla 9.1.0");
        ui.shot("update-ready");
        ui.key(Named::Escape, Modifiers::empty());
        assert_eq!(ui.app.modal, None);
        assert!(!ui.app.updates.busy);

        ui.app.updates.mode = UpdateMode::Off;
        ui.frame();
        assert!(ui.find_all("Aggiorna alla 9.1.0").is_empty());
    }

    #[test]
    fn asking_by_hand_always_answers() {
        let dir = TempDir::new("update-hand");
        let mut ui = Ui::new(Workspace::new(&dir.0));
        checked(&mut ui, true, None);
        let notice = ui.app.notice.clone().unwrap();
        assert!(notice.contains("è la versione più recente"), "{notice}");
        ui.send(Message::Update(Msg::Checked {
            by_hand: true,
            result: Err("niente rete".to_owned()),
        }));
        assert!(ui.app.notice.as_ref().unwrap().contains("niente rete"));
        checked(&mut ui, true, Some(found(true)));
        assert!(matches!(ui.app.modal, Some(Modal::Update { .. })));
    }

    /// Without a session on disk the text not saved would be lost: the
    /// windows of the tests have none.
    #[test]
    fn it_does_not_restart_if_something_would_be_lost() {
        let dir = TempDir::new("update-lost");
        let mut ui = Ui::new(Workspace::new(&dir.0));
        checked(&mut ui, true, Some(found(true)));
        ui.click_on("Aggiorna");
        assert!(matches!(ui.app.modal, Some(Modal::Error { .. })));
        assert!(!ui.app.updates.busy && !ui.app.quitting);
    }

    #[test]
    fn only_the_installed_program_updates_itself() {
        let dir = TempDir::new("update-mark");
        assert!(!is_marked(&dir.0));
        dir.write(MARK, &format!("{}\r\n", dir.0.display()));
        assert!(is_marked(&dir.0));
        // The folder was copied somewhere else.
        std::fs::create_dir(dir.0.join("copia")).unwrap();
        dir.write(&format!("copia/{MARK}"), &dir.0.display().to_string());
        assert!(!is_marked(&dir.0.join("copia")));
    }

    #[cfg(windows)]
    #[test]
    fn the_installer_is_seen_while_it_works() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = TempDir::new("update-lock");
        assert!(!is_installing(&dir.0));
        let file = dir.write(INSTALLING, "");
        assert!(!is_installing(&dir.0));
        let mut options = OpenOptions::new();
        let held = options.write(true).share_mode(0).open(file).unwrap();
        assert!(is_installing(&dir.0));
        drop(held);
        assert!(!is_installing(&dir.0));
    }
}
