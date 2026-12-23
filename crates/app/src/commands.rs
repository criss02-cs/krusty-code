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
    label: &'static str,
    pub scope: Scope,
    /// Default shortcuts, as in the configuration (`mod` = Ctrl, Cmd on macOS).
    pub keys: &'static [&'static str],
}

impl Info {
    pub fn label(&self) -> &'static str {
        editor_i18n::text(self.label)
    }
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
        n!("Debug: Start or Continue"),
        &["f5"],
    ),
    app(
        Cmd::DebugSelect,
        "debug.select",
        n!("Debug: Choose What to Start…"),
        &[],
    ),
    app(
        Cmd::DebugStop,
        "debug.stop",
        n!("Debug: Stop"),
        &["shift+f5"],
    ),
    app(
        Cmd::DebugRestart,
        "debug.restart",
        n!("Debug: Restart"),
        &["mod+shift+f5"],
    ),
    app(Cmd::DebugPause, "debug.pause", n!("Debug: Pause"), &["f6"]),
    app(
        Cmd::StepOver,
        "debug.step_over",
        n!("Debug: Step Over"),
        &["f10"],
    ),
    app(
        Cmd::StepInto,
        "debug.step_into",
        n!("Debug: Step Into"),
        &["f11"],
    ),
    app(
        Cmd::StepOut,
        "debug.step_out",
        n!("Debug: Step Out"),
        &["shift+f11"],
    ),
    app(
        Cmd::DebugPanel,
        "debug.panel",
        n!("Debug: Toggle Panel"),
        &["mod+shift+d"],
    ),
    app(
        Cmd::ToggleBreakpoint,
        "debug.breakpoint",
        n!("Debug: Toggle Breakpoint"),
        &["f9"],
    ),
    app(
        Cmd::ClearBreakpoints,
        "debug.clear_breakpoints",
        n!("Debug: Remove All Breakpoints"),
        &[],
    ),
    app(
        Cmd::Omnibar,
        "omnibar.open",
        n!("Search Everywhere"),
        &["mod+shift+k"],
    ),
    app(
        Cmd::Palette,
        "palette.open",
        n!("Show All Commands"),
        &["mod+shift+p", "f1"],
    ),
    app(
        Cmd::QuickOpen,
        "file.quick_open",
        n!("Go to File…"),
        &["mod+p"],
    ),
    app(
        Cmd::GotoSymbol,
        "symbol.goto",
        n!("Go to Symbol…"),
        &["mod+shift+o"],
    ),
    app(Cmd::GotoLine, "line.goto", n!("Go to Line…"), &["ctrl+g"]),
    app(Cmd::FileNew, "file.new", n!("File: New File"), &["mod+n"]),
    app(
        Cmd::FileOpen,
        "file.open",
        n!("File: Open File…"),
        &["mod+o"],
    ),
    app(
        Cmd::FolderOpen,
        "folder.open",
        n!("File: Open Folder…"),
        &["mod+k mod+o"],
    ),
    app(Cmd::FileSave, "file.save", n!("File: Save"), &["mod+s"]),
    app(
        Cmd::FileSaveAs,
        "file.save_as",
        n!("File: Save As…"),
        &["mod+shift+s"],
    ),
    app(
        Cmd::FileToUtf8,
        "file.convert_to_utf8",
        n!("File: Convert to UTF-8"),
        &[],
    ),
    app(Cmd::TabClose, "tab.close", n!("Tab: Close"), &["mod+w"]),
    app(
        Cmd::MarkdownPreview,
        "markdown.preview",
        n!("Markdown: Preview to the Side"),
        &["mod+k mod+v"],
    ),
    app(
        Cmd::MarkdownOpenPreview,
        "markdown.open_preview",
        n!("Markdown: Open Preview"),
        &[],
    ),
    app(Cmd::GitCommit, "git.commit", n!("Git: Commit"), &[]),
    app(Cmd::GitPush, "git.push", n!("Git: Push"), &[]),
    app(Cmd::GitPull, "git.pull", n!("Git: Pull"), &[]),
    app(
        Cmd::GitFetch,
        "git.fetch",
        n!("Git: Fetch from the Remote"),
        &[],
    ),
    app(
        Cmd::GitAmend,
        "git.amend",
        n!("Git: Amend Last Commit"),
        &[],
    ),
    app(Cmd::GitStash, "git.stash", n!("Git: Stash Changes"), &[]),
    app(
        Cmd::GitUnstash,
        "git.unstash",
        n!("Git: Stashes: View, Restore, Delete"),
        &[],
    ),
    app(
        Cmd::GitStageLines,
        "git.stage_lines",
        n!("Git: Stage Selected Lines"),
        &[],
    ),
    app(
        Cmd::GitLineCommit,
        "git.line_commit",
        n!("Git: Open the Commit of This Line (Blame)"),
        &[],
    ),
    app(
        Cmd::SwitchBranch,
        "git.switch_branch",
        n!("Git: Switch Branch"),
        &[],
    ),
    app(
        Cmd::ConflictNext,
        "git.next_conflict",
        n!("Git: Next Conflict"),
        &[],
    ),
    app(
        Cmd::ConflictKeepFirst,
        "git.keep_first",
        n!("Git: Conflict: Keep First Version"),
        &[],
    ),
    app(
        Cmd::ConflictKeepSecond,
        "git.keep_second",
        n!("Git: Conflict: Keep Second Version"),
        &[],
    ),
    app(
        Cmd::ConflictKeepBoth,
        "git.keep_both",
        n!("Git: Conflict: Keep Both Versions"),
        &[],
    ),
    app(
        Cmd::GitContinue,
        "git.continue",
        n!("Git: Continue Merge or Rebase"),
        &[],
    ),
    app(
        Cmd::GitAbort,
        "git.abort",
        n!("Git: Abort Merge or Rebase"),
        &[],
    ),
    app(
        Cmd::DeleteBranch,
        "git.delete_branch",
        n!("Git: Delete a Local Branch"),
        &[],
    ),
    app(
        Cmd::RenameBranch,
        "git.rename_branch",
        n!("Git: Rename Branch"),
        &[],
    ),
    app(
        Cmd::TabCloseAll,
        "tab.close_all",
        n!("Tab: Close All"),
        &["mod+k mod+w"],
    ),
    app(
        Cmd::TabLeft,
        "tab.move_left",
        n!("Tab: Move Left"),
        &["ctrl+shift+pageup"],
    ),
    app(
        Cmd::TabRight,
        "tab.move_right",
        n!("Tab: Move Right"),
        &["ctrl+shift+pagedown"],
    ),
    // Ctrl also on macOS (Cmd+Tab belongs to the system).
    app(Cmd::TabNext, "tab.next", n!("Tab: Next"), &["ctrl+tab"]),
    app(
        Cmd::TabPrev,
        "tab.prev",
        n!("Tab: Previous"),
        &["ctrl+shift+tab"],
    ),
    app(Cmd::Quit, "app.quit", n!("Quit"), QUIT),
    app(Cmd::OpenLog, "log.open", n!("Open Log"), &[]),
    app(Cmd::OpenLspLog, "log.open_lsp", n!("Open LSP Log"), &[]),
    app(
        Cmd::InstallServer,
        "lsp.install",
        n!("LSP: Install the Language Server"),
        &[],
    ),
    app(
        Cmd::RestartServer,
        "lsp.restart",
        n!("LSP: Restart the Servers of This File"),
        &[],
    ),
    app(
        Cmd::InstallShellCommand,
        "shell.install_command",
        n!("Shell: Install the krustycode Command"),
        &[],
    ),
    app(
        Cmd::Settings,
        "settings.open",
        n!("Preferences: Settings"),
        &["mod+,"],
    ),
    app(Cmd::Welcome, "help.welcome", n!("Help: Welcome"), &[]),
    app(
        Cmd::ReportIssue,
        "help.report_issue",
        n!("Help: Report a Problem…"),
        &[],
    ),
    app(
        Cmd::CheckUpdates,
        "help.check_updates",
        n!("Help: Check for Updates"),
        &[],
    ),
    app(
        Cmd::SettingsFile,
        "settings.open_file",
        n!("Preferences: Open Settings File"),
        &[],
    ),
    app(
        Cmd::ProjectSettings,
        "settings.open_project",
        n!("Preferences: Open Project Settings File"),
        &[],
    ),
    app(
        Cmd::ThemeSelect,
        "theme.select",
        n!("Preferences: Theme…"),
        &["mod+k mod+t"],
    ),
    app(
        Cmd::ToggleSidebar,
        "view.toggle_sidebar",
        n!("View: Toggle Sidebar"),
        &["mod+b"],
    ),
    app(
        Cmd::ToggleInlayHints,
        "view.inlay_hints",
        n!("View: Toggle Inlay Hints"),
        &[],
    ),
    app(
        Cmd::ToggleFrameTimes,
        "view.frame_times",
        n!("View: Toggle Frame Times"),
        &[],
    ),
    app(
        Cmd::ShowExplorer,
        "view.explorer",
        n!("View: File Explorer"),
        &["mod+shift+e"],
    ),
    app(
        Cmd::ProjectSearch,
        "search.project",
        n!("Search in Project"),
        &["mod+shift+f"],
    ),
    app(
        Cmd::NextResult,
        "search.next_result",
        n!("Search in Project: Next Result"),
        &["f4"],
    ),
    app(
        Cmd::PrevResult,
        "search.previous_result",
        n!("Search in Project: Previous Result"),
        &["shift+f4"],
    ),
    app(
        Cmd::ShowChanges,
        "view.git",
        n!("View: Git Changes"),
        &["mod+shift+g"],
    ),
    app(
        Cmd::SplitRight,
        "pane.split_right",
        n!("View: Split Right"),
        &["mod+\\"],
    ),
    app(
        Cmd::SplitDown,
        "pane.split_down",
        n!("View: Split Down"),
        &["mod+k mod+\\"],
    ),
    app(
        Cmd::ToggleSplit,
        "pane.toggle_split",
        n!("View: Split or Join Panes"),
        &[],
    ),
    app(
        Cmd::FocusPane1,
        "pane.focus_1",
        n!("View: Focus First Pane"),
        &["mod+1"],
    ),
    app(
        Cmd::FocusPane2,
        "pane.focus_2",
        n!("View: Focus Second Pane"),
        &["mod+2"],
    ),
    app(
        Cmd::FocusPane3,
        "pane.focus_3",
        n!("View: Focus Third Pane"),
        &["mod+3"],
    ),
    // Many layouts (the Italian one) have no key for the backtick.
    app(
        Cmd::ToggleTerminal,
        "terminal.toggle",
        n!("Terminal: Toggle"),
        &["ctrl+`", "mod+j"],
    ),
    app(
        Cmd::NewTerminal,
        "terminal.new",
        n!("Terminal: New"),
        &["ctrl+shift+`"],
    ),
    terminal(
        Cmd::TerminalCopy,
        "terminal.copy",
        n!("Terminal: Copy"),
        TERMINAL_COPY,
    ),
    terminal(
        Cmd::TerminalPaste,
        "terminal.paste",
        n!("Terminal: Paste"),
        TERMINAL_PASTE,
    ),
    terminal(
        Cmd::TerminalFind,
        "terminal.find",
        n!("Terminal: Find"),
        TERMINAL_FIND,
    ),
    app(Cmd::Find, "find", n!("Find"), &["mod+f"]),
    app(Cmd::FindReplace, "find.replace", n!("Replace"), &["mod+h"]),
    app(
        Cmd::Definition,
        "lsp.definition",
        n!("Go to Definition"),
        &["f12"],
    ),
    app(
        Cmd::References,
        "lsp.references",
        n!("Find References"),
        &["shift+f12"],
    ),
    app(Cmd::Rename, "lsp.rename", n!("Rename Symbol"), &["f2"]),
    app(
        Cmd::CodeAction,
        "lsp.code_action",
        n!("Fixes and Refactorings"),
        &["mod+."],
    ),
    app(
        Cmd::Hover,
        "lsp.hover",
        n!("Show Symbol Information"),
        &["mod+k mod+i"],
    ),
    // Ctrl also on macOS, as in VS Code.
    app(
        Cmd::Complete,
        "lsp.complete",
        n!("Suggestions"),
        &["ctrl+space"],
    ),
    app(
        Cmd::SignatureHelp,
        "lsp.signature_help",
        n!("Parameter Hints"),
        &["ctrl+shift+space"],
    ),
    app(
        Cmd::Format,
        "lsp.format",
        n!("Format Document"),
        &["shift+alt+f"],
    ),
    app(
        Cmd::FormatSelection,
        "lsp.format_selection",
        n!("Format Selection"),
        &["mod+k mod+f"],
    ),
    app(
        Cmd::Problems,
        "view.problems",
        n!("View: Problems"),
        &["mod+shift+m"],
    ),
    app(
        Cmd::NextDiagnostic,
        "diagnostic.next",
        n!("Next Problem"),
        &["f8"],
    ),
    app(
        Cmd::PrevDiagnostic,
        "diagnostic.prev",
        n!("Previous Problem"),
        &["shift+f8"],
    ),
    app(Cmd::NavBack, "nav.back", n!("Back"), NAV_BACK),
    app(Cmd::NavForward, "nav.forward", n!("Forward"), NAV_FORWARD),
    editor(Cmd::Undo, "edit.undo", n!("Undo"), &["mod+z"]),
    editor(
        Cmd::Redo,
        "edit.redo",
        n!("Redo"),
        &["mod+shift+z", "mod+y"],
    ),
    editor(Cmd::Copy, "edit.copy", n!("Copy"), &["mod+c"]),
    editor(Cmd::Cut, "edit.cut", n!("Cut"), &["mod+x"]),
    editor(Cmd::Paste, "edit.paste", n!("Paste"), &["mod+v"]),
    editor(
        Cmd::SelectNextOccurrence,
        "edit.select_next_occurrence",
        n!("Add Next Occurrence to Selection"),
        &["mod+d"],
    ),
    editor(
        Cmd::SelectAllOccurrences,
        "edit.select_all_occurrences",
        n!("Select All Occurrences"),
        &["mod+shift+l"],
    ),
    editor(
        Cmd::SelectAll,
        "edit.select_all",
        n!("Select All"),
        &["mod+a"],
    ),
    editor(
        Cmd::IndentLines,
        "edit.indent",
        n!("Indent Lines"),
        &["mod+]"],
    ),
    editor(
        Cmd::OutdentLines,
        "edit.outdent",
        n!("Outdent Lines"),
        &["mod+["],
    ),
    // On the Italian layout `/` is Shift+7.
    editor(
        Cmd::ToggleComment,
        "edit.toggle_comment",
        n!("Toggle Line Comment"),
        &["mod+/", "mod+shift+7"],
    ),
    editor(
        Cmd::AddComment,
        "edit.add_comment",
        n!("Comment Lines"),
        &["mod+k mod+c"],
    ),
    editor(
        Cmd::RemoveComment,
        "edit.remove_comment",
        n!("Uncomment Lines"),
        &["mod+k mod+u"],
    ),
    editor(
        Cmd::MoveLinesUp,
        "edit.move_lines_up",
        n!("Move Lines Up"),
        &["alt+up"],
    ),
    editor(
        Cmd::MoveLinesDown,
        "edit.move_lines_down",
        n!("Move Lines Down"),
        &["alt+down"],
    ),
    editor(
        Cmd::DuplicateLinesUp,
        "edit.duplicate_lines_up",
        n!("Duplicate Lines Up"),
        &["shift+alt+up"],
    ),
    editor(
        Cmd::DuplicateLinesDown,
        "edit.duplicate_lines_down",
        n!("Duplicate Lines Down"),
        &["shift+alt+down"],
    ),
    editor(
        Cmd::DeleteLines,
        "edit.delete_lines",
        n!("Delete Lines"),
        &[],
    ),
    editor(Cmd::Fold, "edit.fold", n!("Fold Block"), &["mod+shift+["]),
    editor(
        Cmd::Unfold,
        "edit.unfold",
        n!("Unfold Block"),
        &["mod+shift+]"],
    ),
    // The brackets are awkward on many layouts.
    editor(
        Cmd::ToggleFold,
        "edit.toggle_fold",
        n!("Toggle Fold"),
        &["mod+k mod+l"],
    ),
    editor(
        Cmd::FoldAll,
        "edit.fold_all",
        n!("Fold All Blocks"),
        &["mod+k mod+0"],
    ),
    editor(
        Cmd::UnfoldAll,
        "edit.unfold_all",
        n!("Unfold All Blocks"),
        &["mod+k mod+j"],
    ),
    editor(
        Cmd::CursorAbove,
        "edit.cursor_above",
        n!("Add Cursor Above"),
        &["mod+alt+up"],
    ),
    editor(
        Cmd::CursorBelow,
        "edit.cursor_below",
        n!("Add Cursor Below"),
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
