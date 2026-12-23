//! Commit, push e pull: come `git switch`, li fa il programma `git`, che
//! conosce configurazione, hook, credenziali e messaggi d'errore.

use std::ffi::OsStr;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// One command at a time on the index: with two git refuses the second. To
/// be held while they run.
pub(crate) fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How a commit went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Committed {
    /// Short id of the new commit.
    pub id: String,
    /// Nothing was staged: every change went in (`git add -A`).
    pub all: bool,
}

/// Commits what is staged or, with nothing staged, every change (new files
/// too), as VS Code does. `amend`: the last commit is replaced, with what is
/// staged added to it (and nothing else: it may be only for the message).
/// `path`: the PATH of the login shell, if known.
pub fn commit(
    folder: &Path,
    message: &str,
    amend: bool,
    path: Option<&OsStr>,
) -> Result<Committed, String> {
    if message.trim().is_empty() {
        return Err(t!("The commit message is empty").to_owned());
    }
    let _turn = turn();
    // 1: something is staged; 0: nothing.
    let staged = run(folder, &["diff", "--cached", "--quiet"], path)?;
    let all = match staged.status.code() {
        Some(0) => !amend,
        Some(1) => false,
        _ => return Err(failure("git diff", &staged)),
    };
    if all {
        ok("git add", run(folder, &["add", "-A"], path)?)?;
    }
    let mut args = vec!["commit", "-m", message];
    if amend {
        args.push("--amend");
    }
    ok("git commit", run(folder, &args, path)?)?;
    let id = ok(
        "git rev-parse",
        run(folder, &["rev-parse", "--short", "HEAD"], path)?,
    )?;
    Ok(Committed {
        id: id.trim().to_owned(),
        all,
    })
}

/// `git push`; a branch without upstream gets `origin` as its upstream.
pub fn push(folder: &Path, path: Option<&OsStr>) -> Result<(), String> {
    let first = run(folder, &["push"], path)?;
    if first.status.success() {
        return Ok(());
    }
    // Not from its words: they may be translated.
    let upstream = ["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"];
    let branch = run(folder, &["symbolic-ref", "-q", "HEAD"], path)?;
    if branch.status.success() && !run(folder, &upstream, path)?.status.success() {
        let set = run(folder, &["push", "--set-upstream", "origin", "HEAD"], path)?;
        return ok("git push", set).map(drop);
    }
    Err(failure("git push", &first))
}

/// `git pull`, with the user's configuration (merge or rebase).
pub fn pull(folder: &Path, path: Option<&OsStr>) -> Result<(), String> {
    let _turn = turn();
    ok("git pull", run(folder, &["pull"], path)?).map(drop)
}

/// `git fetch`: what the remote has, without touching the files.
pub fn fetch(folder: &Path, path: Option<&OsStr>) -> Result<(), String> {
    ok("git fetch", run(folder, &["fetch"], path)?).map(drop)
}

/// The same when nobody asked for it: never a window that wants a password.
pub fn fetch_quietly(folder: &Path, path: Option<&OsStr>) -> Result<(), String> {
    let args = [
        "-c",
        "credential.interactive=false",
        "-c",
        "core.askPass=",
        "fetch",
        "--quiet",
    ];
    ok("git fetch", run(folder, &args, path)?).map(drop)
}

/// `file` as git wants it: relative to `folder`, with `/`.
pub(crate) fn relative(folder: &Path, file: &Path) -> Result<String, String> {
    let rel = file.strip_prefix(folder).unwrap_or(file);
    rel.to_str()
        .map(|r| r.replace('\\', "/"))
        .ok_or_else(|| tf!("{path}: path is not UTF-8", path = file.display()))
}

/// `file` back as in the last commit, in the index and on disk. A file the
/// last commit does not have only leaves the index: false, and removing it
/// from the disk is up to the caller.
pub fn discard(folder: &Path, file: &Path, path: Option<&OsStr>) -> Result<bool, String> {
    let _turn = turn();
    let rel = relative(folder, file)?;
    let object = format!("HEAD:{rel}");
    let in_head = run(folder, &["cat-file", "-e", &object], path)?
        .status
        .success();
    let args: &[&str] = if in_head {
        &["checkout", "HEAD", "--", &rel]
    } else {
        &["rm", "--cached", "-q", "--ignore-unmatch", "--", &rel]
    };
    ok("git", run(folder, args, path)?)?;
    Ok(in_head)
}

/// Runs git in `folder`, never asking on a terminal that is not there.
pub(crate) fn run(folder: &Path, args: &[&str], path: Option<&OsStr>) -> Result<Output, String> {
    run_with(folder, args, path, None)
}

/// The same, with something to read on its standard input.
pub(crate) fn run_with(
    folder: &Path,
    args: &[&str],
    path: Option<&OsStr>,
    input: Option<&[u8]>,
) -> Result<Output, String> {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(folder)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if args.contains(&"--") {
        // `[id].tsx` is a name, not a pattern. Only with a file: `git stash`
        // uses patterns itself, and would leave the new files on disk.
        command.env("GIT_LITERAL_PATHSPECS", "1");
    }
    if args.contains(&"--continue") {
        // The message is the one git prepared: nobody can write in an editor.
        command.env("GIT_EDITOR", "true");
    }
    if let Some(path) = path {
        command.env("PATH", path);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No console window.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let failed = |e| tf!("Cannot run git: {e}", e);
    let mut child = command.spawn().map_err(failed)?;
    if let Some((mut stdin, input)) = child.stdin.take().zip(input) {
        // The commands that read it say nothing until they have it all.
        stdin.write_all(input).map_err(failed)?;
    }
    child.wait_with_output().map_err(failed)
}

/// The standard output, or what git said.
pub(crate) fn ok(what: &str, output: Output) -> Result<String, String> {
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(failure(what, &output))
    }
}

fn failure(what: &str, output: &Output) -> String {
    let err = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    // Some hooks and `git commit` itself talk on stdout.
    let out = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let words = match (err.is_empty(), out.is_empty()) {
        (false, _) => err,
        (true, false) => out,
        (true, true) => tf!("{what} ended with {status}", what, status = output.status),
    };
    // Before the names of files; the dialogs have no tabs.
    words.replace('\t', "    ")
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(crate) mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::stage;

    pub(crate) struct Dir(pub PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
        ok("git", run(dir, args, None).unwrap()).unwrap()
    }

    /// A repository with its own configuration: not the user's.
    pub(crate) fn repo(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        git(dir, &["init", "-q", "-b", "main"]);
        for (key, value) in [
            ("user.name", "t"),
            ("user.email", "t@example.com"),
            ("core.autocrlf", "false"),
            ("commit.gpgsign", "false"),
            ("pull.rebase", "false"),
        ] {
            git(dir, &["config", key, value]);
        }
    }

    pub(crate) fn temp(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("krusty-remote-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Dir(dir)
    }

    #[test]
    fn without_staged_files_everything_is_committed() {
        let tmp = temp("all");
        let dir = tmp.0.join("repo");
        repo(&dir);
        std::fs::write(dir.join("a.txt"), "a\n").unwrap();
        std::fs::write(dir.join("b.txt"), "b\n").unwrap();
        assert!(commit(&dir, "  ", false, None).is_err());
        let done = commit(&dir, "primo", false, None).unwrap();
        assert!(done.all);
        assert_eq!(git(&dir, &["status", "--porcelain"]), "");
        assert_eq!(git(&dir, &["log", "-1", "--format=%s"]).trim(), "primo");

        // Something staged: only that.
        std::fs::write(dir.join("a.txt"), "a2\n").unwrap();
        std::fs::write(dir.join("b.txt"), "b2\n").unwrap();
        git(&dir, &["add", "a.txt"]);
        let done = commit(&dir, "-solo a", false, None).unwrap();
        assert!(!done.all);
        assert_eq!(git(&dir, &["status", "--porcelain"]).trim(), "M b.txt");
        assert_eq!(git(&dir, &["log", "-1", "--format=%s"]).trim(), "-solo a");
        // Amended: only the message, then with what is staged.
        let done = commit(&dir, "corretto", true, None).unwrap();
        assert!(!done.all);
        assert_eq!(git(&dir, &["status", "--porcelain"]).trim(), "M b.txt");
        assert_eq!(git(&dir, &["log", "--format=%s"]), "corretto\nprimo\n");
        stage(&dir, &dir.join("b.txt"), None).unwrap();
        commit(&dir, "corretto", true, None).unwrap();
        assert_eq!(git(&dir, &["show", "HEAD:b.txt"]), "b2\n");
        assert_eq!(git(&dir, &["rev-list", "--count", "HEAD"]).trim(), "2");
        // Nothing to commit: what git says.
        assert!(commit(&dir, "vuoto", false, None).is_err());
    }

    #[test]
    fn stage_and_discard_one_file() {
        let tmp = temp("discard");
        let dir = tmp.0.join("repo");
        repo(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub/a.txt"), "a\n").unwrap();
        commit(&dir, "primo", false, None).unwrap();
        std::fs::write(dir.join("sub/a.txt"), "cambiato\n").unwrap();
        std::fs::write(dir.join("nuovo.txt"), "n\n").unwrap();
        stage(&dir, &dir.join("sub/a.txt"), None).unwrap();
        stage(&dir, &dir.join("nuovo.txt"), None).unwrap();
        let status = git(&dir, &["status", "--porcelain"]);
        assert!(
            status.contains("M  sub/a.txt") && status.contains("A  nuovo.txt"),
            "{status}"
        );
        // Staged or not, it goes back to the commit.
        assert!(discard(&dir, &dir.join("sub/a.txt"), None).unwrap());
        assert_eq!(
            std::fs::read_to_string(dir.join("sub/a.txt")).unwrap(),
            "a\n"
        );
        // Not in the commit: out of the index, still on disk.
        assert!(!discard(&dir, &dir.join("nuovo.txt"), None).unwrap());
        assert_eq!(git(&dir, &["status", "--porcelain"]).trim(), "?? nuovo.txt");
        // A deletion is staged and discarded too.
        std::fs::remove_file(dir.join("sub/a.txt")).unwrap();
        stage(&dir, &dir.join("sub/a.txt"), None).unwrap();
        assert!(discard(&dir, &dir.join("sub/a.txt"), None).unwrap());
        assert!(dir.join("sub/a.txt").is_file());
    }

    #[test]
    fn push_sets_the_upstream_and_pull_brings_the_commits() {
        let tmp = temp("push");
        let bare = tmp.0.join("remoto.git");
        std::fs::create_dir_all(&bare).unwrap();
        git(&bare, &["init", "-q", "--bare", "-b", "main"]);
        let one = tmp.0.join("uno");
        repo(&one);
        git(&one, &["remote", "add", "origin", &bare.to_string_lossy()]);
        std::fs::write(one.join("a.txt"), "a\n").unwrap();
        commit(&one, "primo", false, None).unwrap();
        // No upstream yet.
        push(&one, None).unwrap();
        assert_eq!(
            git(&one, &["rev-parse", "--abbrev-ref", "@{u}"]).trim(),
            "origin/main"
        );

        let two = tmp.0.join("due");
        git(&tmp.0, &["clone", "-q", &bare.to_string_lossy(), "due"]);
        repo(&two);
        std::fs::write(one.join("b.txt"), "b\n").unwrap();
        commit(&one, "secondo", false, None).unwrap();
        push(&one, None).unwrap();
        pull(&two, None).unwrap();
        assert_eq!(std::fs::read_to_string(two.join("b.txt")).unwrap(), "b\n");
    }
}
