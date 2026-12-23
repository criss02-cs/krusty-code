//! Git con `gix`, in sola lettura: branch, stato dei file, testo di
//! riferimento di un file e differenze con quello in memoria. Tutte le
//! scritture (branch, commit, staging, stash) le fa il programma `git`, come
//! il blame. Nessuna dipendenza di UI. Ogni funzione apre il repository da sé e può essere
//! lenta: va chiamata da un thread.

#![cfg_attr(test, allow(clippy::unwrap_used))]

#[macro_use]
extern crate editor_i18n;

mod blame;
mod branch;
mod commit;
mod diff;
mod index;
mod log;
mod operation;
mod remote;
mod stash;

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use gix::bstr::{BString, ByteSlice};
use gix::index::entry::Stage;
use gix::status::index_worktree::iter::Summary;
use gix::status::tree_index::TrackRenames;
use gix::status::{Item, UntrackedFiles};

pub use blame::{Blame, Origin};
pub use branch::{Branches, Switch, delete_branch, rename_branch, switch};
pub use commit::{CommitFile, CommitFiles};
pub use diff::{Hunk, Kind, Revert, hunks, revert};
pub use index::{part, stage, stage_all, stage_hunks, unstage, unstage_all};
pub use log::{Commit, Graph, Log, MAX_AWAY, RefKind};
pub use operation::{Operation, Proceeded, abort, proceed};
pub use remote::{Committed, commit, discard, fetch, fetch_quietly, pull, push};
pub use stash::{Stash, drop_stash, stash, stash_files, stashes, unstash};

/// Larger files have no reference text (and so no marks).
const MAX_BASE: usize = 16 * 1024 * 1024;

/// The id of an object of git: a commit or the content of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Oid(gix::ObjectId);

impl Oid {
    /// As it is usually shown.
    pub fn short(&self) -> String {
        self.0.to_hex_with_len(7).to_string()
    }
}

/// How a file differs from the last commit, staged or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    New,
    /// New, and git does not know it yet.
    Untracked,
    Modified,
    /// Only of files: their folders are modified.
    Deleted,
    Conflict,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Head {
    /// Maybe without commits yet.
    Branch(String),
    /// Detached: the short id of the commit.
    Commit(String),
}

/// The repository at one moment, with paths written like the folder asked
/// for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub head: Option<Head>,
    files: HashMap<PathBuf, Status>,
    /// The same, sorted by path.
    changes: Vec<(PathBuf, Status)>,
    /// What the next commit has, and what it does not; a file may be in both.
    staged: Vec<(PathBuf, Status)>,
    unstaged: Vec<(PathBuf, Status)>,
    /// The commits to push and to pull (None: no remote branch to follow).
    pub away: Option<(usize, usize)>,
    /// Stopped halfway, usually by a conflict.
    pub operation: Option<Operation>,
    /// There is one to fetch from.
    pub has_remote: bool,
    /// How many times changes were put aside (`git stash`).
    pub stashes: usize,
    /// The last commit, with its message (None: no commits yet).
    pub last: Option<(Oid, String)>,
    /// Folders with something different inside.
    folders: HashMap<PathBuf, Status>,
    /// Untracked folders given whole (another repository): all they contain
    /// is new.
    new_folders: HashSet<PathBuf>,
    ignored: HashSet<PathBuf>,
}

impl Snapshot {
    /// Reads the repository that contains `folder`; None without one.
    /// `open`: files whose ignored state matters.
    pub fn read(folder: &Path, open: &[PathBuf]) -> Result<Option<Self>, String> {
        let Some(repo) = discover(folder) else {
            return Ok(None);
        };
        let Some(names) = Names::new(&repo, folder) else {
            return Ok(None);
        };
        let mut out = Self {
            head: head(&repo),
            away: log::away(&repo),
            operation: Operation::of(&repo),
            has_remote: !repo.remote_names().is_empty(),
            stashes: stash_count(&repo),
            last: last(&repo),
            ..Self::default()
        };
        out.read_statuses(&repo, &names)
            .map_err(|e| e.to_string())?;
        out.ignored = ignored(&repo, &names, open).map_err(|e| e.to_string())?;
        Ok(Some(out))
    }

    fn read_statuses(&mut self, repo: &gix::Repository, names: &Names) -> gix::Result<()> {
        let items = repo
            .status(gix::progress::Discard)?
            .untracked_files(UntrackedFiles::Files)
            .index_worktree_rewrites(None)
            .tree_index_track_renames(TrackRenames::Disabled)
            .into_iter(None::<BString>)?;
        for item in items {
            let item = item?;
            let status = match &item {
                Item::TreeIndex(gix::diff::index::Change::Addition { .. }) => Status::New,
                Item::TreeIndex(gix::diff::index::Change::Deletion { .. }) => Status::Deleted,
                Item::TreeIndex(_) => Status::Modified,
                Item::IndexWorktree(item) => match item.summary() {
                    None => continue,
                    Some(Summary::Conflict) => Status::Conflict,
                    Some(Summary::Added) => Status::Untracked,
                    Some(Summary::IntentToAdd) => Status::New,
                    Some(Summary::Removed) => Status::Deleted,
                    Some(_) => Status::Modified,
                },
            };
            let Some(path) = names.path(item.location()) else {
                continue;
            };
            if status == Status::Untracked && path.is_dir() {
                self.new_folders.insert(path.clone());
            }
            let side = match item {
                Item::TreeIndex(_) => &mut self.staged,
                Item::IndexWorktree(_) => &mut self.unstaged,
            };
            side.push((path.clone(), status));
            self.add(path, status);
        }
        // The index of a conflict also differs from the last commit.
        let conflicts = &self.files;
        self.staged
            .retain(|(p, _)| conflicts.get(p) != Some(&Status::Conflict));
        for side in [&mut self.staged, &mut self.unstaged] {
            side.sort_by(|a, b| a.0.cmp(&b.0));
            side.dedup_by(|a, b| a.0 == b.0);
        }
        for (path, status) in &self.files {
            self.changes.push((path.clone(), *status));
        }
        self.changes.sort_by(|a, b| a.0.cmp(&b.0));
        self.add_folders(&names.top());
        Ok(())
    }

    /// A file may come twice: what is staged and what is on disk, in any
    /// order.
    fn add(&mut self, path: PathBuf, status: Status) {
        use Status::{Conflict, Deleted, Modified, New, Untracked};
        let both = match (self.files.get(&path), status) {
            (None, s) => s,
            (Some(Conflict), _) | (_, Conflict) => Conflict,
            // Removed from the index and still there, or staged and gone.
            (Some(New | Untracked), Deleted) | (Some(Deleted), New | Untracked)
                if path.exists() =>
            {
                Modified
            }
            (Some(Deleted), _) | (_, Deleted) => Deleted,
            (Some(New), _) | (_, New) => New,
            (Some(Modified), _) | (_, Modified) => Modified,
            (Some(Untracked), Untracked) => Untracked,
        };
        self.files.insert(path, both);
    }

    /// The folders that contain the files, up to `top`: one with a modified
    /// file is modified, even if it also has new ones.
    fn add_folders(&mut self, top: &Path) {
        let rank = |s| match s {
            Status::Untracked => 0,
            Status::New => 1,
            Status::Modified | Status::Deleted => 2,
            Status::Conflict => 3,
        };
        for (path, status) in &self.changes {
            let status = match status {
                Status::Deleted => Status::Modified,
                s => *s,
            };
            for folder in path.ancestors().skip(1) {
                if folder == top || !folder.starts_with(top) {
                    break;
                }
                let old = self.folders.entry(folder.to_path_buf()).or_insert(status);
                if rank(status) > rank(*old) {
                    *old = status;
                }
            }
        }
    }

    /// Every file that differs from the last commit, by path.
    pub fn changes(&self) -> &[(PathBuf, Status)] {
        &self.changes
    }

    /// What the next commit has, by path.
    pub fn staged(&self) -> &[(PathBuf, Status)] {
        &self.staged
    }

    /// The changes that are not staged, by path; conflicts too.
    pub fn unstaged(&self) -> &[(PathBuf, Status)] {
        &self.unstaged
    }

    pub fn status(&self, path: &Path) -> Option<Status> {
        let found = self.files.get(path).or_else(|| self.folders.get(path));
        found.copied().or_else(|| {
            path.ancestors()
                .any(|p| self.new_folders.contains(p))
                .then_some(Status::Untracked)
        })
    }

    /// Only for the `open` files given to [`Self::read`].
    pub fn is_ignored(&self, path: &Path) -> bool {
        self.ignored.contains(path)
    }
}

/// From the paths of the repository to those of the editor: the same folder
/// may have two names (a link, `/var` on macOS).
struct Names {
    asked: PathBuf,
    real: PathBuf,
    workdir: PathBuf,
}

impl Names {
    /// None without a working tree.
    fn new(repo: &gix::Repository, folder: &Path) -> Option<Self> {
        Some(Self {
            real: canonical(folder),
            asked: folder.to_path_buf(),
            workdir: repo.workdir().map(canonical)?,
        })
    }

    /// None: not a path for this system.
    fn path(&self, relative: &gix::bstr::BStr) -> Option<PathBuf> {
        let relative = relative.strip_suffix(b"/").unwrap_or(relative);
        let relative = gix::path::from_bstr(relative.as_bstr()).ok()?;
        Some(self.rename(&self.workdir.join(relative)))
    }

    fn rename(&self, path: &Path) -> PathBuf {
        match path.strip_prefix(&self.real) {
            Ok(inside) if inside.as_os_str().is_empty() => self.asked.clone(),
            Ok(inside) => self.asked.join(inside),
            Err(_) => path.to_path_buf(),
        }
    }

    /// The root of the working tree.
    fn top(&self) -> PathBuf {
        self.rename(&self.workdir)
    }
}

fn discover(folder: &Path) -> Option<gix::Repository> {
    // The folder of a new file may not exist yet.
    let folder = folder.ancestors().find(|p| p.is_dir())?;
    gix::discover(folder).ok()
}

fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn head(repo: &gix::Repository) -> Option<Head> {
    match repo.head_name().ok()? {
        Some(name) => Some(Head::Branch(name.shorten().to_str_lossy().into_owned())),
        None => {
            let id = repo.head_id().ok()?;
            Some(Head::Commit(id.to_hex_with_len(7).to_string()))
        }
    }
}

fn last(repo: &gix::Repository) -> Option<(Oid, String)> {
    let commit = repo.head_commit().ok()?;
    let message = commit.message_raw_sloppy().to_str_lossy();
    Some((Oid(commit.id), message.trim().to_owned()))
}

/// The older ones are only in the log of the reference.
fn stash_count(repo: &gix::Repository) -> usize {
    let Ok(stash) = repo.find_reference("refs/stash") else {
        return 0;
    };
    let mut log = stash.log_iter();
    let lines = log.all().ok().flatten();
    lines.map_or(1, |lines| lines.count().max(1))
}

/// `path` relative to the working tree, with `/`; None outside it.
fn relative(workdir: &Path, path: &Path) -> Option<BString> {
    // The file itself may be a link (git stores the link) or be missing.
    let real = canonical(path.parent()?).join(path.file_name()?);
    let relative = real.strip_prefix(workdir).ok()?;
    let normal = relative
        .components()
        .all(|c| matches!(c, Component::Normal(_)));
    if !normal {
        return None;
    }
    let relative = gix::path::into_bstr(relative).ok()?;
    Some(gix::path::to_unix_separators_on_windows(relative).into_owned())
}

fn ignored(
    repo: &gix::Repository,
    names: &Names,
    open: &[PathBuf],
) -> gix::Result<HashSet<PathBuf>> {
    let mut out = HashSet::new();
    if open.is_empty() {
        return Ok(out);
    }
    let index = repo.index_or_empty()?;
    let source = gix::worktree::stack::state::ignore::Source::WorktreeThenIdMappingIfNotSkipped;
    let mut excludes = repo.excludes(&index, None, source)?;
    for path in open {
        let Some(relative) = relative(&names.workdir, path) else {
            continue;
        };
        // A tracked file is never ignored.
        if index.entry_by_path(relative.as_bstr()).is_none()
            && excludes
                .at_entry(relative.as_bstr(), Some(gix::index::entry::Mode::FILE))?
                .is_excluded()
        {
            out.insert(path.clone());
        }
    }
    Ok(out)
}

/// What the text of a file is compared with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Against {
    /// What is staged; the last commit if the index has none (a conflict).
    Index,
    /// The last commit.
    Head,
}

/// The text the changes of `path` are measured from. With `\n` line ends, like
/// the text of the editor. None: not tracked, or not a text.
pub fn base(path: &Path, against: Against) -> Option<String> {
    let repo = discover(path.parent()?)?;
    let workdir = canonical(repo.workdir()?);
    let relative = relative(&workdir, path)?;
    let index = repo.index_or_empty().ok()?;
    let staged = index.entry_by_path_and_stage(relative.as_bstr(), Stage::Unconflicted);
    let id = match staged.filter(|_| against == Against::Index) {
        Some(entry) => entry.id,
        None => {
            let tree = repo.head_tree().ok()?;
            let path = gix::path::from_bstr(relative.as_bstr()).ok()?;
            let entry = tree.lookup_entry_by_path(path).ok()??;
            entry.object_id()
        }
    };
    text(&repo, id)
}

/// The content of a file, with `\n` line ends. None: not a text, or too long.
fn text(repo: &gix::Repository, id: gix::ObjectId) -> Option<String> {
    if repo.find_header(id).ok()?.size() > MAX_BASE as u64 {
        return None;
    }
    let mut blob = repo.find_object(id).ok()?.try_into_blob().ok()?;
    let data = blob.take_data();
    // Git LFS keeps a pointer here, not the text.
    if data.starts_with(b"version https://git-lfs") {
        return None;
    }
    let text = String::from_utf8(data).ok()?;
    Some(if text.contains('\r') {
        text.replace("\r\n", "\n")
    } else {
        text
    })
}

/// The folders of git for the repository of `folder`: its own and, for a
/// linked worktree, the common one. To be watched.
pub fn git_dirs(folder: &Path) -> Vec<PathBuf> {
    let Some(repo) = discover(folder) else {
        return Vec::new();
    };
    let mut dirs = vec![canonical(repo.git_dir())];
    let common = canonical(repo.common_dir());
    if !dirs.contains(&common) {
        dirs.push(common);
    }
    dirs
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    struct Repo(PathBuf);

    impl Repo {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("krusty-git-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            // Not canonical on purpose: on macOS it goes through a link.
            let repo = Self(dir);
            repo.git(&["init", "-q", "-b", "main"]);
            repo
        }

        fn git(&self, args: &[&str]) {
            assert!(self.try_git(args), "git {args:?}");
        }

        fn try_git(&self, args: &[&str]) -> bool {
            // Not the user's configuration.
            Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .current_dir(&self.0)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap()
                .status
                .success()
        }

        fn write(&self, name: &str, text: &str) -> PathBuf {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            path
        }

        fn commit(&self) {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", "x"]);
        }

        fn read(&self, open: &[PathBuf]) -> Snapshot {
            Snapshot::read(&self.0, open).unwrap().unwrap()
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn statuses_reach_the_folders() {
        let repo = Repo::new("status");
        let same = repo.write("src/same.rs", "a\n");
        let modified = repo.write("src/deep/mod.rs", "a\n");
        let removed = repo.write("old/gone.rs", "a\n");
        repo.write(".gitignore", "*.log\n");
        repo.commit();
        assert_eq!(repo.read(&[]).files, HashMap::new());

        repo.write("src/deep/mod.rs", "b\n");
        std::fs::remove_file(&removed).unwrap();
        let untracked = repo.write("new/a/b.rs", "x\n");
        let staged = repo.write("src/staged.rs", "x\n");
        repo.git(&["add", "src/staged.rs"]);
        repo.write("src/staged.rs", "y\n");
        let log = repo.write("x.log", "x\n");
        let s = repo.read(&[log.clone(), same.clone()]);
        let status = |p: &Path| s.status(p);
        assert_eq!(status(&same), None);
        assert_eq!(status(&modified), Some(Status::Modified));
        assert_eq!(status(modified.parent().unwrap()), Some(Status::Modified));
        assert_eq!(status(&repo.0.join("src")), Some(Status::Modified));
        assert_eq!(status(&repo.0.join("old")), Some(Status::Modified));
        assert_eq!(status(&repo.0), None);
        assert_eq!(status(&untracked), Some(Status::Untracked));
        assert_eq!(status(untracked.parent().unwrap()), Some(Status::Untracked));
        assert_eq!(status(&staged), Some(Status::New));
        assert_eq!(status(&log), None);
        let changes = s.changes().iter().map(|(p, s)| (p.as_path(), *s));
        assert_eq!(
            changes.collect::<Vec<_>>(),
            [
                (untracked.as_path(), Status::Untracked),
                (&removed, Status::Deleted),
                (&modified, Status::Modified),
                (&staged, Status::New),
            ]
        );
        let of = |side: &[(PathBuf, Status)]| side.to_vec();
        assert_eq!(of(s.staged()), [(staged.clone(), Status::New)]);
        assert_eq!(
            of(s.unstaged()),
            [
                (untracked.clone(), Status::Untracked),
                (removed.clone(), Status::Deleted),
                (modified.clone(), Status::Modified),
                (staged.clone(), Status::Modified),
            ]
        );
        assert_eq!(s.last.as_ref().map(|(_, m)| m.as_str()), Some("x"));
        assert_eq!((s.away, s.stashes), (None, 0));
        // Staged as removed, but still on disk; staged as new, but gone.
        repo.git(&["rm", "-q", "--cached", "src/same.rs"]);
        std::fs::remove_file(&staged).unwrap();
        let after = repo.read(&[]);
        assert_eq!(after.status(&same), Some(Status::Modified));
        assert_eq!(after.status(&staged), Some(Status::Deleted));
        assert!(s.is_ignored(&log) && !s.is_ignored(&same));
        // From a folder inside the repository.
        let inner = Snapshot::read(&repo.0.join("src"), &[]).unwrap().unwrap();
        assert_eq!(inner.status(&modified), Some(Status::Modified));
    }

    #[test]
    fn branches_and_detached_heads() {
        let repo = Repo::new("head");
        let head = || repo.read(&[]).head;
        // No commits yet.
        assert_eq!(head(), Some(Head::Branch("main".into())));
        repo.write("a", "a\n");
        repo.commit();
        repo.git(&["switch", "-q", "-c", "prova/uno"]);
        assert_eq!(head(), Some(Head::Branch("prova/uno".into())));
        repo.git(&["switch", "-q", "--detach"]);
        assert!(matches!(head(), Some(Head::Commit(id)) if id.len() == 7));
        assert_eq!(git_dirs(&repo.0), [canonical(&repo.0.join(".git"))]);
    }

    #[test]
    fn the_base_is_the_index_then_the_head() {
        let repo = Repo::new("base");
        let file = repo.write("d/a.txt", "uno\r\ndue\r\n");
        assert_eq!(base(&file, Against::Index), None, "not tracked");
        repo.commit();
        repo.write("d/a.txt", "tre\n");
        assert_eq!(base(&file, Against::Index).as_deref(), Some("uno\ndue\n"));
        repo.git(&["add", "-A"]);
        assert_eq!(base(&file, Against::Index).as_deref(), Some("tre\n"));
        let head = base(&file, Against::Head);
        assert_eq!(head.as_deref(), Some("uno\ndue\n"));
        let binary = repo.0.join("bin");
        std::fs::write(&binary, [0xff, 0xfe, 0]).unwrap();
        repo.commit();
        assert_eq!(base(&binary, Against::Index), None);
        assert_eq!(base(&repo.0.join("non/esiste"), Against::Index), None);
    }

    #[test]
    fn conflicts() {
        let repo = Repo::new("conflict");
        let file = repo.write("a.txt", "base\n");
        repo.commit();
        repo.git(&["switch", "-q", "-c", "altro"]);
        repo.write("a.txt", "altro\n");
        repo.commit();
        repo.git(&["switch", "-q", "main"]);
        repo.write("a.txt", "main\n");
        repo.commit();
        assert!(!repo.try_git(&["merge", "altro"]));
        assert_eq!(repo.read(&[]).status(&file), Some(Status::Conflict));
        assert_eq!(base(&file, Against::Index).as_deref(), Some("main\n"));
    }

    #[test]
    fn the_log_knows_branches_and_what_was_pushed() {
        let repo = Repo::new("log");
        let log = |limit| Log::read(&repo.0, limit).unwrap().unwrap();
        assert_eq!(log(9), Log::default());
        for name in ["uno", "due", "tre"] {
            repo.write(name, "x");
            repo.git(&["add", "-A"]);
            repo.git(&["commit", "-q", "-m", &format!("{name}\n\nAltro testo")]);
        }
        let row = |c: &Commit| (c.summary.clone(), c.local_only, c.refs.clone());
        let main = (RefKind::Current, "main".to_owned());
        // No remotes: nothing to push.
        assert_eq!(
            row(&log(9).commits[0]),
            ("tre".into(), false, vec![main.clone()])
        );
        // As after a push of "due".
        repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD~1"]);
        repo.git(&["tag", "-a", "v1", "-m", "v1", "HEAD~2"]);
        let all = log(9);
        assert!(!all.more);
        let remote = (RefKind::Remote, "origin/main".to_owned());
        let tag = (RefKind::Tag, "v1".to_owned());
        assert_eq!(
            all.commits.iter().map(row).collect::<Vec<_>>(),
            [
                ("tre".into(), true, vec![main]),
                ("due".into(), false, vec![remote]),
                ("uno".into(), false, vec![tag]),
            ]
        );
        assert_eq!(all.commits[0].message, "tre\n\nAltro testo");
        assert_eq!(all.commits[0].author, "t");
        assert_eq!(all.commits[0].date.len(), "15/12/2026 20:19".len());
        let some = log(2);
        assert!(some.more && some.commits.len() == 2);
    }

    #[test]
    fn a_commit_tells_its_files() {
        let repo = Repo::new("commit");
        let long: String = (0..30).map(|i| format!("riga {i}\n")).collect();
        repo.write("a.txt", "uno\r\n");
        repo.write("sub/long.txt", &long);
        repo.write("via.txt", "x\n");
        repo.commit();
        repo.write("a.txt", "due\n");
        repo.write("sub/nuovo/c.bin", "\u{0}");
        std::fs::write(repo.0.join("sub/nuovo/c.bin"), [0xff, 0xfe]).unwrap();
        repo.git(&["mv", "sub/long.txt", "sub/lungo.txt"]);
        std::fs::remove_file(repo.0.join("via.txt")).unwrap();
        repo.commit();
        let log = Log::read(&repo.0, 9).unwrap().unwrap();
        let read = |i: usize| CommitFiles::read(&repo.0, log.commits[i].oid).unwrap();

        let last = read(0);
        assert_eq!(last.parent, Some(log.commits[1].oid));
        let files: Vec<_> = last
            .files
            .iter()
            .map(|f| (f.path.clone(), f.status))
            .collect();
        let path = |name: &str| repo.0.join(name);
        assert_eq!(
            files,
            [
                (path("a.txt"), Status::Modified),
                (path("sub/lungo.txt"), Status::Modified),
                (path("sub/nuovo/c.bin"), Status::New),
                (path("via.txt"), Status::Deleted),
            ]
        );
        assert_eq!(last.files[1].from, Some(path("sub/long.txt")));
        let texts = |i: usize| last.files[i].texts(&repo.0);
        assert_eq!(texts(0), Some(("uno\n".into(), "due\n".into())));
        assert_eq!(texts(1), Some((long.clone(), long)));
        assert_eq!(texts(2), None);
        assert_eq!(texts(3), Some(("x\n".into(), String::new())));

        // The first one, from a folder inside the repository.
        let first = CommitFiles::read(&path("sub"), log.commits[1].oid).unwrap();
        assert_eq!((first.parent, first.files.len()), (None, 3));
        assert!(first.files.iter().all(|f| f.status == Status::New));
        assert!(first.files.iter().any(|f| f.path == path("sub/long.txt")));
    }

    #[test]
    fn a_merge_tells_what_it_brought() {
        let repo = Repo::new("merge");
        repo.write("a", "a\n");
        repo.commit();
        repo.git(&["switch", "-q", "-c", "ramo"]);
        repo.write("ramo", "x\n");
        repo.commit();
        repo.git(&["switch", "-q", "main"]);
        repo.write("main", "x\n");
        repo.commit();
        repo.git(&["merge", "-q", "--no-ff", "-m", "unisce", "ramo"]);
        let log = Log::read(&repo.0, 1).unwrap().unwrap();
        let merge = CommitFiles::read(&repo.0, log.commits[0].oid).unwrap();
        assert_eq!(merge.files.len(), 1);
        assert_eq!(merge.files[0].path, repo.0.join("ramo"));
    }

    #[test]
    fn linked_worktrees_and_no_repository() {
        let repo = Repo::new("worktree");
        repo.write("a", "a\n");
        repo.commit();
        let linked = repo.0.join("wt");
        repo.git(&["worktree", "add", "-q", "-b", "altro", "wt"]);
        assert_eq!(git_dirs(&linked).len(), 2);
        let s = Snapshot::read(&linked, &[]).unwrap().unwrap();
        assert_eq!(s.head, Some(Head::Branch("altro".into())));
        let disk = repo.0.ancestors().last().unwrap().to_path_buf();
        assert_eq!(Snapshot::read(&disk, &[]), Ok(None));
    }

    #[test]
    fn commits_to_push_and_to_pull() {
        let repo = Repo::new("away");
        let commit = || repo.git(&["commit", "-q", "--allow-empty", "-m", "x"]);
        commit();
        repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        repo.git(&["config", "remote.origin.url", "x"]);
        repo.git(&[
            "config",
            "remote.origin.fetch",
            "+refs/heads/*:refs/remotes/origin/*",
        ]);
        assert_eq!(repo.read(&[]).away, None, "nothing followed");
        repo.git(&["config", "branch.main.remote", "origin"]);
        repo.git(&["config", "branch.main.merge", "refs/heads/main"]);
        assert_eq!(repo.read(&[]).away, Some((0, 0)));
        commit();
        commit();
        repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD~1"]);
        assert_eq!(repo.read(&[]).away, Some((1, 0)));
        repo.git(&["reset", "-q", "--hard", "HEAD~2"]);
        assert_eq!(repo.read(&[]).away, Some((0, 1)));
        repo.git(&["commit", "-q", "--allow-empty", "-m", "altro"]);
        assert_eq!(repo.read(&[]).away, Some((1, 1)));
        for text in ["a\n", "b\n"] {
            repo.write("a.txt", text);
            repo.git(&["stash", "push", "-q", "-u"]);
        }
        assert_eq!(repo.read(&[]).stashes, 2);
    }
}
