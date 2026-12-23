//! Le modifiche messe da parte (`git stash`), con il programma `git`.

use std::ffi::OsStr;
use std::path::Path;

use crate::remote::{ok, run, turn};
use crate::{CommitFiles, Oid};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stash {
    /// The commit that keeps the changes: its place in the list may change.
    id: String,
    pub message: String,
    /// As git says it ("2 hours ago" has no translation): a date.
    pub date: String,
}

impl Stash {
    pub fn commit(&self) -> Option<Oid> {
        gix::ObjectId::from_hex(self.id.as_bytes()).ok().map(Oid)
    }
}

/// Puts aside every change of the repository, new files too.
pub fn stash(folder: &Path, message: &str, path: Option<&OsStr>) -> Result<(), String> {
    let _turn = turn();
    let before = top(folder, path)?;
    let mut args = vec!["stash", "push", "--include-untracked"];
    if !message.trim().is_empty() {
        args.extend(["-m", message]);
    }
    ok("git stash", run(folder, &args, path)?)?;
    // With nothing to put aside git is content too.
    if top(folder, path)? == before {
        return Err(t!("There is nothing to stash").to_owned());
    }
    Ok(())
}

fn top(folder: &Path, path: Option<&OsStr>) -> Result<Option<String>, String> {
    let args = ["rev-parse", "--verify", "--quiet", "refs/stash"];
    let out = run(folder, &args, path)?;
    let id = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    Ok(out.status.success().then_some(id))
}

/// The most recent first.
pub fn stashes(folder: &Path, path: Option<&OsStr>) -> Result<Vec<Stash>, String> {
    let args = [
        "stash",
        "list",
        &format!("--date=format:{}", crate::log::date()),
        "--format=%H%x00%gs%x00%cd",
    ];
    let out = ok("git stash", run(folder, &args, path)?)?;
    let stash = |line: &str| {
        let mut parts = line.split('\0').map(str::to_owned);
        Some(Stash {
            id: parts.next()?,
            message: parts.next()?,
            date: parts.next()?,
        })
    };
    Ok(out.lines().filter_map(stash).collect())
}

/// Puts the changes back and forgets them. If they do not fit (conflicts)
/// git says so, and keeps them aside.
pub fn unstash(folder: &Path, stash: &Stash, path: Option<&OsStr>) -> Result<(), String> {
    on(folder, stash, "pop", path)
}

/// Forgets the changes without putting them back.
pub fn drop_stash(folder: &Path, stash: &Stash, path: Option<&OsStr>) -> Result<(), String> {
    on(folder, stash, "drop", path)
}

fn on(folder: &Path, stash: &Stash, what: &str, path: Option<&OsStr>) -> Result<(), String> {
    let _turn = turn();
    let all = stashes(folder, path)?;
    let at = all.iter().position(|s| s.id == stash.id);
    let at = at.ok_or(t!("These changes are no longer among the stashed ones"))?;
    let name = format!("stash@{{{at}}}");
    ok(
        "git stash",
        run(folder, &["stash", what, "-q", &name], path)?,
    )
    .map(drop)
}

/// The files changed, against the commit they were put aside on; the new
/// ones that git did not know are in a commit of their own.
pub fn stash_files(folder: &Path, stash: &Stash) -> Result<CommitFiles, String> {
    let id = stash.commit().ok_or(t!("Invalid id"))?;
    let mut files = CommitFiles::read(folder, id)?;
    if let Some(untracked) = third_parent(folder, id) {
        files
            .files
            .extend(CommitFiles::read(folder, untracked)?.files);
        files.files.sort_by(|a, b| a.path.cmp(&b.path));
    }
    Ok(files)
}

fn third_parent(folder: &Path, id: Oid) -> Option<Oid> {
    let repo = crate::discover(folder)?;
    let commit = repo.find_commit(id.0).ok()?;
    let parent = commit.parent_ids().nth(2)?;
    Some(Oid(parent.detach()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Status;
    use crate::remote::tests::{git, repo, temp};

    #[test]
    fn changes_are_put_aside_and_back() {
        let tmp = temp("stash");
        let dir = tmp.0.join("repo");
        repo(&dir);
        let file = dir.join("a.txt");
        std::fs::write(&file, "a\n").unwrap();
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", "x"]);
        assert_eq!(stashes(&dir, None), Ok(Vec::new()));
        assert!(stash(&dir, "", None).is_err(), "nothing to put aside");
        std::fs::write(&file, "b\n").unwrap();
        std::fs::write(dir.join("nuovo"), "n\n").unwrap();
        stash(&dir, "prima", None).unwrap();
        assert_eq!(git(&dir, &["status", "--porcelain"]), "");
        std::fs::write(&file, "c\n").unwrap();
        stash(&dir, "", None).unwrap();
        let all = stashes(&dir, None).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[1].message, "On main: prima");
        assert_eq!(all[1].date.len(), 16, "{}", all[1].date);
        let files = stash_files(&dir, &all[1]).unwrap().files;
        let seen: Vec<_> = files
            .iter()
            .map(|f| (f.path.file_name().unwrap().to_str().unwrap(), f.status))
            .collect();
        let expected = [("a.txt", Status::Modified), ("nuovo", Status::New)];
        assert_eq!(seen, expected);
        assert_eq!(files[0].texts(&dir), Some(("a\n".into(), "b\n".into())));
        unstash(&dir, &all[1], None).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "b\n");
        assert!(dir.join("nuovo").is_file());
        // No longer there; and one that does not fit stays.
        assert!(unstash(&dir, &all[1], None).is_err());
        assert!(unstash(&dir, &all[0], None).is_err());
        assert_eq!(stashes(&dir, None).unwrap(), all[..1]);
        drop_stash(&dir, &all[0], None).unwrap();
        assert_eq!(stashes(&dir, None), Ok(Vec::new()));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "b\n");
    }
}
