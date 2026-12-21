//! Cambio di branch: l'elenco nell'omnibar (un click sul branch nella
//! barra del titolo, o "Git: cambia branch"), poi `git switch` in un thread.
//! I file cambiati sul disco arrivano dal watcher: le tab si ricaricano, e
//! un documento con modifiche non salvate va in conflitto come sempre.

use editor_git::{Branches, Switch};
use iced::Task;

use super::{Msg, Op, background};
use crate::modal::Modal;
use crate::omnibar::{Item, Target};
use crate::{App, Message};

impl App {
    /// Reads the branches; the list opens when they arrive.
    pub(crate) fn open_branches(&mut self) -> Task<Message> {
        let Some(root) = self.ws.root().map(ToOwned::to_owned) else {
            return self.no_folder();
        };
        background(
            move || Branches::read(&root),
            |result| Msg::Branches(result.map(Box::new)),
        )
    }

    pub(super) fn branches_read(
        &mut self,
        result: Option<Box<Result<Option<Branches>, String>>>,
    ) -> Task<Message> {
        let branches = match result.map(|r| *r) {
            Some(Ok(Some(branches))) => branches,
            Some(Ok(None)) => {
                self.notice = Some("La cartella non è in un repository git".to_owned());
                return Task::none();
            }
            Some(Err(e)) => {
                self.show_modal(Modal::Error {
                    title: "Impossibile leggere i branch".to_owned(),
                    details: e,
                });
                return Task::none();
            }
            None => return Task::none(),
        };
        let current = branches.current.clone();
        let mut items = Vec::new();
        // The current one first: choosing it does nothing.
        if let Some(name) = &current {
            items.push(Item {
                title: name.clone(),
                detail: "attuale".to_owned(),
                target: Target::Branch(None),
            });
        }
        for name in branches.local {
            if Some(&name) != current.as_ref() {
                items.push(Item {
                    title: name.clone(),
                    detail: String::new(),
                    target: Target::Branch(Some(Switch::To(name))),
                });
            }
        }
        for name in branches.remote {
            items.push(Item {
                title: name.clone(),
                detail: "remoto".to_owned(),
                target: Target::Branch(Some(Switch::Track(name))),
            });
        }
        self.open_branch_list(items)
    }

    /// Another branch: first a question, if there are documents not saved.
    pub(crate) fn switch_branch(&mut self, to: Switch) -> Task<Message> {
        let count = self.unsaved_in_folder().len();
        // A new one starts from here: no file changes.
        if count > 0 && !matches!(to, Switch::New(_)) {
            self.show_modal(Modal::SwitchUnsaved { to, count });
            return Task::none();
        }
        self.switch_now(to, false)
    }

    pub(crate) fn save_and_switch(&mut self, to: Switch) -> Task<Message> {
        let ids = self.unsaved_in_folder();
        let saves: Vec<_> = ids.into_iter().map(|id| self.save_now(id, false)).collect();
        let saves = Task::batch(saves);
        // One was not saved: a modal says why.
        if !self.unsaved_in_folder().is_empty() {
            return saves;
        }
        Task::batch([saves, self.switch_now(to, false)])
    }

    /// Runs `git switch`; the files follow through the watcher. `aside`:
    /// puts aside the changes first.
    pub(crate) fn switch_now(&mut self, to: Switch, aside: bool) -> Task<Message> {
        let target = to.clone();
        self.git_task(
            Op::Switch,
            move |root, path| {
                let name = match &to {
                    Switch::To(name) | Switch::New(name) => name.as_str(),
                    Switch::Track(name) => name.split_once('/').map_or(name.as_str(), |(_, b)| b),
                };
                if aside {
                    editor_git::stash(root, &format!("Prima del cambio su {name}"), path)?;
                }
                if let Err(e) = editor_git::switch(root, &to, path) {
                    if aside && let Some(last) = editor_git::stashes(root, path)?.first() {
                        editor_git::unstash(root, last, path)?;
                    }
                    return Err(e);
                }
                Ok(if aside {
                    format!("Branch: {name} (le modifiche sono da parte)")
                } else {
                    format!("Branch: {name}")
                })
            },
            move |result| Msg::Switched(target.clone(), aside, result),
        )
    }

    pub(super) fn switched(
        &mut self,
        to: Switch,
        aside: bool,
        result: Option<Result<String, String>>,
    ) {
        match result {
            // With nothing changed, putting aside would not help.
            Some(Err(details))
                if !aside && !matches!(to, Switch::New(_)) && self.git.change_count() > 0 =>
            {
                self.git.busy = None;
                self.show_modal(Modal::SwitchBlocked { to, details });
            }
            result => self.git_done(Op::Switch, result),
        }
    }
}
