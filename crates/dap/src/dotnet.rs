//! I progetti .NET: quali si possono avviare, e il profilo di
//! `launchSettings.json` che userebbe `dotnet run`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ignore::WalkBuilder;
use serde_json::Value;

/// Folders below the root where projects are looked for.
const MAX_DEPTH: usize = 8;

/// The `.csproj` in `root` that make a program, by path. It reads the disk:
/// not on the thread of the UI.
pub fn projects(root: &Path) -> Vec<PathBuf> {
    let walk = WalkBuilder::new(root)
        .max_depth(Some(MAX_DEPTH))
        .require_git(false)
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            !matches!(&*name, "bin" | "obj" | "node_modules" | "target")
        })
        .build();
    let files = walk.flatten().map(ignore::DirEntry::into_path);
    let mut found: Vec<_> = files
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("csproj"))
        })
        .filter(|p| std::fs::read_to_string(p).is_ok_and(|text| is_program(&text)))
        .collect();
    found.sort();
    found
}

/// Whether a project makes something that runs, from its text: MSBuild would
/// know better, but takes seconds.
fn is_program(project: &str) -> bool {
    let text = project.to_ascii_lowercase();
    let output = text
        .split_once("<outputtype>")
        .and_then(|(_, rest)| rest.split_once('<'))
        .map(|(value, _)| value.trim());
    match output {
        Some(kind) => matches!(kind, "exe" | "winexe"),
        // These are programs unless they say otherwise.
        None => ["microsoft.net.sdk.web\"", "microsoft.net.sdk.worker\""]
            .iter()
            .any(|sdk| text.contains(sdk)),
    }
}

/// How a project wants to be started.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profile {
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

/// The first profile that starts the project itself, as `dotnet run` does.
pub fn profile(project: &Path) -> Profile {
    let path = project.with_file_name("Properties/launchSettings.json");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Profile::default();
    };
    match serde_json::from_str(text.trim_start_matches('\u{feff}')) {
        Ok(settings) => parse(&settings),
        Err(e) => {
            tracing::warn!("{}: {e}", path.display());
            Profile::default()
        }
    }
}

fn parse(settings: &Value) -> Profile {
    let profiles = settings["profiles"].as_object();
    let mut profiles = profiles.into_iter().flat_map(|p| p.values());
    let Some(chosen) = profiles.find(|p| p["commandName"] == "Project") else {
        return Profile::default();
    };
    let mut env = BTreeMap::new();
    if let Some(urls) = chosen["applicationUrl"].as_str() {
        env.insert("ASPNETCORE_URLS".to_owned(), urls.to_owned());
    }
    let own = chosen["environmentVariables"].as_object();
    env.extend(own.into_iter().flatten().filter_map(|(name, value)| {
        let value = value.as_str()?;
        Some((name.clone(), value.to_owned()))
    }));
    Profile {
        args: split(chosen["commandLineArgs"].as_str().unwrap_or_default()),
        env,
    }
}

/// The words of a command line; quotes keep the spaces.
fn split(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'"') => {
                chars.next();
                word.get_or_insert_default().push('"');
            }
            '"' => {
                quoted = !quoted;
                word.get_or_insert_default();
            }
            c if c.is_whitespace() && !quoted => words.extend(word.take()),
            c => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    words
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_programs_are_found() {
        let root = std::env::temp_dir().join(format!("dap-dotnet-{}", std::process::id()));
        let write = |name: &str, text: &str| {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let console = "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup>\
                       <OutputType>Exe</OutputType></PropertyGroup></Project>";
        write("src/App/App.csproj", console);
        write("src/App/obj/Copia.csproj", console);
        write(
            "src/Web/Web.csproj",
            "<Project Sdk=\"Microsoft.NET.Sdk.Web\"/>",
        );
        write("src/Lib/Lib.csproj", "<Project Sdk=\"Microsoft.NET.Sdk\"/>");
        write(
            "src/WebLib/WebLib.csproj",
            "<Project Sdk=\"Microsoft.NET.Sdk.Web\"><OutputType>Library</OutputType></Project>",
        );
        let found = projects(&root);
        let names: Vec<_> = found.iter().map(|p| p.file_stem().unwrap()).collect();
        assert_eq!(names, ["App", "Web"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_profile_is_the_one_of_dotnet_run() {
        let settings = json!({ "profiles": {
            "IIS": { "commandName": "IISExpress", "environmentVariables": { "A": "no" } },
            "http": {
                "commandName": "Project",
                "commandLineArgs": "--nome \"due parole\" \\\"x\\\"",
                "applicationUrl": "http://localhost:5123",
                "environmentVariables": { "ASPNETCORE_ENVIRONMENT": "Development" },
            },
        } });
        let profile = parse(&settings);
        assert_eq!(profile.args, ["--nome", "due parole", "\"x\""]);
        let env: Vec<_> = profile.env.iter().map(|(k, v)| (&**k, &**v)).collect();
        assert_eq!(
            env,
            [
                ("ASPNETCORE_ENVIRONMENT", "Development"),
                ("ASPNETCORE_URLS", "http://localhost:5123"),
            ]
        );
        assert_eq!(parse(&json!({})), Profile::default());
    }
}
