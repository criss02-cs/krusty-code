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
    // These are programs unless they say otherwise.
    let output = text
        .split_once("<outputtype>")
        .and_then(|(_, rest)| rest.split_once('<'))
        .map(|(value, _)| value.trim());
    match output {
        Some(kind) => matches!(kind, "exe" | "winexe"),
        None => is_host(&text),
    }
}

/// Whether the project (in lower case) is a site or a service, which write
/// their messages with the logging of .NET.
fn is_host(project: &str) -> bool {
    ["microsoft.net.sdk.web\"", "microsoft.net.sdk.worker\""]
        .iter()
        .any(|sdk| project.contains(sdk))
}

/// With a debugger, sites and services write each message twice: on the
/// console and to the debugger. This turns the second off.
const ONCE: (&str, &str) = ("Logging__Debug__LogLevel__Default", "None");

/// Whether the project's messages come twice: not if its code chooses to
/// write to the debugger, which may then be the only place.
fn logs_twice(project: &Path) -> bool {
    if !std::fs::read_to_string(project).is_ok_and(|t| is_host(&t.to_ascii_lowercase())) {
        return false;
    }
    let dir = project.parent().unwrap_or(project);
    let walk = WalkBuilder::new(dir)
        .max_depth(Some(MAX_DEPTH))
        .require_git(false)
        .filter_entry(|e| !matches!(e.file_name().to_str(), Some("bin" | "obj" | "node_modules")))
        .build();
    !walk
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|e| e == "cs"))
        .any(|e| std::fs::read_to_string(e.path()).is_ok_and(|t| t.contains("AddDebug(")))
}

/// How a project wants to be started.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profile {
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// The page to open once the site answers (`launchUrl`, empty for the
    /// first one); `None`: do not open the browser.
    pub browser: Option<String>,
}

/// The first profile that starts the project itself, as `dotnet run` does.
pub fn profile(project: &Path) -> Profile {
    let mut profile = settings(project);
    if logs_twice(project) {
        let (name, value) = ONCE;
        let env = profile.env.entry(name.to_owned());
        env.or_insert_with(|| value.to_owned());
    }
    profile
}

fn settings(project: &Path) -> Profile {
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
        browser: (chosen["launchBrowser"] == true)
            .then(|| chosen["launchUrl"].as_str().unwrap_or_default().to_owned()),
        args: split(chosen["commandLineArgs"].as_str().unwrap_or_default()),
        env,
    }
}

/// The page to open, if `line` is the one where ASP.NET says its address.
pub fn page(line: &str, launch_url: &str) -> Option<String> {
    let is_web = |url: &str| url.starts_with("http://") || url.starts_with("https://");
    let (_, address) = line.split_once("Now listening on: ")?;
    let address = address.trim().trim_end_matches('/');
    if !is_web(address) {
        return None;
    }
    if is_web(launch_url) {
        return Some(launch_url.to_owned());
    }
    // Every address of this computer: not one a browser can go to.
    let mut address = address.to_owned();
    for any in ["//0.0.0.0", "//[::]", "//*", "//+"] {
        address = address.replacen(any, "//localhost", 1);
    }
    Some(format!("{address}/{}", launch_url.trim_start_matches('/')))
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

        // The messages of a site once, unless it or its profile says otherwise.
        let web = root.join("src/Web/Web.csproj");
        let once = |project: &Path| profile(project).env.get(ONCE.0).cloned();
        assert_eq!(once(&web).as_deref(), Some("None"));
        assert_eq!(once(&root.join("src/App/App.csproj")), None);
        write(
            "src/Web/Properties/launchSettings.json",
            r#"{ "profiles": { "a": { "commandName": "Project",
                "environmentVariables": { "Logging__Debug__LogLevel__Default": "Debug" } } } }"#,
        );
        assert_eq!(once(&web).as_deref(), Some("Debug"));
        write("src/Web/Properties/launchSettings.json", "{}");
        write("src/Web/Program.cs", "builder.Logging.AddDebug();");
        assert_eq!(once(&web), None);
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
        assert_eq!(profile.browser, None);
        assert_eq!(parse(&json!({})), Profile::default());
        let browser = |mut profile: Value| {
            profile["commandName"] = "Project".into();
            parse(&json!({ "profiles": { "a": profile } })).browser
        };
        let page = json!({ "launchBrowser": true, "launchUrl": "swagger" });
        assert_eq!(browser(page).as_deref(), Some("swagger"));
        assert_eq!(
            browser(json!({ "launchBrowser": true })).as_deref(),
            Some("")
        );
        assert_eq!(browser(json!({ "launchUrl": "swagger" })), None);
    }

    #[test]
    fn the_page_is_at_the_address_of_the_site() {
        let line = "      Now listening on: http://localhost:5123";
        let at = |line, url| page(line, url).unwrap_or_default();
        assert_eq!(at(line, ""), "http://localhost:5123/");
        assert_eq!(at(line, "/swagger"), "http://localhost:5123/swagger");
        assert_eq!(at(line, "https://altro.test/a"), "https://altro.test/a");
        assert_eq!(
            at("Now listening on: https://[::]:80", "x"),
            "https://localhost:80/x"
        );
        assert_eq!(page("Now listening on: file:///c:/a.exe", ""), None);
        assert_eq!(page("Application started.", ""), None);
    }
}
