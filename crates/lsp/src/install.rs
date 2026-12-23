//! Installazione guidata dei server: la fanno i programmi che li
//! distribuiscono (rustup, npm, dotnet), che conoscono proxy, registri e
//! versioni. L'editor non scarica niente da solo.
//!
//! I server di npm e dotnet vanno in una cartella nostra (`<base>/<comando>`),
//! cercata dopo il `PATH` (vedi [`find_installed`]): niente permessi di
//! amministratore, niente `PATH` di sistema da toccare. rust-analyzer è un
//! componente di rustup e finisce nel suo proxy, già nel `PATH`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

use crate::servers::find_program;

/// How a server is installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recipe {
    /// `rustup component add <component>`.
    Rustup(&'static str),
    /// `npm install --prefix <dir> <packages>`.
    Npm(&'static [&'static str]),
    /// `dotnet tool install --tool-path <dir> <package>`.
    DotnetTool(&'static str),
}

/// The servers we know how to install, by their program (`ServerConfig::command`).
const RECIPES: &[(&str, Recipe)] = &[
    ("rust-analyzer", Recipe::Rustup("rust-analyzer")),
    (
        "typescript-language-server",
        // The server needs the compiler of the project or, without one, its
        // own; TypeScript 7 has no `tsserver`, the part it uses.
        Recipe::Npm(&["typescript@6", "typescript-language-server"]),
    ),
    ("pyright-langserver", Recipe::Npm(&["pyright"])),
    ("csharp-ls", Recipe::DotnetTool("csharp-ls")),
    (
        "vscode-html-language-server",
        Recipe::Npm(&["vscode-langservers-extracted"]),
    ),
    (
        "vscode-css-language-server",
        Recipe::Npm(&["vscode-langservers-extracted"]),
    ),
    (
        "yaml-language-server",
        Recipe::Npm(&["yaml-language-server"]),
    ),
    (
        "bash-language-server",
        Recipe::Npm(&["bash-language-server"]),
    ),
    ("ngserver", Recipe::Npm(&["@angular/language-server"])),
];

/// How to install the server whose program is `command`; `None` for the
/// others (also a path given by the configuration).
pub fn recipe(command: &str) -> Option<Recipe> {
    RECIPES
        .iter()
        .find(|(c, _)| *c == command)
        .map(|&(_, recipe)| recipe)
}

impl Recipe {
    /// The program that installs.
    pub fn tool(self) -> &'static str {
        match self {
            Self::Rustup(_) => "rustup",
            Self::Npm(_) => "npm",
            Self::DotnetTool(_) => "dotnet",
        }
    }

    /// What gives [`tool`](Self::tool), and where to get it: for the message
    /// when it is missing.
    pub fn provider(self) -> (&'static str, &'static str) {
        match self {
            Self::Rustup(_) => ("Rust (rustup)", "https://rustup.rs"),
            Self::Npm(_) => ("Node.js", "https://nodejs.org"),
            Self::DotnetTool(_) => (".NET SDK", "https://dotnet.microsoft.com/download"),
        }
    }

    /// The arguments of the tool; `dir`: the server's own folder.
    pub fn args(self, dir: &Path) -> Vec<OsString> {
        let words = |w: &[&str]| w.iter().map(OsString::from).collect::<Vec<_>>();
        match self {
            Self::Rustup(component) => words(&["component", "add", component]),
            Self::Npm(packages) => {
                let mut args = words(&["install", "--prefix"]);
                args.push(dir.into());
                args.extend(words(&["--no-audit", "--no-fund", "--loglevel=error"]));
                args.extend(words(packages));
                args
            }
            Self::DotnetTool(package) => {
                let mut args = words(&["tool", "install", "--tool-path"]);
                args.push(dir.into());
                args.push(package.into());
                args
            }
        }
    }

    /// The command line, to show before running it.
    pub fn command_line(self, dir: &Path) -> String {
        let quote = |a: &OsString| {
            let a = a.to_string_lossy();
            if a.contains(' ') {
                format!("\"{a}\"")
            } else {
                a.into_owned()
            }
        };
        let args: Vec<String> = self.args(dir).iter().map(quote).collect();
        format!("{} {}", self.tool(), args.join(" "))
    }

    /// Where the tool puts the program, in the server's folder `dir`;
    /// `None`: rustup's proxy, already in the `PATH`.
    pub fn bin(self, dir: &Path) -> Option<PathBuf> {
        match self {
            Self::Rustup(_) => None,
            Self::Npm(_) => Some(dir.join("node_modules").join(".bin")),
            Self::DotnetTool(_) => Some(dir.to_path_buf()),
        }
    }
}

/// The folder of server `command` in `base` (see `editor_config::servers_dir`).
pub fn dir(base: &Path, command: &str) -> PathBuf {
    base.join(command)
}

/// Server `command` as installed by us in `base`, if it is there.
pub fn find_installed(base: &Path, command: &str) -> Option<PathBuf> {
    let bin = recipe(command)?.bin(&dir(base, command))?;
    find_program(command, Some(bin.to_str()?))
}

/// What a server that is in the `PATH` but could not start is missing, if
/// installing it helps: rustup's proxy without its component (`'rust-analyzer'
/// is not installed for the toolchain …`), or no TypeScript with `tsserver`.
pub fn missing_part(command: &str, failure: &str) -> Option<&'static str> {
    match recipe(command)? {
        Recipe::Rustup(_)
            if failure.contains("is not installed for the toolchain")
                || failure.contains("rustup component add") =>
        {
            Some(t!("rust-analyzer is not installed in rustup"))
        }
        Recipe::Npm(_) if failure.contains("valid TypeScript installation") => {
            Some(t!("a TypeScript with tsserver is missing"))
        }
        _ => None,
    }
}

/// The arguments that depend on where server `command` was found (`program`)
/// and on the `version` of its framework. Angular's looks for TypeScript and
/// for its own library only where it is told.
pub fn found_args(command: &str, program: &Path, version: Option<&str>) -> Vec<String> {
    if command != "ngserver" {
        return Vec::new();
    }
    // npm's program is a link into the package, or a script next to
    // `node_modules` (Windows).
    let real = program.canonicalize();
    let real = real.as_deref().unwrap_or(program);
    let package = |p: &Path| p.join("node_modules/@angular/language-server");
    let package = [real, program]
        .iter()
        .flat_map(|p| p.ancestors().skip(1))
        .map(package)
        .find(|p| p.is_dir());
    let mut args = Vec::new();
    if let Some(package) = package {
        let package = crate::uri::normalize(&package);
        let package = package.to_string_lossy();
        for option in ["--tsProbeLocations", "--ngProbeLocations"] {
            args.extend([option.to_owned(), package.clone().into_owned()]);
        }
    }
    if let Some(version) = version {
        args.extend(["--angularCoreVersion".to_owned(), version.to_owned()]);
    }
    args
}

/// `init_options` of server `command` with, for TypeScript, the `tsserver`
/// installed by us in `base`: used where the project has none, also by a
/// server found in the `PATH`. What the user says wins.
pub fn with_tsserver(base: &Path, command: &str, init_options: Option<Value>) -> Option<Value> {
    if command != "typescript-language-server" {
        return init_options;
    }
    let tsserver = dir(base, command).join("node_modules/typescript/lib/tsserver.js");
    if !tsserver.is_file() {
        return init_options;
    }
    let mut options = init_options.unwrap_or_else(|| json!({}));
    if let Some(options) = options.as_object_mut() {
        let ours = options.entry("tsserver").or_insert_with(|| json!({}));
        if let Some(ours) = ours.as_object_mut() {
            ours.entry("fallbackPath")
                .or_insert_with(|| json!(tsserver));
        }
    }
    Some(options)
}

/// Installs server `command` with `recipe`, in `base` if the tool installs
/// in a folder. Blocks for as long as the tool works (seconds, or minutes
/// with a slow network): to be run in a thread. `path`: the `PATH` of the
/// login shell, if not ours (to find the tool, and for the tool itself).
pub fn install(
    recipe: Recipe,
    base: &Path,
    command: &str,
    path: Option<&str>,
) -> Result<(), String> {
    let tool = recipe.tool();
    let Some(program) = find_program(tool, path) else {
        let (provider, url) = recipe.provider();
        return Err(tf!(
            "{tool} not found in the PATH: {provider} is needed ({url}). Install it and restart Krusty Code.",
            tool,
            provider,
            url
        ));
    };
    let dir = dir(base, command);
    if recipe.bin(&dir).is_some() {
        std::fs::create_dir_all(&dir)
            .map_err(|e| tf!("Cannot create {path}: {e}", path = dir.display(), e))?;
    }
    tracing::info!("installazione di {command}: {}", recipe.command_line(&dir));
    let mut child = Command::new(&program);
    child.args(recipe.args(&dir)).stdin(Stdio::null());
    if recipe.bin(&dir).is_some() {
        // Not the app's folder (`/` from the Finder): the tool may write there.
        child.current_dir(&dir);
    }
    if let Some(path) = path {
        child.env("PATH", path);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No console window.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        child.creation_flags(CREATE_NO_WINDOW);
    }
    let output = child
        .output()
        .map_err(|e| tf!("Cannot run {program}: {e}", program = program.display(), e))?;
    if !output.status.success() {
        return Err(failure(tool, &output));
    }
    if let Some(bin) = recipe.bin(&dir)
        && find_installed(base, command).is_none()
    {
        return Err(tf!(
            "{tool} ended without errors, but {command} is not in {path}",
            tool,
            command,
            path = bin.display()
        ));
    }
    Ok(())
}

/// What the tool said: the end of its errors, or of its output.
fn failure(tool: &str, output: &Output) -> String {
    let err = String::from_utf8_lossy(&output.stderr);
    let out = String::from_utf8_lossy(&output.stdout);
    let text = if err.trim().is_empty() { out } else { err };
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    // npm tells the whole story: the end is what matters.
    let tail = lines[lines.len().saturating_sub(12)..].join("\n");
    if tail.is_empty() {
        tf!("{tool} ended with {status}", tool, status = output.status)
    } else {
        tail
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp(name: &str) -> Temp {
        let dir =
            std::env::temp_dir().join(format!("krusty-install-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }

    #[test]
    fn every_default_server_has_a_recipe() {
        for server in crate::servers::defaults() {
            assert!(recipe(&server.command).is_some(), "{}", server.command);
        }
        assert_eq!(recipe("C:/bin/pylsp.exe"), None);
    }

    #[test]
    fn command_lines_name_the_folder() {
        let dir = Path::new("/dati/server x/typescript-language-server");
        let ts = recipe("typescript-language-server").unwrap();
        assert_eq!(
            ts.command_line(dir),
            format!(
                "npm install --prefix \"{}\" --no-audit --no-fund --loglevel=error typescript@6 \
                 typescript-language-server",
                dir.display()
            )
        );
        let ra = recipe("rust-analyzer").unwrap();
        assert_eq!(ra.command_line(dir), "rustup component add rust-analyzer");
        assert_eq!(ra.bin(dir), None);
        let cs = recipe("csharp-ls").unwrap();
        assert!(
            cs.command_line(dir)
                .starts_with("dotnet tool install --tool-path")
        );
    }

    #[test]
    fn rustup_proxies_without_their_component_are_missing() {
        let failure = "exit code: 1: help: run `rustup component add rust-analyzer` to install it";
        let proxy = "error: 'rust-analyzer.exe' is not installed for the toolchain 'stable'";
        assert!(missing_part("rust-analyzer", failure).is_some());
        assert!(missing_part("rust-analyzer", proxy).is_some());
        assert!(missing_part("rust-analyzer", "exit code: 101: panicked").is_none());
        assert!(missing_part("csharp-ls", failure).is_none());
        // The words of typescript-language-server 6.1.
        let failure = "Could not find a valid TypeScript installation. Please ensure that";
        assert!(missing_part("typescript-language-server", failure).is_some());
        assert!(missing_part("rust-analyzer", failure).is_none());
    }

    #[test]
    fn our_tsserver_is_the_last_resort() {
        let tmp = temp("tsserver");
        let ts = "typescript-language-server";
        assert_eq!(with_tsserver(&tmp.0, ts, None), None, "not installed");
        let lib = dir(&tmp.0, ts).join("node_modules/typescript/lib");
        std::fs::create_dir_all(&lib).unwrap();
        let ours = lib.join("tsserver.js");
        std::fs::write(&ours, "").unwrap();
        let options = with_tsserver(&tmp.0, ts, None).unwrap();
        let path = Path::new(options["tsserver"]["fallbackPath"].as_str().unwrap());
        assert_eq!(path, ours);
        // Next to the options of the user, never over them.
        let user = json!({ "preferences": {}, "tsserver": { "fallbackPath": "x" } });
        assert_eq!(with_tsserver(&tmp.0, ts, Some(user.clone())), Some(user));
        assert_eq!(with_tsserver(&tmp.0, "pyright-langserver", None), None);
    }

    #[test]
    fn a_missing_tool_says_what_to_install() {
        let tmp = temp("missing");
        let empty = tmp.0.to_str().unwrap();
        let ts = recipe("typescript-language-server").unwrap();
        let err = install(ts, &tmp.0, "typescript-language-server", Some(empty)).unwrap_err();
        assert!(
            err.contains("Node.js") && err.contains("nodejs.org"),
            "{err}"
        );
    }

    /// A fake `npm` that does what the real one does with `--prefix`: puts
    /// the program in `node_modules/.bin` (or fails, if asked).
    fn fake_npm(dir: &Path, program: &str, fail: bool) {
        #[cfg(windows)]
        {
            let script = if fail {
                "@echo off\r\necho npm error code E404 1>&2\r\nexit /b 1\r\n".to_owned()
            } else {
                format!(
                    "@echo off\r\nmkdir \"%~3\\node_modules\\.bin\"\r\n\
                     echo @echo off> \"%~3\\node_modules\\.bin\\{program}.cmd\"\r\n"
                )
            };
            std::fs::write(dir.join("npm.cmd"), script).unwrap();
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let script = if fail {
                "#!/bin/sh\necho 'npm error code E404' >&2\nexit 1\n".to_owned()
            } else {
                format!(
                    "#!/bin/sh\n/bin/mkdir -p \"$3/node_modules/.bin\"\n\
                     printf '#!/bin/sh\\n' > \"$3/node_modules/.bin/{program}\"\n\
                     /bin/chmod +x \"$3/node_modules/.bin/{program}\"\n"
                )
            };
            let file = dir.join("npm");
            std::fs::write(&file, script).unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[test]
    fn npm_installs_in_our_folder() {
        let tmp = temp("npm");
        let tools = tmp.0.join("tools");
        let base = tmp.0.join("server");
        std::fs::create_dir_all(&tools).unwrap();
        let command = "typescript-language-server";
        assert_eq!(find_installed(&base, command), None);
        let ts = recipe(command).unwrap();
        let path = tools.to_str().unwrap();

        fake_npm(&tools, command, true);
        let err = install(ts, &base, command, Some(path)).unwrap_err();
        assert!(err.contains("E404"), "{err}");

        fake_npm(&tools, command, false);
        install(ts, &base, command, Some(path)).unwrap();
        let found = find_installed(&base, command).unwrap();
        assert!(
            found.starts_with(dir(&base, command)),
            "{}",
            found.display()
        );
    }
}
