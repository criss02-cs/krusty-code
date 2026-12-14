//! `.editorconfig` (https://editorconfig.org): le proprietà che valgono per
//! un file. Si leggono i `.editorconfig` dalla cartella del file verso
//! l'alto fino a uno con `root = true`; i più vicini vincono, e nello stesso
//! file vince l'ultima sezione che corrisponde.
//!
//! Glob delle sezioni: `*` (non attraversa `/`), `**`, `?`, `[abc]`,
//! `[!abc]`, `{a,b}` (anche annidate), `{1..10}`. Un glob senza `/` vale a
//! qualsiasi livello sotto il file; con `/` è relativo alla sua cartella.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use regex::{Regex, RegexBuilder};

const FILE_NAME: &str = ".editorconfig";

/// Properties by lowercase name; values lowercase (`unset` already removed).
pub type Properties = HashMap<String, String>;

/// The properties for the file at `path` (absolute).
pub fn properties(path: &Path) -> Properties {
    let mut files = Vec::new();
    let mut dir = path.parent();
    while let Some(d) = dir {
        if let Ok(text) = fs::read_to_string(d.join(FILE_NAME)) {
            let parsed = parse(&text);
            let root = parsed.root;
            files.push((d.to_path_buf(), parsed));
            if root {
                break;
            }
        }
        dir = d.parent();
    }
    let mut out = Properties::new();
    // Farthest first: nearer files override.
    for (dir, file) in files.iter().rev() {
        let Ok(relative) = path.strip_prefix(dir) else {
            continue;
        };
        let relative = relative.to_string_lossy().replace('\\', "/");
        file.apply(&relative, &mut out);
    }
    out.retain(|_, v| v != "unset");
    out
}

/// A section: its glob (`None` if it does not compile) and its pairs.
type Section = (Option<Regex>, Vec<(String, String)>);

#[derive(Debug, Default)]
struct File {
    root: bool,
    sections: Vec<Section>,
}

impl File {
    fn apply(&self, relative: &str, out: &mut Properties) {
        for (glob, pairs) in &self.sections {
            if glob.as_ref().is_some_and(|g| g.is_match(relative)) {
                for (k, v) in pairs {
                    out.insert(k.clone(), v.clone());
                }
            }
        }
    }
}

fn parse(text: &str) -> File {
    let mut file = File::default();
    let mut in_section = false;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(glob) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            // A glob that does not compile matches nothing.
            file.sections.push((glob_regex(glob), Vec::new()));
            in_section = true;
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_lowercase();
        let value = value.trim().to_lowercase();
        match file.sections.last_mut() {
            Some((_, pairs)) if in_section => pairs.push((key, value)),
            // The preamble: only `root`.
            _ => {
                if key == "root" {
                    file.root = value == "true";
                }
            }
        }
    }
    file
}

/// The section glob as an anchored regex on `/`-separated relative paths.
fn glob_regex(glob: &str) -> Option<Regex> {
    let glob = glob.trim();
    let has_slash = glob.contains('/');
    let glob = glob.strip_prefix('/').unwrap_or(glob);
    let chars: Vec<char> = glob.chars().collect();
    let mut body = String::new();
    translate(&chars, &mut body)?;
    let pattern = if has_slash {
        format!("^{body}$")
    } else {
        format!("^(?:.*/)?{body}$")
    };
    RegexBuilder::new(&pattern)
        // Paths are case-insensitive on Windows.
        .case_insensitive(cfg!(windows))
        .build()
        .ok()
}

/// Glob chars → regex; `None` for an unbalanced `{` or `[`.
fn translate(chars: &[char], out: &mut String) -> Option<()> {
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' if chars.get(i + 1) == Some(&'*') => {
                // `**/` also matches no directory at all.
                if chars.get(i + 2) == Some(&'/') {
                    out.push_str("(?:.*/)?");
                    i += 3;
                } else {
                    out.push_str(".*");
                    i += 2;
                }
                continue;
            }
            '*' => out.push_str("[^/]*"),
            '?' => out.push_str("[^/]"),
            '[' => {
                let end = i + 1 + chars[i + 1..].iter().position(|&c| c == ']')?;
                let inner: String = chars[i + 1..end].iter().collect();
                let (negated, inner) = match inner.strip_prefix('!') {
                    Some(rest) => (true, rest.to_owned()),
                    None => (false, inner),
                };
                out.push('[');
                if negated {
                    out.push('^');
                }
                for c in inner.chars() {
                    if matches!(c, '\\' | '[' | ']' | '^') {
                        out.push('\\');
                    }
                    out.push(c);
                }
                out.push(']');
                i = end;
            }
            '{' => {
                let end = matching_brace(chars, i)?;
                let inner = &chars[i + 1..end];
                out.push_str(&braces(inner)?);
                i = end;
            }
            '\\' if i + 1 < chars.len() => {
                out.push_str(&regex::escape(&chars[i + 1].to_string()));
                i += 1;
            }
            c => out.push_str(&regex::escape(&c.to_string())),
        }
        i += 1;
    }
    Some(())
}

fn matching_brace(chars: &[char], open: usize) -> Option<usize> {
    let mut depth = 0;
    for (j, &c) in chars.iter().enumerate().skip(open) {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(j);
                }
            }
            _ => {}
        }
    }
    None
}

/// `{a,b}` → `(?:a|b)`; `{1..3}` → the numbers in the range; `{a}` → `\{a\}`.
fn braces(inner: &[char]) -> Option<String> {
    let text: String = inner.iter().collect();
    if let Some((a, b)) = text.split_once("..")
        && let (Ok(a), Ok(b)) = (a.parse::<i64>(), b.parse::<i64>())
    {
        let (lo, hi) = (a.min(b), a.max(b));
        if hi - lo > 10_000 {
            return Some(r"[+-]?\d+".to_owned());
        }
        let alternatives: Vec<String> = (lo..=hi).map(|n| regex::escape(&n.to_string())).collect();
        return Some(format!("(?:{})", alternatives.join("|")));
    }
    // Split on the top-level commas.
    let mut parts: Vec<&[char]> = Vec::new();
    let (mut depth, mut start) = (0, 0);
    for (j, &c) in inner.iter().enumerate() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&inner[start..j]);
                start = j + 1;
            }
            _ => {}
        }
    }
    parts.push(&inner[start..]);
    if parts.len() == 1 {
        let mut literal = String::from(r"\{");
        translate(inner, &mut literal)?;
        literal.push_str(r"\}");
        return Some(literal);
    }
    let mut out = String::from("(?:");
    for (k, part) in parts.iter().enumerate() {
        if k > 0 {
            out.push('|');
        }
        translate(part, &mut out)?;
    }
    out.push(')');
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches(glob: &str, path: &str) -> bool {
        glob_regex(glob).is_some_and(|r| r.is_match(path))
    }

    #[test]
    fn globs() {
        assert!(matches("*", "a.ts"));
        assert!(matches("*", "src/app/a.ts"));
        assert!(matches("*.ts", "src/app/a.ts"));
        assert!(!matches("*.ts", "src/app/a.tsx"));
        assert!(matches("*.{js,ts}", "x/y.js"));
        assert!(matches("*.{js,ts}", "y.ts"));
        assert!(!matches("*.{js,ts}", "y.rs"));
        assert!(matches("Makefile", "sub/Makefile"));
        assert!(matches("lib/**.js", "lib/a/b/c.js"));
        assert!(!matches("lib/**.js", "src/lib/c.js"));
        assert!(matches("/src/*.rs", "src/main.rs"));
        assert!(!matches("/src/*.rs", "src/a/main.rs"));
        assert!(matches("src/**/*.rs", "src/main.rs"));
        assert!(matches("src/**/*.rs", "src/a/b/main.rs"));
        assert!(matches("file?.txt", "file1.txt"));
        assert!(!matches("file?.txt", "file12.txt"));
        assert!(matches("[abc].md", "b.md"));
        assert!(!matches("[!abc].md", "b.md"));
        assert!(matches("[!abc].md", "d.md"));
        assert!(matches("v{1..3}.txt", "v2.txt"));
        assert!(!matches("v{1..3}.txt", "v4.txt"));
        assert!(matches("{a,{b,c}}.x", "c.x"));
        assert!(matches("a.{x}", "a.{x}"));
        assert!(glob_regex("{a,b").is_none());
    }

    #[test]
    fn sections_override_in_order() {
        let file = parse(
            "root = true\n\n[*]\nindent_style = space\nindent_size = 4\n\
             # comment\n[*.ts]\nIndent_Size = 2\n; other\n[*.md]\nindent_size = unset\n",
        );
        assert!(file.root);
        let mut props = Properties::new();
        file.apply("src/a.ts", &mut props);
        assert_eq!(props["indent_size"], "2");
        assert_eq!(props["indent_style"], "space");
        let mut props = Properties::new();
        file.apply("README.md", &mut props);
        assert_eq!(props["indent_size"], "unset");
    }

    #[test]
    fn nearer_files_win_and_root_stops() {
        let base = std::env::temp_dir().join(format!("editorconfig-{}", std::process::id()));
        let sub = base.join("proj").join("src");
        fs::create_dir_all(&sub).unwrap();
        // Above the root: never read.
        fs::write(base.join(FILE_NAME), "[*]\ntab_width = 9\n").unwrap();
        fs::write(
            base.join("proj").join(FILE_NAME),
            "root = true\n[*]\nindent_style = space\nindent_size = 4\ncharset = utf-8\n",
        )
        .unwrap();
        fs::write(
            sub.join(FILE_NAME),
            "[*.ts]\nindent_size = 2\n[*]\ncharset = unset\n",
        )
        .unwrap();
        let props = properties(&sub.join("a.ts"));
        assert_eq!(props.get("indent_size").map(String::as_str), Some("2"));
        assert_eq!(props.get("indent_style").map(String::as_str), Some("space"));
        assert_eq!(props.get("tab_width"), None);
        assert_eq!(props.get("charset"), None);
        let props = properties(&base.join("proj").join("x.rs"));
        assert_eq!(props.get("indent_size").map(String::as_str), Some("4"));
        fs::remove_dir_all(&base).unwrap();
    }
}
