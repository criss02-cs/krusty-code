//! I branch del repository (letti con gix) e il cambio di branch, che è
//! l'unica scrittura: la fa il programma `git` (`git switch`), che rifiuta
//! se si perderebbero modifiche.

use std::ffi::OsStr;
use std::path::Path;

use crate::discover;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Branches {
    /// The branch in use (None when detached).
    pub current: Option<String>,
    /// Local branches, the most recent commit first.
    pub local: Vec<String>,
    /// Remote branches (`origin/x`) without a local one of the same name.
    pub remote: Vec<String>,
}

impl Branches {
    /// None without a repository.
    pub fn read(folder: &Path) -> Result<Option<Self>, String> {
        let Some(repo) = discover(folder) else {
            return Ok(None);
        };
        read(&repo).map(Some).map_err(|e| e.to_string())
    }
}

fn read(repo: &gix::Repository) -> gix::Result<Branches> {
    let current = repo.head_name()?.map(|n| n.shorten().to_string());
    let time = |reference: &mut gix::Reference<'_>| {
        reference
            .peel_to_commit()
            .ok()
            .and_then(|c| c.time().ok())
            .map_or(0, |t| t.seconds)
    };
    let platform = repo.references()?;
    let mut local = Vec::new();
    for mut reference in platform.local_branches()?.filter_map(Result::ok) {
        let name = reference.name().shorten().to_string();
        local.push((time(&mut reference), name));
    }
    local.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let local: Vec<String> = local.into_iter().map(|(_, name)| name).collect();
    let mut remote = Vec::new();
    for reference in platform.remote_branches()?.filter_map(Result::ok) {
        let name = reference.name().shorten().to_string();
        let Some((_, branch)) = name.split_once('/') else {
            continue;
        };
        // `origin/HEAD` points at another; a local one already follows it.
        if branch == "HEAD" || local.iter().any(|l| l == branch) {
            continue;
        }
        remote.push(name);
    }
    remote.sort();
    Ok(Branches {
        current,
        local,
        remote,
    })
}

/// Where to go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Switch {
    /// A local branch.
    To(String),
    /// A remote branch (`origin/x`): a local `x` that follows it.
    Track(String),
    /// A new branch from the current commit.
    New(String),
}

/// Runs `git switch` in `folder`; the error is what git wrote. `path`: the
/// `PATH` to find git with (an app opened from the Finder has a short one).
pub fn switch(folder: &Path, to: &Switch, path: Option<&OsStr>) -> Result<(), String> {
    let _turn = crate::remote::turn();
    let (args, name): (&[&str], &str) = match to {
        Switch::To(name) => (&["switch"], name),
        Switch::Track(name) => (&["switch", "--track"], name),
        Switch::New(name) => (&["switch", "-c"], name),
    };
    // Never an option.
    if name.is_empty() || name.starts_with('-') {
        return Err(format!("Nome di branch non valido: «{name}»"));
    }
    let mut args = args.to_vec();
    args.push(name);
    crate::remote::ok("git switch", crate::remote::run(folder, &args, path)?).map(drop)
}

/// Deletes a local branch and gives the id of its last commit, to be able to
/// go back to it. Without `force` git refuses if its commits would be lost.
pub fn delete_branch(
    folder: &Path,
    name: &str,
    force: bool,
    path: Option<&OsStr>,
) -> Result<String, String> {
    let _turn = crate::remote::turn();
    let run = |args: &[&str]| crate::remote::run(folder, args, path);
    let full = format!("refs/heads/{name}");
    let id = run(&["rev-parse", "--short", "--verify", &full])?;
    let id = crate::remote::ok("git rev-parse", id)?;
    let how = if force { "-D" } else { "-d" };
    crate::remote::ok("git branch", run(&["branch", how, "--", name])?)?;
    Ok(id.trim().to_owned())
}

/// Only here: on the remote it keeps its name.
pub fn rename_branch(
    folder: &Path,
    from: &str,
    to: &str,
    path: Option<&OsStr>,
) -> Result<(), String> {
    let _turn = crate::remote::turn();
    let args = ["branch", "-m", "--", from, to];
    crate::remote::ok("git branch", crate::remote::run(folder, &args, path)?).map(drop)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::process::Command;

    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(status.status.success(), "{status:?}");
    }

    #[test]
    fn branches_are_listed_and_switched() {
        let dir = std::env::temp_dir().join(format!("krusty-branch-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-q"]);
        fs::write(dir.join("a.txt"), "uno\n").unwrap();
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-q", "-m", "primo"]);
        git(&dir, &["branch", "altro"]);
        // Remote branches: refs under refs/remotes of a configured remote.
        git(
            &dir,
            &["remote", "add", "origin", "https://example.invalid/r.git"],
        );
        git(&dir, &["update-ref", "refs/remotes/origin/lontano", "HEAD"]);
        git(&dir, &["update-ref", "refs/remotes/origin/altro", "HEAD"]);

        let b = Branches::read(&dir).unwrap().unwrap();
        assert_eq!(b.current.as_deref(), Some("main"));
        let mut local = b.local.clone();
        local.sort();
        assert_eq!(local, ["altro", "main"]);
        // `origin/altro` has a local one already.
        assert_eq!(b.remote, ["origin/lontano"]);

        switch(&dir, &Switch::To("altro".into()), None).unwrap();
        let current = |dir| Branches::read(dir).unwrap().unwrap().current;
        assert_eq!(current(&dir).as_deref(), Some("altro"));
        switch(&dir, &Switch::New("nuovo".into()), None).unwrap();
        assert_eq!(current(&dir).as_deref(), Some("nuovo"));
        switch(&dir, &Switch::Track("origin/lontano".into()), None).unwrap();
        assert_eq!(current(&dir).as_deref(), Some("lontano"));

        // Git refuses: the error is git's.
        let err = switch(&dir, &Switch::To("inesistente".into()), None).unwrap_err();
        assert!(!err.is_empty());
        assert!(switch(&dir, &Switch::New("-x".into()), None).is_err());

        // On `lontano`: a branch with a commit of its own is not lost by chance.
        switch(&dir, &Switch::To("nuovo".into()), None).unwrap();
        fs::write(dir.join("a.txt"), "due\n").unwrap();
        git(&dir, &["commit", "-q", "-am", "secondo"]);
        rename_branch(&dir, "nuovo", "rinominato", None).unwrap();
        assert_eq!(current(&dir).as_deref(), Some("rinominato"));
        assert!(rename_branch(&dir, "rinominato", "main", None).is_err());
        assert!(delete_branch(&dir, "rinominato", true, None).is_err());
        switch(&dir, &Switch::To("main".into()), None).unwrap();
        assert!(delete_branch(&dir, "rinominato", false, None).is_err());
        let id = delete_branch(&dir, "rinominato", true, None).unwrap();
        git(&dir, &["cat-file", "-e", &id]);
        delete_branch(&dir, "altro", false, None).unwrap();
        let b = Branches::read(&dir).unwrap().unwrap();
        let mut local = b.local.clone();
        local.sort();
        assert_eq!(local, ["lontano", "main"]);
        fs::remove_dir_all(&dir).unwrap();
    }
}
