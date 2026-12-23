//! Chi ha scritto ogni riga di un file nell'ultimo commit (`git blame`).

use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use gix::date::Time;

use crate::remote::{ok, run};
use crate::{Names, Oid, discover, log::date_format};

/// The commit some lines come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    pub oid: Oid,
    pub author: String,
    /// Seconds since 1970.
    pub time: i64,
    pub date: String,
    pub summary: String,
    /// The file, as it was called then.
    pub path: PathBuf,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Blame {
    origins: Vec<Origin>,
    /// For each line, its origin and which line it was in that commit.
    lines: Vec<(usize, usize)>,
}

impl Blame {
    /// `file` in the last commit.
    pub fn read(folder: &Path, file: &Path, path: Option<&OsStr>) -> Result<Self, String> {
        let repo = discover(folder).ok_or(t!("No repository"))?;
        let names = Names::new(&repo, folder).ok_or(t!("No working folder"))?;
        let relative = crate::remote::relative(folder, file)?;
        let args = ["blame", "--porcelain", "HEAD", "--", &relative];
        let out = ok("git blame", run(folder, &args, path)?)?;
        Ok(parse(&out, |p| names.workdir.join(p)).map_paths(|p| names.rename(p)))
    }

    /// Where a line comes from, and its number there.
    pub fn line(&self, line: usize) -> Option<(&Origin, usize)> {
        let (origin, there) = *self.lines.get(line)?;
        Some((self.origins.get(origin)?, there))
    }

    fn map_paths(mut self, f: impl Fn(&Path) -> PathBuf) -> Self {
        for origin in &mut self.origins {
            origin.path = f(&origin.path);
        }
        self
    }
}

/// The "porcelain" format: a header with the commit for each line, followed
/// the first time by what is known of it, then the line after a tab. A path
/// comes again when a commit has lines of more files.
fn parse(out: &str, path: impl Fn(&str) -> PathBuf) -> Blame {
    let mut blame = Blame::default();
    let mut known: HashMap<(String, PathBuf), usize> = HashMap::new();
    let mut commits: HashMap<String, Origin> = HashMap::new();
    let mut current: Option<(String, Origin, usize)> = None;
    for line in out.lines() {
        if line.starts_with('\t') {
            let Some((id, origin, there)) = current.take() else {
                continue;
            };
            let at = *known
                .entry((id.clone(), origin.path.clone()))
                .or_insert_with(|| {
                    blame.origins.push(origin.clone());
                    blame.origins.len() - 1
                });
            blame.lines.push((at, there));
            commits.insert(id, origin);
            continue;
        }
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        let Some((_, origin, _)) = &mut current else {
            if let Ok(oid) = gix::ObjectId::from_hex(word.as_bytes()) {
                let origin = commits.get(word).cloned().unwrap_or_else(|| Origin {
                    oid: Oid(oid),
                    author: String::new(),
                    time: 0,
                    date: String::new(),
                    summary: String::new(),
                    path: PathBuf::new(),
                });
                let there = rest.split(' ').next().and_then(|n| n.parse::<usize>().ok());
                current = Some((
                    word.to_owned(),
                    origin,
                    there.unwrap_or(1).saturating_sub(1),
                ));
            }
            continue;
        };
        match word {
            "author" => rest.clone_into(&mut origin.author),
            "author-time" => origin.time = rest.parse().unwrap_or(0),
            "author-tz" => {
                let hours: i32 = rest.parse().unwrap_or(0);
                let time = Time {
                    seconds: origin.time,
                    offset: (hours / 100 * 60 + hours % 100) * 60,
                };
                origin.date = time.format_or_unix(date_format());
            }
            "summary" => rest.clone_into(&mut origin.summary),
            "filename" => origin.path = path(rest),
            _ => {}
        }
    }
    blame
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::tests::{git, repo, temp};

    #[test]
    fn lines_know_their_commit() {
        let tmp = temp("blame");
        let dir = tmp.0.join("repo");
        repo(&dir);
        let old = dir.join("vecchio.txt");
        let long: String = (0..20).map(|i| format!("riga {i}\n")).collect();
        std::fs::write(&old, &long).unwrap();
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", "primo"]);
        git(&dir, &["mv", "vecchio.txt", "nuovo.txt"]);
        let file = dir.join("nuovo.txt");
        std::fs::write(&file, long.replace("riga 3\n", "\tauthor finto\n")).unwrap();
        let date = "--date=2026-03-04T05:06:07+0530";
        git(&dir, &["commit", "-q", "-a", "-m", "secondo", date]);
        // What is not committed does not count.
        std::fs::write(&file, "x\n").unwrap();
        let blame = Blame::read(&dir, &file, None).unwrap();
        assert_eq!(blame.lines.len(), 20);
        let ((first, 2), (second, 3)) = (blame.line(2).unwrap(), blame.line(3).unwrap()) else {
            panic!("{blame:?}");
        };
        assert_eq!((first.summary.as_str(), &first.path), ("primo", &old));
        assert_eq!((second.summary.as_str(), &second.path), ("secondo", &file));
        assert_eq!(
            (second.author.as_str(), second.date.as_str()),
            ("t", "04/03/2026 05:06")
        );
        assert_eq!(blame.line(4), Some((first, 4)));
        assert_eq!(blame.line(20), None);
        assert!(Blame::read(&dir, &dir.join("manca"), None).is_err());
    }
}
