//! `latest.json`, scritto da `packaging/release/manifest.py`.

use std::collections::BTreeMap;

use minisign_verify::{PublicKey, Signature};
use semver::Version;
use serde::Deserialize;

use crate::Error;

/// Unknown fields are ignored: a future version may add some.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Manifest {
    pub version: Version,
    /// Markdown, in English.
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub packages: BTreeMap<String, Package>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Package {
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

impl Manifest {
    /// Nothing of `text` is read before one of `keys` says it is ours.
    pub(crate) fn verified(text: &[u8], signature: &str, keys: &[String]) -> Result<Self, Error> {
        let signature = Signature::decode(signature)
            .map_err(|_| Error::Untrusted(t!("signature cannot be read")))?;
        let valid = keys.iter().any(|key| {
            let key = PublicKey::decode(key).or_else(|_| PublicKey::from_base64(key.trim()));
            key.is_ok_and(|key| key.verify(text, &signature, false).is_ok())
        });
        if !valid {
            return Err(Error::Untrusted(t!("invalid signature")));
        }
        serde_json::from_slice(text).map_err(|_| Error::Untrusted(t!("content cannot be read")))
    }

    /// Betas are never proposed, not even to who has an older one.
    pub(crate) fn is_newer_than(&self, current: &Version) -> bool {
        self.version.pre.is_empty() && self.version > *current
    }
}
