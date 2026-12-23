//! Chi ha cambiato per ultimo la riga del cursore, nella barra di stato: un
//! `git blame` dell'ultimo commit per documento attivo; le righe di adesso si
//! ritrovano con le differenze dall'ultimo commit.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use editor_core::DocId;
use editor_git::{Against, Blame, CommitFiles, Hunk, Oid, Origin, Status};
use iced::Task;

use super::{Msg, background};
use crate::{App, Message};

/// The blame of a document: for this file, at this commit.
#[derive(Debug)]
pub struct DocBlame {
    path: PathBuf,
    commit: Oid,
    /// None: being read, or not readable.
    blame: Option<Blame>,
}

/// A line of the text, in the reference one; None: it is not there.
fn old_line(hunks: &[Hunk], line: usize) -> Option<usize> {
    let after = hunks.partition_point(|h| h.new.end <= line);
    if hunks.get(after).is_some_and(|h| h.new.contains(&line)) {
        return None;
    }
    let Some(before) = after.checked_sub(1).map(|i| &hunks[i]) else {
        return Some(line);
    };
    Some(before.old.end + (line - before.new.end))
}

/// How long ago, roughly.
fn ago(seconds: i64) -> String {
    const MINUTE: i64 = 60;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;
    let units = [
        (365 * DAY, t!("a year ago"), n!("{n} years ago")),
        (30 * DAY, t!("a month ago"), n!("{n} months ago")),
        (7 * DAY, t!("a week ago"), n!("{n} weeks ago")),
        (DAY, t!("a day ago"), n!("{n} days ago")),
        (HOUR, t!("an hour ago"), n!("{n} hours ago")),
        (MINUTE, t!("a minute ago"), n!("{n} minutes ago")),
    ];
    for (unit, one, many) in units {
        match seconds / unit {
            n if n <= 0 => {}
            1 => return one.to_owned(),
            n => return editor_i18n::fill(editor_i18n::text(many), &[("n", &n)]),
        }
    }
    t!("just now").to_owned()
}

impl App {
    /// The document whose lines are looked for, if it has any in the last
    /// commit.
    pub(super) fn blamed(&self) -> Option<DocId> {
        let id = self.ws.active_id();
        let path = self.doc().buffer().path()?;
        let snapshot = self.git.snapshot.as_ref()?;
        let new = matches!(
            snapshot.status(path),
            Some(Status::New | Status::Untracked | Status::Conflict)
        );
        let wanted = self.settings.config.editor.blame
            && !new
            && snapshot.last.is_some()
            && self.ws.root().is_some_and(|r| path.starts_with(r))
            && !self.huge.contains(id);
        wanted.then_some(id)
    }

    /// Reads the blame of the active document, if it is of another file or
    /// commit. One at a time: they may take seconds.
    pub(super) fn sync_blame(&mut self) -> Task<Message> {
        self.git.blames.retain(|id, _| self.ws.get(*id).is_some());
        let Some(id) = self.blamed().filter(|_| !self.git.blaming) else {
            return Task::none();
        };
        let last = self.git.snapshot.as_ref().and_then(|s| s.last.as_ref());
        let (Some(path), Some(&(commit, _)), Some(root)) =
            (self.doc().buffer().path(), last, self.ws.root())
        else {
            return Task::none();
        };
        let known = self.git.blames.get(&id);
        if known.is_some_and(|b| b.path == path && b.commit == commit) {
            return Task::none();
        }
        let (path, root) = (path.to_path_buf(), root.to_path_buf());
        let git_path = self.git_path();
        let reading = DocBlame {
            path: path.clone(),
            commit,
            blame: None,
        };
        self.git.blames.insert(id, reading);
        self.git.blaming = true;
        background(
            move || Blame::read(&root, &path, git_path.as_deref()),
            move |result| {
                let blame = match result {
                    Some(Ok(blame)) => Some(blame),
                    // An ignored file, for one.
                    Some(Err(e)) => {
                        tracing::debug!("git blame: {e}");
                        None
                    }
                    None => None,
                };
                Msg::Blame(id, commit, blame)
            },
        )
    }

    pub(super) fn blame_read(&mut self, id: DocId, commit: Oid, blame: Option<Blame>) {
        self.git.blaming = false;
        if let Some(entry) = self.git.blames.get_mut(&id)
            && entry.commit == commit
        {
            entry.blame = blame;
        }
    }

    /// Where `line` of the active document comes from: None if unknown, or
    /// Some(None) if it is not in the last commit.
    fn origin(&self, line: usize) -> Option<Option<(&Origin, usize)>> {
        let id = self.blamed()?;
        let blame = self.git.blames.get(&id)?;
        if self.doc().buffer().path() != Some(&blame.path) {
            return None;
        }
        // While a new diff is computed the last one is close enough.
        let diff = self.git.diff(id, Against::Head)?;
        diff.base.as_ref()?;
        let blame = blame.blame.as_ref()?;
        let Some(old) = old_line(&diff.hunks, line) else {
            return Some(None);
        };
        // The empty line at the end is in no commit.
        blame.line(old).map(Some)
    }

    /// For the status bar: in short, and the whole.
    pub(crate) fn blame_words(&self, line: usize) -> Option<(String, String)> {
        let Some((origin, _)) = self.origin(line)? else {
            let words = t!("Not committed yet").to_owned();
            return Some((words.clone(), words));
        };
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
        let ago = ago(i64::try_from(now.as_secs()).ok()? - origin.time);
        let Origin {
            author,
            summary,
            date,
            oid,
            ..
        } = origin;
        Some((
            format!("{author}, {ago} · {summary}"),
            format!("{summary}\n{author}, {date} · {}", oid.short()),
        ))
    }

    /// What the commit of the line of the cursor did to this file.
    pub(crate) fn open_line_commit(&mut self) -> Task<Message> {
        let line = self.doc().rope().char_to_line(self.primary().head);
        let found = self.origin(line);
        let Some(Some((origin, line))) = found else {
            self.notice = Some(match found {
                Some(_) => t!("This line is not committed yet").to_owned(),
                None => t!("The commit of this line is not known").to_owned(),
            });
            return Task::none();
        };
        let (oid, path) = (origin.oid, origin.path.clone());
        let Some(root) = self.ws.root().map(Path::to_path_buf) else {
            return Task::none();
        };
        background(
            move || CommitFiles::read(&root, oid),
            move |files| Msg::LineCommit(oid, path.clone(), line, files.and_then(Result::ok)),
        )
    }

    pub(super) fn line_commit_read(
        &mut self,
        oid: Oid,
        path: &Path,
        line: usize,
        files: Option<CommitFiles>,
    ) -> Task<Message> {
        let found = files.and_then(|files| {
            let index = files.files.iter().position(|f| f.path == path)?;
            Some((index, files.parent, files.files.into_iter().nth(index)?))
        });
        let Some((index, parent, file)) = found else {
            self.notice = Some(tf!("Commit {id} cannot be read", id = oid.short()));
            return Task::none();
        };
        self.show_past((oid, index), parent, file, Some(line))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_found_in_the_last_commit() {
        let hunk = |old, new| Hunk { old, new };
        // Two lines added at 2, then line 5 changed, then two removed at 8.
        let hunks = [hunk(2..2, 2..4), hunk(3..4, 5..6), hunk(6..8, 8..8)];
        let found: Vec<_> = (0..10).map(|l| old_line(&hunks, l)).collect();
        let expected = [Some(0), Some(1), None, None, Some(2), None, Some(4)];
        assert_eq!(found[..7], expected);
        assert_eq!(found[7..], [Some(5), Some(8), Some(9)]);
        assert_eq!(old_line(&[], 3), Some(3));
    }

    #[test]
    fn times_are_rough() {
        for (seconds, words) in [
            (-5, "adesso"),
            (59, "adesso"),
            (60, "un minuto fa"),
            (7300, "2 ore fa"),
            (86_400 * 8, "una settimana fa"),
            (86_400 * 800, "2 anni fa"),
        ] {
            assert_eq!(ago(seconds), words);
        }
    }
}
