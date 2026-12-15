//! Finestre modali disegnate dall'app (conferma di chiusura, errori), con lo
//! stesso tema dell'editor. I dialoghi di file restano quelli di sistema.

use editor_core::DocId;
use iced::widget::{button, column, container, mouse_area, opaque, row, space, text};
use iced::{Border, Color, Element, Length, Shadow, Theme, Vector};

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
        path: std::path::PathBuf,
        name: String,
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
    /// The editor crashed: "Restore the last session?", with the number of
    /// its unsaved documents.
    Restore {
        unsaved: usize,
        report: Option<std::path::PathBuf>,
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
    /// Cancel, or OK for an error: closes the modal and nothing else.
    Dismiss,
}

impl Modal {
    /// Enter: the highlighted button.
    pub fn default_choice(&self) -> Choice {
        match self {
            Self::ConfirmClose { .. }
            | Self::ConfirmDelete { .. }
            | Self::DiskConflict { .. }
            | Self::Restore { .. }
            | Self::ConfirmReplace { .. } => Choice::Save,
            // Reloading can be undone, overwriting cannot.
            Self::SaveConflict { .. } => Choice::Discard,
            Self::Error { .. } | Self::Info { .. } => Choice::Dismiss,
        }
    }

    pub fn view(&self) -> Element<'_, Choice> {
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
                    action("Non salvare", Choice::Discard, secondary),
                    space::horizontal(),
                    action("Annulla", Choice::Dismiss, secondary),
                    action("Salva", Choice::Save, button::primary),
                ]
                .spacing(8)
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
                    action("Mantieni la mia", Choice::Dismiss, secondary),
                    action("Ricarica", Choice::Save, button::primary),
                ]
                .spacing(8)
                .into(),
            ),
            Self::SaveConflict { name, .. } => (
                "File modificato sul disco",
                format!(
                    "{name} è stato modificato da un altro programma: salvando si perdono quelle \
                     modifiche. Ricarica prende il testo del disco (si può annullare)."
                ),
                row![
                    action("Sovrascrivi", Choice::Save, button::danger),
                    space::horizontal(),
                    action("Annulla", Choice::Dismiss, secondary),
                    action("Ricarica", Choice::Discard, button::primary),
                ]
                .spacing(8)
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
                    action("Annulla", Choice::Dismiss, secondary),
                    action("Sostituisci", Choice::Save, button::primary),
                ]
                .spacing(8)
                .into(),
            ),
            Self::Restore { unsaved, report } => (
                "KrustyCode non si è chiuso bene",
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
                    text
                },
                row![
                    action("Mettila da parte", Choice::Discard, secondary),
                    space::horizontal(),
                    action("Riapri", Choice::Save, button::primary),
                ]
                .spacing(8)
                .into(),
            ),
            Self::ConfirmDelete { name, .. } => (
                "Elimina",
                format!("Spostare {name} nel cestino?"),
                row![
                    space::horizontal(),
                    action("Annulla", Choice::Dismiss, secondary),
                    action("Sposta nel cestino", Choice::Save, button::danger),
                ]
                .spacing(8)
                .into(),
            ),
            Self::Error { title, details } | Self::Info { title, details } => (
                title,
                details.clone(),
                row![
                    space::horizontal(),
                    action("OK", Choice::Dismiss, button::primary)
                ]
                .into(),
            ),
        };
        let card = container(
            column![
                text(title).size(16),
                text(details).size(14).style(|theme: &Theme| text::Style {
                    color: Some(
                        theme
                            .extended_palette()
                            .background
                            .base
                            .text
                            .scale_alpha(0.75)
                    ),
                }),
                buttons,
            ]
            .spacing(14),
        )
        .width(420)
        .padding(20)
        .style(card_style);
        let centered = container(opaque(card))
            .center(Length::Fill)
            .style(|_: &Theme| container::background(Color::BLACK.scale_alpha(0.45)));
        // The backdrop swallows clicks: nothing behind it reacts.
        opaque(mouse_area(centered))
    }
}

fn action(
    label: &str,
    choice: Choice,
    style: fn(&Theme, button::Status) -> button::Style,
) -> Element<'_, Choice> {
    button(text(label).size(14))
        .padding([6, 14])
        .style(move |theme, status| {
            let s = style(theme, status);
            button::Style {
                border: s.border.rounded(5),
                ..s
            }
        })
        .on_press(choice)
        .into()
}

/// Like `button::secondary`, darker: the dark theme's one is light grey.
fn secondary(theme: &Theme, status: button::Status) -> button::Style {
    let palette = theme.extended_palette();
    let background = match status {
        button::Status::Hovered | button::Status::Pressed => palette.background.strongest.color,
        _ => palette.background.strong.color,
    };
    button::Style {
        background: Some(background.into()),
        text_color: palette.background.base.text,
        ..button::secondary(theme, status)
    }
}

fn card_style(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style {
        background: Some(palette.background.weak.color.into()),
        border: Border {
            color: palette.background.strong.color,
            width: 1.0,
            radius: 8.0.into(),
        },
        shadow: Shadow {
            color: Color::BLACK.scale_alpha(0.5),
            offset: Vector::new(0.0, 6.0),
            blur_radius: 24.0,
        },
        ..container::Style::default()
    }
}
