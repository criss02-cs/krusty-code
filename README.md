<p align="center">
  <img src="crates/app/assets/icon.png" width="128" alt="Krusty Code logo">
</p>

<h1 align="center">Krusty Code</h1>

<p align="center">A native code editor, written in Rust, built for everyday use.</p>

![Design mockup of the Krusty Code main window](docs/design/Finestra%20principale@2x.png)

<p align="center"><em>Design mockup: the app may differ in the details.</em></p>

Krusty Code brings the editor, language servers, git, a terminal and a debugger together in one
program. It is not based on Electron: the interface is drawn with
[iced](https://github.com/iced-rs/iced) and the text with cosmic-text.

The project is young (version 0.4) and under active development. The interface is in
English and Italian.

## Features

- **Editing**: multiple cursors, column selection, code folding, and find and replace with regular
  expressions, across the whole project too.
- **Languages**: tree-sitter highlighting; completion, diagnostics, code actions, go to definition,
  references and rename through LSP servers.
- **Git**: staging of files and single lines, commit, push, pull, stash, branches, conflicts, blame
  and side-by-side diffs.
- **Debugging**: breakpoints, stepping, variables and expressions for Rust, Python and C#.
- **Integrated terminal** with multiple tabs.
- **Split panes**, Markdown preview, themes and configurable shortcuts.
- **No lost work**: tabs, unsaved changes and undo history come back when you reopen the editor.

### Languages

| | Highlighting | LSP server | Debugger |
|---|:-:|---|---|
| Rust | ✓ | rust-analyzer | CodeLLDB or lldb-dap |
| Python | ✓ | pyright | debugpy |
| C# | ✓ | csharp-ls | netcoredbg |
| JavaScript, TypeScript, JSX/TSX | ✓ | typescript-language-server | |
| HTML, CSS, SCSS | ✓ | VS Code's servers; Angular's in Angular projects | |
| YAML | ✓ | yaml-language-server | |
| Shell | ✓ | bash-language-server | |
| JSON, TOML, Markdown | ✓ | | |

Language servers are not bundled. When one is missing, the status bar offers to install it; this
requires rustup, Node.js or the .NET SDK, depending on the language. Debuggers must be installed
separately.

## Installation

| System | Status |
|---|---|
| Windows x64 | Installer and zip |
| macOS (Apple Silicon and Intel) | `.dmg` and zip |
| Linux | Never tested, no packages |

Packages are available on the [releases page](https://github.com/criss02-cs/krusty-code/releases).
They are not signed yet, so Windows and macOS show a warning on first launch.

The editor checks for a new version once a day. On Windows, when installed for the current user, it
downloads it in the background and installs it the next time it starts; elsewhere it tells you and
opens the download page. `mode` in the `[updates]` section of the settings turns this off.

### From source

You need stable [Rust](https://rustup.rs) and a C compiler (on Windows, the one from Visual Studio).

```sh
cargo build --release -p editor
```

The executable is `target/release/krustycode` (`krustycode.exe` on Windows).

## Usage

```sh
krustycode                 # the current folder, otherwise the last one opened
krustycode <folder>        # opens a folder
krustycode <file>          # opens a file
```

| Shortcut | Action |
|---|---|
| `Ctrl+P` | Go to file |
| `Ctrl+Shift+P` | All commands |
| `Ctrl+Shift+F` | Search in project |
| `Ctrl+.` | Code actions |
| `F12` | Go to definition |
| `F2` | Rename symbol |
| `F5` | Start or continue debugging |
| `Ctrl+J` | Terminal |
| `Ctrl+,` | Settings |

On macOS, use `Cmd` instead of `Ctrl`. Settings are stored in a global TOML file; those in a
project's `.krustycode/config.toml` take precedence.

The language of the interface is the one chosen in the Windows installer, or that of the system;
`language` in the global settings changes it at once.

## Feedback and privacy

"Report a Problem…" in the main menu opens an [issue](https://github.com/criss02-cs/krusty-code/issues)
form in your browser, with the version, the system and the language of the open file filled in. After
a crash, the editor can also copy a cleaned-up report for you to paste. Nothing is sent on its own:
there is no telemetry, and you decide what to submit. The check for
updates asks GitHub for a file, with nothing but the version of the editor in the request. For security problems, see
[SECURITY.md](SECURITY.md).

## Development

```sh
cargo run -p editor -- <file or folder>
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

- [CLAUDE.md](CLAUDE.md): architecture, technical decisions, conventions and known limitations
  (in Italian)
- [ROADMAP.md](ROADMAP.md): what is done and what is missing
- [docs/benchmark-vscode.md](docs/benchmark-vscode.md): performance compared with VS Code
  (in Italian)

The project is developed with the help of [Claude Code](https://claude.com/claude-code).

### Translations

The texts in the code are in English; every other language is a file in
[crates/i18n/locales](crates/i18n/locales). To add one: copy `it.toml`, translate the right-hand
side, and add the language to `LANGUAGES` in `crates/i18n/src/lib.rs` and to the installer
(`packaging/windows/krustycode.iss`). `cargo test -p editor-i18n` lists what is missing.

## License

Licensed under either [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option. The Inter
and JetBrains Mono fonts and the Lucide and Seti icons have their own licenses, in
[crates/app/assets](crates/app/assets).
