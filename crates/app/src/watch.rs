//! File watcher nell'app: eventi del disco → albero, tab (ricarica,
//! conflitto, file eliminati), configurazione e temi, server LSP.

use std::collections::BTreeSet;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use editor_core::{DiskChange, DocId};
use editor_lsp::lsp_types::FileChangeType;
use editor_project::watcher::{FileWatcher, FsEvent, Watcher};
use iced::Subscription;
use iced::futures::Stream;
use iced::futures::StreamExt;
use iced::futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};

use crate::modal::Modal;
use crate::{App, Message, background};

type Receiver = Arc<Mutex<Option<UnboundedReceiver<Vec<FsEvent>>>>>;

/// The receiving end, taken by the subscription once.
#[derive(Clone)]
struct Events(Receiver);

impl Hash for Events {
    fn hash<H: Hasher>(&self, state: &mut H) {
        // One subscription for the whole life of the app.
        "fs-events".hash(state);
    }
}

pub struct Watch {
    /// Filled by the thread that starts the watcher. A new start replaces
    /// the slot: a watcher that arrives late for the old one is dropped.
    watcher: Arc<Mutex<Option<Watcher>>>,
    sender: UnboundedSender<Vec<FsEvent>>,
    events: Events,
    /// Whether the global configuration folder is watched (it may not
    /// exist yet).
    global: bool,
    /// The open files outside the root, and what watches them.
    outside: BTreeSet<PathBuf>,
    outside_watcher: Option<FileWatcher>,
    /// Documents changed on disk and here, waiting for the modal.
    pub conflicts: Vec<DocId>,
}

impl Default for Watch {
    fn default() -> Self {
        let (sender, receiver) = unbounded();
        Self {
            watcher: Arc::default(),
            sender,
            events: Events(Arc::new(Mutex::new(Some(receiver)))),
            global: false,
            outside: BTreeSet::new(),
            outside_watcher: None,
            conflicts: Vec::new(),
        }
    }
}

impl Watch {
    pub fn subscription(&self) -> Subscription<Message> {
        Subscription::run_with(self.events.clone(), stream)
    }
}

fn stream(events: &Events) -> impl Stream<Item = Message> + use<> {
    let receiver = events.0.lock().ok().and_then(|mut r| r.take());
    iced::futures::stream::unfold(receiver, |receiver| async move {
        let mut receiver = receiver?;
        let events = receiver.next().await?;
        Some((Message::Fs(events), Some(receiver)))
    })
}

fn is_inside(event: &FsEvent, dir: &Path) -> bool {
    match event {
        FsEvent::Created(p) | FsEvent::Changed(p) | FsEvent::Removed(p) => p.starts_with(dir),
        FsEvent::Renamed(from, to) => from.starts_with(dir) && to.starts_with(dir),
        FsEvent::Git | FsEvent::Rescan => false,
    }
}

impl App {
    /// Watches the root and the global configuration (again: after
    /// "open folder", or once the configuration folder exists).
    pub(crate) fn start_watcher(&mut self) {
        let global = editor_config::global_dir();
        let extra: Vec<PathBuf> = global.iter().filter(|d| d.is_dir()).cloned().collect();
        let sender = self.watch.sender.clone();
        // The old one stops first (dropped).
        self.watch.watcher = Arc::default();
        self.watch.global = !extra.is_empty();
        let slot = Arc::downgrade(&self.watch.watcher);
        let root = self.ws.root().map(Path::to_path_buf);
        // On macOS inside the configuration folder: we write there all the time
        // (and npm writes thousands of files while installing a server).
        let ours = [
            editor_config::backup_dir(),
            editor_config::log_dir(),
            editor_config::servers_dir(),
            editor_config::instances_dir(),
            editor_config::updates_dir(),
        ];
        // Starting reads the whole root: seconds or minutes if it is huge.
        background::start("watcher", move || {
            let git_dirs = root.as_deref().map(editor_git::git_dirs);
            let git_dirs = git_dirs.unwrap_or_default();
            let watcher = Watcher::new(root.as_deref(), &extra, &git_dirs, move |mut events| {
                events.retain(|e| !ours.iter().flatten().any(|dir| is_inside(e, dir)));
                if !events.is_empty() {
                    let _ = sender.unbounded_send(events);
                }
            });
            match watcher {
                Ok(w) => {
                    if let Some(slot) = slot.upgrade()
                        && let Ok(mut slot) = slot.lock()
                    {
                        *slot = Some(w);
                    }
                }
                Err(e) => background::report(tf!(
                    "Changes made by other programs will not be seen: {e}",
                    e
                )),
            }
        });
    }

    /// After each message: the open files the watcher of the root does not
    /// see are watched one by one.
    pub(crate) fn sync_watched_files(&mut self) {
        let root = self.ws.root();
        let paths = self
            .ws
            .ids()
            .filter_map(|id| self.ws.get(id)?.buffer().path());
        let outside: BTreeSet<PathBuf> = paths
            .filter(|p| !root.is_some_and(|root| p.starts_with(root)))
            .map(Path::to_path_buf)
            .collect();
        if outside == self.watch.outside {
            return;
        }
        self.watch.outside.clone_from(&outside);
        if self.watch.outside_watcher.is_none() {
            let sender = self.watch.sender.clone();
            match FileWatcher::new(move |events| {
                let _ = sender.unbounded_send(events);
            }) {
                Ok(watcher) => self.watch.outside_watcher = Some(watcher),
                Err(e) => {
                    self.notice = Some(tf!(
                        "Changes to files outside the folder will not be seen: {e}",
                        e
                    ));
                    return;
                }
            }
        }
        if let Some(watcher) = &mut self.watch.outside_watcher {
            watcher.set(outside);
        }
    }

    /// The configuration folder was just created: watch it too.
    pub(crate) fn watch_global_dir(&mut self) {
        if !self.watch.global {
            self.start_watcher();
        }
    }

    pub(crate) fn fs_events(&mut self, events: Vec<FsEvent>) {
        let mut config = false;
        let mut lsp: Vec<(PathBuf, FileChangeType)> = Vec::new();
        let mut check: Vec<PathBuf> = Vec::new();
        let mut rescan = false;
        // Any file may have another status now.
        self.git.files_changed();
        for event in events {
            match event {
                FsEvent::Created(path) => {
                    self.refresh_parent(&path);
                    lsp.push((path.clone(), FileChangeType::CREATED));
                    check.push(path);
                }
                FsEvent::Changed(path) => {
                    // Folders "change" when what is inside does.
                    if path.is_dir() {
                        continue;
                    }
                    lsp.push((path.clone(), FileChangeType::CHANGED));
                    check.push(path);
                }
                FsEvent::Removed(path) => {
                    self.refresh_parent(&path);
                    lsp.push((path.clone(), FileChangeType::DELETED));
                    check.push(path);
                }
                FsEvent::Renamed(from, to) => {
                    if to.is_dir() {
                        self.sidebar.tree.renamed(&from, &to);
                    } else {
                        self.refresh_parent(&from);
                        self.refresh_parent(&to);
                    }
                    // Open documents follow the file (already done if the
                    // rename was ours).
                    self.ws.rename_path(&from, &to);
                    self.debug.breakpoints.renamed(&from, &to);
                    lsp.push((from.clone(), FileChangeType::DELETED));
                    lsp.push((to.clone(), FileChangeType::CREATED));
                    check.push(to);
                }
                FsEvent::Git => self.git.commits_changed(),
                FsEvent::Rescan => rescan = true,
            }
        }
        config |= rescan || check.iter().any(|p| self.is_config_path(p));
        if rescan {
            self.git.commits_changed();
            self.sidebar.tree.refresh_all();
            check = self
                .ws
                .ids()
                .filter_map(|id| self.ws.get(id)?.buffer().path().map(Path::to_path_buf))
                .collect();
        }
        // Not for what happens only in `.git`.
        if rescan || !check.is_empty() {
            self.project_search.files_changed();
        }
        self.check_docs(&check);
        if let Some(manager) = self.lsp.manager() {
            manager.did_change_watched_files(&lsp);
        }
        if config {
            self.load_settings();
        }
    }

    fn refresh_parent(&mut self, path: &Path) {
        if path.file_name().is_some_and(|n| n == ".gitignore") {
            // It counts in the folders below too.
            self.sidebar.tree.refresh_all();
        } else if let Some(parent) = path.parent() {
            self.sidebar.tree.refresh(parent);
        }
    }

    fn is_config_path(&self, path: &Path) -> bool {
        let project = self.ws.root().map(editor_config::project_file);
        project.is_some_and(|p| path == p)
            || editor_config::global_file().is_some_and(|g| path == g)
            || editor_config::theme::user_dir().is_some_and(|d| path.starts_with(d))
    }

    /// The open documents at these paths (or inside these folders) compare
    /// themselves with the disk.
    pub(crate) fn check_docs(&mut self, paths: &[PathBuf]) {
        let ids: Vec<DocId> = self
            .ws
            .ids()
            .filter(|&id| {
                self.ws
                    .get(id)
                    .and_then(|d| d.buffer().path())
                    .is_some_and(|p| paths.iter().any(|changed| p.starts_with(changed)))
            })
            .collect();
        for id in ids {
            let Some(doc) = self.ws.get_mut(id) else {
                continue;
            };
            match doc.check_disk(Instant::now()) {
                Ok(DiskChange::Conflict(_)) => {
                    self.watch.conflicts.retain(|c| *c != id);
                    self.watch.conflicts.push(id);
                }
                Ok(DiskChange::Unchanged | DiskChange::Reloaded | DiskChange::Deleted) => {}
                Err(e) => {
                    let name = doc.buffer().display_name();
                    self.notice =
                        Some(tf!("{name} changed but cannot be read again: {e}", name, e));
                }
            }
        }
    }

    /// After each message: the next conflict, when nothing else is open.
    pub(crate) fn show_conflict(&mut self) {
        if self.modal.is_some() || self.dialogs > 0 || self.closing.is_some() {
            return;
        }
        while !self.watch.conflicts.is_empty() {
            let id = self.watch.conflicts.remove(0);
            // Looked at again: it may have been saved or reloaded meanwhile.
            if let Some(doc) = self.ws.get_mut(id)
                && let Ok(DiskChange::Conflict(hash)) = doc.check_disk(Instant::now())
            {
                let name = doc.buffer().display_name();
                self.show_modal(Modal::DiskConflict { id, name, hash });
                return;
            }
        }
    }

    /// The answer to the conflict modal.
    pub(crate) fn resolve_conflict(&mut self, id: DocId, hash: u64, reload: bool) {
        self.watch.conflicts.retain(|c| *c != id);
        let Some(doc) = self.ws.get_mut(id) else {
            return;
        };
        if !reload {
            doc.keep_mine(hash);
        } else if let Err(e) = doc.reload_from_disk(Instant::now()) {
            self.show_modal(Modal::Error {
                title: t!("Cannot reload the file").to_owned(),
                details: e.to_string(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use editor_core::Workspace;

    use super::*;
    use crate::ui_test::{TempDir, Ui};

    #[test]
    fn a_file_outside_the_folder_is_reloaded() {
        let dir = TempDir::new("watch-outside");
        let root = dir.0.join("progetto");
        std::fs::create_dir(&root).unwrap();
        let outside = dir.write("fuori.txt", "uno\n");
        let mut ws = Workspace::new(&root);
        ws.open(&outside).unwrap();
        let mut ui = Ui::new(ws);
        ui.send(Message::Fs(Vec::new()));
        let events = ui.app.watch.events.0.lock().unwrap().take();
        let mut events = events.unwrap();
        std::thread::sleep(Duration::from_millis(300));
        dir.write("fuori.txt", "due\n");
        let start = Instant::now();
        while ui.app.doc().rope() != "due\n" {
            assert!(start.elapsed().as_secs() < 10);
            if let Ok(batch) = events.try_recv() {
                ui.send(Message::Fs(batch));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        // Closed, it is no longer watched.
        let (pane, id) = (ui.app.ws.pane(), ui.app.ws.active_id());
        ui.app.ws.close_tab(pane, id);
        ui.send(Message::Fs(Vec::new()));
        assert!(ui.app.watch.outside.is_empty());
    }
}
