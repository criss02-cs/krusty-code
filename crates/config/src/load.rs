//! Lettura e unione dei file: il globale, poi quello del progetto, che vince.
//! Ogni file è validato da solo (così un errore dice di quale file è); un file
//! con errori è ignorato per intero e restano gli altri e i default.

use std::fmt;
use std::path::{Path, PathBuf};

use crate::Config;

/// An error in a configuration (or theme) file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    pub path: PathBuf,
    /// 1-based; None for errors without a position (unreadable file).
    pub line: Option<usize>,
    pub column: Option<usize>,
    /// The line with the error, trimmed (it names the field).
    pub snippet: Option<String>,
    pub message: String,
}

impl ConfigError {
    pub(crate) fn io(path: &Path, e: &std::io::Error) -> Self {
        Self {
            path: path.to_path_buf(),
            line: None,
            column: None,
            snippet: None,
            message: tf!("cannot read the file: {e}", e),
        }
    }

    pub(crate) fn toml(path: &Path, text: &str, e: &toml::de::Error) -> Self {
        let mut error = Self {
            path: path.to_path_buf(),
            line: None,
            column: None,
            snippet: None,
            message: e.message().trim().to_owned(),
        };
        if let Some(span) = e.span() {
            let start = span.start.min(text.len());
            let before = &text[..start];
            let line_start = before.rfind('\n').map_or(0, |i| i + 1);
            error.line = Some(before.matches('\n').count() + 1);
            error.column = Some(before[line_start..].chars().count() + 1);
            let line_end = text[start..].find('\n').map_or(text.len(), |i| start + i);
            let snippet = text[line_start..line_end].trim();
            if !snippet.is_empty() {
                error.snippet = Some(snippet.to_owned());
            }
        }
        error
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.path.display())?;
        if let Some(line) = self.line {
            f.write_str(&tf!(", line {line}", line))?;
            if let Some(column) = self.column {
                f.write_str(&tf!(", column {column}", column))?;
            }
        }
        write!(f, ": {}", self.message)?;
        if let Some(snippet) = &self.snippet {
            write!(f, "\n    {snippet}")?;
        }
        Ok(())
    }
}

/// The configuration and the errors met while reading it.
#[derive(Debug, Clone, Default)]
pub struct Loaded {
    pub config: Config,
    pub errors: Vec<ConfigError>,
}

/// Reads `global` then `project` (missing files are fine).
pub fn load(global: Option<&Path>, project: Option<&Path>) -> Loaded {
    let mut sources = Vec::new();
    let mut errors = Vec::new();
    for path in [global, project].into_iter().flatten() {
        match std::fs::read_to_string(path) {
            Ok(text) => sources.push((path.to_path_buf(), text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => errors.push(ConfigError::io(path, &e)),
        }
    }
    let mut loaded = from_sources(&sources);
    errors.append(&mut loaded.errors);
    loaded.errors = errors;
    loaded
}

/// Merges the files in order (later ones win). Each one must be valid on
/// its own, or it is left out.
pub fn from_sources(sources: &[(PathBuf, String)]) -> Loaded {
    let mut merged = toml::Table::new();
    let mut errors = Vec::new();
    for (path, text) in sources {
        // Typed first: the errors have positions and field names.
        if let Err(e) = toml::from_str::<Config>(text) {
            errors.push(ConfigError::toml(path, text, &e));
            continue;
        }
        match toml::from_str::<toml::Table>(text) {
            Ok(table) => merge(&mut merged, table),
            Err(e) => errors.push(ConfigError::toml(path, text, &e)),
        }
    }
    let config = match merged.try_into::<Config>() {
        Ok(config) => config,
        Err(e) => {
            // Each file is valid alone: only a mix could fail.
            errors.push(ConfigError {
                path: PathBuf::new(),
                line: None,
                column: None,
                snippet: None,
                message: tf!("invalid merged configuration: {e}", e = e.message()),
            });
            Config::default()
        }
    };
    Loaded { config, errors }
}

/// `over` into `base`: tables merge key by key, anything else (arrays
/// included) is replaced.
fn merge(base: &mut toml::Table, over: toml::Table) {
    for (key, value) in over {
        match (base.get_mut(&key), value) {
            (Some(toml::Value::Table(b)), toml::Value::Table(o)) => merge(b, o),
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Ignored, keys::Binding};

    fn sources(files: &[(&str, &str)]) -> Loaded {
        let sources: Vec<(PathBuf, String)> = files
            .iter()
            .map(|(p, t)| (PathBuf::from(p), (*t).to_owned()))
            .collect();
        from_sources(&sources)
    }

    #[test]
    fn empty_is_the_default() {
        let loaded = sources(&[("g.toml", "")]);
        assert!(loaded.errors.is_empty());
        assert_eq!(loaded.config, Config::default());
        assert_eq!(loaded.config.editor.font_size, 13.5);
    }

    #[test]
    fn project_wins_and_tables_merge() {
        let global = r#"
theme = "Chiaro"
[editor]
font_size = 13
tab_size = 2
[languages.rust]
tab_size = 4
lsp = { command = "ra", args = ["--x"] }
[keys]
"file.save" = "ctrl+s"
"palette.open" = "ctrl+shift+p"
"#;
        let project = r#"
[editor]
tab_size = 8
[languages.rust]
insert_spaces = false
[keys]
"palette.open" = ["f1", "ctrl+shift+p"]
"#;
        let loaded = sources(&[("g.toml", global), ("p.toml", project)]);
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        let c = &loaded.config;
        assert_eq!(c.theme, "Chiaro");
        // Same table: the global's other fields stay.
        assert_eq!(c.editor.font_size, 13.0);
        assert_eq!(c.editor.tab_size, 8);
        let rust = &c.languages["rust"];
        assert_eq!(rust.tab_size, Some(4));
        assert_eq!(rust.insert_spaces, Some(false));
        assert_eq!(rust.lsp.as_ref().unwrap().args, ["--x"]);
        assert_eq!(c.indent(Some("Rust")), (4, false));
        assert_eq!(c.indent(Some("Python")), (8, true));
        // Arrays are replaced, not appended.
        assert_eq!(c.keys["palette.open"].0.len(), 2);
        assert_eq!(c.keys["palette.open"].0[0], Binding::parse("f1").unwrap());
        assert_eq!(c.keys["file.save"].0.len(), 1);
    }

    #[test]
    fn format_on_save_defaults() {
        let c = sources(&[("g.toml", "")]).config;
        assert!(c.format_on_save("Rust"));
        assert!(!c.format_on_save("Python"));
        let c = sources(&[("g.toml", "[editor]\nformat_on_save = true")]).config;
        assert!(c.format_on_save("Python"));
        let c = sources(&[(
            "g.toml",
            "[editor]\nformat_on_save = true\n[languages.rust]\nformat_on_save = false",
        )])
        .config;
        assert!(!c.format_on_save("Rust"));
        assert!(c.format_on_save("TypeScript"));
        // C# is also `csharp`.
        for table in ["csharp", "\"C#\""] {
            let text = format!("[languages.{table}]\nformat_on_save = true");
            let c = sources(&[("g.toml", &text)]).config;
            assert!(c.format_on_save("C#"), "{table}");
        }
    }

    #[test]
    fn a_bad_file_is_left_out_with_a_clear_error() {
        let global = "[editor]\nfont_size = 20\n";
        let project = "[editor]\ntab_size = 2\nfon_size = 12\n";
        let loaded = sources(&[("g.toml", global), ("p.toml", project)]);
        assert_eq!(loaded.config.editor.font_size, 20.0);
        // The project file is ignored as a whole.
        assert_eq!(loaded.config.editor.tab_size, 4);
        let [e] = loaded.errors.as_slice() else {
            panic!("{:?}", loaded.errors);
        };
        assert_eq!(e.path, PathBuf::from("p.toml"));
        assert_eq!(e.line, Some(3));
        assert_eq!(e.column, Some(1));
        assert_eq!(e.snippet.as_deref(), Some("fon_size = 12"));
        assert!(e.message.contains("fon_size"), "{}", e.message);
        let text = e.to_string();
        assert!(text.starts_with("p.toml, riga 3, colonna 1: "), "{text}");
    }

    #[test]
    fn type_and_range_errors_have_the_line() {
        let loaded = sources(&[("g.toml", "theme = \"x\"\n[editor]\nfont_size = \"a\"\n")]);
        let e = &loaded.errors[0];
        assert_eq!(e.line, Some(3));
        assert_eq!(e.snippet.as_deref(), Some("font_size = \"a\""));
        assert_eq!(loaded.config, Config::default());

        let loaded = sources(&[("g.toml", "[editor]\ntab_size = 0\n")]);
        let e = &loaded.errors[0];
        assert_eq!(e.line, Some(2));
        assert!(e.message.contains("tra 1 e 16"), "{}", e.message);

        let loaded = sources(&[("g.toml", "[files]\nignored = \"grey\"\n")]);
        assert_eq!(loaded.errors[0].line, Some(2));
        assert_eq!(loaded.config.files.ignored, Ignored::Dim);
    }

    #[test]
    fn syntax_errors_have_the_line() {
        let loaded = sources(&[("g.toml", "[editor]\nfont_size = = 3\n")]);
        let e = &loaded.errors[0];
        assert_eq!(e.line, Some(2));
        assert_eq!(e.path, PathBuf::from("g.toml"));
    }

    #[test]
    fn bad_keys_have_the_line_and_the_reason() {
        let text = "[keys]\n\"file.save\" = \"ctrl+s\"\n\"palette.open\" = \"ctrl+shitf+p\"\n";
        let loaded = sources(&[("g.toml", text)]);
        let e = &loaded.errors[0];
        assert_eq!(e.line, Some(3));
        assert!(
            e.message.contains("modificatore sconosciuto \"shitf\""),
            "{}",
            e.message
        );
        // Unbinding with "".
        let loaded = sources(&[("g.toml", "[keys]\n\"file.save\" = \"\"\n")]);
        assert!(loaded.errors.is_empty());
        assert!(loaded.config.keys["file.save"].0.is_empty());
    }

    #[test]
    fn missing_files_are_fine() {
        let dir = std::env::temp_dir().join(format!("editor-config-{}", std::process::id()));
        let loaded = load(Some(&dir.join("nope.toml")), None);
        assert!(loaded.errors.is_empty());
        assert_eq!(loaded.config, Config::default());
    }
}
