//! Registro dei server: quale programma serve quali linguaggi.
//!
//! Aggiungere un server = una voce in [`SERVERS`]. I linguaggi sono i nomi
//! del registro di `editor-syntax` (`LanguageConfig::name`).

use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct ServerConfig {
    /// Shown in the status bar and the log.
    pub name: &'static str,
    pub command: &'static str,
    pub args: &'static [&'static str],
    /// `(language of editor-syntax, LSP languageId)`.
    pub languages: &'static [(&'static str, &'static str)],
}

pub static SERVERS: &[ServerConfig] = &[
    ServerConfig {
        name: "rust-analyzer",
        command: "rust-analyzer",
        args: &[],
        languages: &[("Rust", "rust")],
    },
    ServerConfig {
        name: "pyright",
        command: "pyright-langserver",
        args: &["--stdio"],
        languages: &[("Python", "python")],
    },
    ServerConfig {
        name: "typescript-language-server",
        command: "typescript-language-server",
        args: &["--stdio"],
        languages: &[
            ("TypeScript", "typescript"),
            ("TSX", "typescriptreact"),
            ("JavaScript", "javascript"),
        ],
    },
];

/// The server for files of `language` among `servers`, and the languageId
/// of `path`.
pub fn for_language(
    servers: &'static [ServerConfig],
    language: &str,
    path: &Path,
) -> Option<(&'static ServerConfig, &'static str)> {
    servers.iter().find_map(|s| {
        let &(_, id) = s.languages.iter().find(|(l, _)| *l == language)?;
        // JSX shares the JavaScript grammar but has its own languageId.
        let id = match (id, path.extension().and_then(|e| e.to_str())) {
            ("javascript", Some("jsx")) => "javascriptreact",
            _ => id,
        };
        Some((s, id))
    })
}

/// The program `command` as found in `PATH` (on Windows also with the
/// extensions of `PATHEXT`: npm installs servers as `.cmd` scripts, which
/// `Command` would not find by name).
pub fn find_program(command: &str) -> Option<PathBuf> {
    let path = Path::new(command);
    if path.components().count() > 1 {
        return path.is_file().then(|| path.to_path_buf());
    }
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_owned())
            .split(';')
            .filter(|e| !e.is_empty())
            .map(str::to_owned)
            .collect()
    } else {
        Vec::new()
    };
    let dirs = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&dirs) {
        let candidate = dir.join(command);
        if !cfg!(windows) && candidate.is_file() {
            return Some(candidate);
        }
        for ext in &exts {
            let mut name = candidate.clone().into_os_string();
            name.push(ext);
            let candidate = PathBuf::from(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_map_to_servers() {
        let id = |lang: &str, path: &str| {
            for_language(SERVERS, lang, Path::new(path)).map(|(s, id)| (s.name, id))
        };
        assert_eq!(id("Rust", "a.rs"), Some(("rust-analyzer", "rust")));
        assert_eq!(id("Python", "a.py"), Some(("pyright", "python")));
        assert_eq!(
            id("TSX", "a.tsx"),
            Some(("typescript-language-server", "typescriptreact"))
        );
        assert_eq!(
            id("JavaScript", "a.jsx"),
            Some(("typescript-language-server", "javascriptreact"))
        );
        assert_eq!(id("TOML", "Cargo.toml"), None);
    }

    #[test]
    fn missing_programs_are_not_found() {
        assert_eq!(find_program("programma-che-non-esiste-davvero"), None);
        // The test binary itself, by path.
        let exe = std::env::current_exe().unwrap();
        assert_eq!(find_program(exe.to_str().unwrap()), Some(exe));
    }
}
