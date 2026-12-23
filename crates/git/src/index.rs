//! Lo staging: file interi con il programma `git`, e singole righe scrivendo
//! nell'indice il testo di prima con solo quelle cambiate.

use std::ffi::OsStr;
use std::ops::Range;
use std::path::Path;

use gix::bstr::ByteSlice;
use gix::index::entry::Stage;

use crate::remote::{ok, relative as argument, run, run_with, turn};
use crate::{Hunk, canonical, discover, relative};

/// `git add -A` of one file (a deleted one too).
pub fn stage(folder: &Path, file: &Path, path: Option<&OsStr>) -> Result<(), String> {
    let _turn = turn();
    let rel = argument(folder, file)?;
    ok("git add", run(folder, &["add", "-A", "--", &rel], path)?).map(drop)
}

/// Every change, new files too.
pub fn stage_all(folder: &Path, path: Option<&OsStr>) -> Result<(), String> {
    let _turn = turn();
    ok("git add", run(folder, &["add", "-A"], path)?).map(drop)
}

/// `file` in the index as in the last commit; on disk it does not change.
pub fn unstage(folder: &Path, file: &Path, path: Option<&OsStr>) -> Result<(), String> {
    let _turn = turn();
    let rel = argument(folder, file)?;
    ok(
        "git reset",
        run(folder, &["reset", "-q", "--", &rel], path)?,
    )
    .map(drop)
}

pub fn unstage_all(folder: &Path, path: Option<&OsStr>) -> Result<(), String> {
    let _turn = turn();
    ok("git reset", run(folder, &["reset", "-q"], path)?).map(drop)
}

/// The part of `hunk` inside `lines` of the new text; None: they do not
/// touch. Changed lines are paired one by one if they are as many as before,
/// otherwise the hunk stays whole.
pub fn part(hunk: &Hunk, lines: &Range<usize>) -> Option<Hunk> {
    let new = hunk.new.start.max(lines.start)..hunk.new.end.min(lines.end);
    if hunk.new.is_empty() {
        // Removed: the mark is between two lines.
        let at = hunk.new.start;
        return (lines.start <= at && at <= lines.end).then(|| hunk.clone());
    }
    if new.is_empty() {
        return None;
    }
    if hunk.old.is_empty() {
        let old = hunk.old.clone();
        return Some(Hunk { old, new });
    }
    if hunk.old.len() != hunk.new.len() {
        return Some(hunk.clone());
    }
    let from = hunk.old.start + (new.start - hunk.new.start);
    Some(Hunk {
        old: from..from + new.len(),
        new,
    })
}

/// `hunks` (in order, between `base`, what is staged, and `text`) go into the
/// index, and nothing else of the file does.
pub fn stage_hunks(
    file: &Path,
    base: &str,
    text: &str,
    hunks: &[Hunk],
    path: Option<&OsStr>,
) -> Result<(), String> {
    let _turn = turn();
    let gone = || t!("The file changed in the staging area: try again").to_owned();
    let folder = file.parent().ok_or_else(gone)?;
    let repo = discover(folder).ok_or(t!("No repository"))?;
    let workdir = canonical(repo.workdir().ok_or(t!("No working folder"))?);
    let relative = relative(&workdir, file).ok_or_else(gone)?;
    let index = repo.index_or_empty().map_err(|e| e.to_string())?;
    let entry = index
        .entry_by_path_and_stage(relative.as_bstr(), Stage::Unconflicted)
        .ok_or(t!("The file has a conflict, or git does not know it"))?;
    let staged = repo.find_object(entry.id).map_err(|e| e.to_string())?;
    let staged = std::str::from_utf8(&staged.data).map_err(|e| e.to_string())?;
    if staged.replace("\r\n", "\n") != base.replace("\r\n", "\n") {
        return Err(gone());
    }
    let new = spliced(staged, text, hunks);
    let args = ["hash-object", "-w", "--stdin"];
    let id = ok(
        "git hash-object",
        run_with(&workdir, &args, path, Some(new.as_bytes()))?,
    )?;
    let relative = relative.to_str().map_err(|e| e.to_string())?;
    let mode = entry.mode.bits();
    let info = format!("{mode:o},{},{relative}", id.trim());
    let args = ["update-index", "--cacheinfo", &info];
    ok("git update-index", run(&workdir, &args, path)?).map(drop)
}

/// `staged` with the lines of `hunks` taken from `text`, ended like its own.
fn spliced(staged: &str, text: &str, hunks: &[Hunk]) -> String {
    let old: Vec<&str> = staged.split_inclusive('\n').collect();
    let new: Vec<&str> = text.split_inclusive('\n').collect();
    let crlf = 2 * staged.matches("\r\n").count() > staged.matches('\n').count();
    let mut out = String::with_capacity(staged.len().max(text.len()));
    let mut at = 0;
    let mut push = |line: &str| {
        // After a last line without its end, which is no longer the last.
        if !out.is_empty() && !out.ends_with('\n') {
            out.push_str(if crlf { "\r\n" } else { "\n" });
        }
        out.push_str(line);
    };
    for hunk in hunks {
        old[at..hunk.old.start].iter().for_each(|l| push(l));
        for line in &new[hunk.new.clone()] {
            match line.strip_suffix('\n').filter(|_| crlf) {
                Some(line) => push(&format!("{line}\r\n")),
                None => push(line),
            }
        }
        at = hunk.old.end;
    }
    old[at..].iter().for_each(|l| push(l));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::tests::{git, repo, temp};
    use crate::{Against, base, hunks};

    #[test]
    fn files_go_in_and_out_of_the_index() {
        let tmp = temp("stage");
        let dir = tmp.0.join("repo");
        repo(&dir);
        let status = || git(&dir, &["status", "--porcelain"]);
        // Before the first commit too; and the name is not a pattern.
        for name in ["[a].txt", "a.txt"] {
            std::fs::write(dir.join(name), "a\n").unwrap();
        }
        stage(&dir, &dir.join("[a].txt"), None).unwrap();
        assert_eq!(status(), "A  [a].txt\n?? a.txt\n");
        unstage(&dir, &dir.join("[a].txt"), None).unwrap();
        assert_eq!(status(), "?? [a].txt\n?? a.txt\n");
        stage_all(&dir, None).unwrap();
        git(&dir, &["commit", "-q", "-m", "x"]);
        std::fs::write(dir.join("a.txt"), "b\n").unwrap();
        stage_all(&dir, None).unwrap();
        unstage_all(&dir, None).unwrap();
        assert_eq!(status(), " M a.txt\n");
    }

    #[test]
    fn a_part_of_a_hunk() {
        let hunk = |old, new| Hunk { old, new };
        let added = hunk(2..2, 2..6);
        assert_eq!(part(&added, &(3..5)), Some(hunk(2..2, 3..5)));
        assert_eq!(part(&added, &(6..7)), None);
        let changed = hunk(2..5, 3..6);
        assert_eq!(part(&changed, &(4..9)), Some(hunk(3..5, 4..6)));
        let longer = hunk(2..3, 2..6);
        assert_eq!(part(&longer, &(4..5)), Some(longer.clone()));
        let removed = hunk(2..5, 2..2);
        assert_eq!(part(&removed, &(1..2)), Some(removed.clone()));
        assert_eq!(part(&removed, &(3..4)), None);
    }

    #[test]
    fn only_some_lines_are_staged() {
        let tmp = temp("lines");
        let dir = tmp.0.join("repo");
        repo(&dir);
        let file = dir.join("sub/è.txt");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for end in ["\n", "\r\n"] {
            let ended = |s: &str| s.replace('\n', end);
            std::fs::write(&file, ended("a\nb\nc\nd")).unwrap();
            git(&dir, &["add", "-A"]);
            let old = base(&file, Against::Index).unwrap();
            assert_eq!(old, "a\nb\nc\nd");
            let text = "A\nb\nc\nd\ne\nf\n";
            let all = hunks(&old, text);
            // The change of the first line, not those at the end.
            stage_hunks(&file, &old, text, &all[..1], None).unwrap();
            assert_eq!(git(&dir, &["show", ":sub/è.txt"]), ended("A\nb\nc\nd"));
            // Against what was staged before: refused.
            assert!(stage_hunks(&file, &old, text, &all, None).is_err());
            let old = base(&file, Against::Index).unwrap();
            let all = hunks(&old, text);
            stage_hunks(&file, &old, text, &all, None).unwrap();
            assert_eq!(git(&dir, &["show", ":sub/è.txt"]), ended(text));
        }
        // A line after the last one, which had no end.
        let added = Hunk {
            old: 1..1,
            new: 1..2,
        };
        assert_eq!(spliced("a", "a\nb\n", &[added]), "a\nb\n");
    }
}
