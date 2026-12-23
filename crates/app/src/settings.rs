//! La configurazione nell'app: caricamento (globale + progetto), rientro per
//! documento, server LSP, font, e il comando "Apri impostazioni".

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use editor_config::{Config, ConfigError, Loaded};
use editor_core::indent::Prefs;
use editor_core::{DocId, Editing};
use editor_lsp::servers::{self, ServerConfig, ServerSettings};
use editor_syntax::language;
use iced::Task;

use crate::keymap::Keymap;
use crate::modal::Modal;
use crate::theme::AppTheme;
use crate::{App, Message, widget};

/// Written when "Apri impostazioni" finds no file: every setting with its
/// default, commented out.
pub(crate) const EXAMPLE: &str = r#"# Impostazioni dell'editor. Togli il `#` davanti a una riga per cambiarla.
# Il file `.krustycode/config.toml` nella radice di un progetto vince su questo.

# Tema: "Carapace", "Chiaro", "VS Code", "Visual Studio 2026" o il nome di un tema nella
# cartella `themes` accanto a questo file (un .toml con [ui], [syntax], [diagnostics];
# `inherits` per partire da un altro tema).
# theme = "Carapace"

[editor]
# font_family = "JetBrains Mono"
# font_size = 13.5
# line_height = 22
# Il messaggio di una diagnostica anche alla fine della sua riga.
# inline_diagnostics = true
# Tipi e nomi dei parametri mostrati dal server in mezzo al codice.
# inlay_hints = true
# La lampadina accanto alla riga del cursore, se c'è una correzione o un refactoring.
# lightbulb = true
# Le altre occorrenze del simbolo sotto il cursore, evidenziate.
# occurrences = true
# Chi ha cambiato per ultimo la riga del cursore, nella barra di stato (git).
# blame = true
# I nomi colorati secondo quello che sono per il server (tipi, parametri...).
# semantic_tokens = true
# tab_size = 4
# insert_spaces = true
# Il rientro del testo vince su tab_size/insert_spaces (.editorconfig vince su tutto).
# detect_indentation = true
# Parentesi e virgolette a coppie.
# auto_close_brackets = true
# Le righe incollate prendono il rientro del punto in cui finiscono.
# indent_on_paste = true
# Formattazione al salvataggio (di default solo per Rust).
# format_on_save = false
# Al salvataggio, se il server lo sa fare: le correzioni sicure, e gli import in ordine
# (senza quelli non usati).
# fix_on_save = true
# organize_imports_on_save = true

# Per linguaggio (il nome come nella barra di stato, maiuscole ignorate;
# C# si scrive anche csharp).
# [languages.python]
# tab_size = 4
# format_on_save = true
# fix_on_save = false
# organize_imports_on_save = false
# lsp = { command = "pylsp", args = [] }

# Impostazioni dei server, per nome (quello nella barra di stato) e per sezione, con
# gli stessi nomi di VS Code. Valgono subito; `init_options` dal prossimo avvio del server.
# [lsp.rust-analyzer.settings.rust-analyzer]
# check.command = "clippy"
# [lsp.pyright.settings.python.analysis]
# typeCheckingMode = "strict"
# [lsp.typescript-language-server.settings.typescript.inlayHints]
# includeInlayParameterNameHints = "all"
# [lsp.typescript-language-server.init_options]
# preferences.quotePreference = "single"

# Cosa avviare con il debug (F5), per nome. Senza niente qui: i programmi di Cargo, i progetti
# C# e il file Python attivo. `cargo` o `dotnet` compilano; altrimenti si avvia `program`,
# dalla radice del progetto (`${file}`: il file attivo). `options` va all'adattatore com'è,
# con i nomi del launch.json di VS Code.
# [debug.server]
# cargo = ["build", "--bin", "server"]
# args = ["--porta", "8080"]
# env = { RUST_LOG = "debug" }
# [debug.sito]
# dotnet = ["build", "src/Sito/Sito.csproj", "-f", "net8.0"]
# [debug.script]
# adapter = "debugpy"
# program = "strumenti/script.py"
# cwd = "strumenti"
# options = { justMyCode = false }
# [debug.collegati]
# adapter = "codelldb"
# attach = true
# options = { pid = 1234 }
# Un adattatore che l'editor non trova da solo (conosce codelldb, lldb-dap, debugpy
# e netcoredbg).
# [dap.go]
# command = "dlv"
# args = ["dap"]

[files]
# File ignorati da .gitignore nell'albero: "dim" (in grigio) o "hide".
# ignored = "dim"
# Alcuni file sotto un altro: package-lock.json sotto package.json,
# appsettings.Development.json sotto appsettings.json, i file di un componente
# Angular sotto il suo .ts e quelli di Blazor sotto il .razor.
# nest = true

[git]
# Ogni quanti minuti controllare da solo il remoto (fetch); 0: solo quando lo si chiede.
# fetch_every = 0

[updates]
# Le versioni nuove di Krusty Code: "auto" le scarica e le installa al prossimo avvio (dove
# non si può lo dice soltanto), "notify" lo dice soltanto, "off" non controlla. Vale solo nel
# file globale.
# mode = "auto"

[terminal]
# La shell e i suoi argomenti. Di default PowerShell su Windows ("cmd" per il prompt
# dei comandi), altrove quella di sistema.
# shell = "/bin/zsh"
# args = ["-l"]
# Righe conservate sopra lo schermo.
# scrollback = 10000
# Comandi le cui scorciatoie valgono anche nel terminale: le altre vanno alla shell.
# app_keys = ["terminal.toggle", "omnibar.open", "file.quick_open", "palette.open", "settings.open"]
# Chiede prima di chiudere un terminale con un programma in esecuzione.
# confirm_close = true

[log]
# Quanto si scrive nel log ("Apri log" nella palette): "off", "error", "warn",
# "info", "debug" o "trace".
# level = "info"
# Nel log LSP anche tutti i messaggi scambiati con i server (con il testo dei file).
# lsp_messages = false

# Scorciatoie: per ogni id di comando una combinazione, un elenco, o "" per toglierla.
# Gli id sono nella palette dei comandi (Ctrl+Shift+P).
[keys]
# "file.save" = "ctrl+s"
# "palette.open" = ["ctrl+shift+p", "f1"]
"#;

/// What the app keeps of the configuration.
#[derive(Debug, Default)]
pub struct Settings {
    pub config: Config,
    pub font: widget::Font,
    /// Bumped at every load: documents take their indentation again.
    generation: u64,
    /// The generation and path each document's prefs were computed for.
    applied: HashMap<DocId, (u64, Option<PathBuf>, Option<&'static str>)>,
    /// Built-in and user themes.
    pub themes: Vec<editor_config::theme::Theme>,
}

impl Settings {
    /// Takes a new configuration; returns its errors.
    pub fn set(&mut self, loaded: Loaded) -> Vec<ConfigError> {
        self.font = widget::Font {
            family: loaded.config.editor.font_family.clone(),
            size: loaded.config.editor.font_size,
            line_height: loaded.config.editor.line_height,
        };
        self.config = loaded.config;
        self.generation += 1;
        loaded.errors
    }

    /// How `language` is typed, with the choices of the configuration.
    pub fn editing(&self, language: Option<&str>) -> Editing {
        let editor = &self.config.editor;
        let editing = language::editing(language);
        Editing {
            auto_close: editor.auto_close_brackets,
            paste_indent: editing.paste_indent && editor.indent_on_paste,
            ..editing
        }
    }

    /// The indentation the configuration asks for files of `language`.
    pub fn prefs(&self, language: Option<&str>) -> Prefs {
        let (tab_size, spaces) = self.config.indent(language);
        Prefs::new(tab_size, spaces, self.config.editor.detect_indentation)
    }

    /// Default servers, preceded by those the configuration names (they win).
    pub fn servers(&self) -> Vec<ServerConfig> {
        let mut servers: Vec<ServerConfig> = language::LANGUAGES
            .iter()
            .filter_map(|lang| {
                let lsp = self.config.language(lang.name)?.lsp.as_ref()?;
                let name = Path::new(&lsp.command)
                    .file_stem()
                    .map_or_else(|| lsp.command.clone(), |s| s.to_string_lossy().into_owned());
                Some(ServerConfig {
                    name,
                    command: lsp.command.clone(),
                    args: lsp.args.clone(),
                    languages: vec![(lang.name.to_owned(), servers::language_id(lang.name))],
                    beside: None,
                })
            })
            .collect();
        servers.extend(servers::defaults());
        servers
    }

    /// What each of `servers` receives, and the names in `[lsp]` that are
    /// not theirs.
    pub fn server_settings(
        &self,
        servers: &[ServerConfig],
    ) -> (HashMap<String, ServerSettings>, Vec<String>) {
        let unknown = self.config.lsp.keys();
        let unknown = unknown.filter(|name| !servers.iter().any(|s| s.name == **name));
        let settings = servers.iter().map(|server| {
            let user = self.config.lsp.get(&server.name);
            let user = user.map_or_else(ServerSettings::default, |user| ServerSettings {
                settings: match serde_json::to_value(&user.settings) {
                    Ok(serde_json::Value::Object(settings)) => settings,
                    _ => serde_json::Map::new(),
                },
                init_options: user
                    .init_options
                    .as_ref()
                    .and_then(|o| serde_json::to_value(o).ok()),
            });
            let name = server.name.clone();
            let settings = ServerSettings::for_server(&name, user);
            (name, settings)
        });
        (settings.collect(), unknown.cloned().collect())
    }
}

/// The text of the errors, for a modal.
pub fn describe(errors: &[ConfigError]) -> String {
    let mut text = errors
        .iter()
        .map(|e| {
            // No file: an error of the merged configuration.
            if e.path.as_os_str().is_empty() {
                e.message.clone()
            } else {
                e.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    text.push_str("\n\nI file con errori sono ignorati: valgono gli altri e i valori di default.");
    text
}

impl App {
    /// Reads the configuration of the workspace root and applies it.
    pub(crate) fn load_settings(&mut self) {
        // The folders of the old name ("editor") move to the new one, once.
        match editor_config::migrate(self.ws.root()) {
            Ok(moved) if !moved.is_empty() => {
                let list: Vec<_> = moved.iter().map(|p| p.display().to_string()).collect();
                self.notice = Some(format!("Configurazione spostata in {}", list.join(", ")));
                // The tree may have been read before the move.
                self.sidebar.tree.refresh_all();
            }
            Ok(_) => {}
            Err(e) => self.notice = Some(format!("Configurazione non spostata: {e}")),
        }
        let loaded = editor_config::load_for(self.ws.root());
        let mut errors = self.settings.set(loaded);
        self.updates.mode = editor_config::load_for(None).config.updates.mode;
        let servers = self.settings.servers();
        let (server_settings, unknown) = self.settings.server_settings(&servers);
        let names: BTreeSet<&str> = servers.iter().map(|s| s.name.as_str()).collect();
        let names = Vec::from_iter(names).join(", ");
        if let Some(manager) = self.lsp.manager_mut() {
            manager.set_registry(servers);
            let at_start = manager.set_settings(server_settings);
            if !at_start.is_empty() {
                self.notice = Some(format!(
                    "init_options: dal prossimo avvio di {}",
                    at_start.join(", ")
                ));
            }
        }
        self.set_log_level();
        let (themes, theme_errors) =
            editor_config::theme::load_all(editor_config::theme::user_dir().as_deref());
        errors.extend(theme_errors);
        self.settings.themes = themes;
        let files = &self.settings.config.files;
        let hide = files.ignored == editor_config::Ignored::Hide;
        self.sidebar.tree.set_shown(hide, files.nest);
        let (keymap, mut key_errors) = Keymap::new(&self.settings.config.keys);
        self.keymap = keymap;
        if let Some(view) = &mut self.settings_ui {
            view.refresh(self.ws.root());
        }
        key_errors.extend(self.terminals.set_app_keys(&self.settings.config.terminal));
        key_errors.extend(
            unknown
                .iter()
                .map(|name| format!("[lsp]: server \"{name}\" sconosciuto; disponibili: {names}")),
        );
        errors.extend(key_errors.into_iter().map(|message| ConfigError {
            path: PathBuf::new(),
            line: None,
            column: None,
            snippet: None,
            message,
        }));
        let name = self.settings.config.theme.clone();
        if !self.apply_theme(&name) {
            errors.push(ConfigError {
                path: editor_config::global_file().unwrap_or_default(),
                line: None,
                column: None,
                snippet: None,
                message: format!(
                    "tema \"{name}\" sconosciuto; disponibili: {}",
                    self.theme_names().join(", ")
                ),
            });
            self.apply_theme(editor_config::DEFAULT_THEME);
        }
        if !errors.is_empty() {
            self.show_modal(Modal::Error {
                title: "Errori nella configurazione".to_owned(),
                details: describe(&errors),
            });
        }
    }

    /// Uses the theme named `name`; false if there is none.
    pub(crate) fn apply_theme(&mut self, name: &str) -> bool {
        let Some(theme) = editor_config::theme::find(&self.settings.themes, name) else {
            return false;
        };
        self.theme = AppTheme::new(theme, self.theme.generation + 1);
        self.terminals.set_theme(&self.theme);
        true
    }

    /// Writes `theme = "name"` in the global configuration (comments and
    /// the rest of the file stay), creating it from the example if missing.
    pub(crate) fn save_theme(&mut self, name: &str) {
        self.settings.config.theme = name.to_owned();
        let Some(path) = editor_config::global_file() else {
            return;
        };
        let result = write_theme(&path, name);
        if result.is_ok() {
            self.watch_global_dir();
        }
        if let Err(e) = result {
            self.show_modal(Modal::Error {
                title: "Impossibile salvare il tema".to_owned(),
                details: format!("{}\n{e}", path.display()),
            });
        }
    }

    pub(crate) fn theme_names(&self) -> Vec<String> {
        self.settings
            .themes
            .iter()
            .map(|t| t.name.clone())
            .collect()
    }

    /// Every document gets the indentation of the configuration (once per
    /// load and path).
    pub(crate) fn sync_prefs(&mut self) {
        let generation = self.settings.generation;
        self.settings
            .applied
            .retain(|id, _| self.ws.get(*id).is_some());
        let ids: Vec<DocId> = self.ws.ids().collect();
        for id in ids {
            let Some(doc) = self.ws.get_mut(id) else {
                continue;
            };
            let language = crate::doc_language(doc).map(|c| c.name);
            let key = (
                generation,
                doc.buffer().path().map(Path::to_path_buf),
                language,
            );
            if self.settings.applied.get(&id) == Some(&key) {
                continue;
            }
            doc.set_prefs(self.settings.prefs(language));
            doc.set_editing(self.settings.editing(language));
            self.settings.applied.insert(id, key);
        }
    }

    /// Opens the global (or the project's) configuration file in a tab,
    /// creating it with the commented example if missing.
    pub(crate) fn open_settings(&mut self, project: bool) -> Task<Message> {
        let path = if project {
            let Some(root) = self.ws.root() else {
                return self.no_folder();
            };
            Some(editor_config::project_file(root))
        } else {
            editor_config::global_file()
        };
        let Some(path) = path else {
            self.show_modal(Modal::Error {
                title: "Impostazioni non disponibili".to_owned(),
                details: "Cartella home non trovata.".to_owned(),
            });
            return Task::none();
        };
        if !path.exists() {
            let created = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&path, EXAMPLE));
            if let Err(e) = created {
                self.show_modal(Modal::Error {
                    title: "Impossibile creare il file delle impostazioni".to_owned(),
                    details: format!("{}\n{e}", path.display()),
                });
                return Task::none();
            }
        }
        self.watch_global_dir();
        self.open(path)
    }
}

/// Sets the theme in the configuration file `path`. Only a missing file
/// starts from the example: one that cannot be read is left alone.
fn write_theme(path: &std::path::Path, name: &str) -> Result<(), String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => EXAMPLE.to_owned(),
        Err(e) => return Err(e.to_string()),
    };
    let text = set_theme(&text, name).map_err(|e| e.to_string())?;
    write_config(path, &text).map_err(|e| e.to_string())
}

/// Writes a configuration file (its folder too), with a safe save.
pub(crate) fn write_config(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    path.parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| editor_core::save::save(path, |w| w.write_all(text.as_bytes())))
}

/// `text` with its top-level `theme` set to `name`.
fn set_theme(text: &str, name: &str) -> Result<String, toml_edit::TomlError> {
    let mut doc: toml_edit::DocumentMut = text.parse()?;
    doc["theme"] = toml_edit::value(name);
    Ok(doc.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_example_is_valid_and_all_defaults() {
        let loaded = editor_config::from_sources(&[(PathBuf::from("x"), EXAMPLE.to_owned())]);
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        assert_eq!(loaded.config, Config::default());
        // Uncommented, every line is still valid.
        let uncommented: String = EXAMPLE
            .lines()
            .map(|l| {
                l.strip_prefix("# ")
                    .filter(|r| r.contains('=') || r.starts_with('['))
                    .unwrap_or(l)
            })
            .collect::<Vec<_>>()
            .join("\n");
        let loaded = editor_config::from_sources(&[(PathBuf::from("x"), uncommented)]);
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        assert!(loaded.config.format_on_save("Python"));
    }

    #[test]
    fn saving_the_theme_never_replaces_an_unreadable_file() {
        let dir = crate::ui_test::TempDir::new("theme");
        let path = dir.0.join("nuova/config.toml");
        write_theme(&path, "Chiaro").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text, set_theme(EXAMPLE, "Chiaro").unwrap());
        // Latin-1, and broken TOML.
        for bytes in [&b"# perch\xe9\nfont_size = 15\n"[..], b"[editor\n"] {
            std::fs::write(&path, bytes).unwrap();
            assert!(write_theme(&path, "Scuro").is_err());
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
    }

    #[test]
    fn the_theme_is_written_keeping_the_rest() {
        let text = set_theme(EXAMPLE, "Chiaro").unwrap();
        assert!(text.contains("# font_size = 13.5"));
        let loaded = editor_config::from_sources(&[(PathBuf::from("x"), text.clone())]);
        assert_eq!(loaded.config.theme, "Chiaro");
        let again = set_theme(&text, "Scuro").unwrap();
        assert_eq!(
            again.matches("theme = ").count(),
            text.matches("theme = ").count()
        );
    }

    #[test]
    fn configured_servers_come_first() {
        let mut settings = Settings::default();
        let text = "[languages.python]\nlsp = { command = \"C:/bin/pylsp.exe\", args = [\"-v\"] }";
        settings.set(editor_config::from_sources(&[(
            PathBuf::from("x"),
            text.to_owned(),
        )]));
        let servers = settings.servers();
        assert_eq!(servers[0].name, "pylsp");
        assert_eq!(servers[0].args, ["-v"]);
        assert_eq!(
            servers[0].languages,
            [("Python".to_owned(), "python".to_owned())]
        );
        assert!(servers.iter().any(|s| s.name == "pyright"));
    }

    #[test]
    fn settings_reach_the_servers_by_name() {
        let mut settings = Settings::default();
        let text = "[lsp.rust-analyzer.settings.rust-analyzer]\ncheck.command = \"clippy\"\n\
                    [lsp.pyright.init_options]\nx = 1\n[lsp.rust-analizer]\n";
        let source = (PathBuf::from("x"), text.to_owned());
        let errors = settings.set(editor_config::from_sources(&[source]));
        assert!(errors.is_empty(), "{errors:?}");
        let (servers, unknown) = settings.server_settings(&settings.servers());
        assert_eq!(unknown, ["rust-analizer"]);
        assert_eq!(
            servers["rust-analyzer"].initialization("rust-analyzer"),
            Some(serde_json::json!({ "check": { "command": "clippy" } }))
        );
        let options = servers["pyright"].init_options.clone();
        assert_eq!(options, Some(serde_json::json!({ "x": 1 })));
        // Ours, without any in the file.
        let ts = &servers["typescript-language-server"].settings;
        assert!(ts.contains_key("javascript"));
    }

    /// With the real typescript-language-server: the parameter names our
    /// settings ask for, gone when the configuration turns them off.
    #[test]
    #[ignore = "vuole typescript-language-server, e un typescript con tsserver in KRUSTY_TYPESCRIPT"]
    #[cfg(unix)]
    fn typescript_hints_follow_the_configuration() {
        use crate::code_action::tests::wait;
        let dir = crate::ui_test::TempDir::new("ts-hints");
        let typescript = std::env::var("KRUSTY_TYPESCRIPT").unwrap();
        std::fs::create_dir_all(dir.0.join("node_modules")).unwrap();
        std::os::unix::fs::symlink(typescript, dir.0.join("node_modules/typescript")).unwrap();
        dir.write("tsconfig.json", "{}\n");
        let code = "function somma(primo: number, secondo: number) {\n    return primo + secondo;\n}\n\
                    const v = somma(1, 2);\n";
        let mut ws = editor_core::Workspace::new(&dir.0);
        ws.open(dir.write("a.ts", code)).unwrap();
        let mut ui = crate::ui_test::Ui::new(ws);
        let doc = ui.app.ws.active_id();
        let events = &mut ui.app.lsp.take_events().unwrap();
        let has = |app: &App, text: &str| {
            app.inlay_hints
                .of(doc)
                .iter()
                .any(|h| h.text.contains(text))
        };
        ui.app.load_settings();
        wait(&mut ui, events, "hint", |app| {
            has(app, "primo") && has(app, "number")
        });
        dir.write(
            ".krustycode/config.toml",
            "[lsp.typescript-language-server.settings.typescript.inlayHints]\n\
             includeInlayParameterNameHints = \"none\"\n",
        );
        ui.app.load_settings();
        wait(&mut ui, events, "senza nomi", |app| {
            !has(app, "primo") && has(app, "number")
        });
    }

    /// With the real servers of web pages, as installed by the editor in
    /// `KRUSTY_SERVERS`: they start, and report mistakes.
    #[test]
    #[ignore = "vuole i server installati, nella cartella KRUSTY_SERVERS"]
    fn web_servers_find_mistakes() {
        use crate::code_action::tests::wait;
        let cases = [
            ("a.css", ".a { color: red; .\n"),
            ("a.scss", ".a { colr: red; }\n"),
            ("a.html", "<style>\n.a { colr: red; }\n</style>\n"),
            ("a.yml", "a: 1\na: 2\n"),
        ];
        for (file, code) in cases {
            let dir = crate::ui_test::TempDir::new("web-servers");
            let mut ui = crate::ui_test::Ui::new(editor_core::Workspace::new(&dir.0));
            let servers = std::env::var("KRUSTY_SERVERS").unwrap();
            let manager = ui.app.lsp.manager_mut().unwrap();
            manager.set_servers_dir(servers.into());
            let events = &mut ui.app.lsp.take_events().unwrap();
            ui.app.load_settings();
            ui.app.ws.open(dir.write(file, code)).unwrap();
            ui.send(Message::Fs(Vec::new()));
            let doc = ui.app.ws.active_id();
            wait(&mut ui, events, file, |app| {
                !app.diagnostics.of(doc).is_empty()
            });
        }
    }

    /// With the real servers in `KRUSTY_SERVERS` and, in `KRUSTY_ANGULAR`, a
    /// project with `@angular/core` installed: in a template both servers
    /// work, and the one of Angular sees the components.
    #[test]
    #[ignore = "vuole i server (KRUSTY_SERVERS) e un progetto Angular (KRUSTY_ANGULAR)"]
    fn angular_works_beside_the_other_servers() {
        use crate::code_action::tests::wait;
        let root = std::path::PathBuf::from(std::env::var("KRUSTY_ANGULAR").unwrap());
        // Not saved over what is there.
        let base = root.join("src/krusty-prova.component");
        let (page, code) = (
            base.with_extension("component.html"),
            base.with_extension("component.ts"),
        );
        let component = "import { Component } from '@angular/core';\n\
            @Component({ selector: 'krusty-prova', templateUrl: './krusty-prova.component.html' })\n\
            export class Prova { utente = 'Ada'; }\n";
        std::fs::write(&page, "<p>{{ utente }}</p>\n<p>{{ utnte }}</p>\n").unwrap();
        std::fs::write(&code, component).unwrap();
        let mut ui = crate::ui_test::Ui::new(editor_core::Workspace::new(&root));
        let servers = std::env::var("KRUSTY_SERVERS").unwrap();
        let manager = ui.app.lsp.manager_mut().unwrap();
        manager.set_servers_dir(servers.into());
        let events = &mut ui.app.lsp.take_events().unwrap();
        ui.app.load_settings();
        ui.app.ws.open(&page).unwrap();
        ui.send(Message::Fs(Vec::new()));
        let doc = ui.app.ws.active_id();
        wait(&mut ui, events, "the mistake", |app| {
            app.diagnostics
                .of(doc)
                .iter()
                .any(|d| d.message.contains("utnte"))
        });
        assert_eq!(ui.app.lsp.statuses(doc).len(), 2);
        // The components of one, the tags of the other.
        ui.type_text("<");
        wait(&mut ui, events, "the completion", |app| {
            let has = |label| app.completion.as_ref().is_some_and(|c| c.has(label));
            has("krusty-prova") && has("section")
        });
        std::fs::remove_file(page).unwrap();
        std::fs::remove_file(code).unwrap();
    }

    /// With the real typescript-language-server and only TypeScript 7 (without
    /// `tsserver`): it asks for the installation, then uses what is in our folder.
    #[test]
    #[ignore = "vuole typescript-language-server, e un typescript con tsserver in KRUSTY_TYPESCRIPT"]
    #[cfg(unix)]
    fn our_typescript_replaces_one_without_tsserver() {
        use crate::code_action::tests::wait;
        let dir = crate::ui_test::TempDir::new("ts-7");
        let mut ui = crate::ui_test::Ui::new(editor_core::Workspace::new(&dir.0));
        let manager = ui.app.lsp.manager_mut().unwrap();
        manager.set_servers_dir(dir.0.join("server"));
        let events = &mut ui.app.lsp.take_events().unwrap();
        ui.app.load_settings();
        let package = "progetto/node_modules/typescript/package.json";
        dir.write(
            package,
            "{ \"name\": \"typescript\", \"version\": \"7.1.2\" }",
        );
        dir.write("progetto/node_modules/typescript/lib/tsc.js", "");
        let root = dir.0.join("progetto");
        ui.app.ws.set_root(root);
        let code = "const v = [1, 2].length;\n";
        ui.app.ws.open(dir.write("progetto/a.ts", code)).unwrap();
        ui.send(Message::Fs(Vec::new()));
        let doc = ui.app.ws.active_id();
        wait(&mut ui, events, "manca", |app| {
            app.lsp.statuses(doc)[0].install.is_some()
        });
        let text = ui.app.lsp.statuses(doc).remove(0).text;
        assert!(text.contains("tsserver"), "{text}");

        // As npm would leave it.
        let modules = dir.0.join("server/typescript-language-server/node_modules");
        std::fs::create_dir_all(&modules).unwrap();
        let typescript = std::env::var("KRUSTY_TYPESCRIPT").unwrap();
        std::os::unix::fs::symlink(typescript, modules.join("typescript")).unwrap();
        let command = "typescript-language-server".to_owned();
        ui.send(Message::Lsp(crate::lsp::Msg::Installed(command, Ok(()))));
        wait(&mut ui, events, "hint", |app| {
            let hints = app.inlay_hints.of(doc);
            hints.iter().any(|h| h.text.contains("number"))
        });
    }

    /// With the real rust-analyzer: read at the start, and while it runs.
    #[test]
    #[ignore = "vuole rust-analyzer"]
    fn rust_analyzer_follows_the_configuration() {
        use crate::code_action::tests::wait;
        let dir = crate::ui_test::TempDir::new("rust-settings");
        // No project yet: the server starts after the configuration.
        let mut ui = crate::ui_test::Ui::new(editor_core::Workspace::new(&dir.0));
        dir.write(
            "Cargo.toml",
            "[package]\nname = \"prova\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        let code = "fn main() {\n    let v = somma(1, 2);\n}\n\n\
                    fn somma(primo: u8, secondo: u8) -> u8 {\n    primo + secondo\n}\n";
        let config = |parameters: bool, types: bool| {
            let text = format!(
                "[lsp.rust-analyzer.settings.rust-analyzer.inlayHints]\n\
                 parameterHints.enable = {parameters}\ntypeHints.enable = {types}\n"
            );
            dir.write(".krustycode/config.toml", &text);
        };
        config(false, true);
        ui.app.load_settings();
        ui.app.ws.open(dir.write("src/main.rs", code)).unwrap();
        ui.send(Message::Fs(Vec::new()));
        let doc = ui.app.ws.active_id();
        let events = &mut ui.app.lsp.take_events().unwrap();
        let has = |app: &App, text: &str| {
            let hints = app.inlay_hints.of(doc);
            hints.iter().any(|h| h.text.contains(text))
        };
        wait(&mut ui, events, "solo i tipi", |app| {
            has(app, "u8") && !has(app, "primo")
        });
        config(true, false);
        ui.app.load_settings();
        wait(&mut ui, events, "solo i nomi", |app| {
            !has(app, "u8") && has(app, "primo")
        });
    }
}
