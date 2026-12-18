//! Il tipo di progetto di una cartella, dai file che ha nella radice: dice
//! quali server di linguaggio avviare appena la si apre.

use std::path::Path;

/// For each language (a name of `editor-syntax`), the files that make a
/// folder a project of it: `*.x` is any file with that extension.
const MARKERS: &[(&str, &[&str])] = &[
    ("Rust", &["Cargo.toml"]),
    (
        "Python",
        &[
            "pyproject.toml",
            "setup.py",
            "setup.cfg",
            "requirements.txt",
            "Pipfile",
            "pyrightconfig.json",
        ],
    ),
    (
        "TypeScript",
        &[
            "tsconfig.json",
            "jsconfig.json",
            "package.json",
            "deno.json",
            "deno.jsonc",
        ],
    ),
    ("C#", &["*.sln", "*.slnx", "*.csproj"]),
];

/// The languages of the project in `root`, in a fixed order.
pub fn languages(root: &Path) -> Vec<&'static str> {
    // The names of the files in the root, read once and only if a marker
    // needs them.
    let mut names: Option<Vec<String>> = None;
    let mut has = |marker: &str| match marker.strip_prefix("*.") {
        None => root.join(marker).is_file(),
        Some(ext) => names
            .get_or_insert_with(|| file_names(root))
            .iter()
            .any(|n| {
                n.rsplit_once('.')
                    .is_some_and(|(_, e)| e.eq_ignore_ascii_case(ext))
            }),
    };
    MARKERS
        .iter()
        .filter(|(_, files)| files.iter().any(|f| has(f)))
        .map(|&(language, _)| language)
        .collect()
}

fn file_names(root: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_marker_files_say_the_languages() {
        let dir = std::env::temp_dir().join(format!("kind-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(languages(&dir).is_empty());
        std::fs::write(dir.join("package.json"), "{}").unwrap();
        std::fs::write(dir.join("Cargo.toml"), "").unwrap();
        // A folder with a marker's name does not count.
        std::fs::create_dir_all(dir.join("setup.py")).unwrap();
        assert_eq!(languages(&dir), ["Rust", "TypeScript"]);
        std::fs::write(dir.join("App.CSPROJ"), "").unwrap();
        assert_eq!(languages(&dir), ["Rust", "TypeScript", "C#"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
