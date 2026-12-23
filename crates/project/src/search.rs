//! Ricerca nei file del progetto: `ignore` (parallelo, `.gitignore`, filtri
//! glob include/escludi) + `grep-searcher` per trovare le righe candidate, poi
//! il `Searcher` dell'editor per le occorrenze (stessa semantica della barra di
//! ricerca: parola intera, regex). I documenti aperti si cercano in memoria.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use editor_core::encoding::{self, Encoding};
use editor_core::line_ending;
use editor_core::ropey::Rope;
use editor_core::search::{SearchQuery, Searcher};
use grep_matcher::LineTerminator;
use grep_regex::RegexMatcherBuilder;
use grep_searcher::sinks::Lossy;
use grep_searcher::{BinaryDetection, SearcherBuilder};
use ignore::overrides::{Override, OverrideBuilder};
use ignore::{WalkBuilder, WalkState};

/// More matches than this: the search stops (the panel says so).
pub const MAX_MATCHES: usize = 10_000;
/// Longer lines are cut in the preview.
const MAX_LINE_CHARS: usize = 1000;

#[derive(Debug, Clone, Default)]
pub struct Query {
    pub search: SearchQuery,
    /// Comma-separated globs: only matching files (`*.rs, src`).
    pub include: String,
    /// Comma-separated globs: these files and folders are skipped.
    pub exclude: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineMatch {
    /// From 0.
    pub line: usize,
    /// The line without `\n` (cut after `MAX_LINE_CHARS`).
    pub text: String,
    /// Matches in chars of `text`.
    pub ranges: Vec<(usize, usize)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMatches {
    pub path: PathBuf,
    pub lines: Vec<LineMatch>,
}

impl FileMatches {
    pub fn count(&self) -> usize {
        self.lines.iter().map(|l| l.ranges.len()).sum()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Outcome {
    /// Stopped at `MAX_MATCHES`.
    pub truncated: bool,
    /// Files and folders that could not be read: their matches are missing.
    pub unreadable: usize,
    pub cancelled: bool,
}

fn split_globs(text: &str) -> impl Iterator<Item = &str> {
    text.split(',').map(str::trim).filter(|g| !g.is_empty())
}

/// The include and exclude globs, with gitignore syntax relative to the
/// root; a folder includes what is inside it.
pub fn overrides(root: &Path, include: &str, exclude: &str) -> Result<Override, String> {
    let mut builder = OverrideBuilder::new(root);
    let mut add = |glob: &str| {
        builder
            .add(glob)
            .map(drop)
            .map_err(|e| tf!("invalid filter \"{glob}\": {e}", glob, e))
    };
    for glob in split_globs(include) {
        let glob = glob.trim_end_matches('/');
        add(glob)?;
        // A folder: its files (an override does not look at parents).
        add(&format!("{glob}/**"))?;
    }
    for glob in split_globs(exclude) {
        add(&format!("!{}", glob.trim_end_matches('/')))?;
    }
    builder.build().map_err(|e| e.to_string())
}

/// The matching lines of `text`, a document open in the editor.
fn search_rope(searcher: &Searcher, rope: &Rope, cancel: &AtomicBool) -> Vec<LineMatch> {
    let Some(matches) = searcher.find_all(rope, || cancel.load(Ordering::Relaxed)) else {
        return Vec::new();
    };
    let mut lines: Vec<LineMatch> = Vec::new();
    for (from, to) in matches {
        let line = rope.char_to_line(from);
        let start = rope.line_to_char(line);
        // Of a match on several lines, what is on the first.
        let end = start + rope.line(line).len_chars();
        let end = if to >= end {
            end.saturating_sub(1).max(from)
        } else {
            to
        };
        let range = (from - start, end - start);
        match lines.last_mut() {
            Some(last) if last.line == line => last.ranges.push(range),
            _ => {
                let text: String = rope.line(line).chars().filter(|&c| c != '\n').collect();
                lines.push(LineMatch {
                    line,
                    text,
                    ranges: vec![range],
                });
            }
        }
    }
    lines
}

/// The matches in a file read whole, if its encoding is among those `asked`.
fn search_decoded(
    searcher: &Searcher,
    path: &Path,
    asked: impl Fn(Encoding) -> bool,
    cancel: &AtomicBool,
) -> Option<Vec<LineMatch>> {
    let (text, encoding) = encoding::read(path).ok()?;
    if !asked(encoding) || text.contains('\0') {
        return None;
    }
    let rope = Rope::from_str(&line_ending::normalize(&text));
    Some(search_rope(searcher, &rope, cancel))
}

fn cut(mut line: LineMatch) -> LineMatch {
    if let Some((byte, _)) = line.text.char_indices().nth(MAX_LINE_CHARS) {
        line.text.truncate(byte);
        line.ranges.retain(|&(_, to)| to <= MAX_LINE_CHARS);
    }
    line
}

/// Searches every file under `root` (in parallel), calling `on_file` for
/// each file with matches, as soon as it is done. `open` holds the
/// documents open in the editor (their text may differ from the disk's).
pub fn search(
    root: &Path,
    query: &Query,
    open: &HashMap<PathBuf, Rope>,
    cancel: &AtomicBool,
    on_file: &(dyn Fn(FileMatches) + Sync),
) -> Result<Outcome, String> {
    let searcher = Searcher::new(query.search.clone()).map_err(|e| e.to_string())?;
    if searcher.is_empty() {
        return Ok(Outcome::default());
    }
    let matcher = RegexMatcherBuilder::new()
        .case_insensitive(!query.search.case_sensitive)
        // `$` also before `\r\n`, as in the editor, whose text has no `\r`.
        .crlf(true)
        // The searcher strips only `\r\n` before matching a single line.
        .multi_line(true)
        // It refuses a `\n`: those files are read whole.
        .build(if searcher.is_multiline() {
            ""
        } else {
            searcher.pattern()
        })
        .map_err(|e| e.to_string())?;
    let overrides = overrides(root, &query.include, &query.exclude)?;
    let accents = !query.search.text.is_ascii();
    let found = AtomicUsize::new(0);
    let truncated = AtomicBool::new(false);
    let unreadable = AtomicUsize::new(0);
    WalkBuilder::new(root)
        .hidden(false)
        .require_git(false)
        .overrides(overrides)
        .filter_entry(|e| e.file_name() != ".git")
        .build_parallel()
        .run(|| {
            let mut grep = SearcherBuilder::new()
                .line_number(true)
                // Must be the matcher's; lines still end at every `\n`.
                .line_terminator(LineTerminator::crlf())
                .binary_detection(BinaryDetection::quit(0))
                .build();
            let (matcher, searcher) = (&matcher, &searcher);
            let (found, truncated, unreadable) = (&found, &truncated, &unreadable);
            Box::new(move |entry| {
                if cancel.load(Ordering::Relaxed) || truncated.load(Ordering::Relaxed) {
                    return WalkState::Quit;
                }
                let Ok(entry) = entry else {
                    unreadable.fetch_add(1, Ordering::Relaxed);
                    return WalkState::Continue;
                };
                if !entry.file_type().is_some_and(|t| t.is_file()) {
                    return WalkState::Continue;
                }
                let path = entry.path();
                let lines = if let Some(rope) = open.get(path) {
                    search_rope(searcher, rope, cancel)
                } else if searcher.is_multiline() {
                    search_decoded(searcher, path, |_| true, cancel).unwrap_or_default()
                } else {
                    let mut lines = Vec::new();
                    let result = grep.search_path(
                        matcher,
                        path,
                        Lossy(|number, line| {
                            let text = line.trim_end_matches(['\n', '\r']);
                            let ranges = searcher.find_in_line(text);
                            if !ranges.is_empty() {
                                lines.push(LineMatch {
                                    line: usize::try_from(number).unwrap_or(1).saturating_sub(1),
                                    text: text.to_owned(),
                                    ranges,
                                });
                            }
                            Ok(!cancel.load(Ordering::Relaxed))
                        }),
                    );
                    // A file deleted meanwhile is not missing.
                    if result.is_err_and(|e| e.kind() != io::ErrorKind::NotFound) {
                        unreadable.fetch_add(1, Ordering::Relaxed);
                    }
                    let garbled = lines.iter().any(|l| l.text.contains('\u{fffd}'));
                    // Byte by byte its accents are not those of the query.
                    let asked = |e| e == Encoding::Windows1252;
                    let decoded =
                        (accents || garbled).then(|| search_decoded(searcher, path, asked, cancel));
                    decoded.flatten().unwrap_or(lines)
                };
                if lines.is_empty() {
                    return WalkState::Continue;
                }
                let file = FileMatches {
                    path: path.to_path_buf(),
                    lines: lines.into_iter().map(cut).collect(),
                };
                let total = found.fetch_add(file.count(), Ordering::Relaxed) + file.count();
                on_file(file);
                if total >= MAX_MATCHES {
                    truncated.store(true, Ordering::Relaxed);
                    return WalkState::Quit;
                }
                WalkState::Continue
            })
        });
    Ok(Outcome {
        truncated: truncated.load(Ordering::Relaxed),
        unreadable: unreadable.load(Ordering::Relaxed),
        cancelled: cancel.load(Ordering::Relaxed),
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("editor-search-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn file(&self, rel: &str, text: &str) {
            let path = self.0.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn project(name: &str) -> TempDir {
        let dir = TempDir::new(name);
        dir.file(".gitignore", "target/\n");
        dir.file("a.rs", "fn foo() {}\nlet foo_bar = 1;\n");
        dir.file("b.txt", "foo\r\nFOO\r\n");
        dir.file("src/c.rs", "// foo foo\n");
        dir.file("src/deep/d.md", "foo\n");
        dir.file("target/e.rs", "foo\n");
        dir.file("bin.dat", "foo\0\0\0");
        dir
    }

    fn query(text: &str, include: &str, exclude: &str) -> Query {
        Query {
            search: SearchQuery {
                text: text.to_owned(),
                case_sensitive: true,
                ..SearchQuery::default()
            },
            include: include.to_owned(),
            exclude: exclude.to_owned(),
        }
    }

    #[test]
    fn accents_are_found_in_any_encoding() {
        let dir = TempDir::new("encodings");
        dir.file("utf8.txt", "perché foo\n");
        std::fs::write(dir.0.join("latin.txt"), b"x\r\nperch\xe9 foo\r\n").unwrap();
        let utf16 = "perché foo\n".encode_utf16().flat_map(u16::to_le_bytes);
        let utf16: Vec<u8> = [0xff, 0xfe].into_iter().chain(utf16).collect();
        std::fs::write(dir.0.join("utf16.txt"), utf16).unwrap();
        for text in ["perché", "foo"] {
            let found = Mutex::new(Vec::new());
            let never = AtomicBool::new(false);
            search(
                &dir.0,
                &query(text, "", ""),
                &HashMap::new(),
                &never,
                &|f| {
                    found.lock().unwrap().push(f);
                },
            )
            .unwrap();
            let found = found.into_inner().unwrap();
            assert_eq!(found.len(), 3, "{text}");
            for file in found {
                assert_eq!(file.lines[0].text, "perché foo", "{text}");
            }
        }
    }

    /// Relative paths with their match counts, sorted.
    fn run(dir: &TempDir, q: &Query, open: &HashMap<PathBuf, Rope>) -> Vec<(String, usize)> {
        let found = Mutex::new(Vec::new());
        let outcome = search(&dir.0, q, open, &AtomicBool::new(false), &|f| {
            let rel = f
                .path
                .strip_prefix(&dir.0)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            found.lock().unwrap().push((rel, f.count()));
        })
        .unwrap();
        assert_eq!(outcome, Outcome::default());
        let mut found = found.into_inner().unwrap();
        found.sort();
        found
    }

    fn pairs(list: &[(&str, usize)]) -> Vec<(String, usize)> {
        list.iter().map(|(p, n)| ((*p).to_owned(), *n)).collect()
    }

    #[cfg(unix)]
    #[test]
    fn what_cannot_be_read_is_counted() {
        use std::os::unix::fs::PermissionsExt;
        let dir = project("unreadable");
        let mode = |rel: &str, mode| {
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(dir.0.join(rel), mode).unwrap();
        };
        mode("a.rs", 0o000);
        mode("src/deep", 0o000);
        let found = AtomicUsize::new(0);
        let none = HashMap::new();
        let q = query("foo", "", "");
        let outcome = search(&dir.0, &q, &none, &AtomicBool::new(false), &|f| {
            found.fetch_add(f.count(), Ordering::Relaxed);
        });
        mode("src/deep", 0o755);
        assert_eq!(outcome.unwrap().unreadable, 2);
        // The rest is still found: b.txt and src/c.rs.
        assert_eq!(found.into_inner(), 3);
    }

    #[test]
    fn matches_on_several_lines() {
        let dir = TempDir::new("multiline");
        dir.file("dos.txt", "a {\r\n}\r\nb {\r\n}\r\n");
        dir.file("binario.bin", "a {\n}\0");
        let mut q = query(r"\{\n\}", "", "");
        q.search.regex = true;
        assert_eq!(run(&dir, &q, &HashMap::new()), pairs(&[("dos.txt", 2)]));
        let open = HashMap::from([(dir.0.join("dos.txt"), Rope::from_str("x {\n}"))]);
        assert_eq!(run(&dir, &q, &open), pairs(&[("dos.txt", 1)]));
        let s = Searcher::new(q.search).unwrap();
        let rope = Rope::from_str("a {\n}\nb");
        let found = search_rope(&s, &rope, &AtomicBool::new(false));
        assert_eq!(
            (found[0].text.as_str(), &found[0].ranges[..]),
            ("a {", &[(2, 3)][..])
        );
    }

    #[test]
    fn line_anchors_in_crlf_files() {
        let dir = TempDir::new("crlf");
        dir.file("dos.txt", "foo\r\nfoo bar\r\n\r\nfoo");
        dir.file("unix.txt", "foo\nfoo bar\n\nfoo");
        let regex = |text: &str| {
            let mut q = query(text, "", "");
            q.search.regex = true;
            run(&dir, &q, &HashMap::new())
        };
        for (text, n) in [("foo$", 2), ("^foo", 3), ("^foo$", 2), ("o.bar$", 1)] {
            assert_eq!(regex(text), pairs(&[("dos.txt", n), ("unix.txt", n)]));
        }
    }

    #[test]
    fn glob_filters() {
        let dir = project("glob");
        let none = HashMap::new();
        // Ignored folders and binary files are skipped.
        assert_eq!(
            run(&dir, &query("foo", "", ""), &none),
            pairs(&[
                ("a.rs", 2),
                ("b.txt", 1),
                ("src/c.rs", 2),
                ("src/deep/d.md", 1)
            ])
        );
        assert_eq!(
            run(&dir, &query("foo", "*.rs", ""), &none),
            pairs(&[("a.rs", 2), ("src/c.rs", 2)])
        );
        // A folder includes what is inside; several globs with commas.
        assert_eq!(
            run(&dir, &query("foo", "src, *.txt", ""), &none),
            pairs(&[("b.txt", 1), ("src/c.rs", 2), ("src/deep/d.md", 1)])
        );
        assert_eq!(
            run(&dir, &query("foo", "src/**/*.md", ""), &none),
            pairs(&[("src/deep/d.md", 1)])
        );
        assert_eq!(
            run(&dir, &query("foo", "", "src/, *.txt"), &none),
            pairs(&[("a.rs", 2)])
        );
        assert_eq!(
            run(&dir, &query("foo", "*.rs", "deep, c.rs"), &none),
            pairs(&[("a.rs", 2)])
        );
        let bad = search(
            &dir.0,
            &query("foo", "[", ""),
            &none,
            &AtomicBool::new(false),
            &|_| {},
        );
        assert!(bad.unwrap_err().contains("filtro non valido"));
    }

    #[test]
    fn options_and_open_documents() {
        let dir = project("options");
        let none = HashMap::new();
        let mut q = query("foo", "", "");
        q.search.whole_word = true;
        q.search.case_sensitive = false;
        // foo_bar is not a whole word; FOO is a match without case.
        assert_eq!(
            run(&dir, &q, &none),
            pairs(&[
                ("a.rs", 1),
                ("b.txt", 2),
                ("src/c.rs", 2),
                ("src/deep/d.md", 1)
            ])
        );
        let mut q = query(r"f(o+)\(", "", "");
        q.search.regex = true;
        assert_eq!(run(&dir, &q, &none), pairs(&[("a.rs", 1)]));
        // An open document is searched as it is in the editor.
        let open = HashMap::from([(dir.0.join("a.rs"), Rope::from_str("x\nfoo foo foo\n"))]);
        let found = Mutex::new(Vec::new());
        search(
            &dir.0,
            &query("foo", "a.rs", ""),
            &open,
            &AtomicBool::new(false),
            &|f| {
                found.lock().unwrap().push(f);
            },
        )
        .unwrap();
        let found = found.into_inner().unwrap();
        assert_eq!(
            found[0].lines,
            [LineMatch {
                line: 1,
                text: "foo foo foo".to_owned(),
                ranges: vec![(0, 3), (4, 7), (8, 11)],
            }]
        );
    }

    #[test]
    fn lines_and_columns_are_in_chars() {
        let dir = TempDir::new("chars");
        dir.file("x.txt", "uno\nè foo è foo\r\n");
        let found = Mutex::new(Vec::new());
        search(
            &dir.0,
            &query("foo", "", ""),
            &HashMap::new(),
            &AtomicBool::new(false),
            &|f| {
                found.lock().unwrap().push(f);
            },
        )
        .unwrap();
        let found = found.into_inner().unwrap();
        assert_eq!(
            found[0].lines,
            [LineMatch {
                line: 1,
                text: "è foo è foo".to_owned(),
                ranges: vec![(2, 5), (8, 11)],
            }]
        );
    }

    #[test]
    fn cancelled_searches_stop() {
        let dir = project("cancel");
        let cancel = AtomicBool::new(true);
        let outcome = search(
            &dir.0,
            &query("foo", "", ""),
            &HashMap::new(),
            &cancel,
            &|_| {
                panic!("no results after cancel");
            },
        )
        .unwrap();
        assert!(outcome.cancelled);
    }
}
