//! Percorsi ↔ URI `file://`.
//!
//! I server non scrivono gli URI tutti allo stesso modo (su Windows
//! `file:///C:/x`, `file:///c%3A/x`...): ogni URI ricevuto torna a essere un
//! percorso e i confronti si fanno su [`normalize`].

use std::path::{Component, Path, PathBuf, Prefix};
use std::str::FromStr;

use lsp_types::Uri;

/// The `file://` URI of an absolute path.
pub fn from_path(path: &Path) -> Option<Uri> {
    let path = normalize(path);
    let mut out = String::from("file://");
    let mut components = path.components().peekable();
    if let Some(Component::Prefix(prefix)) = components.peek() {
        match prefix.kind() {
            Prefix::Disk(d) | Prefix::VerbatimDisk(d) => {
                out.push('/');
                out.push(char::from(d));
                out.push(':');
            }
            Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
                encode(&server.to_string_lossy(), &mut out);
                out.push('/');
                encode(&share.to_string_lossy(), &mut out);
            }
            _ => return None,
        }
        components.next();
    }
    let mut any = false;
    for c in components {
        match c {
            Component::RootDir => {}
            Component::Normal(s) => {
                out.push('/');
                encode(&s.to_string_lossy(), &mut out);
                any = true;
            }
            _ => return None,
        }
    }
    if !any {
        out.push('/');
    }
    Uri::from_str(&out).ok()
}

/// The path of a `file://` URI; `None` for other schemes.
pub fn to_path(uri: &Uri) -> Option<PathBuf> {
    let s = uri.as_str();
    let rest = s
        .strip_prefix("file://")
        .or_else(|| s.strip_prefix("FILE://"))?;
    let (authority, path) = match rest.find('/') {
        Some(i) => rest.split_at(i),
        None => (rest, "/"),
    };
    let path = decode(path)?;
    let authority = decode(authority)?;
    let mut out = String::new();
    if !authority.is_empty() && authority != "localhost" {
        // \\server\share\...
        out.push_str(if cfg!(windows) { r"\\" } else { "//" });
        out.push_str(&authority);
    }
    // "/C:/x" → "C:/x" (also with a lowercase or encoded drive letter).
    let bytes = path.as_bytes();
    let path = if cfg!(windows)
        && bytes.len() >= 3
        && bytes[0] == b'/'
        && bytes[1].is_ascii_alphabetic()
        && bytes[2] == b':'
    {
        &path[1..]
    } else {
        &path[..]
    };
    out.push_str(path);
    if cfg!(windows) {
        out = out.replace('/', "\\");
    }
    Some(normalize(Path::new(&out)))
}

/// The same path in one spelling: on Windows the drive letter uppercase and
/// no `\\?\` prefix (paths compared as keys of open documents and
/// diagnostics).
pub fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::Prefix(p) => match p.kind() {
                Prefix::Disk(d) | Prefix::VerbatimDisk(d) => {
                    out.push(format!("{}:", char::from(d.to_ascii_uppercase())));
                }
                Prefix::VerbatimUNC(server, share) => {
                    out.push(format!(
                        r"\\{}\{}",
                        server.to_string_lossy(),
                        share.to_string_lossy()
                    ));
                }
                _ => out.push(p.as_os_str()),
            },
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Percent-encodes everything but unreserved characters (RFC 3986).
fn encode(s: &str, out: &mut String) {
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
}

fn decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uri(s: &str) -> Uri {
        Uri::from_str(s).unwrap()
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_round_trip() {
        let path = Path::new(r"c:\Progetti\caffè e latte\#1 100%.rs");
        let u = from_path(path).unwrap();
        assert_eq!(
            u.as_str(),
            "file:///C:/Progetti/caff%C3%A8%20e%20latte/%231%20100%25.rs"
        );
        assert_eq!(
            to_path(&u).unwrap(),
            PathBuf::from(r"C:\Progetti\caffè e latte\#1 100%.rs")
        );
        // Spellings used by other clients and servers.
        let expected = PathBuf::from(r"F:\Source\a.rs");
        assert_eq!(to_path(&uri("file:///f%3A/Source/a.rs")).unwrap(), expected);
        assert_eq!(to_path(&uri("file:///f:/Source/a.rs")).unwrap(), expected);
        assert_eq!(
            to_path(&uri("file:///F:/Source/a.rs")),
            Some(normalize(Path::new(r"\\?\F:\Source\a.rs")))
        );
        // UNC.
        let unc = Path::new(r"\\server\share\dir\x.py");
        let u = from_path(unc).unwrap();
        assert_eq!(u.as_str(), "file://server/share/dir/x.py");
        assert_eq!(to_path(&u).unwrap(), unc);
    }

    #[cfg(unix)]
    #[test]
    fn unix_paths_round_trip() {
        let path = Path::new("/home/me/caffè e latte/a.rs");
        let u = from_path(path).unwrap();
        assert_eq!(u.as_str(), "file:///home/me/caff%C3%A8%20e%20latte/a.rs");
        assert_eq!(to_path(&u).unwrap(), path);
    }

    #[test]
    fn other_schemes_are_not_paths() {
        assert_eq!(to_path(&uri("untitled:Untitled-1")), None);
        assert_eq!(to_path(&uri("https://example.com/a")), None);
    }
}
