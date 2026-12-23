//! Branch: eliminare, rinominare e cambiare. Per il cambio, l'elenco nell'omnibar (un click sul branch nella
//! barra del titolo, o "Git: cambia branch"), poi `git switch` in un thread.
//! I file cambiati sul disco arrivano dal watcher: le tab si ricaricano, e
//! un documento con modifiche non salvate va in conflitto come sempre.

use editor_git::{Branches, Head, Switch};
use iced::Task;

use super::{Choice, Msg, Op, background};
use crate::modal::Modal;
use crate::omnibar::{Item, Target};
use crate::{App, Message};

/// What the list of the branches is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Switch,
    Delete,
}

impl App {
    /// Reads the branches; the list opens when they arrive.
    pub(crate) fn open_branches(&mut self, purpose: Purpose) -> Task<Message> {
        let Some(root) = self.ws.root().map(ToOwned::to_owned) else {
            return self.no_folder();
        };
        background(
            move || Branches::read(&root),
            move |result| Msg::Branches(purpose, result.map(Box::new)),
        )
    }

    pub(super) fn branches_read(
        &mut self,
        purpose: Purpose,
        result: Option<Box<Result<Option<Branches>, String>>>,
    ) -> Task<Message> {
        let branches = match result.map(|r| *r) {
            Some(Ok(Some(branches))) => branches,
            Some(Ok(None)) => {
                self.notice = Some(t!("The folder is not in a git repository").to_owned());
                return Task::none();
            }
            Some(Err(e)) => {
                self.show_modal(Modal::Error {
                    title: t!("Cannot read the branches").to_owned(),
                    details: e,
                });
                return Task::none();
            }
            None => return Task::none(),
        };
        if purpose == Purpose::Delete {
            return self.open_branches_to_delete(branches);
        }
        let current = branches.current.clone();
        let mut items = Vec::new();
        // The current one first: choosing it does nothing.
        if let Some(name) = &current {
            items.push(Item {
                title: name.clone(),
                detail: t!("current").to_owned(),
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
                detail: t!("remote").to_owned(),
                target: Target::Branch(Some(Switch::Track(name))),
            });
        }
        self.open_branch_list(items)
    }

    /// Not the one in use: git would refuse.
    fn open_branches_to_delete(&mut self, branches: Branches) -> Task<Message> {
        let mut local = branches.local;
        local.retain(|name| Some(name) != branches.current.as_ref());
        if local.is_empty() {
            self.notice = Some(t!("There are no other local branches to delete").to_owned());
            return Task::none();
        }
        let items = local.into_iter().map(|name| Item {
            title: name.clone(),
            detail: String::new(),
            target: Target::Git(Box::new(Choice::DeleteBranch(name))),
        });
        self.open_locations(t!("Local branch to delete…").to_owned(), items.collect())
    }

    /// The name of the branch in use, to be changed.
    pub(crate) fn start_branch_rename(&mut self) -> Task<Message> {
        let head = self.git.snapshot.as_ref().and_then(|s| s.head.as_ref());
        let Some(Head::Branch(name)) = head else {
            self.notice = Some(t!("No current branch to rename").to_owned());
            return Task::none();
        };
        let name = name.clone();
        self.open_branch_name(name)
    }

    pub(super) fn rename_branch(&mut self, from: String, to: String) -> Task<Message> {
        self.git_task(
            Op::Branch,
            move |root, path| {
                editor_git::rename_branch(root, &from, &to, path)?;
                Ok(tf!("Branch “{from}” renamed to “{to}”", from, to))
            },
            |result| Msg::Done(Op::Branch, result),
        )
    }

    /// Without `force`, a refusal of git becomes a question.
    pub(crate) fn delete_branch(&mut self, name: String, force: bool) -> Task<Message> {
        let branch = name.clone();
        self.git_task(
            Op::Branch,
            move |root, path| {
                let id = editor_git::delete_branch(root, &name, force, path)?;
                Ok(tf!("Branch “{name}” deleted (it was at {id})", name, id))
            },
            move |result| Msg::BranchDeleted(branch.clone(), force, result),
        )
    }

    pub(super) fn branch_deleted(
        &mut self,
        name: String,
        force: bool,
        result: Option<Result<String, String>>,
    ) {
        match result {
            Some(Err(details)) if !force => {
                self.git.busy = None;
                self.show_modal(Modal::ForceDeleteBranch { name, details });
            }
            result => self.git_done(Op::Branch, result),
        }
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
                    editor_git::stash(root, &tf!("Before switching to {name}", name), path)?;
                }
                if let Err(e) = editor_git::switch(root, &to, path) {
                    if aside && let Some(last) = editor_git::stashes(root, path)?.first() {
                        editor_git::unstash(root, last, path)?;
                    }
                    return Err(e);
                }
                Ok(if aside {
                    tf!("Branch: {name} (your changes are stashed)", name)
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
