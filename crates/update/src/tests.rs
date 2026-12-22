//! Un server finto su 127.0.0.1 e chiavi create al momento: mai GitHub.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use minisign::KeyPair;
use sha2::{Digest, Sha256};

use super::*;

const SETUP: &str = "windows-x64-setup.exe";

type Files = Arc<Mutex<HashMap<String, Vec<u8>>>>;

struct Server {
    base: String,
    files: Files,
    requests: Arc<AtomicUsize>,
    keys: KeyPair,
    dir: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn server(name: &str) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let files = Files::default();
    let requests = Arc::new(AtomicUsize::new(0));
    let (served, count) = (files.clone(), requests.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut lines = BufReader::new(&stream).lines();
            let first = lines.next().unwrap().unwrap();
            while lines.next().is_some_and(|l| !l.unwrap().is_empty()) {}
            count.fetch_add(1, Ordering::Relaxed);
            let path = first.split(' ').nth(1).unwrap().trim_start_matches('/');
            let body = served.lock().unwrap().get(path).cloned();
            let status = if body.is_some() {
                "200 OK"
            } else {
                "404 Not Found"
            };
            let body = body.unwrap_or_default();
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            // Who has read enough goes away.
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    let dir = std::env::temp_dir().join(format!("krusty-update-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    Server {
        base,
        files,
        requests,
        keys: KeyPair::generate_unencrypted_keypair().unwrap(),
        dir,
    }
}

impl Server {
    fn put(&self, name: &str, body: &[u8]) {
        let mut files = self.files.lock().unwrap();
        files.insert(name.to_owned(), body.to_vec());
    }

    /// A release with `body` as its installer.
    fn publish(&self, version: &str, body: &[u8]) {
        let hash: String = Sha256::digest(body)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let text = format!(
            r#"{{"version":"{version}","notes":"novità","future":1,"packages":{{"{SETUP}":
            {{"url":"{}/setup","sha256":"{hash}","size":{}}}}}}}"#,
            self.base,
            body.len()
        );
        self.put("latest.json", text.as_bytes());
        self.put(
            "latest.json.minisig",
            self.sign(&self.keys, &text).as_bytes(),
        );
        self.put("setup", body);
    }

    fn sign(&self, keys: &KeyPair, text: &str) -> String {
        minisign::sign(None, &keys.sk, text.as_bytes(), None, None)
            .unwrap()
            .into_string()
    }

    fn store(&self, current: &str) -> Store {
        self.store_with(current, &[&self.keys])
    }

    fn store_with(&self, current: &str, keys: &[&KeyPair]) -> Store {
        let source = Source {
            base: self.base.clone(),
            keys: keys
                .iter()
                .map(|k| k.pk.clone().to_box().unwrap().into_string())
                .collect(),
        };
        let current = Version::parse(current).unwrap();
        Store::new(self.dir.clone(), source, current, Some(SETUP))
    }

    fn requests(&self) -> usize {
        self.requests.load(Ordering::Relaxed)
    }
}

fn untrusted<T: std::fmt::Debug>(result: Result<T, Error>) {
    assert!(matches!(result, Err(Error::Untrusted(_))), "{result:?}");
}

#[test]
fn an_update_is_downloaded_and_installed_once() {
    let server = server("once");
    server.publish("0.5.0", b"installer");
    let store = server.store("0.4.0");
    let found = store.check(false, true).unwrap().unwrap();
    assert_eq!(
        (found.version.to_string().as_str(), found.ready),
        ("0.5.0", true)
    );
    assert_eq!(found.notes, "novità");
    assert_eq!(server.requests(), 3);
    // Another window, the same day: nothing is asked.
    assert_eq!(
        server.store("0.4.0").check(false, true).unwrap(),
        Some(found)
    );
    assert_eq!(server.requests(), 3);

    let file = store.installer().unwrap().unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"installer");
    // It did not work: not again, but it is still known.
    assert_eq!(store.installer().unwrap(), None);
    let found = store.check(true, true).unwrap().unwrap();
    assert!(!found.ready);
    // The next one gets its chance, and the old file goes away.
    server.publish("0.5.1", b"another");
    assert!(store.check(true, true).unwrap().unwrap().ready);
    assert!(!file.exists());
    assert!(store.installer().unwrap().is_some());
    // It worked.
    let store = server.store("0.5.1");
    assert_eq!(store.check(false, true).unwrap(), None);
    assert_eq!(store.installer().unwrap(), None);
    let left = fs::read_dir(&server.dir).unwrap().flatten();
    assert!(
        !left
            .map(|f| f.file_name())
            .any(|n| n.to_string_lossy().ends_with(".exe"))
    );
}

#[test]
fn only_newer_versions_count() {
    let server = server("newer");
    for version in ["0.4.0", "0.3.9", "0.5.0-beta.1"] {
        server.publish(version, b"x");
        assert_eq!(server.store("0.4.0").check(true, true).unwrap(), None);
    }
    server.publish("0.10.0", b"x");
    assert!(server.store("0.9.0").check(true, true).unwrap().is_some());
    // From a beta to its final version.
    assert!(
        server
            .store("0.10.0-beta.2")
            .check(true, true)
            .unwrap()
            .is_some()
    );
}

#[test]
fn only_our_signature_counts() {
    let server = server("signature");
    let other = KeyPair::generate_unencrypted_keypair().unwrap();
    server.publish("0.5.0", b"x");
    untrusted(server.store_with("0.4.0", &[&other]).check(true, true));
    untrusted(server.store_with("0.4.0", &[]).check(true, true));
    // The spare one is as good.
    let both = server.store_with("0.4.0", &[&other, &server.keys]);
    assert!(both.check(true, false).unwrap().is_some());
    // A changed text with the signature of the real one.
    let real = server.files.lock().unwrap()["latest.json"].clone();
    let text = String::from_utf8(real).unwrap();
    server.put("latest.json", text.replace("0.5.0", "0.6.0").as_bytes());
    untrusted(both.check(true, false));
    server.put("latest.json.minisig", b"boh");
    untrusted(both.check(true, false));
    // What was known stays.
    assert_eq!(both.found().unwrap().version.to_string(), "0.5.0");
    // Neither the file on disk is trusted.
    let state = server.dir.join("state.json");
    let text = fs::read_to_string(&state).unwrap();
    fs::write(&state, text.replace("0.5.0", "0.6.0")).unwrap();
    assert_eq!(both.found(), None);
}

#[test]
fn only_the_signed_package_is_installed() {
    let server = server("package");
    server.publish("0.5.0", b"installer");
    let store = server.store("0.4.0");
    for wrong in [&b"INSTALLER"[..], b"install", b"installer and more"] {
        server.put("setup", wrong);
        untrusted(store.check(true, true));
        assert!(!store.found().unwrap().ready);
        assert_eq!(store.installer().unwrap(), None);
    }
    server.put("setup", b"installer");
    assert!(store.check(true, true).unwrap().unwrap().ready);
    // Changed after the download: thrown away, and downloaded again.
    fs::write(server.dir.join("KrustyCode-0.5.0-setup.exe"), b"INSTALLER").unwrap();
    untrusted(store.installer());
    assert!(store.check(false, true).unwrap().unwrap().ready);
    assert!(store.installer().unwrap().is_some());
}

#[test]
fn without_download_it_only_tells() {
    let server = server("notify");
    server.publish("0.5.0", b"x");
    let found = server.store("0.4.0").check(true, false).unwrap().unwrap();
    assert!(!found.ready);
    assert_eq!(server.requests(), 2);
    // An installation that cannot do it by itself.
    let mut store = server.store("0.4.0");
    store.package = None;
    assert!(!store.check(true, true).unwrap().unwrap().ready);
    assert_eq!(store.installer().unwrap(), None);
}

#[test]
fn problems_of_the_network() {
    let server = server("network");
    let store = server.store("0.4.0");
    // No release yet, or a private repository.
    assert!(matches!(store.check(true, true), Err(Error::Network(_))));
    server.put("latest.json", &vec![b' '; 300 * 1024]);
    assert!(matches!(store.check(true, true), Err(Error::Network(_))));
    // It is asked again, without waiting a day.
    server.publish("0.5.0", b"x");
    assert!(store.check(false, true).unwrap().is_some());
}

#[test]
fn one_window_at_a_time() {
    let server = server("lock");
    server.publish("0.5.0", b"x");
    let store = server.store("0.4.0");
    fs::create_dir_all(&server.dir).unwrap();
    let lock = File::create(server.dir.join("check.lock")).unwrap();
    lock.lock().unwrap();
    assert_eq!(store.check(false, true).unwrap(), None);
    assert!(matches!(store.check(true, true), Err(Error::Busy)));
    drop(lock);
    assert!(store.check(false, true).unwrap().is_some());
}

#[test]
fn the_windows_are_reopened_once() {
    let server = server("reopen");
    fs::create_dir_all(&server.dir).unwrap();
    let store = server.store("0.4.0");
    let window = |arg: &str| Reopen {
        args: vec![arg.to_owned()],
        current_dir: None,
    };
    let windows = [window("C:\\è \"x\""), window("b")];
    store.save_reopen(&windows[..1]).unwrap();
    store.add_reopen(windows[1].clone()).unwrap();
    assert_eq!(store.take_reopen(), windows);
    assert_eq!(store.take_reopen(), []);
}
