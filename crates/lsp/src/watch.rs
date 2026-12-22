//! `workspace/didChangeWatchedFiles`: the watchers a server registers
//! (`client/registerCapability`) and which file events they want.

use std::path::{Path, PathBuf};

use globset::{GlobBuilder, GlobMatcher};
use lsp_types::{
    DidChangeWatchedFilesRegistrationOptions, FileChangeType, FileOperationPatternKind,
    FileOperationRegistrationOptions, GlobPattern, OneOf, RegistrationParams, UnregistrationParams,
    WatchKind,
};

use crate::uri;

pub const METHOD: &str = "workspace/didChangeWatchedFiles";

#[derive(Debug)]
struct Matcher {
    glob: GlobMatcher,
    /// Relative patterns match the path relative to this folder.
    base: Option<PathBuf>,
    kind: WatchKind,
}

#[derive(Debug, Default)]
pub struct Watchers {
    registrations: Vec<(String, Vec<Matcher>)>,
}

/// `/` separators: the patterns are written that way.
fn slashes(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Whether a server is interested in what happens to `path` as a file.
pub(crate) fn wants(options: &FileOperationRegistrationOptions, path: &Path, is_dir: bool) -> bool {
    options.filters.iter().any(|f| {
        let kind = match &f.pattern.matches {
            Some(FileOperationPatternKind::File) => !is_dir,
            Some(FileOperationPatternKind::Folder) => is_dir,
            None => true,
        };
        kind && f.scheme.as_deref().is_none_or(|s| s == "file")
            && glob(&f.pattern.glob).is_some_and(|g| g.is_match(slashes(path)))
    })
}

fn glob(pattern: &str) -> Option<GlobMatcher> {
    GlobBuilder::new(pattern)
        // `*` stops at `/`, `**` crosses folders (as LSP says).
        .literal_separator(true)
        .case_insensitive(cfg!(windows))
        .build()
        .ok()
        .map(|g| g.compile_matcher())
}

impl Watchers {
    pub fn is_empty(&self) -> bool {
        self.registrations.is_empty()
    }

    /// `client/registerCapability`: keeps those for watched files.
    pub fn register(&mut self, params: RegistrationParams) {
        for reg in params.registrations {
            if reg.method != METHOD {
                continue;
            }
            let Some(options) = reg.register_options.and_then(|o| {
                serde_json::from_value::<DidChangeWatchedFilesRegistrationOptions>(o).ok()
            }) else {
                continue;
            };
            let matchers = options
                .watchers
                .into_iter()
                .filter_map(|w| {
                    let kind = w.kind.unwrap_or(WatchKind::all());
                    let (pattern, base) = match w.glob_pattern {
                        GlobPattern::String(p) => (p, None),
                        GlobPattern::Relative(r) => {
                            let base = match &r.base_uri {
                                OneOf::Left(folder) => &folder.uri,
                                OneOf::Right(uri) => uri,
                            };
                            (r.pattern, Some(uri::to_path(base)?))
                        }
                    };
                    Some(Matcher {
                        glob: glob(&pattern)?,
                        base,
                        kind,
                    })
                })
                .collect();
            self.registrations.push((reg.id, matchers));
        }
    }

    pub fn unregister(&mut self, params: &UnregistrationParams) {
        for u in &params.unregisterations {
            self.registrations.retain(|(id, _)| *id != u.id);
        }
    }

    /// Whether some watcher wants this event.
    pub fn wants(&self, path: &Path, change: FileChangeType) -> bool {
        let bit = match change {
            FileChangeType::CREATED => WatchKind::Create,
            FileChangeType::DELETED => WatchKind::Delete,
            _ => WatchKind::Change,
        };
        let full = slashes(path);
        self.registrations
            .iter()
            .flat_map(|(_, m)| m)
            .filter(|m| m.kind.contains(bit))
            .any(|m| match &m.base {
                Some(base) => path
                    .strip_prefix(base)
                    .is_ok_and(|rel| m.glob.is_match(slashes(rel))),
                None => m.glob.is_match(&full),
            })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn register(watchers: &mut Watchers, id: &str, list: serde_json::Value) {
        let params = serde_json::from_value(json!({
            "registrations": [{
                "id": id,
                "method": METHOD,
                "registerOptions": { "watchers": list }
            }, {
                "id": "other",
                "method": "textDocument/formatting"
            }]
        }))
        .unwrap();
        watchers.register(params);
    }

    #[test]
    fn patterns_and_kinds() {
        let root = std::env::current_dir().unwrap();
        let base = uri::from_path(&root).unwrap();
        let mut w = Watchers::default();
        register(
            &mut w,
            "a",
            json!([
                { "globPattern": "**/*.rs" },
                { "globPattern": { "baseUri": base.as_str(), "pattern": "Cargo.{toml,lock}" }, "kind": 1 }
            ]),
        );
        assert!(w.wants(&root.join("src/main.rs"), FileChangeType::CHANGED));
        assert!(!w.wants(&root.join("src/main.py"), FileChangeType::CHANGED));
        assert!(w.wants(&root.join("Cargo.toml"), FileChangeType::CREATED));
        // Only creation for that one; not in subfolders (`*`-less pattern).
        assert!(!w.wants(&root.join("Cargo.toml"), FileChangeType::DELETED));
        assert!(!w.wants(&root.join("sub/Cargo.toml"), FileChangeType::CREATED));
        w.unregister(
            &serde_json::from_value(json!({
                "unregisterations": [{ "id": "a", "method": METHOD }]
            }))
            .unwrap(),
        );
        assert!(w.is_empty());
    }
}
