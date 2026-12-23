//! Le lingue dell'interfaccia. Nel codice sta il testo in inglese, che è anche
//! la chiave: `t!("Open File")`, o `tf!("{n} results", n)` se ha delle parti che
//! cambiano. Ogni altra lingua è un file di `locales/` (inglese = traduzione); ciò
//! che lì manca si vede in inglese. Un test controlla che i file siano completi.
//!
//! Aggiungere una lingua = il suo file, una voce in `LANGUAGES` e una nell'installer
//! (`packaging/windows/krustycode.iss`).
//!
//! Se due testi inglesi uguali si traducono in modo diverso, uno prende un contesto
//! che non si vede: `t!("Update##title")`.

#![cfg_attr(test, allow(clippy::unwrap_used))]

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

pub struct Language {
    /// As in the configuration and in the system's locale (`it` of `it-IT`).
    pub code: &'static str,
    /// In the language itself.
    pub name: &'static str,
    /// None: the texts of the code.
    catalog: Option<&'static str>,
}

pub const LANGUAGES: &[Language] = &[
    Language {
        code: "en",
        name: "English",
        catalog: None,
    },
    Language {
        code: "it",
        name: "Italiano",
        catalog: Some(include_str!("../locales/it.toml")),
    },
];

const ENGLISH: usize = 0;
/// Until `set` is called, that is only in the tests: they read the texts in Italian.
const ITALIAN: usize = 1;

static CURRENT: AtomicUsize = AtomicUsize::new(ITALIAN);

type Catalog = HashMap<String, String>;

fn catalog(language: usize) -> Option<&'static Catalog> {
    static CATALOGS: [OnceLock<Catalog>; LANGUAGES.len()] =
        [const { OnceLock::new() }; LANGUAGES.len()];
    let source = LANGUAGES.get(language)?.catalog?;
    // The test `catalogs_are_complete` reads them all: an invalid one cannot be released.
    Some(CATALOGS[language].get_or_init(|| toml::from_str(source).unwrap_or_default()))
}

pub fn current() -> &'static Language {
    &LANGUAGES[CURRENT.load(Ordering::Relaxed)]
}

/// False if the language is not among `LANGUAGES`: nothing changes.
pub fn set(code: &str) -> bool {
    let found = find(code);
    if let Some(language) = found {
        CURRENT.store(language, Ordering::Relaxed);
    }
    found.is_some()
}

/// `it`, `it-IT` and `it_IT.UTF-8` are all Italian.
fn find(locale: &str) -> Option<usize> {
    let code = locale.trim().split(['-', '_', '.']).next()?;
    LANGUAGES
        .iter()
        .position(|l| l.code.eq_ignore_ascii_case(code))
}

/// The first of `choices` that exists, then those of the system, then English.
pub fn choose(choices: &[&str]) -> &'static str {
    let system: Vec<String> = sys_locale::get_locales().collect();
    first(choices, &system)
}

fn first(choices: &[&str], system: &[String]) -> &'static str {
    let system = system.iter().map(String::as_str);
    let found = choices.iter().copied().chain(system).find_map(find);
    LANGUAGES[found.unwrap_or(ENGLISH)].code
}

/// `key` in the current language. Use `t!`, so that the tests find the text.
pub fn text(key: &'static str) -> &'static str {
    text_in(CURRENT.load(Ordering::Relaxed), key)
}

fn text_in(language: usize, key: &'static str) -> &'static str {
    match catalog(language).and_then(|c| c.get(key)) {
        Some(text) => text,
        None => key.split_once("##").map_or(key, |(text, _)| text),
    }
}

/// `template` with `{name}` replaced by its value. Use `tf!`.
pub fn fill(template: &str, args: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(template.len() + 32);
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        let (before, from) = rest.split_at(start);
        out.push_str(before);
        let arg = from.find('}').and_then(|end| {
            let (_, value) = args.iter().find(|(name, _)| *name == &from[1..end])?;
            Some((value.to_string(), end + 1))
        });
        let (value, end) = arg.unwrap_or_else(|| ("{".to_owned(), 1));
        out.push_str(&value);
        rest = &from[end..];
    }
    out + rest
}

/// The parts of `template` are exactly `names`. Checked by `tf!` while compiling.
#[doc(hidden)]
pub const fn matches(template: &str, names: &[&str]) -> bool {
    let text = template.as_bytes();
    let mut used = 0;
    let mut n = 0;
    while n < names.len() {
        let found = occurrences(text, names[n].as_bytes());
        if found == 0 {
            return false;
        }
        used += found;
        n += 1;
    }
    let mut braces = 0;
    let mut i = 0;
    while i < text.len() {
        if text[i] == b'{' {
            braces += 1;
        }
        i += 1;
    }
    used == braces
}

/// How many times `{name}` is in `text`.
const fn occurrences(text: &[u8], name: &[u8]) -> usize {
    let mut found = 0;
    let mut start = 0;
    while start + name.len() + 1 < text.len() {
        let mut same = text[start] == b'{' && text[start + name.len() + 1] == b'}';
        let mut i = 0;
        while same && i < name.len() {
            same = text[start + 1 + i] == name[i];
            i += 1;
        }
        if same {
            found += 1;
        }
        start += 1;
    }
    found
}

/// A text in the current language.
#[macro_export]
macro_rules! t {
    ($text:literal) => {
        $crate::text($text)
    };
}

/// A text in the current language with its parts: `tf!("{n} of {total}", n, total = f())`.
#[macro_export]
macro_rules! tf {
    ($text:literal, $($name:ident $(= $value:expr)?),+ $(,)?) => {{
        const { assert!($crate::matches($text, &[$(stringify!($name)),+]), "names") };
        $crate::fill($crate::text($text), &[$($crate::arg!($name $(= $value)?)),+])
    }};
}

#[doc(hidden)]
#[macro_export]
macro_rules! arg {
    ($name:ident) => {
        (stringify!($name), &$name as &dyn ::std::fmt::Display)
    };
    ($name:ident = $value:expr) => {
        (stringify!($name), &$value as &dyn ::std::fmt::Display)
    };
}

/// A text translated later, with `text`: for the constants.
#[macro_export]
macro_rules! n {
    ($text:literal) => {
        $text
    };
}

#[cfg(test)]
mod tests;
