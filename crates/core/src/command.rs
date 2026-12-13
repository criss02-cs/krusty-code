use crate::movement::Movement;
use crate::selection::Selection;
use crate::snippet::Snippet;

/// Un completamento accettato, da applicare a ogni cursore come fa VS Code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    /// Char cancellati prima del primario (la parte di parola già scritta);
    /// sugli altri cursori solo se prima di loro c'è lo stesso testo.
    pub before: usize,
    /// Char cancellati dopo il primario (stessa regola).
    pub after: usize,
    /// Il testo inserito a ogni cursore, con i suoi tab stop.
    pub snippet: Snippet,
    /// Modifiche non legate ai cursori (gli import): `(from, to, testo)` in
    /// char del testo attuale, ordinate. Quelle che toccano il testo
    /// sostituito ai cursori sono ignorate.
    pub extra: Vec<(usize, usize, String)>,
}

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
    /// Applica un completamento: una transazione, un undo. Se lo snippet ha
    /// tab stop, Tab e Shift+Tab ci si spostano finché il cursore resta nel
    /// testo inserito.
    Complete(Completion),
    /// Shift+Tab: il tab stop precedente dello snippet (niente fuori da uno snippet).
    PrevTabStop,
    /// Esc in uno snippet: i tab stop non servono più, la selezione resta.
    LeaveSnippet,
}
