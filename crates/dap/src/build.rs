//! La compilazione prima del debug: dice anche quale programma ha prodotto,
//! e quello che scrive va nella console.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use editor_lsp::servers::find_program;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::Command;

use crate::session::{Launch, Output};

/// What makes the program, with its arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Build {
    Cargo(Vec<String>),
    /// `build` and a project; the other arguments are of `dotnet build`.
    Dotnet(Vec<String>),
}

const FORMAT: &str = "--message-format=json-render-diagnostics";
/// For what is still in the pipes once the program is over: the servers that
/// `dotnet` leaves running may keep them open for ever.
const DRAIN: Duration = Duration::from_millis(500);

impl Build {
    fn tool(&self) -> (&'static str, &[String]) {
        match self {
            Self::Cargo(args) => ("cargo", args),
            Self::Dotnet(args) => ("dotnet", args),
        }
    }

    /// The program in a line of the output, if the line says one.
    fn program(&self, line: &str) -> Option<PathBuf> {
        match self {
            Self::Cargo(_) => executable(line),
            Self::Dotnet(args) => assembly(line, args),
        }
    }
}

/// `args` with the format, before what goes to the program.
fn with_format(args: &[String]) -> Vec<String> {
    let end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    let mut all = args.to_vec();
    all.insert(end, FORMAT.to_owned());
    all
}

/// The program in a line of cargo.
fn executable(line: &str) -> Option<PathBuf> {
    let message: Value = serde_json::from_str(line).ok()?;
    let program = message["executable"].as_str()?;
    (message["reason"] == "compiler-artifact").then(|| program.into())
}

/// The assembly in a line of MSBuild (`  App -> C:\src\App\bin\...\App.dll`),
/// if it is of the project in `args` and not of one it depends on.
fn assembly(line: &str, args: &[String]) -> Option<PathBuf> {
    let (name, path) = line.trim().split_once(" -> ")?;
    let path = Path::new(path);
    let extension = path.extension()?;
    let known = extension == "dll" || extension == "exe";
    let project = args.iter().find(|a| a.ends_with("proj")).map(Path::new);
    let own = project.is_none_or(|p| p.file_stem().is_some_and(|stem| stem == name));
    (known && own).then(|| path.to_path_buf())
}

async fn lines(from: impl AsyncRead + Unpin, mut each: impl FnMut(String)) {
    let mut from = BufReader::new(from);
    let mut line = Vec::new();
    while let Ok(1..) = from.read_until(b'\n', &mut line).await {
        each(String::from_utf8_lossy(&line).into_owned());
        line.clear();
    }
}

/// Builds; the program that comes out.
pub async fn run(
    launch: &Launch,
    build: &Build,
    path: Option<&str>,
    output: impl Fn(Output, String),
) -> Result<PathBuf, String> {
    let (tool, args) = build.tool();
    let program = find_program(tool, path).ok_or_else(|| format!("{tool} non è nel PATH"))?;
    output(Output::Console, format!("{tool} {}\n", args.join(" ")));
    let mut command = Command::new(program);
    match build {
        Build::Cargo(_) => command.args(with_format(args)),
        // Its lines are read: not redrawn as on a terminal.
        Build::Dotnet(_) => command
            .args(args)
            .env("MSBUILDTERMINALLOGGER", "off")
            .env("DOTNET_NOLOGO", "1"),
    };
    command
        .current_dir(crate::adapters::plain(&launch.root))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(path) = path {
        command.env("PATH", path);
    }
    #[cfg(windows)]
    command.creation_flags(crate::session::CREATE_NO_WINDOW);
    let mut child = command.spawn().map_err(|e| format!("{tool}: {e}"))?;
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return Err(format!("{tool}: output non disponibile"));
    };
    let mut programs = Vec::new();
    let status = {
        let out = lines(stdout, |line| {
            programs.extend(build.program(&line));
            // Those of cargo are for programs, not for people.
            if matches!(build, Build::Dotnet(_)) {
                output(Output::Console, line);
            }
        });
        let err = lines(stderr, |line| output(Output::Console, line));
        let read = async { tokio::join!(out, err) };
        tokio::pin!(read);
        tokio::select! {
            _ = &mut read => child.wait().await,
            status = child.wait() => {
                let _ = tokio::time::timeout(DRAIN, &mut read).await;
                status
            }
        }
    };
    let status = status.map_err(|e| format!("{tool}: {e}"))?;
    if !status.success() {
        return Err("La compilazione non è riuscita: vedi la console".to_owned());
    }
    programs.sort();
    programs.dedup();
    match (programs.as_slice(), build) {
        ([program], Build::Dotnet(_)) if program.extension().is_some_and(|e| e == "exe") => Err(
            "Il progetto è per .NET Framework: si può fare il debug solo di .NET \
                 (Core) 3.1 o successivo"
                .to_owned(),
        ),
        ([program], _) => Ok(program.clone()),
        ([], _) => Err(format!("{tool} non ha prodotto nessun programma")),
        (many, Build::Cargo(_)) => {
            let names = many.iter().filter_map(|p| p.file_stem());
            let names: Vec<_> = names.map(|n| n.to_string_lossy()).collect();
            Err(format!(
                "cargo ha prodotto più programmi ({}): sceglierne uno, per esempio con --bin",
                names.join(", ")
            ))
        }
        (many, Build::Dotnet(_)) => {
            let names: Vec<_> = many.iter().map(|p| p.to_string_lossy()).collect();
            Err(format!(
                "Il progetto si compila per più versioni di .NET: sceglierne una in \
                 [debug.<nome>], per esempio dotnet = [\"build\", \"App.csproj\", \"-f\", \
                 \"net8.0\"]\n{}",
                names.join("\n")
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_is_the_one_cargo_says() {
        let line = r#"{"reason":"compiler-artifact","executable":"/t/a","target":{}}"#;
        assert_eq!(executable(line), Some("/t/a".into()));
        let line = r#"{"reason":"compiler-artifact","executable":null}"#;
        assert_eq!(executable(line), None);
        assert_eq!(executable("Compiling a"), None);
    }

    #[test]
    fn the_format_goes_before_the_arguments_of_the_program() {
        let args = ["test", "--no-run", "--", "x"].map(str::to_owned);
        assert_eq!(with_format(&args), ["test", "--no-run", FORMAT, "--", "x"]);
        assert_eq!(with_format(&args[..1]), ["test", FORMAT]);
    }

    #[test]
    fn the_assembly_is_the_one_of_the_project() {
        let args = ["build", "src/App/App.csproj"].map(str::to_owned);
        let found = |line| assembly(line, &args);
        assert_eq!(
            found("  App -> /src/App/bin/Debug/net8.0/Altro.dll\r\n"),
            Some("/src/App/bin/Debug/net8.0/Altro.dll".into())
        );
        assert_eq!(found("  Lib -> /src/Lib/bin/Lib.dll"), None);
        assert_eq!(found("  App -> /src/App/bin/App.nupkg"), None);
        assert!(assembly("Lib -> /Lib.dll", &args[..1]).is_some());
    }
}
