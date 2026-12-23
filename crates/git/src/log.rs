//! I commit precedenti, dal più recente, con le etichette dei branch e le
//! linee del grafo.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use gix::bstr::ByteSlice;
use gix::date::time::CustomFormat;
use gix::traverse::commit::simple::CommitTimeOrder::NewestFirst;

use crate::{Oid, discover};

/// How dates are written, for `git --date` too.
pub(crate) fn date() -> &'static str {
    t!("%Y-%m-%d %H:%M")
}

pub(crate) fn date_format() -> CustomFormat {
    CustomFormat::new(date())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RefKind {
    /// The branch in use (or `HEAD`, when detached).
    Current,
    Branch,
    Remote,
    Tag,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub oid: Oid,
    /// The first line of the message.
    pub summary: String,
    pub message: String,
    pub author: String,
    pub date: String,
    /// In no branch of a remote (false if there are none).
    pub local_only: bool,
    pub refs: Vec<(RefKind, String)>,
    pub graph: Graph,
}

/// The lines of the graph around a commit, in columns: each goes from one
/// column to another, above (`up`: from the row before to this) and below.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Graph {
    /// Where the commit is.
    pub column: usize,
    pub up: Vec<(usize, usize)>,
    pub down: Vec<(usize, usize)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Log {
    pub commits: Vec<Commit>,
    /// There are older ones.
    pub more: bool,
}

impl Log {
    /// The last `limit` commits of the current branch and of the remote one
    /// it follows; None without a repository.
    pub fn read(folder: &Path, limit: usize) -> Result<Option<Self>, String> {
        let Some(repo) = discover(folder) else {
            return Ok(None);
        };
        read(&repo, limit).map(Some).map_err(|e| e.to_string())
    }
}

fn read(repo: &gix::Repository, limit: usize) -> gix::Result<Log> {
    // No commits yet.
    let Ok(head) = repo.head_id().map(gix::Id::detach) else {
        return Ok(Log::default());
    };
    let current = repo.head_name()?;
    let mut refs: HashMap<gix::ObjectId, Vec<(RefKind, String)>> = HashMap::new();
    let mut remotes = Vec::new();
    let platform = repo.references()?;
    let all = [
        (RefKind::Branch, platform.local_branches()?),
        (RefKind::Remote, platform.remote_branches()?),
        (RefKind::Tag, platform.tags()?),
    ];
    for (kind, iter) in all {
        // A broken reference is not worth the whole list.
        for mut reference in iter.filter_map(Result::ok) {
            let name = reference.name().shorten().to_str_lossy().into_owned();
            let is_current = current
                .as_ref()
                .is_some_and(|c| c.as_ref() == reference.name());
            let Ok(id) = reference.peel_to_id().map(gix::Id::detach) else {
                continue;
            };
            if kind == RefKind::Remote {
                remotes.push(id);
                // Only another name of the main branch.
                if name.ends_with("/HEAD") {
                    continue;
                }
            }
            let kind = if is_current { RefKind::Current } else { kind };
            refs.entry(id).or_default().push((kind, name));
        }
    }
    if current.is_none() {
        let head_refs = refs.entry(head).or_default();
        head_refs.push((RefKind::Current, "HEAD".to_owned()));
    }

    let mut tips = vec![head];
    tips.extend(upstream(repo).filter(|id| *id != head));

    // By time: the topological orders read the whole history first.
    let sorting = gix::revision::walk::Sorting::ByCommitTime(NewestFirst);
    let mut local = HashSet::new();
    if !remotes.is_empty() {
        let walk = repo.rev_walk([head]).sorting(sorting).with_hidden(remotes);
        for info in walk.all()?.take(limit) {
            local.insert(info?.id);
        }
    }
    let mut log = Log::default();
    let mut lanes = Lanes::default();
    for info in repo.rev_walk(tips).sorting(sorting).all()? {
        if log.commits.len() == limit {
            log.more = true;
            break;
        }
        let info = info?;
        let commit = info.object()?;
        let message = commit.message_raw_sloppy().to_str_lossy();
        let message = message.trim().to_owned();
        let author = commit.author()?;
        let mut names = refs.remove(&info.id).unwrap_or_default();
        names.sort();
        log.commits.push(Commit {
            oid: Oid(info.id),
            summary: message.lines().next().unwrap_or_default().to_owned(),
            author: author.name.to_str_lossy().trim().to_owned(),
            date: author
                .time()
                .map(|t| t.format_or_unix(date_format()))
                .unwrap_or_default(),
            local_only: local.contains(&info.id),
            refs: names,
            graph: lanes.next(info.id, &info.parent_ids),
            message,
        });
    }
    Ok(log)
}

/// Where the remote branch followed by the current one is.
fn upstream(repo: &gix::Repository) -> Option<gix::ObjectId> {
    let name = repo.head_name().ok()??;
    let name = repo.branch_remote_tracking_ref_name(name.as_ref(), gix::remote::Direction::Fetch);
    let mut upstream = repo.find_reference(name?.ok()?.as_ref()).ok()?;
    upstream.peel_to_id().ok().map(gix::Id::detach)
}

/// Counted up to here.
pub const MAX_AWAY: usize = 1000;

/// The commits to push and those to pull, as of the last fetch; None without
/// a remote branch to follow.
pub(crate) fn away(repo: &gix::Repository) -> Option<(usize, usize)> {
    let (head, upstream) = (repo.head_id().ok()?.detach(), upstream(repo)?);
    if head == upstream {
        return Some((0, 0));
    }
    let count = |from, hidden| {
        let walk = repo.rev_walk([from]).with_hidden([hidden]).all().ok()?;
        Some(walk.take(MAX_AWAY).filter_map(Result::ok).count())
    };
    Some((count(head, upstream)?, count(upstream, head)?))
}

/// The columns of the graph: each waits for a commit, the parent of one
/// already seen.
#[derive(Debug)]
struct Lanes<T> {
    waiting: Vec<Option<T>>,
    seen: HashSet<T>,
}

impl<T> Default for Lanes<T> {
    fn default() -> Self {
        Self {
            waiting: Vec::new(),
            seen: HashSet::new(),
        }
    }
}

impl<T: Copy + Eq + std::hash::Hash> Lanes<T> {
    fn free(&mut self) -> usize {
        match self.waiting.iter().position(Option::is_none) {
            Some(i) => i,
            None => {
                self.waiting.push(None);
                self.waiting.len() - 1
            }
        }
    }

    fn next(&mut self, id: T, parents: &[T]) -> Graph {
        self.seen.insert(id);
        let expected = self.waiting.iter().position(|w| *w == Some(id));
        let column = expected.unwrap_or_else(|| self.free());
        let mut graph = Graph {
            column,
            ..Graph::default()
        };
        // Those waiting for this commit meet in it, the others go on.
        for (i, lane) in self.waiting.iter_mut().enumerate() {
            if *lane == Some(id) {
                graph.up.push((i, column));
                *lane = None;
            } else if lane.is_some() {
                graph.up.push((i, i));
                graph.down.push((i, i));
            }
        }
        for (n, parent) in parents.iter().enumerate() {
            // With wrong clocks a parent may have come before its child.
            if self.seen.contains(parent) {
                continue;
            }
            let lane = match self.waiting.iter().position(|w| *w == Some(*parent)) {
                Some(lane) if n > 0 => lane,
                _ if n == 0 => column,
                _ => {
                    // The column of the commit is for its first parent.
                    let lane = self.free();
                    if lane == column && self.waiting[column].is_none() {
                        self.waiting.push(None);
                        self.waiting.len() - 1
                    } else {
                        lane
                    }
                }
            };
            self.waiting[lane] = Some(*parent);
            graph.down.push((column, lane));
        }
        while self.waiting.last().is_some_and(Option::is_none) {
            self.waiting.pop();
        }
        graph
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_straight_history_is_one_line() {
        let mut lanes = Lanes::default();
        let line = |up: &[_], down: &[_]| Graph {
            column: 0,
            up: up.to_vec(),
            down: down.to_vec(),
        };
        assert_eq!(lanes.next(3, &[2]), line(&[], &[(0, 0)]));
        assert_eq!(lanes.next(2, &[1]), line(&[(0, 0)], &[(0, 0)]));
        assert_eq!(lanes.next(1, &[]), line(&[(0, 0)], &[]));
    }

    #[test]
    fn a_branch_leaves_and_comes_back() {
        let mut lanes = Lanes::default();
        // 5 merges 3 into 4; both come from 1.
        let merge = lanes.next(5, &[4, 3]);
        assert_eq!(merge.down, [(0, 0), (0, 1)]);
        let main = lanes.next(4, &[1]);
        assert_eq!((main.column, main.up), (0, vec![(0, 0), (1, 1)]));
        let side = lanes.next(3, &[1]);
        assert_eq!((side.column, side.down), (1, vec![(0, 0), (1, 1)]));
        let base = lanes.next(1, &[]);
        assert_eq!((base.column, base.up), (0, vec![(0, 0), (1, 0)]));
        assert_eq!(base.down, []);
    }

    /// Every line that leaves a row reaches the next one.
    #[test]
    fn lines_are_never_broken() {
        let mut seed = 11_u32;
        let mut random = move |n: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) % n
        };
        for _ in 0..200 {
            let mut lanes = Lanes::default();
            let mut before: Vec<usize> = Vec::new();
            for id in (0..20_u32).rev() {
                let mut parents: Vec<u32> = Vec::new();
                for _ in 0..random(4) {
                    let parent = if id == 0 { break } else { random(id) };
                    if !parents.contains(&parent) {
                        parents.push(parent);
                    }
                }
                let graph = lanes.next(id, &parents);
                let mut up: Vec<usize> = graph.up.iter().map(|l| l.0).collect();
                up.sort_unstable();
                assert_eq!(up, before, "{id} {parents:?}");
                before = graph.down.iter().map(|l| l.1).collect();
                before.sort_unstable();
                before.dedup();
            }
            assert_eq!(before, []);
        }
    }
}
