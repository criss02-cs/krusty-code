//! "Segnala un problema": il modulo delle issue di GitHub nel browser, con
//! versione, sistema e linguaggio già scritti. Dopo un crash anche il
//! resoconto, negli appunti e ripulito. Niente parte da solo: invia l'utente,
//! dal suo account.

use std::path::Path;

use crate::modal::Modal;
use crate::{App, crash};

pub(crate) const REPOSITORY: &str = "https://github.com/criss02-cs/krusty-code";

impl App {
    pub(crate) fn report_issue(&mut self) {
        let language = crate::doc_language(self.doc()).map(|l| l.name);
        self.open_address(&form(language));
    }

    /// The button of [`Modal::Restore`], which stays open: its question still
    /// waits for an answer.
    pub(crate) fn report_crash(&mut self) {
        let Some(Modal::Restore {
            report: Some(path), ..
        }) = &self.modal
        else {
            return;
        };
        let home = std::env::home_dir();
        let copy = std::fs::read_to_string(path)
            .map(|text| clean(&text, home.as_deref()))
            .map_err(|e| e.to_string())
            .and_then(|text| {
                let clipboard = self.clipboard.as_mut();
                let clipboard = clipboard.ok_or(t!("clipboard not available"))?;
                clipboard.set_text(text).map_err(|e| e.to_string())
            });
        if let Err(e) = &copy {
            tracing::error!("resoconto non copiato: {e}");
        }
        if let Some(Modal::Restore { copied, .. }) = &mut self.modal {
            *copied = Some(copy.is_ok());
        }
        // Not of the open file: it is not the one of the crash.
        self.open_address(&form(None));
    }
}

/// The address of the form. Only what is in it is sent: never paths, names or
/// text of files.
fn form(language: Option<&str>) -> String {
    let os = match std::env::consts::OS {
        "windows" => "Windows",
        "macos" => "macOS",
        other => other,
    };
    let mut url = format!(
        "{REPOSITORY}/issues/new?template=bug.yml&version={}&os={}",
        encode(env!("CARGO_PKG_VERSION")),
        encode(&format!("{os} {}", std::env::consts::ARCH)),
    );
    if let Some(language) = language {
        url += "&language=";
        url += &encode(language);
    }
    url
}

fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            out += &format!("%{b:02X}");
        }
    }
    out
}

/// What of a report can be public: not the log, which names files and
/// projects, nor the home folder, nor the text a panic quotes, which can come
/// from a document.
fn clean(report: &str, home: Option<&Path>) -> String {
    let end = report.find(crash::LOG_TITLE).unwrap_or(report.len());
    let mut text = without_quote(report[..end].trim_end());
    if let Some(home) = home.and_then(Path::to_str).filter(|h| h.len() > 1) {
        // As it is, with the other slashes, and as `{:?}` writes it.
        for home in [
            home.replace('\\', "\\\\"),
            home.to_owned(),
            home.replace('\\', "/"),
        ] {
            text = replace_ignoring_case(&text, &home, "~");
        }
    }
    text + "\n"
}

/// The panics of the slices of a `str` end with its text: ``… of `text` ``,
/// ``… when slicing `text` ``, then our `[file:line]`.
fn without_quote(text: &str) -> String {
    let start = ["bounds of `", ") of `", "when slicing `"]
        .iter()
        .filter_map(|p| text.find(p).map(|at| at + p.len()))
        .min();
    let Some(start) = start else {
        return text.to_owned();
    };
    // The text may have anything in it, line ends and quotes included.
    let end = ["` [", "`[...] ["]
        .iter()
        .filter_map(|p| text[start..].rfind(p))
        .max();
    let rest = end.map_or("", |end| &text[start + end..]);
    format!("{}…{rest}", &text[..start])
}

/// Windows does not care about the case of a path, and who writes it neither.
fn replace_ignoring_case(text: &str, from: &str, to: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let same = rest.get(..from.len());
        if same.is_some_and(|s| s.eq_ignore_ascii_case(from)) {
            out += to;
            rest = &rest[from.len()..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_has_only_version_system_and_language() {
        let url = form(Some("C#"));
        let version = env!("CARGO_PKG_VERSION");
        assert!(url.starts_with(&format!(
            "{REPOSITORY}/issues/new?template=bug.yml&version={version}&os="
        )));
        assert!(url.ends_with("&language=C%23"), "{url}");
        assert!(!url.contains(' '));
        assert!(!form(None).contains("language"));
        assert_eq!(encode("è a&b"), "%C3%A8%20a%26b");
    }

    #[test]
    fn a_report_is_cleaned() {
        let report = format!(
            "KrustyCode 1 (windows x86_64)\n\nno C:\\Users\\Anna\\x, c:/users/anna/y, \
             \"C:\\\\Users\\\\Anna\\\\z\" [a.rs:1]\n\n0: main{}segreto\n",
            crash::LOG_TITLE
        );
        let text = clean(&report, Some(Path::new("C:\\Users\\Anna")));
        assert_eq!(
            text,
            "KrustyCode 1 (windows x86_64)\n\nno ~\\x, ~/y, \"~\\\\z\" [a.rs:1]\n\n0: main\n"
        );
        let text = clean("in /home/anna/è/x\n", Some(Path::new("/home/anna")));
        assert_eq!(text, "in ~/è/x\n");
        assert_eq!(clean("x /a", None), "x /a\n");
    }

    #[test]
    fn the_text_of_a_document_is_left_out() {
        // The real messages, whatever this version of Rust writes in them.
        let secret = "mia `password`\n\n[segreta] è";
        let long = secret.repeat(20);
        let slices: [&(dyn Fn() + std::panic::RefUnwindSafe); 4] = [
            &|| drop(std::hint::black_box(&secret[secret.len() - 1..]).to_owned()),
            &|| drop(std::hint::black_box(&secret[..secret.len() + 9]).to_owned()),
            &|| drop(std::hint::black_box(&secret[std::hint::black_box(5)..3]).to_owned()),
            &|| drop(std::hint::black_box(&long[..long.len() - 1]).to_owned()),
        ];
        for slice in slices {
            let e = std::panic::catch_unwind(slice).unwrap_err();
            let message = e.downcast_ref::<String>().unwrap();
            let text = clean(&format!("K\n\n{message} [a.rs:1]\n\n0: main"), None);
            assert!(!text.contains("password"), "{text}");
            assert!(!text.contains("segreta"), "{text}");
            assert!(text.ends_with("[a.rs:1]\n\n0: main\n"), "{text}");
        }
        let other = "called `Result::unwrap()` on an `Err` value: X [a.rs:1]";
        assert_eq!(clean(other, None), format!("{other}\n"));
    }
}
