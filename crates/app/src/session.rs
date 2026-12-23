//! La sessione della cartella aperta: dopo ogni messaggio un'istantanea va al
//! thread che la scrive (crate `session`); all'avvio si torna dov'eravamo,
//! con i testi non salvati. Per questo uscire non chiede niente.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use editor_core::workspace::PaneTabs;
use editor_core::{DocId, Document, PaneId, Range, Selection, Workspace};
use editor_session::{Backup, Doc, Layout, Loaded, Pane, Saver, Snapshot, Store, Tab, Text, Undo};
use iced::widget::pane_grid::{Axis, Configuration};

use crate::modal::{Choice, Modal};
use crate::{App, background, crash, file_tree};

/// Where the views are scrolled to: the first line (with its fraction) and
/// the pixels on the left. The editors, which own their scroll, write it at
/// each frame and read it when they show a document for the first time.
#[derive(Debug, Default)]
pub struct Scrolls(RefCell<HashMap<(PaneId, DocId), (f32, f32)>>);

impl Scrolls {
    pub fn get(&self, pane: PaneId, doc: DocId) -> Option<(f32, f32)> {
        self.0.borrow().get(&(pane, doc)).copied()
    }

    pub fn set(&self, pane: PaneId, doc: DocId, scroll: (f32, f32)) {
        self.0.borrow_mut().insert((pane, doc), scroll);
    }

    fn retain(&self, ws: &Workspace) {
        self.0
            .borrow_mut()
            .retain(|(pane, doc), _| ws.tabs(*pane).contains(doc));
    }
}

/// The text of the undo kept for each document, in bytes.
const MAX_UNDO: usize = 4 << 20;

#[derive(Default)]
pub struct Session {
    /// Holds the sessions and what is set aside. None: nothing is written
    /// (the tests, or no folder for the data).
    base: Option<PathBuf>,
    saver: Option<Saver>,
    /// What the saver has, to send only what changes.
    last: Option<Snapshot>,
    /// After a crash, until the user has answered.
    pending: Option<Box<(Store, Loaded)>>,
    pub scrolls: Scrolls,
}

impl App {
    /// Goes back to the last session of the folder, and from now on saves
    /// it. After a crash, asks first.
    pub(crate) fn start_session(&mut self, base: PathBuf) {
        let opened = Store::open(&base.join("sessions"), self.ws.root());
        self.session.base = Some(base);
        match opened {
            Ok((store, loaded)) => match &loaded.crash {
                Some(crash) if !loaded.is_empty() => {
                    self.show_modal(Modal::Restore {
                        unsaved: loaded.unsaved(),
                        report: crash.report.clone(),
                        copied: None,
                    });
                    self.session.pending = Some(Box::new((store, loaded)));
                }
                _ => self.resume(store, loaded),
            },
            Err(e) => self.no_backups(&e),
        }
    }

    fn no_backups(&mut self, e: &std::io::Error) {
        self.notice = Some(format!(
            "Le modifiche non salvate non avranno una copia di sicurezza: {e}"
        ));
    }

    fn resume(&mut self, store: Store, loaded: Loaded) {
        self.restore(&store, loaded, false);
        self.save_session_to(store);
    }

    fn save_session_to(&mut self, store: Store) {
        let on_error = |e| background::report(format!("Copie di sicurezza non scritte: {e}"));
        match Saver::start(store, on_error) {
            Ok(saver) => {
                crash::protect(&saver);
                self.session.saver = Some(saver);
            }
            Err(e) => self.no_backups(&e),
        }
        self.session.last = None;
    }

    /// The answer to [`Modal::Restore`].
    pub(crate) fn restore_choice(&mut self, choice: Choice) {
        let Some(pending) = self.session.pending.take() else {
            return;
        };
        let (mut store, mut loaded) = *pending;
        if choice == Choice::Discard
            && let Some(base) = &self.session.base
        {
            match store.set_aside(&base.join("aside")) {
                Ok(dir) => {
                    self.notice = Some(format!("La sessione di prima è in {}", dir.display()));
                    loaded = Loaded::default();
                }
                // Starting afresh would overwrite it.
                Err(e) => self.show_modal(Modal::Error {
                    title: "Impossibile mettere da parte la sessione".to_owned(),
                    details: format!("{e}. È stata ripristinata."),
                }),
            }
        }
        self.resume(store, loaded);
    }

    /// Another folder: its session replaces an untouched window, otherwise
    /// the open tabs stay and only its unsaved documents join them.
    pub(crate) fn session_folder_changed(&mut self) {
        let Some(base) = &self.session.base else {
            return;
        };
        match Store::open(&base.join("sessions"), self.ws.root()) {
            Ok((store, loaded)) => {
                let keep = self.ws.len() > 1 || !self.ws.active_doc().is_pristine();
                self.restore(&store, loaded, keep);
                match &self.session.saver {
                    Some(saver) => {
                        saver.switch(store);
                        self.session.last = None;
                    }
                    None => self.save_session_to(store),
                }
            }
            // The session goes on in the folder before.
            Err(e) => self.no_backups(&e),
        }
    }

    /// After every message.
    pub(crate) fn sync_session(&mut self) {
        let Some(saver) = &self.session.saver else {
            return;
        };
        self.session.scrolls.retain(&self.ws);
        let snapshot = self.snapshot();
        if self.session.last.as_ref() != Some(&snapshot) {
            saver.save(snapshot.clone());
            self.session.last = Some(snapshot);
        }
    }

    /// Writes everything now. False: it is not safe to quit without asking.
    pub(crate) fn flush_session(&mut self) -> bool {
        self.sync_session();
        match self.session.saver.as_ref().map(|s| s.finish(self.undo())) {
            Some(Ok(())) => true,
            Some(Err(e)) => {
                self.notice = Some(format!("Copie di sicurezza non scritte: {e}"));
                false
            }
            None => false,
        }
    }

    fn undo(&self) -> Vec<Undo> {
        let docs = self.ws.ids().filter_map(|id| self.ws.get(id));
        let undo = docs.filter_map(|doc| {
            let history = doc.saved_undo(MAX_UNDO)?;
            Some(Undo {
                path: doc.buffer().path().map(Path::to_path_buf),
                hash: doc.text_hash(),
                history,
            })
        });
        undo.collect()
    }

    /// Gives the undo back to the documents whose text is still the same.
    fn restore_undo(&mut self, mut undo: Vec<Undo>) {
        let ids: Vec<DocId> = self.ws.ids().collect();
        for id in ids {
            let Some(doc) = self.ws.get_mut(id) else {
                continue;
            };
            let path = doc.buffer().path();
            if !undo.iter().any(|u| u.path.as_deref() == path) {
                continue;
            }
            let hash = doc.text_hash();
            let same = |u: &Undo| u.path.as_deref() == path && u.hash == hash;
            if let Some(i) = undo.iter().position(same) {
                doc.restore_undo(undo.swap_remove(i).history);
            }
        }
    }

    fn snapshot(&self) -> Snapshot {
        let ids: Vec<DocId> = self.ws.ids().collect();
        let mut docs = Vec::with_capacity(ids.len());
        let mut texts = Vec::with_capacity(ids.len());
        for &id in &ids {
            let doc = self.ws.get(id);
            let unsaved = doc.filter(|d| d.needs_saving());
            docs.push(Doc {
                // JSON has no other paths.
                path: doc
                    .and_then(|d| d.buffer().path())
                    .filter(|p| p.to_str().is_some())
                    .map(Path::to_path_buf),
                backup: unsaved.map(|d| {
                    Backup::new(
                        d.buffer().line_ending(),
                        d.buffer().encoding(),
                        d.buffer().disk_hash(),
                    )
                }),
            });
            texts.push(unsaved.map(|d| Text {
                key: (id.into(), d.revision()),
                rope: d.rope().clone(),
            }));
        }
        let layout = self.panes.layout(&|pane| self.pane_session(pane, &ids));
        let mut session = editor_session::Session::new(docs, layout);
        let order = self.panes.order();
        session.focused = order.iter().position(|p| *p == self.ws.pane()).unwrap_or(0);
        session.sidebar = editor_session::Sidebar {
            visible: self.sidebar.visible,
            width: self.sidebar.width,
            view: self.sidebar.mode.id().to_owned(),
            outline_height: self.outline.height,
            files_height: self.git.files_height,
        };
        session.terminal = self.terminals.session();
        session.breakpoints = self.saved_breakpoints();
        Snapshot { session, texts }
    }

    fn pane_session(&self, pane: PaneId, ids: &[DocId]) -> Pane {
        let tabs = self.ws.tabs(pane);
        let active = self.ws.active_in(pane);
        let saved = tabs.iter().filter_map(|id| {
            let doc = ids.iter().position(|d| d == id)?;
            let selection = self.ws.get(*id)?.selection(pane);
            Some(Tab {
                doc,
                ranges: selection
                    .ranges()
                    .iter()
                    .map(|r| (r.anchor, r.head))
                    .collect(),
                primary: selection.primary_index(),
                scroll: self.session.scrolls.get(pane, *id).unwrap_or_default(),
            })
        });
        Pane {
            tabs: saved.collect(),
            active: tabs.iter().position(|id| Some(*id) == active).unwrap_or(0),
        }
    }

    /// Opens what `loaded` holds. With `keep` the open tabs stay, and of the
    /// session come only the documents not saved.
    fn restore(&mut self, store: &Store, mut loaded: Loaded, keep: bool) {
        // Those of the folder before are in its session.
        let session = loaded.session.as_mut();
        let breakpoints = session.map(|s| std::mem::take(&mut s.breakpoints));
        self.restore_breakpoints(breakpoints.unwrap_or_default());
        if loaded.is_empty() {
            return;
        }
        // If the next lines crash, the next start asks. Not worth a failure.
        let _ = store.restoring();
        // The file of the command line, which stays in front.
        let requested = self.ws.active_doc().buffer().path().map(Path::to_path_buf);
        let mut problems = Vec::new();
        let mut unsaved: Vec<(Doc, String)> = Vec::new();
        match loaded.session {
            Some(session) if keep => {
                let copies = session.docs.into_iter().zip(loaded.texts);
                unsaved.extend(copies.filter_map(|(doc, text)| Some((doc, text?))));
            }
            Some(session) => self.restore_session(session, loaded.texts, &mut problems),
            None => {}
        }
        unsaved.extend(loaded.orphans);
        for (doc, text) in unsaved {
            let mut document = recovered(&doc, &text);
            // Already open, with another text: this one is kept next to it.
            if let Some(path) = &doc.path
                && self.ws.find_path(path).is_some()
            {
                problems.push(format!(
                    "{}: un'altra versione non salvata è in una tab senza nome",
                    path.display()
                ));
                document = recovered(&Doc { path: None, ..doc }, &text);
            }
            self.ws.add_background(document);
        }
        // The tabs that stayed have their own.
        if !keep {
            self.restore_undo(loaded.undo);
        }
        if let Some(path) = requested.filter(|_| !keep)
            && let Err(e) = self.ws.open(&path)
        {
            problems.push(format!("{}: {e}", path.display()));
        }
        // Changed by others meanwhile: the usual question. A file that never
        // existed is not a deleted one.
        let check: Vec<PathBuf> = self
            .ws
            .ids()
            .filter_map(|id| self.ws.get(id))
            .filter(|d| d.is_modified())
            .filter_map(|d| {
                let path = d.buffer().path()?;
                (d.buffer().disk_hash().is_some() || path.exists()).then(|| path.to_path_buf())
            })
            .collect();
        self.check_docs(&check);
        if !problems.is_empty() {
            self.show_modal(Modal::Info {
                title: "Sessione ripristinata in parte".to_owned(),
                details: problems.join("\n"),
            });
        }
    }

    fn restore_session(
        &mut self,
        session: editor_session::Session,
        texts: Vec<Option<String>>,
        problems: &mut Vec<String>,
    ) {
        let mut docs = Vec::new();
        // From the session's documents to those that could be opened.
        let mut opened = Vec::new();
        for (doc, text) in session.docs.iter().zip(texts) {
            opened.push(reopen(doc, text.as_deref(), problems).map(|d| {
                docs.push(d);
                docs.len() - 1
            }));
        }
        let saved = session.layout.panes();
        let tabs_of = |pane: &Pane| -> Vec<(usize, Tab)> {
            let index = |t: &Tab| opened.get(t.doc).copied().flatten();
            let tabs = pane.tabs.iter();
            tabs.filter_map(|t| Some((index(t)?, t.clone()))).collect()
        };
        let panes = saved.iter().map(|pane| {
            let tabs = tabs_of(pane);
            let active = pane.tabs.get(pane.active).map(|t| t.doc);
            PaneTabs {
                active: tabs
                    .iter()
                    .position(|(_, t)| Some(t.doc) == active)
                    .unwrap_or(0),
                tabs: tabs.iter().map(|(doc, t)| (*doc, selection(t))).collect(),
            }
        });
        let panes = self.ws.restore(docs, panes.collect(), session.focused);
        for (pane, id) in saved.iter().zip(&panes) {
            let Some(id) = *id else { continue };
            for ((_, tab), doc) in tabs_of(pane).iter().zip(self.ws.tabs(id)) {
                self.session.scrolls.set(id, *doc, tab.scroll);
            }
        }
        if let Some(grid) = configuration(&session.layout, &mut panes.into_iter()) {
            self.panes = crate::panes::Panes::with_layout(grid);
        }
        self.sidebar.visible = session.sidebar.visible;
        self.sidebar.width = file_tree::clamp_width(session.sidebar.width);
        self.outline.height = session.sidebar.outline_height;
        self.git.files_height = session.sidebar.files_height;
        if let Some(mode) = file_tree::Mode::by_id(&session.sidebar.view) {
            self.sidebar.mode = mode;
        }
        self.terminals.restore(&session.terminal);
        if let Some(path) = self.ws.active_doc().buffer().path() {
            self.sidebar.tree.reveal(path);
        }
    }
}

/// None: nothing to open, the file is gone (or it was an empty buffer).
fn reopen(doc: &Doc, text: Option<&str>, problems: &mut Vec<String>) -> Option<Document> {
    if let Some(text) = text {
        return Some(recovered(doc, text));
    }
    let name = doc.path.as_ref().map_or_else(
        || "un documento senza nome".to_owned(),
        |p| p.display().to_string(),
    );
    if doc.backup.is_some() {
        problems.push(format!(
            "{name}: la copia delle modifiche non si può leggere"
        ));
    }
    let path = doc.path.as_ref().filter(|p| p.is_file())?;
    Document::open(path)
        .inspect_err(|e| problems.push(format!("{name}: {e}")))
        .ok()
}

fn recovered(doc: &Doc, text: &str) -> Document {
    let backup = doc.backup.as_ref();
    Document::recovered(
        doc.path.clone(),
        text,
        backup.map(Backup::line_ending).unwrap_or_default(),
        backup.map(Backup::encoding).unwrap_or_default(),
        backup.and_then(|b| b.disk),
    )
}

fn selection(tab: &Tab) -> Selection {
    let ranges = tab.ranges.iter().map(|&(a, h)| Range::new(a, h)).collect();
    Selection::new(ranges, tab.primary)
}

/// The grid for `layout`, without the panes that have no tab any more.
/// `panes`: the new ones, in order.
fn configuration(
    layout: &Layout,
    panes: &mut impl Iterator<Item = Option<PaneId>>,
) -> Option<Configuration<PaneId>> {
    match layout {
        Layout::Pane(_) => panes.next().flatten().map(Configuration::Pane),
        Layout::Split {
            side_by_side,
            ratio,
            a,
            b,
        } => {
            let (a, b) = (configuration(a, panes), configuration(b, panes));
            let (Some(a), Some(b)) = (&a, &b) else {
                return a.or(b);
            };
            Some(Configuration::Split {
                axis: if *side_by_side {
                    Axis::Vertical
                } else {
                    Axis::Horizontal
                },
                ratio: ratio.clamp(0.05, 0.95),
                a: Box::new(a.clone()),
                b: Box::new(b.clone()),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use iced::keyboard::{Modifiers, key::Named};

    use super::*;
    use crate::ui_test::{MOD, TempDir, Ui};
    use crate::{Axis, Message};

    /// A start of the editor on `root`, with `file` on the command line.
    fn start(dir: &TempDir, root: &Path, file: Option<&Path>) -> Ui {
        let mut ws = Workspace::new(root);
        if let Some(file) = file {
            ws.open(file).unwrap();
        }
        let mut ui = Ui::new(ws);
        ui.app.start_session(dir.0.join("base"));
        // The app gets its first message at once (`Started`).
        ui.send(Message::Fs(Vec::new()));
        ui.frame();
        ui
    }

    /// Cmd+Q, then the end of the process (which releases the session).
    fn quit(mut ui: Ui, dir: &TempDir) {
        ui.send(Message::CloseWindow);
        assert!(ui.app.quitting && ui.app.modal.is_none());
        stop(ui, dir);
    }

    /// The end of the process, whatever was going on.
    fn stop(ui: Ui, dir: &TempDir) {
        drop(ui);
        // The thread ends by itself; its locks say when.
        let free = || {
            let sessions = std::fs::read_dir(dir.0.join("base/sessions")).unwrap();
            sessions.flatten().all(|e| {
                let lock = std::fs::File::open(e.path().join("lock")).unwrap();
                lock.try_lock().is_ok()
            })
        };
        let start = std::time::Instant::now();
        while !free() {
            assert!(start.elapsed().as_secs() < 10, "la sessione resta occupata");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn project(name: &str) -> (TempDir, PathBuf) {
        let dir = TempDir::new(name);
        let root = dir.0.join("progetto");
        std::fs::create_dir(&root).unwrap();
        (dir, root)
    }

    fn text(ui: &Ui) -> String {
        ui.app.doc().rope().to_string()
    }

    /// The texts of every tab, pane by pane.
    fn tabs(ui: &Ui) -> Vec<Vec<String>> {
        let ws = &ui.app.ws;
        let text = |id: &DocId| ws.get(*id).unwrap().rope().to_string();
        let order = ui.app.panes.order();
        let panes = order.iter();
        panes
            .map(|p| ws.tabs(*p).iter().map(text).collect())
            .collect()
    }

    #[test]
    fn the_encoding_comes_back_and_can_change() {
        let (dir, root) = project("session-encoding");
        let path = dir.write("progetto/a.txt", "");
        std::fs::write(&path, b"\xe8\n").unwrap();
        let mut ui = start(&dir, &root, Some(&path));
        ui.type_text("à");
        quit(ui, &dir);
        let mut ui = start(&dir, &root, None);
        assert_eq!(text(&ui), "àè\n");
        ui.chord("s", MOD);
        assert_eq!(std::fs::read(&path).unwrap(), b"\xe0\xe8\n");
        // Not in Windows-1252: an error, then converted.
        ui.type_text("😀");
        ui.chord("s", MOD);
        assert!(matches!(&ui.app.modal, Some(Modal::Error { details, .. })
            if details.contains("converti in UTF-8")));
        assert_eq!(std::fs::read(&path).unwrap(), b"\xe0\xe8\n");
        ui.key(Named::Escape, Modifiers::empty());
        let convert = crate::commands::Cmd::FileToUtf8;
        ui.send(Message::Status(crate::status_bar::Msg::Run(convert)));
        ui.chord("s", MOD);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "à😀è\n");
        assert!(!ui.app.doc().is_modified());
    }

    #[test]
    fn everything_comes_back_after_quitting() {
        let (dir, root) = project("session-all");
        let lines: String = (0..300).map(|i| format!("riga {i}\n")).collect();
        let long = dir.write("progetto/a.txt", &lines);
        let crlf = dir.write("progetto/b.txt", "uno\r\ndue\r\n");
        let mut ui = start(&dir, &root, Some(&long));
        ui.move_to(600.0, 300.0);
        ui.wheel(-20.0);
        ui.send(Message::OpenPicked(Some(crlf.clone())));
        ui.type_text("x");
        let task = ui.app.split(Axis::Horizontal);
        drop(task);
        ui.frame();
        ui.chord("n", MOD);
        ui.type_text("mai salvato è");
        ui.app.sidebar.width = 300.0;
        ui.app.outline.height = Some(150.0);
        ui.app.git.files_height = Some(90.0);
        ui.app.sidebar.mode = file_tree::Mode::Git;
        let before = tabs(&ui);
        assert_eq!(before.len(), 2);
        quit(ui, &dir);
        // Nothing was written to the files.
        assert_eq!(std::fs::read_to_string(&crlf).unwrap(), "uno\r\ndue\r\n");

        let mut ui = start(&dir, &root, None);
        assert_eq!(tabs(&ui), before);
        assert_eq!(text(&ui), "mai salvato è");
        assert_eq!(ui.app.primary().head, 13);
        assert!(ui.app.doc().is_modified());
        assert_eq!(ui.app.sidebar.width, 300.0);
        assert_eq!(ui.app.outline.height, Some(150.0));
        assert_eq!(ui.app.git.files_height, Some(90.0));
        assert_eq!(ui.app.sidebar.mode, file_tree::Mode::Git);
        assert!(matches!(
            ui.app.snapshot().session.layout,
            Layout::Split {
                side_by_side: false,
                ..
            }
        ));
        // The scroll, also of a tab that was not in front.
        let panes = ui.app.panes.order();
        let id = ui.app.ws.find_path(&long).unwrap();
        ui.app.ws.focus_pane(panes[0]);
        ui.app.ws.activate(id);
        ui.frame();
        let (line, _) = ui.app.session.scrolls.get(panes[0], id).unwrap();
        assert!((line - 60.0).abs() < 0.01, "{line}");
        // Saving keeps the line endings, and then there is nothing to copy.
        let id = ui.app.ws.find_path(&crlf).unwrap();
        ui.app.ws.activate(id);
        ui.chord("s", MOD);
        assert_eq!(std::fs::read_to_string(&crlf).unwrap(), "xuno\r\ndue\r\n");
        assert_eq!(ui.app.snapshot().texts.iter().flatten().count(), 1);
    }

    #[test]
    fn the_undo_comes_back() {
        let (dir, root) = project("session-undo");
        let file = root.join("a.txt");
        std::fs::write(&file, "uno\n").unwrap();
        let mut ui = start(&dir, &root, Some(&file));
        ui.type_text("x");
        ui.chord("s", MOD);
        ui.type_text("y");
        assert_eq!(text(&ui), "xyuno\n");
        quit(ui, &dir);
        let mut ui = start(&dir, &root, None);
        assert_eq!(text(&ui), "xyuno\n");
        ui.chord("z", MOD);
        assert!(!ui.app.doc().is_modified());
        ui.chord("z", MOD);
        assert_eq!(text(&ui), "uno\n");
        assert!(ui.app.doc().is_modified());
        ui.chord("z", MOD | Modifiers::SHIFT);
        ui.chord("s", MOD);
        quit(ui, &dir);
        // Another text: the undo is not for it.
        std::fs::write(&file, "altro\n").unwrap();
        let mut ui = start(&dir, &root, None);
        ui.chord("z", MOD);
        assert_eq!(text(&ui), "altro\n");
    }

    #[test]
    fn a_file_changed_meanwhile_is_a_conflict() {
        let (dir, root) = project("session-conflict");
        let path = dir.write("progetto/a.txt", "base\n");
        let mut ui = start(&dir, &root, Some(&path));
        ui.type_text("x");
        quit(ui, &dir);
        std::fs::write(&path, "altri\n").unwrap();
        let mut ui = start(&dir, &root, None);
        assert!(matches!(ui.app.modal, Some(Modal::DiskConflict { .. })));
        ui.key(Named::Escape, Modifiers::empty());
        assert_eq!(text(&ui), "xbase\n");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "altri\n");
    }

    #[test]
    fn the_file_asked_for_is_in_front_and_the_rest_is_there() {
        let (dir, root) = project("session-arg");
        let a = dir.write("progetto/a.txt", "a\n");
        let b = dir.write("progetto/b.txt", "b\n");
        let mut ui = start(&dir, &root, Some(&a));
        ui.type_text("x");
        quit(ui, &dir);
        let ui = start(&dir, &root, Some(&b));
        assert_eq!(tabs(&ui), [["xa\n", "b\n"]]);
        assert_eq!(text(&ui), "b\n");
        // Files deleted meanwhile do not come back, their changes do.
        quit(ui, &dir);
        std::fs::remove_file(&a).unwrap();
        std::fs::remove_file(&b).unwrap();
        let ui = start(&dir, &root, None);
        assert_eq!(tabs(&ui), [["xa\n"]]);
        assert!(ui.app.doc().needs_saving());
    }

    #[test]
    fn after_a_crash_it_asks() {
        let (dir, root) = project("session-crash");
        let report = dir.write("rapporto.txt", "x");
        let mut ui = start(&dir, &root, None);
        // The empty buffer is hidden until asked for (see `welcome.rs`).
        ui.chord("n", crate::ui_test::MOD);
        ui.type_text("testo");
        // What the panic hook does.
        let saver = ui.app.session.saver.clone().unwrap();
        saver.crashed(&report).unwrap();
        drop(saver);
        stop(ui, &dir);

        let mut ui = start(&dir, &root, None);
        let asked = Some(Modal::Restore {
            unsaved: 1,
            report: Some(report),
            copied: None,
        });
        assert_eq!(ui.app.modal, asked);
        ui.shot("restore");
        // Reporting it is not an answer. The clipboard is the user's.
        ui.app.clipboard = None;
        ui.click_on("Segnala…");
        ui.shot("restore-report");
        let opened = crate::preview::OPENED.take();
        assert!(opened[0].contains("/issues/new?"), "{opened:?}");
        assert!(matches!(
            ui.app.modal,
            Some(Modal::Restore {
                copied: Some(false),
                ..
            })
        ));
        // Until the answer nothing is written over it.
        assert!(ui.app.session.saver.is_none());
        stop(ui, &dir);
        let mut ui = start(&dir, &root, None);
        assert_eq!(ui.app.modal, asked);
        ui.key(Named::Enter, Modifiers::empty());
        assert_eq!(text(&ui), "testo");
        quit(ui, &dir);

        // Put aside: an empty window, and the text is still on disk.
        let ui = start(&dir, &root, None);
        assert_eq!(text(&ui), "testo");
        ui.app
            .session
            .saver
            .clone()
            .unwrap()
            .crashed(&root)
            .unwrap();
        stop(ui, &dir);
        let mut ui = start(&dir, &root, None);
        ui.send(Message::Modal(Choice::Discard));
        assert!(ui.app.doc().is_pristine());
        let aside = std::fs::read_dir(dir.0.join("base/aside")).unwrap();
        let aside = aside.flatten().next().unwrap().path();
        let copies = std::fs::read_dir(aside).unwrap().flatten();
        let mut copies = copies.filter_map(|e| std::fs::read_to_string(e.path()).ok());
        assert!(copies.any(|t| t == "testo"));
        quit(ui, &dir);
        assert!(start(&dir, &root, None).app.modal.is_none());
    }

    #[test]
    fn opening_a_folder_takes_the_documents_along() {
        let (dir, root) = project("session-folder");
        let other = dir.0.join("altro");
        std::fs::create_dir(&other).unwrap();
        let mut ui = start(&dir, &other, None);
        ui.chord("n", crate::ui_test::MOD);
        ui.type_text("di altro");
        quit(ui, &dir);

        let mut ui = start(&dir, &root, None);
        ui.chord("n", crate::ui_test::MOD);
        ui.type_text("di progetto");
        // The same folder: nothing happens.
        ui.send(Message::FolderPicked(Some(root.clone())));
        assert_eq!(tabs(&ui), [["di progetto"]]);
        ui.send(Message::FolderPicked(Some(other.clone())));
        assert_eq!(tabs(&ui), [["di progetto", "di altro"]]);
        quit(ui, &dir);
        // Each text in one place only.
        assert_eq!(tabs(&start(&dir, &root, None)), [[""]]);
        let mut ui = start(&dir, &other, None);
        assert_eq!(tabs(&ui), [["di progetto", "di altro"]]);
        // From an untouched window, the whole session.
        quit(ui, &dir);
        ui = start(&dir, &root, None);
        ui.send(Message::FolderPicked(Some(other)));
        assert_eq!(tabs(&ui), [["di progetto", "di altro"]]);
    }

    #[test]
    fn without_copies_quitting_asks() {
        let (dir, root) = project("session-full");
        let mut ui = start(&dir, &root, None);
        ui.chord("n", crate::ui_test::MOD);
        ui.type_text("x");
        // The session cannot be written: a folder is in its place.
        let sessions = dir.0.join("base/sessions");
        let session = std::fs::read_dir(sessions).unwrap().flatten().next();
        std::fs::create_dir(session.unwrap().path().join("session.json")).unwrap();
        ui.send(Message::CloseWindow);
        assert!(!ui.app.quitting);
        assert!(matches!(ui.app.modal, Some(Modal::ConfirmClose { .. })));
        assert!(ui.app.notice.is_some());
    }

    #[test]
    fn an_update_closes_the_window_and_keeps_its_text() {
        let dir = TempDir::new("session-update");
        let file = dir.write("progetto/a.txt", "uno\n");
        let root = file.parent().unwrap().to_path_buf();
        let mut ui = start(&dir, &root, Some(&file));
        ui.type_text("non salvato ");
        let ask = |ui: &mut Ui, now| {
            let (request, answer) = crate::single::close_request(now);
            ui.send(Message::HandedOver(request));
            answer.try_recv().unwrap()
        };
        // A question waits: not now.
        ui.app.show_modal(Modal::Error {
            title: "x".into(),
            details: "y".into(),
        });
        assert!(!ask(&mut ui, false) && !ask(&mut ui, true));
        assert!(!ui.app.quitting);
        ui.key(Named::Enter, Modifiers::empty());
        assert!(ask(&mut ui, false) && !ui.app.quitting);
        assert!(ask(&mut ui, true) && ui.app.quitting);
        stop(ui, &dir);
        let ui = start(&dir, &root, None);
        assert_eq!(text(&ui), "non salvato uno\n");
        quit(ui, &dir);
    }
}
