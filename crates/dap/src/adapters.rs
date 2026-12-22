//! Gli adattatori noti: dove trovarli e la forma dei loro argomenti di avvio,
//! che il protocollo lascia a ognuno. Non se ne scarica nessuno.

use std::path::{Path, PathBuf};

use editor_lsp::servers::find_program;
use serde_json::{Map, Value, json};

use crate::build::Build;
use crate::session::Launch;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Rust, C, C++. Also the one inside the extension of VS Code.
    CodeLldb,
    /// The one of LLVM (and Xcode).
    LldbDap,
    /// Python.
    Debugpy,
    /// .NET. Not the one of Microsoft, whose license is only for its editors.
    NetCoreDbg,
    /// Named by the configuration: its launch arguments are only `options`
    /// and the common ones.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adapter {
    pub kind: Kind,
    pub name: String,
    pub program: PathBuf,
    pub args: Vec<String>,
}

impl Kind {
    pub fn of(name: &str) -> Self {
        match name {
            "codelldb" => Self::CodeLldb,
            "lldb-dap" => Self::LldbDap,
            "debugpy" => Self::Debugpy,
            "netcoredbg" => Self::NetCoreDbg,
            _ => Self::Other,
        }
    }

    /// What makes it speak the protocol.
    pub fn args(self) -> Vec<String> {
        let args: &[&str] = match self {
            Self::Debugpy => &["-m", "debugpy.adapter"],
            Self::NetCoreDbg => &["--interpreter=vscode"],
            _ => &[],
        };
        args.iter().map(ToString::to_string).collect()
    }

    /// It connects to a port of ours, instead of using its stdio (where what
    /// the program prints comes out).
    pub(crate) fn connects(self) -> bool {
        self == Self::CodeLldb
    }

    /// A line of the adapter itself, among those of the program.
    pub(crate) fn is_noise(self, line: &str) -> bool {
        self == Self::CodeLldb && line.starts_with('[') && line.contains(" codelldb::")
    }
}

/// Where to look.
#[derive(Debug, Clone, Default)]
pub struct Places {
    /// The `PATH` (`None`: ours).
    pub path: Option<String>,
    pub home: Option<PathBuf>,
    /// The project, for the virtual environments of Python.
    pub root: Option<PathBuf>,
}

/// The adapter for what cargo builds: CodeLLDB, which shows the types of
/// Rust better, or the one of LLVM.
pub fn native(places: &Places) -> Result<Adapter, String> {
    find("codelldb", places)
        .or_else(|_| find("lldb-dap", places))
        .map_err(|_| {
            "Per il debug di Rust, C e C++ serve CodeLLDB: installa l'estensione CodeLLDB di \
             VS Code (l'editor la trova da solo) o metti `codelldb` nel PATH. Va bene anche \
             `lldb-dap` di LLVM."
                .to_owned()
        })
}

/// The adapter called `name`, or why there is none.
pub fn find(name: &str, places: &Places) -> Result<Adapter, String> {
    let kind = Kind::of(name);
    let on_path = |name: &str| find_program(name, places.path.as_deref());
    let program = match kind {
        Kind::CodeLldb => on_path("codelldb").or_else(|| in_extensions(places.home.as_deref()?)),
        Kind::LldbDap => on_path("lldb-dap").or_else(lldb_dap),
        Kind::Debugpy => python(places),
        Kind::NetCoreDbg => on_path("netcoredbg").or_else(|| winget(places.home.as_deref()?)),
        Kind::Other => on_path(name),
    };
    let missing = match kind {
        Kind::Debugpy => "Python non è nel PATH".to_owned(),
        Kind::NetCoreDbg if cfg!(windows) => {
            "Per il debug di C# serve netcoredbg. Nel terminale:\n\n\
             winget install Samsung.NetCoreDbg"
                .to_owned()
        }
        Kind::NetCoreDbg => "Per il debug di C# serve netcoredbg: scaricalo da \
                             github.com/Samsung/netcoredbg/releases e mettilo nel PATH, o \
                             indicalo in [dap.netcoredbg] command."
            .to_owned(),
        Kind::Other => {
            format!("L'adattatore \"{name}\" non è nel PATH: indicalo in [dap.{name}] command")
        }
        _ => format!("{name} non trovato"),
    };
    Ok(Adapter {
        kind,
        name: name.to_owned(),
        program: program.ok_or(missing)?,
        args: kind.args(),
    })
}

/// The Python of the project's virtual environment, or the one in the `PATH`.
fn python(places: &Places) -> Option<PathBuf> {
    let inside = if cfg!(windows) {
        "Scripts/python.exe"
    } else {
        "bin/python"
    };
    let environments = places
        .root
        .iter()
        .flat_map(|root| [".venv", "venv"].map(|name| root.join(name).join(inside)));
    let found = environments.into_iter().find(|p| p.is_file());
    let names = ["python3", "python"];
    // On Windows `python3` may be only the shortcut to the Store.
    let names = if cfg!(windows) {
        [names[1], names[0]]
    } else {
        names
    };
    found.or_else(|| {
        names
            .iter()
            .find_map(|name| find_program(name, places.path.as_deref()))
    })
}

fn lldb_dap() -> Option<PathBuf> {
    let known: &[&str] = if cfg!(target_os = "macos") {
        &[
            "/Library/Developer/CommandLineTools/usr/bin/lldb-dap",
            "/Applications/Xcode.app/Contents/Developer/usr/bin/lldb-dap",
        ]
    } else if cfg!(windows) {
        &[r"C:\Program Files\LLVM\bin\lldb-dap.exe"]
    } else {
        &[]
    };
    known.iter().map(PathBuf::from).find(|p| p.is_file())
}

/// Where winget puts it: right after, our `PATH` is still the old one.
fn winget(home: &Path) -> Option<PathBuf> {
    let packages = home.join("AppData/Local/Microsoft/WinGet/Packages");
    let mut packages = std::fs::read_dir(packages).ok()?.flatten();
    let own = packages.find(|e| {
        let name = e.file_name();
        name.to_string_lossy().starts_with("Samsung.NetCoreDbg_")
    });
    let program = own?.path().join("netcoredbg/netcoredbg.exe");
    program.is_file().then_some(program)
}

/// The newest CodeLLDB among the extensions of VS Code and its relatives.
fn in_extensions(home: &Path) -> Option<PathBuf> {
    const EDITORS: &[&str] = &[".vscode", ".vscode-insiders", ".vscode-oss", ".cursor"];
    let program = format!("adapter/codelldb{}", std::env::consts::EXE_SUFFIX);
    let dirs = EDITORS
        .iter()
        .filter_map(|editor| std::fs::read_dir(home.join(editor).join("extensions")).ok());
    let found = dirs.flatten().flatten().filter_map(|entry| {
        let name = entry.file_name().into_string().ok()?;
        let version = version(name.strip_prefix("vadimcn.vscode-lldb-")?);
        let program = entry.path().join(&program);
        program.is_file().then_some((version, program))
    });
    found.max().map(|(_, program)| program)
}

/// `1.12.3-win32-x64` → `[1, 12, 3]`.
fn version(text: &str) -> Vec<u32> {
    let numbers = text.split('-').next().unwrap_or_default();
    numbers.split('.').map_while(|n| n.parse().ok()).collect()
}

/// The arguments of `launch` (or `attach`) for `program`.
pub(crate) fn arguments(adapter: &Adapter, launch: &Launch, program: Option<&Path>) -> Value {
    let mut out = Map::new();
    let mut set = |key: &str, value: Value| {
        out.insert(key.to_owned(), value);
    };
    set("name", launch.name.as_str().into());
    set("type", adapter.name.as_str().into());
    set("request", launch.request().into());
    if let Some(program) = program {
        set("program", plain(program).into());
    }
    if !launch.attach {
        set("args", launch.args.clone().into());
        set("cwd", plain(&launch.cwd).into());
        set("env", json!(launch.env));
    }
    match adapter.kind {
        Kind::CodeLldb => {
            // Its stdout, which we read, instead of a terminal of VS Code.
            set("terminal", "console".into());
            if matches!(launch.build, Some(Build::Cargo(_))) {
                set("sourceLanguages", json!(["rust"]));
            }
        }
        Kind::LldbDap => {
            let env = launch.env.iter().map(|(k, v)| format!("{k}={v}"));
            set("env", env.collect::<Vec<_>>().into());
        }
        Kind::Debugpy => {
            set("console", "internalConsole".into());
            set("redirectOutput", true.into());
            set("python", json!([plain(&adapter.program)]));
            // A child process would need a session of its own.
            set("subProcess", false.into());
        }
        Kind::NetCoreDbg | Kind::Other => {}
    }
    // The user knows better.
    out.extend(launch.options.clone());
    Value::Object(out)
}

/// A path as programs want it: without the `\\?\` of `canonicalize`.
pub(crate) fn plain(path: &Path) -> String {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => rest.to_owned(),
        _ => text.into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_extension_wins() {
        let home = std::env::temp_dir().join(format!("dap-home-{}", std::process::id()));
        let exe = format!("codelldb{}", std::env::consts::EXE_SUFFIX);
        for v in ["1.9.2", "1.12.3-win32-x64", "1.11.8"] {
            let dir = home.join(format!(
                ".vscode/extensions/vadimcn.vscode-lldb-{v}/adapter"
            ));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(&exe), "").unwrap();
        }
        // Removed by VS Code, but for its folder.
        let empty = home.join(".vscode/extensions/vadimcn.vscode-lldb-2.0.0");
        std::fs::create_dir_all(empty).unwrap();
        let places = Places {
            path: Some(String::new()),
            home: Some(home.clone()),
            root: None,
        };
        let found = find("codelldb", &places).unwrap();
        assert!(found.program.to_string_lossy().contains("1.12.3"));
        assert!(
            find("inesistente", &places)
                .unwrap_err()
                .contains("[dap.inesistente]")
        );
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn the_virtual_environment_comes_first() {
        let root = std::env::temp_dir().join(format!("dap-venv-{}", std::process::id()));
        let inside = if cfg!(windows) {
            "Scripts/python.exe"
        } else {
            "bin/python"
        };
        let python = root.join(".venv").join(inside);
        std::fs::create_dir_all(python.parent().unwrap()).unwrap();
        std::fs::write(&python, "").unwrap();
        let places = Places {
            root: Some(root.clone()),
            ..Places::default()
        };
        let found = find("debugpy", &places).unwrap();
        assert_eq!(found.program, python);
        assert_eq!(found.args, ["-m", "debugpy.adapter"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_options_of_the_user_win() {
        let adapter = Adapter {
            kind: Kind::Debugpy,
            name: "debugpy".into(),
            program: "/usr/bin/python".into(),
            args: Vec::new(),
        };
        let mut launch = Launch::new("prova", adapter.clone(), "/tmp");
        launch.args = vec!["-v".into()];
        launch.options = Map::from_iter([("subProcess".to_owned(), true.into())]);
        let args = arguments(&adapter, &launch, Some(Path::new("/tmp/a.py")));
        assert_eq!(args["request"], "launch");
        assert_eq!(args["program"], "/tmp/a.py");
        assert_eq!(args["args"], json!(["-v"]));
        assert_eq!(args["subProcess"], true);
        launch.attach = true;
        let args = arguments(&adapter, &launch, None);
        assert_eq!(args["request"], "attach");
        assert_eq!(args.get("program"), None);
        assert_eq!(args.get("cwd"), None);
    }

    #[test]
    fn verbatim_paths_are_simplified() {
        assert_eq!(plain(Path::new(r"\\?\C:\a\b")), r"C:\a\b");
        assert_eq!(plain(Path::new("/a/b")), "/a/b");
    }
}
