//! Il tipo di progetto di una cartella, dai file che ha nella radice: dice
//! quali server di linguaggio avviare appena la si apre.

use std::path::Path;

/// For each language (a name of `editor-syntax`), the files that make a
/// folder a project of it.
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
];

/// The languages of the project in `root`, in a fixed order.
pub fn languages(root: &Path) -> Vec<&'static str> {
    MARKERS
        .iter()
        .filter(|(_, files)| files.iter().any(|f| root.join(f).is_file()))
        .map(|&(language, _)| language)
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
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
