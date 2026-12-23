//! Le richieste, sincrone: girano in un thread dell'app.

use std::io::{Read, Write};
use std::time::Duration;

use sha2::{Digest, Sha256};
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use crate::{Error, Package};

/// The manifest and its signature.
const MAX_TEXT: u64 = 256 * 1024;
const TEXT_TIMEOUT: Duration = Duration::from_secs(20);
/// Of the whole package: 12 MB on a very slow line.
const PACKAGE_TIMEOUT: Duration = Duration::from_secs(30 * 60);

fn agent(timeout: Duration) -> Agent {
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(timeout))
        .timeout_connect(Some(TEXT_TIMEOUT))
        // Who we are, and nothing about the user or the computer.
        .user_agent(concat!("KrustyCode/", env!("CARGO_PKG_VERSION")))
        .build()
        .new_agent()
}

fn network(e: ureq::Error) -> Error {
    Error::Network(e.to_string())
}

pub fn text(url: &str) -> Result<Vec<u8>, Error> {
    let mut answer = agent(TEXT_TIMEOUT).get(url).call().map_err(network)?;
    let body = answer.body_mut().with_config().limit(MAX_TEXT);
    body.read_to_vec().map_err(network)
}

/// Writes the package in `out`, if it is the one of the manifest.
pub fn package(package: &Package, out: &mut impl Write) -> Result<(), Error> {
    let mut answer = agent(PACKAGE_TIMEOUT)
        .get(&package.url)
        .call()
        .map_err(network)?;
    // One byte more than it should have, to notice.
    let body = answer.body_mut().as_reader().take(package.size + 1);
    check(package, body, out)
}

/// Copies `from` in `out` while checking size and hash.
pub fn check(package: &Package, mut from: impl Read, out: &mut impl Write) -> Result<(), Error> {
    let mut hash = Sha256::new();
    let mut size = 0;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let n = match from.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(Error::Network(e.to_string())),
        };
        hash.update(&buffer[..n]);
        out.write_all(&buffer[..n])?;
        size += n as u64;
    }
    if size != package.size {
        return Err(Error::Untrusted(t!("the package is incomplete")));
    }
    let hex: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if !hex.eq_ignore_ascii_case(&package.sha256) {
        return Err(Error::Untrusted(t!("the package is not the signed one")));
    }
    Ok(())
}
