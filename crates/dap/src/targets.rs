//! Cosa si può avviare in un progetto Cargo senza configurare niente: i suoi
//! programmi, chiesti a `cargo metadata`.

use std::path::Path;
use std::process::{Command, Stdio};

use editor_lsp::servers::find_program;
use serde_json::Value;

/// A program of a Cargo project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bin {
    pub package: String,
    pub name: String,
}

impl Bin {
    /// The arguments of cargo that build it.
    pub fn cargo(&self) -> Vec<String> {
        ["build", "--package", &self.package, "--bin", &self.name]
            .map(str::to_owned)
            .to_vec()
    }
}

/// The programs of the project in `root`; it runs cargo, so not on the
/// thread of the UI.
pub fn bins(root: &Path, path: Option<&str>) -> Result<Vec<Bin>, String> {
    let cargo = find_program("cargo", path).ok_or(t!("cargo is not in the PATH"))?;
    let mut command = Command::new(cargo);
    command
        .args([
            "metadata",
            "--no-deps",
            "--offline",
            "--format-version",
            "1",
        ])
        .current_dir(crate::adapters::plain(root))
        .stdin(Stdio::null());
    if let Some(path) = path {
        command.env("PATH", path);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(crate::session::CREATE_NO_WINDOW);
    }
    let output = command.output().map_err(|e| format!("cargo: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    let metadata = serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
    Ok(parse(&metadata))
}

fn parse(metadata: &Value) -> Vec<Bin> {
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let mut bins = Vec::new();
    for package in list(&metadata["packages"]) {
        let Some(name) = package["name"].as_str() else {
            continue;
        };
        for target in list(&package["targets"]) {
            let is_bin = list(&target["kind"]).iter().any(|k| k == "bin");
            if let (true, Some(bin)) = (is_bin, target["name"].as_str()) {
                bins.push(Bin {
                    package: name.to_owned(),
                    name: bin.to_owned(),
                });
            }
        }
    }
    bins
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_programs_are_listed() {
        let metadata = json!({ "packages": [
            { "name": "a", "targets": [
                { "name": "a", "kind": ["lib"] },
                { "name": "uno", "kind": ["bin"] },
                { "name": "prova", "kind": ["test"] },
            ] },
            { "name": "b", "targets": [{ "name": "due", "kind": ["bin"] }] },
        ] });
        let bins = parse(&metadata);
        let names: Vec<_> = bins.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["uno", "due"]);
        assert_eq!(bins[1].cargo(), ["build", "--package", "b", "--bin", "due"]);
    }

    #[test]
    fn this_project_has_its_programs() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let bins = bins(&root, None).unwrap();
        assert!(bins.iter().any(|b| b.name == "krustycode"));
    }
}
