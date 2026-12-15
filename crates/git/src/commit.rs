//! Cosa ha cambiato un commit, rispetto al suo (primo) genitore.

use std::path::{Path, PathBuf};

use gix::object::tree::diff::ChangeDetached as Change;

use crate::{Names, Oid, Status, discover, text};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitFile {
    pub path: PathBuf,
    /// Its old path, if it was renamed.
    pub from: Option<PathBuf>,
    pub status: Status,
    old: Option<Oid>,
    new: Option<Oid>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommitFiles {
    /// None for the first commit: every file is new.
    pub parent: Option<Oid>,
    /// By path.
    pub files: Vec<CommitFile>,
}

impl CommitFiles {
    pub fn read(folder: &Path, commit: Oid) -> Result<Self, String> {
        let repo = discover(folder).ok_or("nessun repository")?;
        let names = Names::new(&repo, folder).ok_or("nessuna cartella di lavoro")?;
        read(&repo, &names, commit).map_err(|e| e.to_string())
    }
}

fn read(repo: &gix::Repository, names: &Names, commit: Oid) -> gix::Result<CommitFiles> {
    let commit = repo.find_commit(commit.0)?;
    let tree = commit.tree()?;
    // Missing at the end of a shallow clone.
    let parent = commit.parent_ids().next();
    let parent = parent.and_then(|id| repo.find_commit(id).ok());
    let parent_tree = parent.as_ref().map(gix::Commit::tree).transpose()?;
    let mut files = Vec::new();
    for change in repo.diff_tree_to_tree(parent_tree.as_ref(), &tree, None)? {
        let (location, from, mode, status, old, new) = match change {
            Change::Addition {
                location,
                entry_mode,
                id,
                ..
            } => (location, None, entry_mode, Status::New, None, Some(id)),
            Change::Deletion {
                location,
                entry_mode,
                id,
                ..
            } => (location, None, entry_mode, Status::Deleted, Some(id), None),
            Change::Modification {
                location,
                entry_mode,
                previous_id,
                id,
                ..
            } => {
                let (old, new) = (Some(previous_id), Some(id));
                (location, None, entry_mode, Status::Modified, old, new)
            }
            Change::Rewrite {
                source_location,
                location,
                entry_mode,
                source_id,
                id,
                ..
            } => {
                let (old, new) = (Some(source_id), Some(id));
                let from = Some(source_location);
                (location, from, entry_mode, Status::Modified, old, new)
            }
        };
        if mode.is_tree() {
            continue;
        }
        let Some(path) = names.path(location.as_ref()) else {
            continue;
        };
        files.push(CommitFile {
            path,
            from: from.and_then(|from| names.path(from.as_ref())),
            status,
            old: old.map(Oid),
            new: new.map(Oid),
        });
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(CommitFiles {
        parent: parent.map(|p| Oid(p.id)),
        files,
    })
}

impl CommitFile {
    /// The text before and after the commit, empty where the file was not
    /// there. None: not a text (see [`crate::base`]).
    pub fn texts(&self, folder: &Path) -> Option<(String, String)> {
        let repo = discover(folder)?;
        let read = |id: Option<Oid>| match id {
            Some(Oid(id)) => text(&repo, id),
            None => Some(String::new()),
        };
        Some((read(self.old)?, read(self.new)?))
    }
}
