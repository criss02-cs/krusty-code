//! L'icona di un file, dal suo nome: i disegni di Seti (licenza MIT in
//! `assets/icons/files`), con le scelte di VS Code. Il colore è una delle
//! tinte di `[icons]` del tema.

use std::path::Path;
use std::sync::LazyLock;

use editor_config::theme::{Icons, Rgba};
use iced::widget::svg::{self, Handle, Svg};
use iced::{Color, Length};

use crate::theme::{AppTheme, color};

/// Side of the icon; the drawing leaves some room around itself.
const SIZE: f32 = 16.0;

macro_rules! drawings {
    ($($name:ident => $file:literal),* $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum Drawing { $($name),* }

        static HANDLES: LazyLock<Vec<Handle>> = LazyLock::new(|| vec![
            $(Handle::from_memory(
                include_bytes!(concat!("../../assets/icons/files/", $file, ".svg")).as_slice(),
            )),*
        ]);
    };
}

drawings! {
    Audio => "audio",
    Babel => "babel",
    C => "c",
    CSharp => "c-sharp",
    Clock => "clock",
    Config => "config",
    Cpp => "cpp",
    Css => "css",
    Csv => "csv",
    Dart => "dart",
    Db => "db",
    Docker => "docker",
    Eslint => "eslint",
    FSharp => "f-sharp",
    Favicon => "favicon",
    Font => "font",
    Git => "git",
    Gitlab => "gitlab",
    Go => "go",
    Gradle => "gradle",
    Graphql => "graphql",
    Html => "html",
    Image => "image",
    Info => "info",
    Java => "java",
    Javascript => "javascript",
    Json => "json",
    Kotlin => "kotlin",
    Less => "less",
    License => "license",
    Lock => "lock",
    Lua => "lua",
    Makefile => "makefile",
    Markdown => "markdown",
    Notebook => "notebook",
    Npm => "npm",
    Pdf => "pdf",
    Php => "php",
    Powershell => "powershell",
    Prisma => "prisma",
    Python => "python",
    React => "react",
    Rollup => "rollup",
    Ruby => "ruby",
    Rust => "rust",
    Sass => "sass",
    Shell => "shell",
    Svelte => "svelte",
    Svg => "svg",
    Swift => "swift",
    Terraform => "terraform",
    Text => "text",
    Tsconfig => "tsconfig",
    Typescript => "typescript",
    Video => "video",
    Vite => "vite",
    Vue => "vue",
    Wasm => "wasm",
    Webpack => "webpack",
    Windows => "windows",
    Word => "word",
    Xls => "xls",
    Xml => "xml",
    Yarn => "yarn",
    Yml => "yml",
    Zig => "zig",
    Zip => "zip",
}

type Tint = fn(&Icons) -> Rgba;

const WHITE: Tint = |i| i.white;
const GREY: Tint = |i| i.grey;
const BLUE: Tint = |i| i.blue;
const GREEN: Tint = |i| i.green;
const YELLOW: Tint = |i| i.yellow;
const ORANGE: Tint = |i| i.orange;
const RED: Tint = |i| i.red;
const PINK: Tint = |i| i.pink;
const PURPLE: Tint = |i| i.purple;

/// The icon in front of a file's name.
pub fn file_mark<'a>(path: &Path, theme: &AppTheme) -> Svg<'a> {
    let (drawing, tint) = of(path);
    draw(drawing, color(tint(&theme.icons)))
}

/// The same icon in a given color (ignored files).
pub fn file_mark_in<'a>(path: &Path, tint: Color) -> Svg<'a> {
    draw(of(path).0, tint)
}

fn draw<'a>(drawing: Drawing, tint: Color) -> Svg<'a> {
    Svg::new(HANDLES[drawing as usize].clone())
        .width(Length::Fixed(SIZE))
        .height(Length::Fixed(SIZE))
        .style(move |_, _| svg::Style { color: Some(tint) })
}

/// By whole name, then by the longest extension (`spec.ts` before `ts`).
fn of(path: &Path) -> (Drawing, Tint) {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    by_name(&name)
        .or_else(|| {
            name.match_indices('.')
                .find_map(|(dot, _)| by_extension(&name[dot + 1..]))
        })
        .unwrap_or((Drawing::Text, WHITE))
}

fn by_name(name: &str) -> Option<(Drawing, Tint)> {
    use Drawing as D;
    let stem = name.split('.').next().unwrap_or(name);
    Some(match name {
        "tsconfig.json" => (D::Tsconfig, BLUE),
        "yarn.lock" => (D::Yarn, BLUE),
        "package-lock.json" | "package.json" => (D::Npm, RED),
        "cmakelists.txt" => (D::Makefile, BLUE),
        "swagger.json" | "swagger.yml" | "swagger.yaml" => (D::Json, GREEN),
        "docker-compose.yml" | "docker-compose.yaml" | "compose.yml" | "compose.yaml" => {
            (D::Docker, PINK)
        }
        _ if name.starts_with("vite.config.") => (D::Vite, YELLOW),
        _ if name.starts_with("webpack.") => (D::Webpack, BLUE),
        _ if name.starts_with("rollup.config.") => (D::Rollup, RED),
        _ if name.starts_with("babel.config.") => (D::Babel, YELLOW),
        _ if name.starts_with("eslint.config.") || name.starts_with(".eslintrc") => {
            (D::Eslint, PURPLE)
        }
        _ if name.starts_with("tsconfig.") && name.ends_with(".json") => (D::Tsconfig, BLUE),
        _ if name.starts_with(".env") => (D::Config, GREY),
        // Texts with no extension or a plain one: `license.rs` is code.
        _ if matches!(
            name[stem.len()..].trim_start_matches('.'),
            "" | "md" | "txt"
        ) =>
        {
            match stem {
                "readme" => (D::Info, BLUE),
                "changelog" | "changes" | "version" => (D::Clock, BLUE),
                "license" | "licence" | "copying" => (D::License, YELLOW),
                "dockerfile" => (D::Docker, BLUE),
                "makefile" => (D::Makefile, ORANGE),
                _ if stem.starts_with("license-") => (D::License, YELLOW),
                _ => return None,
            }
        }
        _ => return None,
    })
}

fn by_extension(ext: &str) -> Option<(Drawing, Tint)> {
    use Drawing as D;
    Some(match ext {
        "rs" => (D::Rust, GREY),
        "py" | "pyi" | "pyw" => (D::Python, BLUE),
        "ts" | "mts" | "cts" => (D::Typescript, BLUE),
        "spec.ts" | "test.ts" => (D::Typescript, ORANGE),
        "js" | "mjs" | "cjs" | "js.map" => (D::Javascript, YELLOW),
        "spec.js" | "test.js" => (D::Javascript, ORANGE),
        "tsx" | "jsx" => (D::React, BLUE),
        "spec.tsx" | "test.tsx" | "spec.jsx" | "test.jsx" => (D::React, ORANGE),
        "json" | "jsonc" | "jsonl" | "json5" => (D::Json, YELLOW),
        "md" | "markdown" | "mdx" => (D::Markdown, BLUE),
        "cs" | "csx" => (D::CSharp, BLUE),
        "sln" | "slnx" => (D::CSharp, PURPLE),
        "fs" | "fsx" => (D::FSharp, BLUE),
        "html" | "htm" => (D::Html, ORANGE),
        "cshtml" | "razor" | "aspx" => (D::Html, BLUE),
        "css" | "css.map" => (D::Css, BLUE),
        "scss" | "sass" => (D::Sass, PINK),
        "less" => (D::Less, BLUE),
        "yml" | "yaml" => (D::Yml, PURPLE),
        "gitlab-ci.yml" => (D::Gitlab, ORANGE),
        "toml" | "ini" | "cfg" | "conf" | "config" | "properties" | "editorconfig" => {
            (D::Config, GREY)
        }
        "sh" | "bash" | "zsh" | "fish" => (D::Shell, GREEN),
        "ps1" | "psm1" | "psd1" => (D::Powershell, BLUE),
        "bat" | "cmd" | "exe" | "dll" | "iss" => (D::Windows, BLUE),
        "xml" | "xaml" | "plist" | "csproj" | "fsproj" | "props" | "targets" | "resx" => {
            (D::Xml, ORANGE)
        }
        "svg" => (D::Svg, PURPLE),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "bmp" | "tiff" | "icns" => {
            (D::Image, PURPLE)
        }
        "ico" => (D::Favicon, YELLOW),
        "lock" | "key" | "pub" | "pem" | "crt" | "cer" | "cert" => (D::Lock, GREEN),
        "sql" | "db" | "sqlite" => (D::Db, PINK),
        "go" => (D::Go, BLUE),
        "java" | "class" => (D::Java, RED),
        "kt" | "kts" => (D::Kotlin, ORANGE),
        "c" => (D::C, BLUE),
        "h" => (D::C, PURPLE),
        "cpp" | "cc" | "cxx" => (D::Cpp, BLUE),
        "hpp" | "hh" | "hxx" => (D::Cpp, PURPLE),
        "php" => (D::Php, PURPLE),
        "rb" => (D::Ruby, RED),
        "swift" => (D::Swift, ORANGE),
        "dart" => (D::Dart, BLUE),
        "lua" => (D::Lua, BLUE),
        "vue" => (D::Vue, GREEN),
        "svelte" => (D::Svelte, RED),
        "zig" => (D::Zig, ORANGE),
        "dockerfile" => (D::Docker, BLUE),
        "dockerignore" => (D::Docker, GREY),
        "gitignore" | "gitattributes" | "gitmodules" | "gitkeep" | "gitconfig" => (D::Git, GREY),
        "npmrc" | "npmignore" => (D::Npm, RED),
        "babelrc" => (D::Babel, YELLOW),
        "mk" => (D::Makefile, ORANGE),
        "gradle" => (D::Gradle, BLUE),
        "graphql" | "gql" => (D::Graphql, PINK),
        "prisma" => (D::Prisma, BLUE),
        "tf" | "tfvars" => (D::Terraform, PURPLE),
        "zip" | "gz" | "tar" | "7z" | "rar" => (D::Zip, GREY),
        "jar" => (D::Zip, RED),
        "pdf" => (D::Pdf, RED),
        "ttf" | "otf" | "woff" | "woff2" | "eot" => (D::Font, RED),
        "mp4" | "mov" | "webm" | "avi" | "mpg" => (D::Video, PINK),
        "mp3" | "wav" | "ogg" | "flac" => (D::Audio, PURPLE),
        "csv" => (D::Csv, GREEN),
        "xls" | "xlsx" => (D::Xls, GREEN),
        "doc" | "docx" => (D::Word, BLUE),
        "ipynb" => (D::Notebook, BLUE),
        "wasm" => (D::Wasm, PURPLE),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_decides_the_icon() {
        let check = |name: &str, drawing: Drawing, tint: Tint| {
            let icons = AppTheme::dark().icons;
            let found = of(Path::new(name));
            assert_eq!(found.0, drawing, "{name}");
            assert_eq!(found.1(&icons), tint(&icons), "{name}");
        };
        check("src/main.rs", Drawing::Rust, GREY);
        check("app/Program.CS", Drawing::CSharp, BLUE);
        // The longest extension first, dots in the name or not.
        check("app.component.ts", Drawing::Typescript, BLUE);
        check("app.component.spec.ts", Drawing::Typescript, ORANGE);
        // Whole names before extensions.
        check("package.json", Drawing::Npm, RED);
        check("tsconfig.app.json", Drawing::Tsconfig, BLUE);
        check("README.md", Drawing::Info, BLUE);
        check("LICENSE-MIT", Drawing::License, YELLOW);
        check("Dockerfile", Drawing::Docker, BLUE);
        check(".gitignore", Drawing::Git, GREY);
        check(".env.local", Drawing::Config, GREY);
        // Code that only looks like a text of the project.
        check("version.rs", Drawing::Rust, GREY);
        check("license.py", Drawing::Python, BLUE);
        // Neither.
        check("notes", Drawing::Text, WHITE);
        check("a.unknown", Drawing::Text, WHITE);
        check("", Drawing::Text, WHITE);
    }
}
