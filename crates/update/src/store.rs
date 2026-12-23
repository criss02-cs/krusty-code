//! La cartella degli aggiornamenti, comune a tutte le finestre: l'ultimo
//! `latest.json` con la sua firma, il pacchetto scaricato, che cosa si è già
//! provato a installare. Di quello che c'è scritto non ci si fida: firma e
//! hash si ricontrollano a ogni uso.

use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use semver::Version;
use serde::{Deserialize, Serialize};

use crate::{Error, Manifest, Source, fetch};

/// Between a check and the next.
const EVERY: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
    source: Source,
    current: Version,
    /// The package this installation can install by itself.
    package: Option<&'static str>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    /// Seconds from the Unix epoch.
    checked: u64,
    manifest: String,
    signature: String,
    /// Tried once: if it is still here it did not work.
    attempted: Option<Version>,
}

/// A newer version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub version: Version,
    pub notes: String,
    /// Downloaded: the next start installs it.
    pub ready: bool,
}

/// How to start again after the installation: one for each window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reopen {
    /// Its command line, without the program.
    pub args: Vec<String>,
    /// The folder it was started in.
    pub current_dir: Option<PathBuf>,
}

impl Store {
    pub fn new(
        dir: PathBuf,
        source: Source,
        current: Version,
        package: Option<&'static str>,
    ) -> Self {
        Self {
            dir,
            source,
            current,
            package,
        }
    }

    /// Asks for the latest version, at most once a day unless `now`, and
    /// downloads it if this installation can use it and `download` is set.
    pub fn check(&self, now: bool, download: bool) -> Result<Option<Found>, Error> {
        fs::create_dir_all(&self.dir)?;
        let lock = File::create(self.dir.join("check.lock"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) if now => return Err(Error::Busy),
            Err(TryLockError::WouldBlock) => return Ok(self.found()),
            Err(TryLockError::Error(e)) => return Err(e.into()),
        }
        let mut state = self.state();
        // A clock that went back must not stop the checks.
        let age = seconds().checked_sub(state.checked);
        if now || age.is_none_or(|a| a >= EVERY.as_secs()) || self.manifest(&state).is_none() {
            let base = &self.source.base;
            let text = fetch::text(&format!("{base}/latest.json"))?;
            let signature = fetch::text(&format!("{base}/latest.json.minisig"))?;
            let not_text = |_| Error::Untrusted(t!("content cannot be read"));
            let signature = String::from_utf8(signature).map_err(not_text)?;
            Manifest::verified(&text, &signature, &self.source.keys)?;
            // Meanwhile a start may have tried to install.
            state.attempted = self.state().attempted;
            state.checked = seconds();
            state.manifest = String::from_utf8(text).map_err(not_text)?;
            state.signature = signature;
            self.write(&state)?;
        }
        let newer = self.newer(&state);
        if download && let Some(manifest) = &newer {
            self.download(manifest, &state)?;
        }
        self.clean(newer.as_ref());
        Ok(self.found())
    }

    /// What is known without asking.
    pub fn found(&self) -> Option<Found> {
        let state = self.state();
        let manifest = self.newer(&state)?;
        let ready = self.package_of(&manifest, &state).is_some_and(|(_, file)| {
            // The whole check is of `installer`: this is only for the words.
            file.is_file()
        });
        Some(Found {
            version: manifest.version,
            notes: manifest.notes,
            ready,
        })
    }

    /// The installer to run now, checked again. It is given only once: from
    /// now on this version counts as tried.
    pub fn installer(&self) -> Result<Option<PathBuf>, Error> {
        let mut state = self.state();
        let Some(manifest) = self.newer(&state) else {
            return Ok(None);
        };
        let Some((package, file)) = self.package_of(&manifest, &state) else {
            return Ok(None);
        };
        let from = match File::open(&file) {
            Ok(from) => from,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        if let Err(e) = fetch::check(package, from, &mut io::sink()) {
            // The next check downloads it again.
            fs::remove_file(&file)?;
            return Err(e);
        }
        state.attempted = Some(manifest.version);
        // If this cannot be written, a broken installer would run at each start.
        self.write(&state)?;
        Ok(Some(file))
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// For the process the installer starts.
    pub fn save_reopen(&self, windows: &[Reopen]) -> io::Result<()> {
        write(&self.reopen_file(), &serde_json::to_vec(windows)?)
    }

    /// One more, from a process started during the installation.
    pub fn add_reopen(&self, window: Reopen) -> io::Result<()> {
        let mut windows = self.reopen();
        windows.push(window);
        self.save_reopen(&windows)
    }

    /// Only once.
    pub fn take_reopen(&self) -> Vec<Reopen> {
        let windows = self.reopen();
        let _ = fs::remove_file(self.reopen_file());
        windows
    }

    fn reopen(&self) -> Vec<Reopen> {
        let text = fs::read(self.reopen_file()).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    fn reopen_file(&self) -> PathBuf {
        self.dir.join("reopen.json")
    }

    fn download(&self, manifest: &Manifest, state: &State) -> Result<(), Error> {
        let Some((package, file)) = self.package_of(manifest, state) else {
            return Ok(());
        };
        if file.is_file() {
            return Ok(());
        }
        let part = file.with_extension("part");
        let mut out = File::create(&part)?;
        let done = fetch::package(package, &mut out).and_then(|()| Ok(out.sync_all()?));
        drop(out);
        let done = done.and_then(|()| Ok(fs::rename(&part, &file)?));
        if done.is_err() {
            let _ = fs::remove_file(&part);
        }
        done
    }

    /// The package of `manifest` for this installation, and where it is or
    /// will be. None if it was already tried.
    fn package_of<'m>(
        &self,
        manifest: &'m Manifest,
        state: &State,
    ) -> Option<(&'m crate::Package, PathBuf)> {
        if state.attempted.as_ref() == Some(&manifest.version) {
            return None;
        }
        let package = manifest.packages.get(self.package?)?;
        Some((package, self.dir.join(name(&manifest.version))))
    }

    /// Removes the installers that are not of `keep`.
    fn clean(&self, keep: Option<&Manifest>) {
        let keep = keep.map(|m| name(&m.version));
        for file in fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let name = file.file_name();
            let Some(name) = name.to_str() else { continue };
            let ours = name.starts_with(PREFIX) && Some(name) != keep.as_deref();
            // It may be running.
            if ours && let Err(e) = fs::remove_file(file.path()) {
                tracing::debug!("{name} non eliminato: {e}");
            }
        }
    }

    fn newer(&self, state: &State) -> Option<Manifest> {
        let manifest = self.manifest(state)?;
        manifest.is_newer_than(&self.current).then_some(manifest)
    }

    fn manifest(&self, state: &State) -> Option<Manifest> {
        let text = state.manifest.as_bytes();
        Manifest::verified(text, &state.signature, &self.source.keys).ok()
    }

    fn state(&self) -> State {
        let text = fs::read(self.dir.join("state.json")).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    fn write(&self, state: &State) -> Result<(), Error> {
        let text = serde_json::to_vec(state).map_err(io::Error::from)?;
        Ok(write(&self.dir.join("state.json"), &text)?)
    }
}

const PREFIX: &str = "KrustyCode-";

fn name(version: &Version) -> String {
    format!("{PREFIX}{version}-setup.exe")
}

/// In one step: another window may be reading it.
fn write(file: &Path, text: &[u8]) -> io::Result<()> {
    let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&tmp, text)?;
    fs::rename(&tmp, file)
}

fn seconds() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |d| d.as_secs())
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
