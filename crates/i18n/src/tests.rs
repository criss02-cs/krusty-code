use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use regex::Regex;

use super::*;

#[test]
fn the_first_known_language_is_chosen() {
    let system = |codes: &[&str]| codes.iter().map(|c| (*c).to_owned()).collect::<Vec<_>>();
    assert_eq!(first(&["it"], &system(&["en-US"])), "it");
    assert_eq!(first(&["auto"], &system(&["it-IT", "en-US"])), "it");
    assert_eq!(first(&[], &system(&["fr-FR", "it_IT.UTF-8"])), "it");
    assert_eq!(first(&[], &system(&["fr-FR"])), "en");
}

#[test]
fn a_missing_text_stays_in_english_without_its_context() {
    assert_eq!(text_in(ITALIAN, "Not in the file##here"), "Not in the file");
    assert_eq!(text_in(ENGLISH, "Update##title"), "Update");
    assert_eq!(text_in(ITALIAN, "Save"), "Salva");
}

#[test]
fn only_known_names_are_filled_and_values_are_not_read_again() {
    let args: [(&str, &dyn Display); 2] = [("a", &"{b}"), ("b", &2)];
    assert_eq!(fill("{b} [{a}] {c} {", &args), "2 [{b}] {c} {");
}

#[test]
fn the_parts_of_a_text_are_checked() {
    assert!(matches("{n} of {total}, {n}", &["n", "total"]));
    assert!(!matches("{n} of {total}", &["n"]));
    assert!(!matches("{n}", &["n", "total"]));
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// The texts of the code.
fn keys() -> BTreeSet<String> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    for entry in std::fs::read_dir(crates).unwrap() {
        let path = entry.unwrap().path();
        if path.join("src").is_dir() && !path.ends_with("i18n") {
            sources(&path.join("src"), &mut files);
        }
    }
    let text = Regex::new(r#"\b(?:t|tf|n)!\(\s*"((?:[^"\\]|\\[\s\S])*)""#).unwrap();
    let next_line = Regex::new(r"\\\r?\n\s*").unwrap();
    let mut keys = BTreeSet::new();
    for file in files {
        let source = std::fs::read_to_string(file).unwrap();
        for found in text.captures_iter(&source) {
            // The escapes the texts use are the same in TOML.
            let literal = next_line.replace_all(&found[1], "");
            let table: BTreeMap<String, String> =
                toml::from_str(&format!("key = \"{literal}\"")).unwrap();
            keys.insert(table["key"].clone());
        }
    }
    keys
}

fn names(text: &str) -> BTreeSet<&str> {
    let name = Regex::new(r"\{([a-z_]+)\}").unwrap();
    name.captures_iter(text)
        .map(|c| c.get(1).unwrap().as_str())
        .collect()
}

#[test]
fn catalogs_are_complete() {
    let keys = keys();
    assert!(keys.len() > 500, "{} texts found", keys.len());
    let mut wrong = Vec::new();
    for language in LANGUAGES {
        let Some(source) = language.catalog else {
            continue;
        };
        let catalog: BTreeMap<String, String> = toml::from_str(source).unwrap();
        for key in &keys {
            match catalog.get(key) {
                None => wrong.push(format!("{}: missing {key:?}", language.code)),
                Some(text) if names(text) != names(key) => {
                    wrong.push(format!("{}: other names in {key:?}", language.code));
                }
                Some(_) => {}
            }
        }
        for key in catalog.keys().filter(|k| !keys.contains(*k)) {
            wrong.push(format!("{}: no longer used {key:?}", language.code));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
