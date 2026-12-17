//! Cambio di branch: l'elenco nell'omnibar (un click sul branch nella
//! barra del titolo, o "Git: cambia branch"), poi `git switch` in un thread.
//! I file cambiati sul disco arrivano dal watcher: le tab si ricaricano, e
//! un documento con modifiche non salvate va in conflitto come sempre.

use std::ffi::OsString;

use editor_git::{Branches, Switch};
use iced::Task;

use super::{Msg, background};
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

    /// Runs `git switch`; the files follow through the watcher.
    pub(crate) fn switch_branch(&mut self, to: Switch) -> Task<Message> {
        let Some(root) = self.ws.root().map(ToOwned::to_owned) else {
            return Task::none();
        };
        let path = self
            .lsp
            .manager()
            .and_then(|m| m.path())
            .map(OsString::from);
        background(
            move || {
                editor_git::switch(&root, &to, path.as_deref())?;
                Ok(match to {
                    Switch::To(name) | Switch::New(name) => name,
                    Switch::Track(name) => name
                        .split_once('/')
                        .map_or(name.clone(), |(_, b)| b.to_owned()),
                })
            },
            Msg::Switched,
        )
    }

    pub(super) fn switched(&mut self, result: Option<Result<String, String>>) {
        match result {
            Some(Ok(name)) => {
                self.notice = Some(format!("Branch: {name}"));
                self.git.commits_changed();
            }
            Some(Err(details)) => self.show_modal(Modal::Error {
                title: "Impossibile cambiare branch".to_owned(),
                details,
            }),
            None => {}
        }
    }
}
