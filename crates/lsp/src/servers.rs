//! Registro dei server: quale programma serve quali linguaggi.
//!
//! Aggiungere un server = una voce in [`defaults`] (o `[languages.<nome>.lsp]`
//! nella configurazione). I linguaggi sono i nomi
//! del registro di `editor-syntax` (`LanguageConfig::name`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Map, Value, json};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerConfig {
    /// Shown in the status bar and the log.
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    /// `(language of editor-syntax, LSP languageId)`.
    pub languages: Vec<(String, String)>,
    /// It works beside the server of the language, only in these projects.
    pub beside: Option<Framework>,
}

/// A framework with a server of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Framework {
    Angular,
}

impl Framework {
    /// The file at `path` is in a project of this framework: with the version
    /// of the framework, if installed.
    pub fn project_of(self, path: &Path) -> Option<Option<String>> {
        let Self::Angular = self;
        path.ancestors().skip(1).find_map(|dir| {
            let core = dir.join("node_modules/@angular/core/package.json");
            if let Ok(text) = std::fs::read_to_string(core) {
                let package: Option<Value> = serde_json::from_str(&text).ok();
                return Some(package.and_then(|p| Some(p["version"].as_str()?.to_owned())));
            }
            dir.join("angular.json").is_file().then_some(None)
        })
    }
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
            beside: None,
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
        ServerConfig::new(
            "vscode-html",
            "vscode-html-language-server",
            &["--stdio"],
            &[("HTML", "html")],
        ),
        ServerConfig::new(
            "vscode-css",
            "vscode-css-language-server",
            &["--stdio"],
            &[("CSS", "css"), ("SCSS", "scss")],
        ),
        ServerConfig::new(
            "yaml-language-server",
            "yaml-language-server",
            &["--stdio"],
            &[("YAML", "yaml")],
        ),
        ServerConfig::new(
            "bash-language-server",
            "bash-language-server",
            &["start"],
            &[("Shell", "shellscript")],
        ),
        // The templates, also the ones in a component.
        ServerConfig {
            beside: Some(Framework::Angular),
            ..ServerConfig::new(
                "angular",
                "ngserver",
                &["--stdio"],
                &[("HTML", "html"), ("TypeScript", "typescript")],
            )
        },
    ]
}

/// What a server is told about how to work.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ServerSettings {
    /// By section: the answers to `workspace/configuration`, and the content
    /// of `workspace/didChangeConfiguration`.
    pub settings: Map<String, Value>,
    pub init_options: Option<Value>,
}

impl ServerSettings {
    /// The settings `user` on top of the defaults of server `name`.
    pub fn for_server(name: &str, user: Self) -> Self {
        let mut settings = default_settings(name);
        merge(&mut settings, user.settings);
        Self {
            settings,
            init_options: user.init_options,
        }
    }

    /// The `initializationOptions` of server `name`: without any, ours, or the
    /// section with its own name (rust-analyzer reads its settings there at the
    /// start).
    pub fn initialization(&self, name: &str) -> Option<Value> {
        let own = || self.settings.get(name).cloned();
        self.init_options
            .clone()
            .or_else(|| default_init_options(name))
            .or_else(own)
    }
}

/// The part of `settings` a server asks for: `python.analysis` is the table
/// `analysis` in `python`. Null, that is the server's default, if missing.
pub fn section(settings: &Map<String, Value>, section: Option<&str>) -> Value {
    let Some(section) = section.filter(|s| !s.is_empty()) else {
        return Value::Object(settings.clone());
    };
    let mut keys = section.split('.');
    let first = keys.next().and_then(|key| settings.get(key));
    keys.fold(first, |value, key| value?.get(key))
        .cloned()
        .unwrap_or(Value::Null)
}

/// What the servers of VS Code are told by its extensions: without it they do
/// not format, and scripts and styles in a page are plain text.
fn default_init_options(name: &str) -> Option<Value> {
    match name {
        "vscode-html" => Some(json!({
            "provideFormatter": true,
            "embeddedLanguages": { "css": true, "javascript": true }
        })),
        "vscode-css" => Some(json!({ "provideFormatter": true })),
        _ => None,
    }
}

/// Settings of ours: a server that gives inlay hints only when asked to
/// gives them (`[editor] inlay_hints` hides them).
fn default_settings(name: &str) -> Map<String, Value> {
    let settings = match name {
        "typescript-language-server" => {
            // Not "all": `...data:` in every `console.log`.
            let hints = json!({ "inlayHints": {
                "includeInlayParameterNameHints": "literals",
                "includeInlayParameterNameHintsWhenArgumentMatchesName": false,
                "includeInlayFunctionParameterTypeHints": true,
                "includeInlayVariableTypeHints": true,
                "includeInlayVariableTypeHintsWhenTypeMatchesName": false,
                "includeInlayPropertyDeclarationTypeHints": true,
                "includeInlayFunctionLikeReturnTypeHints": true,
                "includeInlayEnumMemberValueHints": true
            } });
            json!({ "typescript": hints, "javascript": hints })
        }
        // Without these sections (null, for VS Code's own servers) they fail
        // to check the styles.
        "vscode-html" | "vscode-css" => {
            let style = json!({ "validate": true, "lint": {} });
            json!({
                "css": style, "scss": style, "less": style,
                "html": {}, "javascript": {}, "js/ts": {}
            })
        }
        _ => Value::Null,
    };
    match settings {
        Value::Object(settings) => settings,
        _ => Map::new(),
    }
}

/// `over` into `base`: objects key by key, anything else is replaced.
fn merge(base: &mut Map<String, Value>, over: Map<String, Value>) {
    for (key, value) in over {
        match (base.get_mut(&key), value) {
            (Some(Value::Object(b)), Value::Object(o)) => merge(b, o),
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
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

/// The servers beside the one of `language` for the file at `path`, with the
/// version of their framework.
pub fn beside(
    servers: &[Arc<ServerConfig>],
    language: &str,
    path: &Path,
) -> Vec<(Arc<ServerConfig>, Option<String>)> {
    servers
        .iter()
        .filter(|s| s.languages.iter().any(|(l, _)| l == language))
        .filter_map(|s| Some((s.clone(), s.beside?.project_of(path)?)))
        .collect()
}

/// The server for files of `language` among `servers` (the first that
/// serves it), and the languageId of `path`.
pub fn for_language(
    servers: &[Arc<ServerConfig>],
    language: &str,
    path: &Path,
) -> Option<(Arc<ServerConfig>, String)> {
    servers.iter().filter(|s| s.beside.is_none()).find_map(|s| {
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
        // On Windows only a name that already ends like a program (`x.exe`):
        // next to the `.cmd` of npm there is a script for Unix without it.
        let whole = !cfg!(windows)
            || candidate.extension().is_some_and(|e| {
                let mut exts = exts.iter().filter_map(|x| x.strip_prefix('.'));
                exts.any(|x| e.eq_ignore_ascii_case(x))
            });
        if whole && candidate.is_file() {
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
    fn settings_have_sections_and_go_over_the_defaults() {
        let Value::Object(settings) = json!({
            "python": { "analysis": { "typeCheckingMode": "strict" } },
            "rust-analyzer": { "check": { "command": "clippy" } }
        }) else {
            unreachable!()
        };
        let get = |s: &str| section(&settings, Some(s));
        assert_eq!(
            get("python.analysis"),
            json!({ "typeCheckingMode": "strict" })
        );
        assert_eq!(get("python.analysis.typeCheckingMode"), json!("strict"));
        assert_eq!(get("python.altro.x"), Value::Null);
        assert_eq!(get("pyright"), Value::Null);
        assert_eq!(section(&settings, None), Value::Object(settings.clone()));

        // At the start: the server's own section, or what is asked for.
        let user = ServerSettings {
            settings,
            init_options: None,
        };
        let mut rust = ServerSettings::for_server("rust-analyzer", user);
        let own = json!({ "check": { "command": "clippy" } });
        assert_eq!(rust.initialization("rust-analyzer"), Some(own));
        assert_eq!(rust.initialization("pyright"), None);
        rust.init_options = Some(json!({ "a": 1 }));
        assert_eq!(
            rust.initialization("rust-analyzer"),
            Some(json!({ "a": 1 }))
        );

        // One value of ours is replaced, the others stay.
        let hints = json!({ "inlayHints": { "includeInlayParameterNameHints": "none" } });
        let user = ServerSettings {
            settings: Map::from_iter([("typescript".to_owned(), hints)]),
            init_options: None,
        };
        let ts = ServerSettings::for_server("typescript-language-server", user).settings;
        let get = |s: &str| section(&ts, Some(s));
        let names = "inlayHints.includeInlayParameterNameHints";
        assert_eq!(get(&format!("typescript.{names}")), json!("none"));
        assert_eq!(get(&format!("javascript.{names}")), json!("literals"));
        let types = "typescript.inlayHints.includeInlayVariableTypeHints";
        assert_eq!(get(types), json!(true));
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
