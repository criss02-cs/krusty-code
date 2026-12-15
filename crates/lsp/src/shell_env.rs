//! Il `PATH` della shell di login. Un'app aperta dal Finder (o dal menu di un
//! desktop Linux) riceve solo quello di sistema, senza Homebrew, rustup, nvm:
//! i server non si troverebbero, né i programmi che lanciano (`cargo`, `node`).

use std::ffi::OsString;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

/// A shell whose startup files wait for something is given up.
pub const TIMEOUT: Duration = Duration::from_secs(5);

/// Printed before the environment: startup files may print too.
const MARK: &str = "__krustycode_env__";

/// Whether the `PATH` must be asked to the shell: not from a terminal, which
/// sets `TERM` and has the right one already.
pub fn needed() -> bool {
    cfg!(unix) && std::env::var_os("TERM").is_none()
}

/// The user's shell.
pub fn shell() -> OsString {
    std::env::var_os("SHELL")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/bin/sh".into())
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

    #[cfg(unix)]
    #[tokio::test]
    async fn a_shell_that_fails_gives_nothing() {
        assert_eq!(path_of("/shell/che/non/esiste".into()).await, None);
        assert_eq!(path_of("/usr/bin/false".into()).await, None);
    }
}
