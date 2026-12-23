//! Il comando `krustycode` nel terminale. Su Windows lo mette nel PATH
//! l'installer; su macOS lo installa "Shell: installa il comando krustycode",
//! come fa VS Code con `code`: uno script in `/usr/local/bin` che apre l'app
//! (`open -n -a`) con il percorso reso assoluto, perché l'app parte nella
//! cartella `/` e non in quella del terminale.

use std::path::{Path, PathBuf};

use iced::Task;

use crate::{App, Message};

/// Where the script goes: in the PATH of every shell on macOS.
const TARGET: &str = "/usr/local/bin/krustycode";

impl App {
    pub(crate) fn install_shell_command(&mut self) -> Task<Message> {
        if !cfg!(target_os = "macos") {
            self.notice = Some(if cfg!(windows) {
                t!("On Windows the installer adds the krustycode command").to_owned()
            } else {
                t!("The krustycode command is installed only on macOS").to_owned()
            });
            return Task::none();
        }
        let Some(app) = std::env::current_exe().ok().as_deref().and_then(bundle) else {
            self.notice =
                Some(t!("The command is installed by the app in an .app bundle").to_owned());
            return Task::none();
        };
        Task::perform(
            crate::background::run("shell-command", move || install(&app)),
            |result| {
                Message::Report(match result {
                    Some(Ok(())) => tf!("Command installed: {path}", path = TARGET),
                    Some(Err(e)) => tf!("Command not installed: {e}", e),
                    None => t!("Command not installed").to_owned(),
                })
            },
        )
    }
}

/// The `.app` that contains `exe` (`….app/Contents/MacOS/krustycode`).
fn bundle(exe: &Path) -> Option<PathBuf> {
    let app = exe.parent()?.parent()?.parent()?;
    let is_app = app.extension().is_some_and(|e| e == "app");
    is_app.then(|| app.to_path_buf())
}

/// The script that opens `app` with a file or folder (the current one without
/// arguments): in a window already open, or in a new one (see
/// [`crate::single`]). `-n` asks for a new one.
fn script(app: &Path) -> String {
    let app = app.display().to_string();
    let app = app
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('$', "\\$")
        .replace('`', "\\`");
    format!(
        r#"#!/bin/sh
# Krusty Code: krustycode [-n] [file o cartella]
new=""
case "$1" in
    -n|--new-window) new="-n"; shift ;;
esac
target="${{1:-.}}"
case "$target" in
    /*) ;;
    *) target="$PWD/$target" ;;
esac
exec open -n -a "{app}" --args $new "$target"
"#
    )
}

/// Writes the script; where the user may not write, asks for the password
/// with the system's dialog.
fn install(app: &Path) -> Result<(), String> {
    let text = script(app);
    let target = Path::new(TARGET);
    let direct = target
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(target, &text))
        .and_then(|()| set_executable(target));
    match direct {
        Ok(()) => return Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {}
        Err(e) => return Err(e.to_string()),
    }
    let temp = std::env::temp_dir().join(format!("krustycode-{}", std::process::id()));
    std::fs::write(&temp, &text).map_err(|e| e.to_string())?;
    let shell = format!(
        "mkdir -p /usr/local/bin && cp {} {TARGET} && chmod 755 {TARGET}",
        quote(&temp.display().to_string())
    );
    let apple = format!(
        "do shell script \"{}\" with administrator privileges",
        shell.replace('\\', "\\\\").replace('"', "\\\"")
    );
    let out = std::process::Command::new("osascript")
        .args(["-e", &apple])
        .output();
    let _ = std::fs::remove_file(&temp);
    let out = out.map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

/// `text` in single quotes for the shell.
fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

#[cfg(unix)]
fn set_executable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
fn set_executable(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_around_the_program() {
        let exe = Path::new("/Applications/Krusty Code.app/Contents/MacOS/krustycode");
        assert_eq!(
            bundle(exe).as_deref(),
            Some(Path::new("/Applications/Krusty Code.app"))
        );
        assert_eq!(bundle(Path::new("/x/target/debug/krustycode")), None);
    }

    #[test]
    fn the_script_quotes_the_app() {
        let text = script(Path::new("/Applications/Krusty $Code.app"));
        assert!(text.contains(
            r#"exec open -n -a "/Applications/Krusty \$Code.app" --args $new "$target""#
        ));
        assert!(text.contains(r#"target="${1:-.}""#));
        assert_eq!(quote("a'b"), r"'a'\''b'");
    }

    /// The script, run by `sh` (Git for Windows has one too): `open` is a
    /// function that prints what it was given.
    #[test]
    fn the_script_makes_paths_absolute() {
        let Ok(sh) = which_sh() else { return };
        let text = script(Path::new("/A pp.app"));
        let body = text.replace("exec open", "show");
        let program = format!("show() {{ printf '%s|' \"$@\"; }}\n{body}");
        let run = |args: &[&str]| {
            let out = std::process::Command::new(&sh)
                .arg("-c")
                .arg(&program)
                .arg("krustycode")
                .args(args)
                .current_dir(std::env::temp_dir())
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        let here = run(&[]);
        assert!(here.starts_with("-n|-a|/A pp.app|--args|/"), "{here}");
        assert!(here.ends_with("/.|"), "{here}");
        assert!(run(&["a b.txt"]).ends_with("/a b.txt|"));
        assert_eq!(run(&["/x/y"]), "-n|-a|/A pp.app|--args|/x/y|");
        assert_eq!(run(&["-n", "/x/y"]), "-n|-a|/A pp.app|--args|-n|/x/y|");
    }

    fn which_sh() -> Result<PathBuf, ()> {
        if cfg!(unix) {
            return Ok(PathBuf::from("/bin/sh"));
        }
        let git = PathBuf::from(r"C:\Program Files\Git\bin\sh.exe");
        if git.exists() { Ok(git) } else { Err(()) }
    }
}
