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
                    "File eliminato"
                } else {
                    "Modifiche non salvate"
                },
                if *deleted {
                    format!("{name} non è più sul disco. Salvarlo di nuovo prima di chiudere?")
                } else {
                    format!("Salvare le modifiche a {name} prima di chiudere?")
                },
                row![
                    action("Non salvare", Choice::Discard, Kind::Secondary),
                    space::horizontal(),
                    action("Annulla", Choice::Dismiss, Kind::Secondary),
                    action("Salva", Choice::Save, Kind::Primary),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::DiskConflict { name, .. } => (
                "File modificato sul disco",
                format!(
                    "{name} è stato modificato da un altro programma e ha modifiche non salvate \
                     qui. Ricaricarlo dal disco? (Ricarica si può annullare con Ctrl+Z.)"
                ),
                row![
                    space::horizontal(),
                    action("Mantieni la mia", Choice::Dismiss, Kind::Secondary),
                    action("Ricarica", Choice::Save, Kind::Primary),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::SaveConflict { name, .. } => (
                "File modificato sul disco",
                format!(
                    "{name} è stato modificato da un altro programma: salvando si perdono quelle \
                     modifiche. Ricarica prende il testo del disco (si può annullare)."
                ),
                row![
                    action("Sovrascrivi", Choice::Save, Kind::Danger),
                    space::horizontal(),
                    action("Annulla", Choice::Dismiss, Kind::Secondary),
                    action("Ricarica", Choice::Discard, Kind::Primary),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::ConfirmReplace {
                count,
                files,
                replacement,
            } => (
                "Sostituisci nei file",
                format!(
                    "Sostituire {count} occorrenze in {files} file con «{replacement}»? I file \
                     non aperti si aprono in background; niente viene salvato."
                ),
                row![
                    space::horizontal(),
                    action("Annulla", Choice::Dismiss, Kind::Secondary),
                    action("Sostituisci", Choice::Save, Kind::Primary),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::ConfirmInstall { name, line, .. } => (
                "Installa il server",
                format!(
                    "Per completamento, errori e definizioni servono {name} e quello che \
                     usa. Krusty Code eseguirà:\n\n{line}\n\nServe la rete; può volerci \
                     qualche minuto."
                ),
                row![
                    space::horizontal(),
                    action("Annulla", Choice::Dismiss, Kind::Secondary),
                    action("Installa", Choice::Save, Kind::Primary),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::Restore {
                unsaved,
                report,
                copied,
            } => (
                "Krusty Code non si è chiuso bene",
                {
                    let mut text = match unsaved {
                        0 => "Riaprire la sessione di prima?".to_owned(),
                        1 => "Riaprire la sessione di prima, con un documento non salvato?"
                            .to_owned(),
                        n => {
                            format!("Riaprire la sessione di prima, con {n} documenti non salvati?")
                        }
                    };
                    if let Some(report) = report {
                        text += &format!(" Il resoconto dell'errore è in {}", report.display());
                    }
                    match copied {
                        Some(true) => {
                            text += "\n\nIl resoconto è negli appunti, senza il log e la tua \
                                     cartella: incollalo nel modulo aperto nel browser, e rileggilo \
                                     prima di inviarlo.";
                        }
                        Some(false) => {
                            text += "\n\nNon è stato possibile copiare il resoconto: si può \
                                     prendere da quel file.";
                        }
                        None => {}
                    }
                    text
                },
                row![
                    action("Mettila da parte", Choice::Discard, Kind::Secondary),
                    report
                        .is_some()
                        .then(|| action("Segnala…", Choice::Report, Kind::Secondary)),
                    space::horizontal(),
                    action("Riapri", Choice::Save, Kind::Primary),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::TerminalsRunning { names, .. } => (
                "Programma in esecuzione",
                match names.as_slice() {
                    [name] => {
                        format!("Nel terminale «{name}» c'è un programma in esecuzione. Fermarlo?")
                    }
                    _ => format!(
                        "In {} terminali c'è un programma in esecuzione: {}. Fermarli?",
                        names.len(),
                        names.join(", ")
                    ),
                },
                row![
                    space::horizontal(),
                    action("Annulla", Choice::Dismiss, Kind::Secondary),
                    action("Ferma e chiudi", Choice::Save, Kind::Danger),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::ConfirmDelete { name, .. } => (
                "Elimina",
                format!("Spostare {name} nel cestino?"),
                row![
                    space::horizontal(),
                    action("Annulla", Choice::Dismiss, Kind::Secondary),
                    action("Sposta nel cestino", Choice::Save, Kind::Danger),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::ConfirmDiscard {
                name, untracked, ..
            } => (
                "Scarta le modifiche",
                if *untracked {
                    format!("{name} non è in git: spostarlo nel cestino?")
                } else {
                    format!(
                        "Riportare {name} a com'era nell'ultimo commit? Le modifiche, anche \
                         quelle in staging, andranno perse."
                    )
                },
                row![
                    space::horizontal(),
                    action("Annulla", Choice::Dismiss, Kind::Secondary),
                    action(
                        if *untracked {
                            "Sposta nel cestino"
                        } else {
                            "Scarta le modifiche"
                        },
                        Choice::Save,
                        Kind::Danger,
                    ),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::SwitchUnsaved { count, .. } => (
                "Modifiche non salvate",
                match count {
                    1 => "Un documento di questa cartella ha modifiche non salvate. Se nell'altro \
                          branch il file è diverso, andrà in conflitto."
                        .to_owned(),
                    n => format!(
                        "{n} documenti di questa cartella hanno modifiche non salvate. Se \
                         nell'altro branch i file sono diversi, andranno in conflitto."
                    ),
                },
                row![
                    action("Cambia senza salvare", Choice::Discard, Kind::Secondary),
                    space::horizontal(),
                    action("Annulla", Choice::Dismiss, Kind::Secondary),
                    action("Salva e cambia", Choice::Save, Kind::Primary),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::SwitchBlocked { details, .. } => (
                "Impossibile cambiare branch",
                format!(
                    "{details}\n\nSi possono mettere da parte tutte le modifiche (stash), \
                     cambiare branch, e riprenderle quando servono."
                ),
                row![
                    space::horizontal(),
                    action("Annulla", Choice::Dismiss, Kind::Secondary),
                    action("Metti da parte e cambia", Choice::Save, Kind::Primary),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::ForceDeleteBranch { name, details } => (
                "Branch non eliminato",
                format!(
                    "{details}\n\nEliminando comunque «{name}», i commit che ha solo lui non \
                     si vedranno più."
                ),
                row![
                    space::horizontal(),
                    action("Annulla", Choice::Dismiss, Kind::Secondary),
                    action("Elimina comunque", Choice::Save, Kind::Danger),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::ConfirmAbort { operation } => (
                "Torna a prima",
                format!(
                    "Interrompere il {}? I file tornano com'erano prima di iniziarlo e i \
                     conflitti già risolti si perdono.",
                    operation.name()
                ),
                row![
                    space::horizontal(),
                    action("Annulla", Choice::Dismiss, Kind::Secondary),
                    action("Interrompi", Choice::Save, Kind::Danger),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::ConfirmDropStash { stash } => (
                "Elimina le modifiche da parte",
                format!(
                    "Eliminare «{}», del {}, senza riprenderle? Non si può annullare.",
                    stash.message, stash.date
                ),
                row![
                    space::horizontal(),
                    action("Annulla", Choice::Dismiss, Kind::Secondary),
                    action("Elimina", Choice::Save, Kind::Danger),
                ]
                .spacing(2.0 * GRID)
                .into(),
            ),
            Self::Update { found } => (
                "Aggiornamento",
                format!(
                    "{}\n\n{}",
                    if found.ready {
                        format!(
                            "Krusty Code {} è pronto. «Aggiorna» lo riavvia e riapre tutto \
                             com'è adesso; altrimenti si installa alla prossima apertura.",
                            found.version
                        )
                    } else {
                        format!("C'è Krusty Code {}, da scaricare.", found.version)
                    },
                    crate::update::plain(&found.notes)
                ),
                row![
                    space::horizontal(),
                    action("Più tardi", Choice::Dismiss, Kind::Secondary),
                    action(
                        if found.ready {
                            "Aggiorna"
                        } else {
                            "Apri la pagina"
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
