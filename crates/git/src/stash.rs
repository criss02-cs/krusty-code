//! Le modifiche messe da parte (`git stash`), con il programma `git`.

use std::ffi::OsStr;
use std::path::Path;

use crate::remote::{ok, run, turn};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stash {
    /// The commit that keeps the changes: its place in the list may change.
    id: String,
    pub message: String,
    /// As git says it ("2 hours ago" has no translation): a date.
    pub date: String,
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
        return Err("Non c'è niente da mettere da parte".to_owned());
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
        "--date=format:%d/%m/%Y %H:%M",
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
    let _turn = turn();
    let all = stashes(folder, path)?;
    let at = all.iter().position(|s| s.id == stash.id);
    let at = at.ok_or("Queste modifiche non sono più tra quelle messe da parte")?;
    let name = format!("stash@{{{at}}}");
    ok(
        "git stash",
        run(folder, &["stash", "pop", "-q", &name], path)?,
    )
    .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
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
        unstash(&dir, &all[1], None).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "b\n");
        assert!(dir.join("nuovo").is_file());
        // No longer there; and one that does not fit stays.
        assert!(unstash(&dir, &all[1], None).is_err());
        assert!(unstash(&dir, &all[0], None).is_err());
        assert_eq!(stashes(&dir, None).unwrap(), all[..1]);
    }
}
