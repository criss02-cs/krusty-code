//! Registro dei server: quale programma serve quali linguaggi.
//!
//! Aggiungere un server = una voce in [`defaults`] (o `[languages.<nome>.lsp]`
//! nella configurazione). I linguaggi sono i nomi
//! del registro di `editor-syntax` (`LanguageConfig::name`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerConfig {
    /// Shown in the status bar and the log.
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    /// `(language of editor-syntax, LSP languageId)`.
    pub languages: Vec<(String, String)>,
}

impl ServerConfig {
    pub fn new(name: &str, command: &str, args: &[&str], languages: &[(&str, &str)]) -> Self {
        Self {
            name: name.to_owned(),
            command: command.to_owned(),
            args: args.iter().map(|&a| a.to_owned()).collect(),
            languages: languages
                .iter()
                .map(|&(l, id)| (l.to_owned(), id.to_owned()))
                .collect(),
        }
    }
}

/// The servers known without configuration.
pub fn defaults() -> Vec<ServerConfig> {
    vec![
        ServerConfig::new("rust-analyzer", "rust-analyzer", &[], &[("Rust", "rust")]),
        ServerConfig::new(
            "pyright",
            "pyright-langserver",
            &["--stdio"],
            &[("Python", "python")],
        ),
        ServerConfig::new(
            "typescript-language-server",
            "typescript-language-server",
            &["--stdio"],
            &[
                ("TypeScript", "typescript"),
                ("TSX", "typescriptreact"),
                ("JavaScript", "javascript"),
            ],
        ),
        // `dotnet tool install -g csharp-ls`
        // (versions without the `server` subcommand: `args = []` in the configuration)
        ServerConfig::new(
            "csharp-ls",
            "csharp-ls",
            &["server", "--stdio"],
            &[("C#", "csharp")],
        ),
    ]
}

/// The LSP languageId of `language` according to the defaults (the
/// lowercase name otherwise), for servers given by the configuration.
pub fn language_id(language: &str) -> String {
    defaults()
        .iter()
        .flat_map(|s| s.languages.iter())
        .find(|(l, _)| l == language)
        .map_or_else(|| language.to_lowercase(), |(_, id)| id.clone())
}

/// The server for files of `language` among `servers` (the first that
/// serves it), and the languageId of `path`.
pub fn for_language(
    servers: &[Arc<ServerConfig>],
    language: &str,
    path: &Path,
) -> Option<(Arc<ServerConfig>, String)> {
    servers.iter().find_map(|s| {
        let (_, id) = s.languages.iter().find(|(l, _)| l == language)?;
        // JSX shares the JavaScript grammar but has its own languageId.
        let id = match (id.as_str(), path.extension().and_then(|e| e.to_str())) {
            ("javascript", Some("jsx")) => "javascriptreact".to_owned(),
            _ => id.clone(),
        };
        Some((s.clone(), id))
    })
}

/// The program `command` as found in `search`, or in our `PATH` (on Windows also with the
/// extensions of `PATHEXT`: npm installs servers as `.cmd` scripts, which
/// `Command` would not find by name).
pub fn find_program(command: &str, search: Option<&str>) -> Option<PathBuf> {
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
    let dirs = search.map_or_else(|| std::env::var_os("PATH"), |p| Some(p.into()))?;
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
        let servers: Vec<Arc<ServerConfig>> = defaults().into_iter().map(Arc::new).collect();
        let id = |lang: &str, path: &str| {
            for_language(&servers, lang, Path::new(path)).map(|(s, id)| (s.name.clone(), id))
        };
        let pair = |a: &str, b: &str| Some((a.to_owned(), b.to_owned()));
        assert_eq!(id("Rust", "a.rs"), pair("rust-analyzer", "rust"));
        assert_eq!(id("Python", "a.py"), pair("pyright", "python"));
        assert_eq!(
            id("TSX", "a.tsx"),
            pair("typescript-language-server", "typescriptreact")
        );
        assert_eq!(
            id("JavaScript", "a.jsx"),
            pair("typescript-language-server", "javascriptreact")
        );
        assert_eq!(id("TOML", "Cargo.toml"), None);
        assert_eq!(language_id("TSX"), "typescriptreact");
        assert_eq!(language_id("Go"), "go");
    }

    #[test]
    fn missing_programs_are_not_found() {
        assert_eq!(find_program("programma-che-non-esiste-davvero", None), None);
        // The test binary itself, by path.
        let exe = std::env::current_exe().unwrap();
        assert_eq!(find_program(exe.to_str().unwrap(), None), Some(exe.clone()));
        // By name, in a given path only.
        let name = exe.file_name().unwrap().to_str().unwrap();
        let dir = exe.parent().unwrap().to_str();
        assert_eq!(find_program(name, None), None);
        assert_eq!(find_program(name, dir), Some(exe.clone()));
    }
}
