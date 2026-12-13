use crate::movement::Movement;
use crate::selection::Selection;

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
    /// Alt+click: aggiunge un cursore (o toglie quello che c'è già lì).
    AddCursor {
        pos: usize,
    },
    /// Ctrl+Alt+↑/↓: un cursore sulla riga sopra il più alto / sotto il più basso.
    AddCursorVertical {
        down: bool,
    },
    /// Ctrl+D: seleziona la parola sotto il cursore o, se il primario è già
    /// una selezione, aggiunge la sua prossima occorrenza.
    SelectNextOccurrence,
    /// Ctrl+Shift+L: tutte le occorrenze della selezione (o della parola).
    SelectAllOccurrences,
    /// Sostituisci / Sostituisci tutto: `(from, to, testo)` ordinati, in una
    /// sola transazione. Le selezioni sono mappate attraverso la modifica.
    ReplaceRanges(Vec<(usize, usize, String)>),
    /// Esc: resta solo il range primario.
    CollapseToPrimary,
    /// Sostituisce l'intera selezione (es. occorrenza trovata dalla ricerca).
    SetSelection(Selection),
    /// Testo digitato (anche più char: emoji ZWJ, IME).
    InsertText(String),
    /// Incolla: se il testo ha tante righe quanti sono i cursori (più di uno),
    /// una riga per cursore; altrimenti il testo intero su ognuno.
    Paste(String),
    InsertNewline,
    InsertTab,
    DeleteBackward,
    DeleteForward,
    /// Cancella il testo selezionato (usato dal "taglia").
    DeleteSelection,
    Undo,
    Redo,
}
