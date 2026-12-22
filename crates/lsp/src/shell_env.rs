//! Il `PATH` della shell di login. Un'app aperta dal Finder (o dal menu di un
//! desktop Linux) riceve solo quello di sistema, senza Homebrew, rustup, nvm:
//! i server non si troverebbero, né i programmi che lanciano (`cargo`, `node`).
//!
//! Su Windows un'app ha il `PATH` di chi l'ha avviata, che può essere più
//! vecchio dell'ultima installazione: si aggiungono le cartelle del registro,
//! come fa il terminale integrato. Solo se anche così manca Node.js si chiede
//! a PowerShell, il cui profilo può aggiungerlo (fnm).

use std::ffi::OsString;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

/// A shell whose startup files wait for something is given up.
pub const TIMEOUT: Duration = Duration::from_secs(5);

/// Printed before the environment: startup files may print too.
const MARK: &str = "__krustycode_env__";

/// Whether the `PATH` must be asked to the shell: not from a terminal, which
/// sets `TERM` and has the right one already. On Windows only if Node.js is
/// not in `path` (ours, with the registry's).
pub fn needed(path: Option<&str>) -> bool {
    if cfg!(windows) {
        crate::servers::find_program("node", path).is_none()
    } else {
        std::env::var_os("TERM").is_none()
    }
}

/// `current` (or our `PATH`) with the folders that the registry has now;
/// `None` where there is no registry.
#[cfg(not(windows))]
pub fn with_registry(_current: Option<&str>) -> Option<String> {
    None
}

#[cfg(windows)]
pub fn with_registry(current: Option<&str>) -> Option<String> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

    const MACHINE: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";
    let current = match current {
        Some(path) => path.to_owned(),
        None => std::env::var("PATH").unwrap_or_default(),
    };
    let open = |root, key| RegKey::predef(root).open_subkey(key).ok();
    let keys = [
        open(HKEY_CURRENT_USER, "Environment"),
        open(HKEY_LOCAL_MACHINE, MACHINE),
    ];
    let value = |key: &Option<RegKey>, name: &str| key.as_ref()?.get_value::<String, _>(name).ok();
    let var = |name: &str| {
        let new = keys.iter().find_map(|key| value(key, name));
        new.or_else(|| std::env::var(name).ok())
    };
    // The machine's first, as Windows does.
    let lists = keys.iter().rev().filter_map(|key| value(key, "Path"));
    let added: Vec<String> = lists.map(|list| expand(&list, &var)).collect();
    Some(join(&current, &added.join(";")))
}

/// The variables (`%NAME%`) of `text` with their values, which may have
/// others; an unknown one stays.
#[cfg(any(windows, test))]
fn expand(text: &str, var: &impl Fn(&str) -> Option<String>) -> String {
    fn go(text: &str, var: &impl Fn(&str) -> Option<String>, depth: u8) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some((before, after)) = rest.split_once('%') {
            out.push_str(before);
            let known = after.split_once('%').and_then(|(name, next)| {
                let value = var(name).filter(|_| !name.is_empty() && depth < 4)?;
                Some((go(&value, var, depth + 1), next))
            });
            match known {
                Some((value, next)) => {
                    out.push_str(&value);
                    rest = next;
                }
                None => {
                    out.push('%');
                    rest = after;
                }
            }
        }
        out + rest
    }
    go(text, var, 0)
}

/// Windows' list `first`, then the folders of `then` that it does not have.
#[cfg(any(windows, test))]
fn join(first: &str, then: &str) -> String {
    let plain = |dir: &str| dir.trim_end_matches('\\').to_lowercase();
    let mut seen = std::collections::HashSet::new();
    let dirs = first.split(';').chain(then.split(';'));
    let dirs = dirs.map(str::trim).filter(|d| !d.is_empty());
    let dirs: Vec<&str> = dirs.filter(|d| seen.insert(plain(d))).collect();
    dirs.join(";")
}

/// The user's shell.
pub fn shell() -> OsString {
    std::env::var_os("SHELL")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/bin/sh".into())
}

/// The `PATH` of PowerShell after the user's profile, with the folders of
/// `path` first. The execution policy stays the user's.
#[cfg(windows)]
pub async fn path_of_powershell(path: Option<String>) -> Option<String> {
    // No console window.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let find = |name| crate::servers::find_program(name, path.as_deref());
    let shell = find("pwsh").or_else(|| find("powershell"))?;
    let script = format!(
        "try {{ [Console]::OutputEncoding = [Text.Encoding]::UTF8 }} catch {{}}; \
         Write-Output '{MARK}'; Write-Output \"PATH=$env:Path\""
    );
    let mut command = Command::new(shell);
    if let Some(path) = &path {
        command.env("PATH", path);
    }
    let output = command
        .args(["-NoLogo", "-NonInteractive", "-Command", &script])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .kill_on_drop(true)
        .output()
        .await
        .ok()?;
    let found = parse(&String::from_utf8_lossy(&output.stdout))?;
    Some(join(path.as_deref().unwrap_or_default(), &found))
}

/// The `PATH` of `shell` as login and interactive (`.zprofile` and `.zshrc`
/// both change it). None if it fails; the caller sets a [`TIMEOUT`].
pub async fn path_of(shell: OsString) -> Option<String> {
    // `env` and not `$PATH`: it is a list in fish.
    let output = Command::new(shell)
        .args(["-l", "-i", "-c", &format!("echo {MARK}; /usr/bin/env")])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .ok()?;
    parse(&String::from_utf8_lossy(&output.stdout))
}

fn parse(output: &str) -> Option<String> {
    let (_, env) = output.split_once(MARK)?;
    env.lines()
        .find_map(|l| l.strip_prefix("PATH="))
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_path_is_read_after_the_mark() {
        let out = format!("PATH=no\nbenvenuto{MARK}\nHOME=/h\nPATH=/a:/b c\nX=1\n");
        assert_eq!(parse(&out).as_deref(), Some("/a:/b c"));
        assert_eq!(parse("PATH=/a\n"), None);
        assert_eq!(parse(&format!("{MARK}\nPATH=\n")), None);
    }

    #[test]
    fn the_registry_adds_what_is_missing() {
        // nvm-windows: variables that our environment may not have yet.
        let var = |name: &str| match name {
            "NVM_HOME" => Some(r"%APPDATA%\nvm".to_owned()),
            "APPDATA" => Some(r"C:\Users\è\Roaming".to_owned()),
            "GIRO" => Some("%GIRO%".to_owned()),
            _ => None,
        };
        assert_eq!(
            expand(r"%NVM_HOME%;C:\100%;%BOH%\x", &var),
            r"C:\Users\è\Roaming\nvm;C:\100%;%BOH%\x"
        );
        assert_eq!(expand("%GIRO%", &var), "%GIRO%");
        assert_eq!(
            join(
                r"C:\Windows;C:\a\;",
                r"c:\windows\;C:\Program Files\nodejs\;C:\A"
            ),
            r"C:\Windows;C:\a\;C:\Program Files\nodejs\"
        );
    }

    /// Started before an installation: the folders come from the registry.
    #[cfg(windows)]
    #[tokio::test]
    async fn an_old_path_is_completed() {
        let path = with_registry(Some(r"C:\vecchia")).unwrap();
        assert!(path.starts_with(r"C:\vecchia;"), "{path}");
        assert!(crate::servers::find_program("cmd", Some(&path)).is_some());
        let shell = path_of_powershell(Some(path.clone())).await.unwrap();
        assert!(shell.starts_with(&path), "{shell}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_shell_that_fails_gives_nothing() {
        assert_eq!(path_of("/shell/che/non/esiste".into()).await, None);
        assert_eq!(path_of("/usr/bin/false".into()).await, None);
    }
}
