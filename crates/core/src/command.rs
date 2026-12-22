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
    SelectAll,
    /// Alt+trascinamento: il rettangolo tra due angoli `(riga, colonna
    /// visiva)`, un range per riga.
    SelectColumns {
        from: (usize, usize),
        to: (usize, usize),
    },
    /// Doppio e triplo click (e trascinamento): dalla parola o riga in
    /// `origin` a quella in `pos`, intere.
    SelectUnits {
        unit: Unit,
        origin: usize,
        pos: usize,
    },
    /// Sostituisci / Sostituisci tutto: `(from, to, testo)` ordinati, in una
    /// sola transazione. Le selezioni sono mappate attraverso la modifica.
    ReplaceRanges(Vec<(usize, usize, String)>),
    /// Esc: resta solo il range primario.
    CollapseToPrimary,
    /// Sostituisce l'intera selezione (es. occorrenza trovata dalla ricerca).
    SetSelection(Selection),
    /// Testo digitato (anche più char: emoji ZWJ, IME). Un carattere solo può
    /// chiudere una parentesi o circondare la selezione (vedi `Editing`).
    InsertText(String),
    /// Incolla: se il testo ha tante righe quanti sono i cursori (più di uno),
    /// una riga per cursore; altrimenti il testo intero su ognuno.
    Paste(String),
    /// Righe copiate intere (senza selezione): sopra quelle dei cursori.
    PasteLines(String),
    /// Invio, con il rientro della riga.
    InsertNewline,
    /// Tab: il prossimo tab stop dello snippet, il rientro delle righe se la
    /// selezione ne tocca più di una, altrimenti il rientro del documento.
    InsertTab,
    /// Un livello in più o in meno per le righe toccate.
    IndentLines,
    OutdentLines,
    ToggleComment,
    /// Comments the lines, also those that already are.
    AddComment,
    /// Uncomments the lines that are commented.
    RemoveComment,
    MoveLines {
        down: bool,
    },
    DuplicateLines {
        down: bool,
    },
    DeleteLines,
    DeleteBackward,
    DeleteForward,
    /// Ctrl+Backspace, Ctrl+Canc.
    DeleteWord {
        forward: bool,
    },
    /// Cmd+Backspace su macOS.
    DeleteToLineStart,
    /// Cancella il testo selezionato (usato dal "taglia").
    DeleteSelection,
    Undo,
    Redo,
    /// Applica un completamento: una transazione, un undo. Se lo snippet ha
    /// tab stop, Tab e Shift+Tab ci si spostano finché il cursore resta nel
    /// testo inserito.
    Complete(Completion),
    /// Shift+Tab: il tab stop precedente dello snippet; fuori da uno snippet toglie
    /// un livello di rientro.
    BackTab,
    /// Esc in uno snippet: i tab stop non servono più, la selezione resta.
    LeaveSnippet,
    /// Comprime il blocco che inizia a questa riga, o lo riapre.
    ToggleFold {
        line: usize,
    },
    /// Comprime il blocco più interno ancora aperto intorno a ogni cursore.
    Fold,
    /// Riapre il blocco compresso alla riga di ogni cursore.
    Unfold,
    /// Riapre quello alla riga del cursore, altrimenti comprime.
    ToggleFoldHere,
    FoldAll,
    UnfoldAll,
}

/// Cosa seleziona un click ripetuto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Word,
    Line,
}
