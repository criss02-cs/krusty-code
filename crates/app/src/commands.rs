//! Registro dei comandi: id (per la configurazione), nome leggibile (per la
//! palette), ambito e scorciatoie di default. È l'unico elenco: lo usano la
//! palette, il menu e le scorciatoie personalizzate (`[keys]`).

/// Every command that can be bound to a key or run from the palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Cmd {
    FileNew,
    FileOpen,
    FileSave,
    FileSaveAs,
    FileToUtf8,
    ReportIssue,
    CheckUpdates,
    FolderOpen,
    TabClose,
    TabCloseAll,
    SwitchBranch,
    DeleteBranch,
    RenameBranch,
    ConflictNext,
    GitContinue,
    GitAbort,
    ConflictKeepFirst,
    ConflictKeepSecond,
    ConflictKeepBoth,
    GitCommit,
    GitPush,
    GitPull,
    GitFetch,
    GitAmend,
    GitStash,
    GitUnstash,
    GitStageLines,
    GitLineCommit,
    MarkdownPreview,
    MarkdownOpenPreview,
    TabNext,
    TabPrev,
    Quit,
    OpenLog,
    OpenLspLog,
    InstallServer,
    RestartServer,
    InstallShellCommand,
    Settings,
    SettingsFile,
    Welcome,
    ProjectSettings,
    ThemeSelect,
    Omnibar,
    Palette,
    QuickOpen,
    GotoSymbol,
    GotoLine,
    Find,
    FindReplace,
    Definition,
    References,
    Rename,
    CodeAction,
    Hover,
    Complete,
    SignatureHelp,
    Format,
    FormatSelection,
    TabLeft,
    TabRight,
    NextDiagnostic,
    Problems,
    PrevDiagnostic,
    NavBack,
    NavForward,
    Undo,
    Redo,
    Copy,
    Cut,
    Paste,
    SelectNextOccurrence,
    SelectAllOccurrences,
    SelectAll,
    IndentLines,
    OutdentLines,
    ToggleComment,
    AddComment,
    Fold,
    Unfold,
    ToggleFold,
    FoldAll,
    UnfoldAll,
    RemoveComment,
    MoveLinesUp,
    MoveLinesDown,
    DuplicateLinesUp,
    DuplicateLinesDown,
    DeleteLines,
    CursorAbove,
    CursorBelow,
    ToggleSidebar,
    ToggleFrameTimes,
    ToggleInlayHints,
    ShowExplorer,
    ProjectSearch,
    NextResult,
    PrevResult,
    ShowChanges,
    SplitRight,
    SplitDown,
    ToggleSplit,
    FocusPane1,
    FocusPane2,
    FocusPane3,
    ToggleTerminal,
    NewTerminal,
    TerminalCopy,
    TerminalPaste,
    TerminalFind,
    ToggleBreakpoint,
    ClearBreakpoints,
    DebugStart,
    DebugSelect,
    DebugStop,
    DebugRestart,
    DebugPause,
    StepOver,
    StepInto,
    StepOut,
    DebugPanel,
}

/// Where a command's keys are handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Wherever the focus is (keys reach the app's subscription).
    App,
    /// Only while the editor has the focus (fields keep their own keys,
    /// like Ctrl+C in the search field).
    Editor,
    /// Only while the terminal has the focus.
    Terminal,
}

pub struct Info {
    pub cmd: Cmd,
    /// For `[keys]` in the configuration.
    pub id: &'static str,
    /// For the palette.
    pub label: &'static str,
    pub scope: Scope,
    /// Default shortcuts, as in the configuration (`mod` = Ctrl, Cmd on macOS).
    pub keys: &'static [&'static str],
}

const fn app(
    cmd: Cmd,
    id: &'static str,
    label: &'static str,
    keys: &'static [&'static str],
) -> Info {
    Info {
        cmd,
        id,
        label,
        scope: Scope::App,
        keys,
    }
}

const fn editor(
    cmd: Cmd,
    id: &'static str,
    label: &'static str,
    keys: &'static [&'static str],
) -> Info {
    Info {
        cmd,
        id,
        label,
        scope: Scope::Editor,
        keys,
    }
}

const fn terminal(
    cmd: Cmd,
    id: &'static str,
    label: &'static str,
    keys: &'static [&'static str],
) -> Info {
    Info {
        cmd,
        id,
        label,
        scope: Scope::Terminal,
        keys,
    }
}

/// In the terminal Ctrl+C belongs to the programs; Cmd+C does not.
const TERMINAL_COPY: &[&str] = if cfg!(target_os = "macos") {
    &["ctrl+shift+c", "cmd+c"]
} else {
    &["ctrl+shift+c"]
};
const TERMINAL_PASTE: &[&str] = if cfg!(target_os = "macos") {
    &["ctrl+shift+v", "cmd+v"]
} else {
    &["ctrl+shift+v"]
};

const TERMINAL_FIND: &[&str] = if cfg!(target_os = "macos") {
    &["ctrl+shift+f", "cmd+f"]
} else {
    &["ctrl+shift+f"]
};

/// Elsewhere Alt+F4 closes the window.
const QUIT: &[&str] = if cfg!(target_os = "macos") {
    &["cmd+q"]
} else {
    &[]
};

/// History of positions: Alt+←/→, or on macOS (where Alt+arrows jump
/// words) Ctrl+- / Ctrl+Shift+-.
const NAV_BACK: &[&str] = if cfg!(target_os = "macos") {
    &["ctrl+-"]
} else {
    &["alt+left"]
};
const NAV_FORWARD: &[&str] = if cfg!(target_os = "macos") {
    &["ctrl+shift+-"]
} else {
    &["alt+right"]
};

pub static COMMANDS: &[Info] = &[
    app(
        Cmd::DebugStart,
        "debug.start",
        "Debug: avvia o continua",
        &["f5"],
    ),
    app(
        Cmd::DebugSelect,
        "debug.select",
        "Debug: scegli cosa avviare…",
        &[],
    ),
    app(Cmd::DebugStop, "debug.stop", "Debug: ferma", &["shift+f5"]),
    app(
        Cmd::DebugRestart,
        "debug.restart",
        "Debug: riavvia",
        &["mod+shift+f5"],
    ),
    app(Cmd::DebugPause, "debug.pause", "Debug: pausa", &["f6"]),
    app(
        Cmd::StepOver,
        "debug.step_over",
        "Debug: riga successiva",
        &["f10"],
    ),
    app(
        Cmd::StepInto,
        "debug.step_into",
        "Debug: entra nella funzione",
        &["f11"],
    ),
    app(
        Cmd::StepOut,
        "debug.step_out",
        "Debug: esci dalla funzione",
        &["shift+f11"],
    ),
    app(
        Cmd::DebugPanel,
        "debug.panel",
        "Debug: mostra/nascondi il pannello",
        &["mod+shift+d"],
    ),
    app(
        Cmd::ToggleBreakpoint,
        "debug.breakpoint",
        "Debug: metti/togli un breakpoint",
        &["f9"],
    ),
    app(
        Cmd::ClearBreakpoints,
        "debug.clear_breakpoints",
        "Debug: togli tutti i breakpoint",
        &[],
    ),
    app(
        Cmd::Omnibar,
        "omnibar.open",
        "Cerca ovunque",
        &["mod+shift+k"],
    ),
    app(
        Cmd::Palette,
        "palette.open",
        "Mostra tutti i comandi",
        &["mod+shift+p", "f1"],
    ),
    app(
        Cmd::QuickOpen,
        "file.quick_open",
        "Vai al file…",
        &["mod+p"],
    ),
    app(
        Cmd::GotoSymbol,
        "symbol.goto",
        "Vai al simbolo…",
        &["mod+shift+o"],
    ),
    app(Cmd::GotoLine, "line.goto", "Vai alla riga…", &["ctrl+g"]),
    app(Cmd::FileNew, "file.new", "File: nuovo file", &["mod+n"]),
    app(Cmd::FileOpen, "file.open", "File: apri file…", &["mod+o"]),
    app(
        Cmd::FolderOpen,
        "folder.open",
        "File: apri cartella…",
        &["mod+k mod+o"],
    ),
    app(Cmd::FileSave, "file.save", "File: salva", &["mod+s"]),
    app(
        Cmd::FileSaveAs,
        "file.save_as",
        "File: salva con nome…",
        &["mod+shift+s"],
    ),
    app(
        Cmd::FileToUtf8,
        "file.convert_to_utf8",
        "File: converti in UTF-8",
        &[],
    ),
    app(Cmd::TabClose, "tab.close", "Tab: chiudi", &["mod+w"]),
    app(
        Cmd::MarkdownPreview,
        "markdown.preview",
        "Markdown: anteprima a lato",
        &["mod+k mod+v"],
    ),
    app(
        Cmd::MarkdownOpenPreview,
        "markdown.open_preview",
        "Markdown: apri l'anteprima",
        &[],
    ),
    app(Cmd::GitCommit, "git.commit", "Git: commit", &[]),
    app(Cmd::GitPush, "git.push", "Git: push", &[]),
    app(Cmd::GitPull, "git.pull", "Git: pull", &[]),
    app(
        Cmd::GitFetch,
        "git.fetch",
        "Git: controlla il remoto (fetch)",
        &[],
    ),
    app(
        Cmd::GitAmend,
        "git.amend",
        "Git: correggi l'ultimo commit (amend)",
        &[],
    ),
    app(
        Cmd::GitStash,
        "git.stash",
        "Git: metti da parte le modifiche (stash)",
        &[],
    ),
    app(
        Cmd::GitUnstash,
        "git.unstash",
        "Git: modifiche messe da parte (stash): guarda, riprendi, elimina",
        &[],
    ),
    app(
        Cmd::GitStageLines,
        "git.stage_lines",
        "Git: metti in staging le righe selezionate",
        &[],
    ),
    app(
        Cmd::GitLineCommit,
        "git.line_commit",
        "Git: apri il commit di questa riga (blame)",
        &[],
    ),
    app(
        Cmd::SwitchBranch,
        "git.switch_branch",
        "Git: cambia branch",
        &[],
    ),
    app(
        Cmd::ConflictNext,
        "git.next_conflict",
        "Git: prossimo conflitto",
        &[],
    ),
    app(
        Cmd::ConflictKeepFirst,
        "git.keep_first",
        "Git: conflitto, tieni la prima versione",
        &[],
    ),
    app(
        Cmd::ConflictKeepSecond,
        "git.keep_second",
        "Git: conflitto, tieni la seconda versione",
        &[],
    ),
    app(
        Cmd::ConflictKeepBoth,
        "git.keep_both",
        "Git: conflitto, tieni entrambe le versioni",
        &[],
    ),
    app(
        Cmd::GitContinue,
        "git.continue",
        "Git: continua il merge o il rebase",
        &[],
    ),
    app(
        Cmd::GitAbort,
        "git.abort",
        "Git: interrompi il merge o il rebase",
        &[],
    ),
    app(
        Cmd::DeleteBranch,
        "git.delete_branch",
        "Git: elimina un branch locale",
        &[],
    ),
    app(
        Cmd::RenameBranch,
        "git.rename_branch",
        "Git: rinomina il branch",
        &[],
    ),
    app(
        Cmd::TabCloseAll,
        "tab.close_all",
        "Tab: chiudi tutte",
        &["mod+k mod+w"],
    ),
    app(
        Cmd::TabLeft,
        "tab.move_left",
        "Tab: sposta a sinistra",
        &["ctrl+shift+pageup"],
    ),
    app(
        Cmd::TabRight,
        "tab.move_right",
        "Tab: sposta a destra",
        &["ctrl+shift+pagedown"],
    ),
    // Ctrl also on macOS (Cmd+Tab belongs to the system).
    app(Cmd::TabNext, "tab.next", "Tab: successiva", &["ctrl+tab"]),
    app(
        Cmd::TabPrev,
        "tab.prev",
        "Tab: precedente",
        &["ctrl+shift+tab"],
    ),
    app(Cmd::Quit, "app.quit", "Esci", QUIT),
    app(Cmd::OpenLog, "log.open", "Apri log", &[]),
    app(Cmd::OpenLspLog, "log.open_lsp", "Apri log LSP", &[]),
    app(
        Cmd::InstallServer,
        "lsp.install",
        "LSP: installa il server del linguaggio",
        &[],
    ),
    app(
        Cmd::RestartServer,
        "lsp.restart",
        "LSP: riavvia i server del file",
        &[],
    ),
    app(
        Cmd::InstallShellCommand,
        "shell.install_command",
        "Shell: installa il comando krustycode",
        &[],
    ),
    app(
        Cmd::Settings,
        "settings.open",
        "Preferenze: impostazioni",
        &["mod+,"],
    ),
    app(Cmd::Welcome, "help.welcome", "Aiuto: benvenuto", &[]),
    app(
        Cmd::ReportIssue,
        "help.report_issue",
        "Aiuto: segnala un problema…",
        &[],
    ),
    app(
        Cmd::CheckUpdates,
        "help.check_updates",
        "Aiuto: controlla gli aggiornamenti",
        &[],
    ),
    app(
        Cmd::SettingsFile,
        "settings.open_file",
        "Preferenze: apri il file delle impostazioni",
        &[],
    ),
    app(
        Cmd::ProjectSettings,
        "settings.open_project",
        "Preferenze: apri il file delle impostazioni del progetto",
        &[],
    ),
    app(
        Cmd::ThemeSelect,
        "theme.select",
        "Preferenze: tema…",
        &["mod+k mod+t"],
    ),
    app(
        Cmd::ToggleSidebar,
        "view.toggle_sidebar",
        "Vista: mostra/nascondi la barra laterale",
        &["mod+b"],
    ),
    app(
        Cmd::ToggleInlayHints,
        "view.inlay_hints",
        "Vista: mostra/nascondi i suggerimenti nel codice",
        &[],
    ),
    app(
        Cmd::ToggleFrameTimes,
        "view.frame_times",
        "Vista: mostra/nascondi i tempi di disegno",
        &[],
    ),
    app(
        Cmd::ShowExplorer,
        "view.explorer",
        "Vista: esplora file",
        &["mod+shift+e"],
    ),
    app(
        Cmd::ProjectSearch,
        "search.project",
        "Cerca nel progetto",
        &["mod+shift+f"],
    ),
    app(
        Cmd::NextResult,
        "search.next_result",
        "Cerca nel progetto: risultato successivo",
        &["f4"],
    ),
    app(
        Cmd::PrevResult,
        "search.previous_result",
        "Cerca nel progetto: risultato precedente",
        &["shift+f4"],
    ),
    app(
        Cmd::ShowChanges,
        "view.git",
        "Vista: modifiche di git",
        &["mod+shift+g"],
    ),
    app(
        Cmd::SplitRight,
        "pane.split_right",
        "Vista: dividi a destra",
        &["mod+\\"],
    ),
    app(
        Cmd::SplitDown,
        "pane.split_down",
        "Vista: dividi in basso",
        &["mod+k mod+\\"],
    ),
    app(
        Cmd::ToggleSplit,
        "pane.toggle_split",
        "Vista: dividi o unisci i pannelli",
        &[],
    ),
    app(
        Cmd::FocusPane1,
        "pane.focus_1",
        "Vista: vai al primo pannello",
        &["mod+1"],
    ),
    app(
        Cmd::FocusPane2,
        "pane.focus_2",
        "Vista: vai al secondo pannello",
        &["mod+2"],
    ),
    app(
        Cmd::FocusPane3,
        "pane.focus_3",
        "Vista: vai al terzo pannello",
        &["mod+3"],
    ),
    // Many layouts (the Italian one) have no key for the backtick.
    app(
        Cmd::ToggleTerminal,
        "terminal.toggle",
        "Terminale: mostra/nascondi",
        &["ctrl+`", "mod+j"],
    ),
    app(
        Cmd::NewTerminal,
        "terminal.new",
        "Terminale: nuovo",
        &["ctrl+shift+`"],
    ),
    terminal(
        Cmd::TerminalCopy,
        "terminal.copy",
        "Terminale: copia",
        TERMINAL_COPY,
    ),
    terminal(
        Cmd::TerminalPaste,
        "terminal.paste",
        "Terminale: incolla",
        TERMINAL_PASTE,
    ),
    terminal(
        Cmd::TerminalFind,
        "terminal.find",
        "Terminale: cerca",
        TERMINAL_FIND,
    ),
    app(Cmd::Find, "find", "Cerca", &["mod+f"]),
    app(Cmd::FindReplace, "find.replace", "Sostituisci", &["mod+h"]),
    app(
        Cmd::Definition,
        "lsp.definition",
        "Vai alla definizione",
        &["f12"],
    ),
    app(
        Cmd::References,
        "lsp.references",
        "Trova i riferimenti",
        &["shift+f12"],
    ),
    app(Cmd::Rename, "lsp.rename", "Rinomina simbolo", &["f2"]),
    app(
        Cmd::CodeAction,
        "lsp.code_action",
        "Correzioni e refactoring",
        &["mod+."],
    ),
    app(
        Cmd::Hover,
        "lsp.hover",
        "Mostra informazioni sul simbolo",
        &["mod+k mod+i"],
    ),
    // Ctrl also on macOS, as in VS Code.
    app(
        Cmd::Complete,
        "lsp.complete",
        "Suggerimenti",
        &["ctrl+space"],
    ),
    app(
        Cmd::SignatureHelp,
        "lsp.signature_help",
        "Suggerimenti sui parametri",
        &["ctrl+shift+space"],
    ),
    app(
        Cmd::Format,
        "lsp.format",
        "Formatta documento",
        &["shift+alt+f"],
    ),
    app(
        Cmd::FormatSelection,
        "lsp.format_selection",
        "Formatta la selezione",
        &["mod+k mod+f"],
    ),
    app(
        Cmd::Problems,
        "view.problems",
        "Vista: problemi",
        &["mod+shift+m"],
    ),
    app(
        Cmd::NextDiagnostic,
        "diagnostic.next",
        "Problema successivo",
        &["f8"],
    ),
    app(
        Cmd::PrevDiagnostic,
        "diagnostic.prev",
        "Problema precedente",
        &["shift+f8"],
    ),
    app(Cmd::NavBack, "nav.back", "Indietro", NAV_BACK),
    app(Cmd::NavForward, "nav.forward", "Avanti", NAV_FORWARD),
    editor(Cmd::Undo, "edit.undo", "Annulla", &["mod+z"]),
    editor(Cmd::Redo, "edit.redo", "Ripeti", &["mod+shift+z", "mod+y"]),
    editor(Cmd::Copy, "edit.copy", "Copia", &["mod+c"]),
    editor(Cmd::Cut, "edit.cut", "Taglia", &["mod+x"]),
    editor(Cmd::Paste, "edit.paste", "Incolla", &["mod+v"]),
    editor(
        Cmd::SelectNextOccurrence,
        "edit.select_next_occurrence",
        "Aggiungi la prossima occorrenza alla selezione",
        &["mod+d"],
    ),
    editor(
        Cmd::SelectAllOccurrences,
        "edit.select_all_occurrences",
        "Seleziona tutte le occorrenze",
        &["mod+shift+l"],
    ),
    editor(
        Cmd::SelectAll,
        "edit.select_all",
        "Seleziona tutto",
        &["mod+a"],
    ),
    editor(
        Cmd::IndentLines,
        "edit.indent",
        "Aumenta il rientro delle righe",
        &["mod+]"],
    ),
    editor(
        Cmd::OutdentLines,
        "edit.outdent",
        "Riduci il rientro delle righe",
        &["mod+["],
    ),
    // On the Italian layout `/` is Shift+7.
    editor(
        Cmd::ToggleComment,
        "edit.toggle_comment",
        "Commenta o decommenta le righe",
        &["mod+/", "mod+shift+7"],
    ),
    editor(
        Cmd::AddComment,
        "edit.add_comment",
        "Commenta le righe",
        &["mod+k mod+c"],
    ),
    editor(
        Cmd::RemoveComment,
        "edit.remove_comment",
        "Decommenta le righe",
        &["mod+k mod+u"],
    ),
    editor(
        Cmd::MoveLinesUp,
        "edit.move_lines_up",
        "Sposta le righe in alto",
        &["alt+up"],
    ),
    editor(
        Cmd::MoveLinesDown,
        "edit.move_lines_down",
        "Sposta le righe in basso",
        &["alt+down"],
    ),
    editor(
        Cmd::DuplicateLinesUp,
        "edit.duplicate_lines_up",
        "Duplica le righe in alto",
        &["shift+alt+up"],
    ),
    editor(
        Cmd::DuplicateLinesDown,
        "edit.duplicate_lines_down",
        "Duplica le righe in basso",
        &["shift+alt+down"],
    ),
    editor(
        Cmd::DeleteLines,
        "edit.delete_lines",
        "Elimina le righe",
        &[],
    ),
    editor(
        Cmd::Fold,
        "edit.fold",
        "Comprimi il blocco",
        &["mod+shift+["],
    ),
    editor(
        Cmd::Unfold,
        "edit.unfold",
        "Espandi il blocco",
        &["mod+shift+]"],
    ),
    // The brackets are awkward on many layouts.
    editor(
        Cmd::ToggleFold,
        "edit.toggle_fold",
        "Comprimi o espandi il blocco",
        &["mod+k mod+l"],
    ),
    editor(
        Cmd::FoldAll,
        "edit.fold_all",
        "Comprimi tutti i blocchi",
        &["mod+k mod+0"],
    ),
    editor(
        Cmd::UnfoldAll,
        "edit.unfold_all",
        "Espandi tutti i blocchi",
        &["mod+k mod+j"],
    ),
    editor(
        Cmd::CursorAbove,
        "edit.cursor_above",
        "Aggiungi un cursore sopra",
        &["mod+alt+up"],
    ),
    editor(
        Cmd::CursorBelow,
        "edit.cursor_below",
        "Aggiungi un cursore sotto",
        &["mod+alt+down"],
    ),
];

pub fn info(cmd: Cmd) -> &'static Info {
    // Every command has its entry in the table.
    COMMANDS
        .iter()
        .find(|i| i.cmd == cmd)
        .unwrap_or(&COMMANDS[0])
}

pub fn by_id(id: &str) -> Option<&'static Info> {
    COMMANDS.iter().find(|i| i.id == id)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use editor_config::keys::Binding;

    use super::*;

    #[test]
    fn ids_are_unique_and_keys_parse() {
        let mut ids = HashSet::new();
        let mut cmds = HashSet::new();
        for info in COMMANDS {
            assert!(ids.insert(info.id), "id doppio {}", info.id);
            assert!(cmds.insert(info.cmd), "comando doppio {:?}", info.cmd);
            for key in info.keys {
                Binding::parse(key).unwrap();
            }
        }
        assert_eq!(info(Cmd::CursorBelow).id, "edit.cursor_below");
        assert_eq!(by_id("file.save").map(|i| i.cmd), Some(Cmd::FileSave));
    }
}
