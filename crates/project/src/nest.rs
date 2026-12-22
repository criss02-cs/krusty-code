//! File che nell'albero stanno sotto un altro della stessa cartella:
//! `package-lock.json` sotto `package.json`, `appsettings.Development.json`
//! sotto `appsettings.json`. Regole fisse, solo per nomi che dicono da soli
//! di chi sono: `app.config.ts` accanto ad `app.ts` è un file come gli altri.

/// Written by a tool from the other one.
const LOCKS: &[(&str, &str)] = &[
    ("package-lock.json", "package.json"),
    ("npm-shrinkwrap.json", "package.json"),
    ("yarn.lock", "package.json"),
    ("pnpm-lock.yaml", "package.json"),
    ("bun.lock", "package.json"),
    ("bun.lockb", "package.json"),
    ("cargo.lock", "cargo.toml"),
    ("composer.lock", "composer.json"),
    ("gemfile.lock", "gemfile"),
    ("go.sum", "go.mod"),
    ("poetry.lock", "pyproject.toml"),
    ("uv.lock", "pyproject.toml"),
    ("pdm.lock", "pyproject.toml"),
];

/// `name.something.ext` is a variant of `name.ext`.
const VARIANTS: &[&str] = &["json", "yaml", "yml", "config", "resx"];

/// Pages: `Page.razor.cs` and `Page.razor.css` are parts of `Page.razor`.
const PAGES: &[&str] = &["cshtml", "razor", "xaml", "axaml", "aspx", "ascx", "master"];

/// The template and the styles of an Angular component, under its class.
const PARTS: &[&str] = &["html", "css", "scss", "sass", "less"];

/// The files that `name` may go under, the closest first; all in lower case.
pub fn parents(name: &str) -> Vec<String> {
    if let Some((_, parent)) = LOCKS.iter().find(|(lock, _)| *lock == name) {
        return vec![(*parent).to_owned()];
    }
    if name.starts_with(".env.") {
        return vec![".env".to_owned()];
    }
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return Vec::new();
    };
    let mut found = variants(stem, ext);
    // The page of a site is not a part of its script.
    if PARTS.contains(&ext) && stem != "index" {
        found.push(format!("{stem}.ts"));
    }
    found
}

/// Those that end as `stem.ext` without a piece of `stem`.
fn variants(stem: &str, ext: &str) -> Vec<String> {
    let inner = stem.rsplit_once('.').filter(|(first, _)| !first.is_empty());
    let Some((first, middle)) = inner else {
        return Vec::new();
    };
    if VARIANTS.contains(&ext) {
        let shorter = std::iter::successors(Some(first), |s| {
            let (first, _) = s.rsplit_once('.')?;
            (!first.is_empty()).then_some(first)
        });
        return shorter.map(|s| format!("{s}.{ext}")).collect();
    }
    match (middle, ext) {
        (_, "map") => vec![stem.to_owned()],
        (page, _) if PAGES.contains(&page) => vec![stem.to_owned()],
        ("min", "js" | "css") => vec![format!("{first}.{ext}")],
        ("spec", "ts") => vec![format!("{first}.ts")],
        ("designer", "cs") => vec![format!("{first}.cs"), format!("{first}.resx")],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_say_whose_they_are() {
        let first = |name: &str| parents(name).into_iter().next().unwrap_or_default();
        for (name, parent) in [
            ("package-lock.json", "package.json"),
            ("cargo.lock", "cargo.toml"),
            ("appsettings.development.json", "appsettings.json"),
            ("tsconfig.app.json", "tsconfig.json"),
            ("docker-compose.override.yml", "docker-compose.yml"),
            ("web.release.config", "web.config"),
            (".env.local", ".env"),
            ("index.razor.css", "index.razor"),
            ("app.min.js", "app.js"),
            ("app.js.map", "app.js"),
            ("form1.designer.cs", "form1.cs"),
            ("package.json", ""),
            ("app.config.ts", ""),
            ("app.component.html", "app.component.ts"),
            ("app.component.scss", "app.component.ts"),
            ("app.component.spec.ts", "app.component.ts"),
            ("app.html", "app.ts"),
            ("app.routes.ts", ""),
            ("app.module.ts", ""),
            ("index.html", ""),
            ("counter.razor.cs", "counter.razor"),
            ("counter.razor.js", "counter.razor"),
            ("counter.razor.min.css", "counter.razor.css"),
            (".eslintrc.json", ""),
            ("main.rs", ""),
            ("makefile", ""),
        ] {
            assert_eq!(first(name), parent, "{name}");
        }
        assert_eq!(parents("a.b.c.json"), ["a.b.json", "a.json"]);
    }
}
