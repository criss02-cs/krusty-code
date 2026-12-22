//! La compilazione prima del debug: cargo dice da sé quale programma ha
//! prodotto (`--message-format`), e quello che scrive va nella console.

use std::path::PathBuf;
use std::process::Stdio;

use editor_lsp::servers::find_program;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

use crate::session::{Launch, Output};

const FORMAT: &str = "--message-format=json-render-diagnostics";

/// `args` with the format, before what goes to the program.
fn with_format(args: &[String]) -> Vec<String> {
    let end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    let mut all = args.to_vec();
    all.insert(end, FORMAT.to_owned());
    all
}

/// The program in a line of cargo, if the line says one.
fn executable(line: &str) -> Option<PathBuf> {
    let message: Value = serde_json::from_str(line).ok()?;
    let program = message["executable"].as_str()?;
    (message["reason"] == "compiler-artifact").then(|| program.into())
}

/// Runs cargo; the program it built.
pub async fn run(
    launch: &Launch,
    args: &[String],
    path: Option<&str>,
    output: impl Fn(Output, String),
) -> Result<PathBuf, String> {
    let cargo = find_program("cargo", path).ok_or("cargo non è nel PATH")?;
    output(Output::Console, format!("cargo {}\n", args.join(" ")));
    let mut command = Command::new(cargo);
    command
        .args(with_format(args))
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
    let mut child = command.spawn().map_err(|e| format!("cargo: {e}"))?;
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return Err("cargo: output non disponibile".to_owned());
    };
    let mut programs = Vec::new();
    let read_out = async {
        let mut lines = BufReader::new(stdout).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            programs.extend(executable(&line));
        }
    };
    let read_err = async {
        let mut stderr = BufReader::new(stderr);
        let mut line = Vec::new();
        while let Ok(1..) = stderr.read_until(b'\n', &mut line).await {
            output(Output::Console, String::from_utf8_lossy(&line).into_owned());
            line.clear();
        }
    };
    tokio::join!(read_out, read_err);
    let status = child.wait().await.map_err(|e| format!("cargo: {e}"))?;
    if !status.success() {
        return Err("La compilazione non è riuscita: vedi la console".to_owned());
    }
    programs.dedup();
    match programs.as_slice() {
        [program] => Ok(program.clone()),
        [] => Err("cargo non ha prodotto nessun programma".to_owned()),
        many => {
            let names: Vec<_> = many
                .iter()
                .filter_map(|p| p.file_stem())
                .map(|n| n.to_string_lossy())
                .collect();
            Err(format!(
                "cargo ha prodotto più programmi ({}): sceglierne uno, per esempio con --bin",
                names.join(", ")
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
}
