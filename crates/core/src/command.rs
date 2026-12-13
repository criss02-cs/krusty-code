use crate::movement::Movement;

/// Operazioni sul documento. La UI traduce gli input in comandi; tutta la
/// logica di editing sta in [`crate::Document::execute`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Move {
        movement: Movement,
        extend: bool,
    },
    /// Click/trascinamento: la UI converte la posizione del mouse in offset.
    SetCursor {
        pos: usize,
        extend: bool,
    },
    /// Testo digitato o incollato (anche più char: emoji ZWJ, IME, incolla).
    InsertText(String),
    InsertNewline,
    InsertTab,
    DeleteBackward,
    DeleteForward,
    /// Cancella il testo selezionato (usato dal "taglia").
    DeleteSelection,
    Undo,
    Redo,
}
