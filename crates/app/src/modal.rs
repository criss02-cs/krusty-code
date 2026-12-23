//! Finestre modali disegnate dall'app (conferma di chiusura, errori), con lo
//! stesso tema dell'editor. I dialoghi di file restano quelli di sistema.

use editor_core::DocId;
use iced::widget::{column, container, opaque, row, space, text};
use iced::{Element, Length};

use crate::theme::{AppTheme, color};
use crate::ui::{self, GRID, Kind};

/// A question or a report waiting for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Modal {
    /// "Save changes to `name`?" before closing document `id`.
    ConfirmClose {
        id: DocId,
        name: String,
        /// The file is no longer on disk: this is the only copy.
        deleted: bool,
    },
    Error {
        title: String,
        details: String,
    },
    /// "Move `name` to the trash?" (from the file tree).
    ConfirmDelete {
        paths: Vec<std::path::PathBuf>,
        name: String,
    },
    /// "Discard the changes to `name`?" (the GIT view); a file git does not
    /// track goes to the trash.
    ConfirmDiscard {
        path: std::path::PathBuf,
        name: String,
        untracked: bool,
    },
    /// Another branch, with documents not saved.
    SwitchUnsaved {
        to: editor_git::Switch,
        count: usize,
    },
    /// Git refused, in its words: the changes can be put aside first.
    SwitchBlocked {
        to: editor_git::Switch,
        details: String,
    },
    /// Git refused to delete this branch, in its words: it may have commits
    /// of its own.
    ForceDeleteBranch {
        name: String,
        details: String,
    },
    /// "Go back to before the merge?"
    ConfirmAbort {
        operation: editor_git::Operation,
    },
    /// "Delete these changes put aside?"
    ConfirmDropStash {
        stash: editor_git::Stash,
    },
    /// The file changed on disk and here: "Reload" (undoable) or "Keep mine".
    DiskConflict {
        id: editor_core::DocId,
        name: String,
        hash: u64,
    },
    /// Saving would overwrite what another program wrote; with `closing`,
    /// the save was the answer to a close.
    SaveConflict {
        id: DocId,
        name: String,
        hash: u64,
        closing: bool,
    },
    /// "Replace N matches in M files?" (project search).
    ConfirmReplace {
        count: usize,
        files: usize,
        replacement: String,
    },
    /// "Install the language server `name`?", with the command line that
    /// will run.
    ConfirmInstall {
        name: String,
        /// The server's program (`ServerConfig::command`).
        command: String,
        line: String,
    },
    /// The editor crashed: "Restore the last session?", with the number of
    /// its unsaved documents.
    Restore {
        unsaved: usize,
        report: Option<std::path::PathBuf>,
        /// "Segnala…" was pressed: whether the report is in the clipboard.
        copied: Option<bool>,
    },
    /// Closing would stop the programs of these terminals.
    TerminalsRunning {
        names: Vec<String>,
        closing: crate::terminal::Closing,
    },
    /// A new version of the editor.
    Update {
        found: editor_update::Found,
    },
    /// A report with only OK (e.g. the files a rename changed).
    Info {
        title: String,
        details: String,
    },
}

/// What the user chose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Save,
    Discard,
    /// The report of a crash: the modal stays open.
    Report,
    /// Cancel, or OK for an error: closes the modal and nothing else.
    Dismiss,
}

impl Modal {
    /// Enter: the highlighted button.
    pub fn default_choice(&self) -> Choice {
        match self {
            Self::ConfirmClose { .. }
            | Self::ConfirmDelete { .. }
            | Self::ConfirmDiscard { .. }
            | Self::SwitchUnsaved { .. }
            | Self::SwitchBlocked { .. }
            | Self::ForceDeleteBranch { .. }
            | Self::ConfirmDropStash { .. }
            | Self::ConfirmAbort { .. }
            | Self::DiskConflict { .. }
            | Self::Restore { .. }
            | Self::Update { .. }
            | Self::ConfirmReplace { .. }
            | Self::TerminalsRunning { .. }
            | Self::ConfirmInstall { .. } => Choice::Save,
            // Reloading can be undone, overwriting cannot.
            Self::SaveConflict { .. } => Choice::Discard,
            Self::Error { .. } | Self::Info { .. } => Choice::Dismiss,
        }
    }

    pub fn view(&self, theme: &AppTheme) -> Element<'_, Choice> {
        let action = |label, choice, kind| ui::action(label, kind, theme).on_press(choice);
        let (title, details, buttons): (&str, String, Element<'_, Choice>) = match self {
            Self::ConfirmClose { name, deleted, .. } => (
                if *deleted {
                    t!("File deleted")
                } else {
                    t!("Unsaved changes")
                },
                if *deleted {
                    tf!("{name} is no longer on disk. Save it again before closing?", name)
                } else {
                    tf!("Save the changes to {name} before closing?", name)
                },
                row![
                    action(t!("Don't Save"), Choice::Discard, Kind::Secondary),
                    space::horizontal(),
                    action(t!("Cancel"), Choice::Dismiss, Kind::Secondary),
                    action(t!("Save"), Choice::Save, Kind::Primary),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::DiskConflict { name, .. } => (
                t!("File changed on disk"),
                tf!("{name} was changed by another program and has unsaved changes here. Reload it from disk? (Reloading can be undone with Ctrl+Z.)", name),
                row![
                    space::horizontal(),
                    action(t!("Keep Mine"), Choice::Dismiss, Kind::Secondary),
                    action(t!("Reload"), Choice::Save, Kind::Primary),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::SaveConflict { name, .. } => (
                t!("File changed on disk"),
                tf!("{name} was changed by another program: saving loses those changes. Reload takes the text on disk (it can be undone).", name),
                row![
                    action(t!("Overwrite"), Choice::Save, Kind::Danger),
                    space::horizontal(),
                    action(t!("Cancel"), Choice::Dismiss, Kind::Secondary),
                    action(t!("Reload"), Choice::Discard, Kind::Primary),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::ConfirmReplace {
                count,
                files,
                replacement,
            } => (
                t!("Replace in files"),
                tf!("Replace {count} occurrences in {files} files with “{replacement}”? Files that are not open are opened in the background; nothing is saved.", count, files, replacement),
                row![
                    space::horizontal(),
                    action(t!("Cancel"), Choice::Dismiss, Kind::Secondary),
                    action(t!("Replace"), Choice::Save, Kind::Primary),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::ConfirmInstall { name, line, .. } => (
                t!("Install the server"),
                tf!("Completion, errors and definitions need {name} and what it uses. Krusty Code will run:\n\n{line}\n\nIt needs the network and may take a few minutes.", name, line),
                row![
                    space::horizontal(),
                    action(t!("Cancel"), Choice::Dismiss, Kind::Secondary),
                    action(t!("Install"), Choice::Save, Kind::Primary),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::Restore {
                unsaved,
                report,
                copied,
            } => (
                t!("Krusty Code did not close properly"),
                {
                    let mut text = match unsaved {
                        0 => t!("Reopen the previous session?").to_owned(),
                        1 => t!("Reopen the previous session, with one unsaved document?")
                            .to_owned(),
                        n => {
                            tf!("Reopen the previous session, with {n} unsaved documents?", n)
                        }
                    };
                    if let Some(report) = report {
                        text += &tf!(" The error report is in {path}", path = report.display());
                    }
                    match copied {
                        Some(true) => {
                            text += t!("\n\nThe report is on the clipboard, without the log and your folder: paste it into the form opened in the browser, and read it again before sending it.");
                        }
                        Some(false) => {
                            text += t!("\n\nThe report could not be copied: you can take it from that file.");
                        }
                        None => {}
                    }
                    text
                },
                row![
                    action(t!("Set It Aside"), Choice::Discard, Kind::Secondary),
                    report
                        .is_some()
                        .then(|| action(t!("Report…"), Choice::Report, Kind::Secondary)),
                    space::horizontal(),
                    action(t!("Reopen"), Choice::Save, Kind::Primary),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::TerminalsRunning { names, .. } => (
                t!("Program running"),
                match names.as_slice() {
                    [name] => {
                        tf!("A program is running in the terminal “{name}”. Stop it?", name)
                    }
                    _ => tf!("Programs are running in {n} terminals: {names}. Stop them?", n = names.len(), names = names.join(", ")),
                },
                row![
                    space::horizontal(),
                    action(t!("Cancel"), Choice::Dismiss, Kind::Secondary),
                    action(t!("Stop and Close"), Choice::Save, Kind::Danger),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::ConfirmDelete { name, .. } => (
                t!("Delete"),
                tf!("Move {name} to the trash?", name),
                row![
                    space::horizontal(),
                    action(t!("Cancel"), Choice::Dismiss, Kind::Secondary),
                    action(t!("Move to Trash"), Choice::Save, Kind::Danger),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::ConfirmDiscard {
                name, untracked, ..
            } => (
                t!("Discard Changes"),
                if *untracked {
                    tf!("{name} is not in git: move it to the trash?", name)
                } else {
                    tf!("Take {name} back to the last commit? Its changes, staged ones included, will be lost.", name)
                },
                row![
                    space::horizontal(),
                    action(t!("Cancel"), Choice::Dismiss, Kind::Secondary),
                    action(
                        if *untracked {
                            t!("Move to Trash")
                        } else {
                            t!("Discard Changes")
                        },
                        Choice::Save,
                        Kind::Danger,
                    ),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::SwitchUnsaved { count, .. } => (
                t!("Unsaved changes"),
                match count {
                    1 => t!("A document of this folder has unsaved changes. If the file is different in the other branch, it will be in conflict.")
                        .to_owned(),
                    n => tf!("{n} documents of this folder have unsaved changes. If the files are different in the other branch, they will be in conflict.", n),
                },
                row![
                    action(t!("Switch Without Saving"), Choice::Discard, Kind::Secondary),
                    space::horizontal(),
                    action(t!("Cancel"), Choice::Dismiss, Kind::Secondary),
                    action(t!("Save and Switch"), Choice::Save, Kind::Primary),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::SwitchBlocked { details, .. } => (
                t!("Cannot switch branch"),
                tf!("{details}\n\nYou can stash all the changes, switch branch, and restore them when you need them.", details),
                row![
                    space::horizontal(),
                    action(t!("Cancel"), Choice::Dismiss, Kind::Secondary),
                    action(t!("Stash and Switch"), Choice::Save, Kind::Primary),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::ForceDeleteBranch { name, details } => (
                t!("Branch not deleted"),
                tf!("{details}\n\nIf you delete “{name}” anyway, the commits that only it has will no longer be visible.", details, name),
                row![
                    space::horizontal(),
                    action(t!("Cancel"), Choice::Dismiss, Kind::Secondary),
                    action(t!("Delete Anyway"), Choice::Save, Kind::Danger),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::ConfirmAbort { operation } => (
                t!("Go Back"),
                tf!("Abort the {name}? The files go back to how they were before it started, and conflicts already resolved are lost.", name = operation.name()),
                row![
                    space::horizontal(),
                    action(t!("Cancel"), Choice::Dismiss, Kind::Secondary),
                    action(t!("Abort"), Choice::Save, Kind::Danger),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::ConfirmDropStash { stash } => (
                t!("Delete the stashed changes"),
                tf!("Delete “{name}”, of {date}, without restoring it? This cannot be undone.", name = stash.message, date = stash.date),
                row![
                    space::horizontal(),
                    action(t!("Cancel"), Choice::Dismiss, Kind::Secondary),
                    action(t!("Delete"), Choice::Save, Kind::Danger),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::Update { found } => (
                t!("Update##title"),
                format!(
                    "{}\n\n{}",
                    if found.ready {
                        tf!("Krusty Code {version} is ready. “Update” restarts it and reopens everything as it is now; otherwise it is installed the next time you open it.", version = found.version)
                    } else {
                        tf!("Krusty Code {version} is available for download.", version = found.version)
                    },
                    crate::update::plain(&found.notes)
                ),
                row![
                    space::horizontal(),
                    action(t!("Later"), Choice::Dismiss, Kind::Secondary),
                    action(
                        if found.ready {
                            t!("Update")
                        } else {
                            t!("Open the Page")
                        },
                        Choice::Save,
                        Kind::Primary
                    ),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::Error { title, details } | Self::Info { title, details } => (
                title,
                details.clone(),
                row![
                    space::horizontal(),
                    action("OK", Choice::Dismiss, Kind::Primary)
                ]
                .into(),
            ),
        };
        let details = text(details).size(ui::TEXT);
        // The notes of a version may be long.
        let details: Element<'_, Choice> = if let Self::Update { .. } = self {
            let text = container(details).padding(iced::Padding::ZERO.right(4.0 * GRID));
            container(
                iced::widget::scrollable(text)
                    .direction(ui::list_bar())
                    .style(ui::scroll_style(theme.ui)),
            )
            .max_height(280)
            .into()
        } else {
            details.into()
        };
        let content = column![
            text(title)
                .size(ui::TITLE)
                .font(ui::SEMIBOLD)
                .color(color(theme.ui.foreground)),
            details,
            buttons,
        ]
        .spacing(4.0 * GRID);
        let card = ui::popover(content, theme).width(440).padding(5.0 * GRID);
        // The veil swallows clicks: nothing behind it reacts.
        ui::scrim(container(opaque(card)).center(Length::Fill), None, theme)
    }
}
