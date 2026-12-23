//! Aggiornamenti: `latest.json` dell'ultima release di GitHub, la sua firma,
//! il pacchetto scaricato. Nessuna dipendenza di UI: quando controllare e
//! quando installare lo decide l'app.
//!
//! Si fida solo della firma: chi può scrivere nelle release, o in mezzo alla
//! rete, non può far installare niente senza la chiave privata.

#![cfg_attr(test, allow(clippy::unwrap_used))]

#[macro_use]
extern crate editor_i18n;

mod fetch;
mod manifest;
mod store;

pub use manifest::{Manifest, Package};
pub use semver::Version;
pub use store::{Found, Reopen, Store};

/// Where to look, and whom to trust.
#[derive(Debug, Clone)]
pub struct Source {
    /// `latest.json` and `latest.json.minisig` are under it.
    pub base: String,
    /// Any of them, as in a `.pub` file or only its base64.
    pub keys: Vec<String>,
}

/// The public keys of the releases (see `keys/README.md`).
const KEYS: &[&str] = &[
    include_str!("../keys/release.pub"),
    include_str!("../keys/spare.pub"),
];

const RELEASES: &str = "https://github.com/criss02-cs/krusty-code/releases";

impl Source {
    /// The releases of the project.
    pub fn official() -> Self {
        Self {
            base: format!("{RELEASES}/latest/download"),
            keys: KEYS.iter().map(|k| (*k).to_owned()).collect(),
        }
    }
}

/// The version of this program.
pub fn current() -> Version {
    // Cargo has already read it as a version.
    Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or_else(|_| Version::new(0, 0, 0))
}

/// The page of a version, for the browser.
pub fn page(version: &Version) -> String {
    format!("{RELEASES}/tag/v{version}")
}

#[derive(Debug)]
pub enum Error {
    /// No answer, or not a good one.
    Network(String),
    /// The signature, the hash or the size are not right.
    Untrusted(&'static str),
    Io(std::io::Error),
    /// Another window is already at it.
    Busy,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Network(e) => write!(f, "{e}"),
            Self::Untrusted(what) => f.write_str(what),
            Self::Io(e) => write!(f, "{e}"),
            Self::Busy => f.write_str(t!("another window is already checking")),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    /// The release checks its signature with the files: the program must
    /// know the same keys.
    #[test]
    fn the_program_has_the_keys_of_the_repository() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("keys");
        let files = std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path());
        let files = files.filter(|p| p.extension().is_some_and(|e| e == "pub"));
        let mut keys: Vec<String> = files.map(|p| std::fs::read_to_string(p).unwrap()).collect();
        for key in &keys {
            minisign_verify::PublicKey::decode(key).unwrap();
        }
        let mut known = Source::official().keys;
        keys.sort();
        known.sort();
        assert_eq!(keys, known);
        assert_eq!(keys.len(), 2, "in use and spare");
    }

    /// Signed with minisign 2.0.1, as the releases are (SLH-DSA): the other
    /// tests have Ed25519 keys, the only ones their library can make.
    #[test]
    fn the_signatures_of_minisign_2_are_accepted() {
        let text = include_bytes!("../tests-data/latest.json");
        let signature = include_str!("../tests-data/latest.json.minisig");
        let key = include_str!("../tests-data/prova.pub").to_owned();
        let manifest = Manifest::verified(text, signature, std::slice::from_ref(&key)).unwrap();
        assert_eq!(manifest.version, Version::new(9, 9, 9));
        assert!(Manifest::verified(b"{}", signature, &[key]).is_err());
        let ours = Source::official().keys;
        assert!(Manifest::verified(text, signature, &ours).is_err());
    }
}
