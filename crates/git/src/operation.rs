//! Un'operazione di git ferma a metà, di solito per un conflitto: merge,
//! rebase, cherry-pick o revert. Continuarla o interromperla, con `git`.

use std::ffi::OsStr;
use std::path::Path;

use gix::state::InProgress;

use crate::remote::{ok, run, turn};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

/// How far [`proceed`] went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Proceeded {
    Done,
    /// It stopped again (a rebase has many commits).
    Stopped,
}

impl Operation {
    /// As git calls it, and the user too.
    pub fn name(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Rebase => "rebase",
            Self::CherryPick => "cherry-pick",
            Self::Revert => "revert",
        }
    }

    pub(crate) fn of(repo: &gix::Repository) -> Option<Self> {
        match repo.state()? {
            InProgress::Merge => Some(Self::Merge),
            InProgress::Rebase | InProgress::RebaseInteractive => Some(Self::Rebase),
            InProgress::CherryPick | InProgress::CherryPickSequence => Some(Self::CherryPick),
            InProgress::Revert | InProgress::RevertSequence => Some(Self::Revert),
            InProgress::ApplyMailbox | InProgress::ApplyMailboxRebase | InProgress::Bisect => None,
        }
    }

    fn in_progress(folder: &Path) -> Option<Self> {
        Self::of(&crate::discover(folder)?)
    }
}

fn has_conflicts(folder: &Path, path: Option<&OsStr>) -> Result<bool, String> {
    let args = ["diff", "--name-only", "--diff-filter=U"];
    let files = ok("git diff", run(folder, &args, path)?)?;
    Ok(!files.trim().is_empty())
}

/// Goes on with what is staged and the message git prepared.
pub fn proceed(
    folder: &Path,
    operation: Operation,
    path: Option<&OsStr>,
) -> Result<Proceeded, String> {
    let _turn = turn();
    if has_conflicts(folder, path)? {
        return Err(t!("There are still files in conflict").to_owned());
    }
    let out = run(folder, &[operation.name(), "--continue"], path)?;
    let went = ok(&format!("git {} --continue", operation.name()), out);
    // For git the next conflict is a failure.
    if went.is_err() && !has_conflicts(folder, path)? {
        return went.map(|_| Proceeded::Stopped);
    }
    Ok(match Operation::in_progress(folder) {
        Some(_) => Proceeded::Stopped,
        None => Proceeded::Done,
    })
}

/// Everything back as before it started.
pub fn abort(folder: &Path, operation: Operation, path: Option<&OsStr>) -> Result<(), String> {
    let _turn = turn();
    let out = run(folder, &[operation.name(), "--abort"], path)?;
    ok(&format!("git {} --abort", operation.name()), out).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Snapshot;
    use crate::remote::tests::{git, repo, temp};

    /// `altro` and `main` change the same line, `altro` in two commits.
    fn diverged(dir: &Path) {
        repo(dir);
        let commit = |text: &str| {
            std::fs::write(dir.join("f.txt"), text).unwrap();
            git(dir, &["add", "-A"]);
            git(dir, &["commit", "-q", "-m", text.trim()]);
        };
        commit("base\n");
        git(dir, &["checkout", "-q", "-b", "altro"]);
        commit("altro 1\n");
        commit("altro 2\n");
        git(dir, &["checkout", "-q", "main"]);
        commit("mio\n");
    }

    fn resolve(dir: &Path, text: &str) {
        std::fs::write(dir.join("f.txt"), text).unwrap();
        git(dir, &["add", "-A"]);
    }

    fn operation(dir: &Path) -> Option<Operation> {
        Snapshot::read(dir, &[]).unwrap().unwrap().operation
    }

    #[test]
    fn a_merge_goes_on_or_back() {
        let temp = temp("operation-merge");
        let dir = temp.0.clone();
        diverged(&dir);
        assert_eq!(operation(&dir), None);
        assert!(
            !run(&dir, &["merge", "altro"], None)
                .unwrap()
                .status
                .success()
        );
        assert_eq!(operation(&dir), Some(Operation::Merge));
        assert!(proceed(&dir, Operation::Merge, None).is_err());
        abort(&dir, Operation::Merge, None).unwrap();
        assert_eq!(operation(&dir), None);
        let text = std::fs::read_to_string(dir.join("f.txt")).unwrap();
        assert_eq!(text, "mio\n");

        run(&dir, &["merge", "altro"], None).unwrap();
        resolve(&dir, "tutti e due\n");
        let went = proceed(&dir, Operation::Merge, None);
        assert_eq!(went, Ok(Proceeded::Done));
        assert_eq!(operation(&dir), None);
        git(&dir, &["rev-parse", "--verify", "-q", "HEAD^2"]);
    }

    #[test]
    fn a_rebase_stops_at_each_conflict() {
        let temp = temp("operation-rebase");
        let dir = temp.0.clone();
        diverged(&dir);
        git(&dir, &["checkout", "-q", "altro"]);
        run(&dir, &["rebase", "main"], None).unwrap();
        assert_eq!(operation(&dir), Some(Operation::Rebase));
        resolve(&dir, "primo\n");
        let went = proceed(&dir, Operation::Rebase, None);
        assert_eq!(went, Ok(Proceeded::Stopped));
        assert_eq!(operation(&dir), Some(Operation::Rebase));
        resolve(&dir, "secondo\n");
        let went = proceed(&dir, Operation::Rebase, None);
        assert_eq!(went, Ok(Proceeded::Done));
        assert_eq!(operation(&dir), None);
    }
}
