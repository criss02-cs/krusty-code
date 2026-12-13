# editor

Editor di codice in Rust con GUI, da usare ogni giorno (obiettivo a lungo termine: un
piccolo Zed/Lapce). Si lavora per milestone.

- **M1 (fatto):** un buffer, un cursore lato UI: apertura da riga di comando, rendering
  con gutter e scroll, movimento, editing, selezione, undo/redo raggruppato, salvataggio
  atomico, clipboard. Fluido su file da 100.000 righe.
- **M2 (fatto):** multi-cursore (Alt+click, Ctrl+Alt+↑/↓, Ctrl+D, Ctrl+Shift+L, Esc),
  copia/incolla per cursore, barra cerca/sostituisci (Ctrl+F/Ctrl+H) con regex e gruppi.
- M3: tree-sitter, più buffer, fuzzy file
  picker (`nucleo`) · M4: client LSP (`positionEncoding: utf-8`) · M5: split, albero
  dei file, terminale integrato, git gutter, temi.

## Comandi

```powershell
cargo run -p editor -- <file>           # apre un file; senza argomenti: buffer vuoto
cargo build --release -p editor         # target\release\editor.exe (niente console)
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

- `cargo test`/`cargo clippy` **non** aggiornano `target\debug\editor.exe`: prima di
  provare l'app a mano serve `cargo build -p editor` (o `cargo run`).
- Su Windows un `editor.exe` in esecuzione blocca la ricompilazione di quel profilo
  ("failed to remove file"): va chiuso prima.
- In dev le dipendenze sono compilate con `opt-level = 2` (`Cargo.toml` del workspace),
  altrimenti lo shaping di cosmic-text è troppo lento anche per l'uso normale.

## Struttura

```
Cargo.toml                 workspace (resolver 3, edition 2024, lint condivisi)
crates/core  (editor-core) nessuna dipendenza di UI: ropey, unicode-segmentation,
                           unicode-width
  buffer.rs       Buffer: Rope + path + LineEnding; open, serializzazione
  save.rs         salvataggio sicuro: symlink, permessi, fallback sul posto
  save/windows.rs ReplaceFileW (unico codice unsafe del progetto)
  line_ending.rs  rilevamento LF/CRLF, normalizzazione
  grapheme.rs     confini di grafema su Rope, righe, colonne visive
  selection.rs    Range { anchor, head, horiz }, Selection
  transaction.rs  Change, Transaction (apply, invert, map_pos), Assoc
  history.rs      undo/redo con raggruppamento, EditKind, state_id
  movement.rs     Movement e move_head (grafemi, parole, righe, pagine), word_at
  search.rs       SearchQuery, Searcher: ricerca riga per riga sul rope (regex)
  command.rs      enum Command
  document.rs     Document::execute: unico punto con logica di editing
crates/app   (editor, bin) iced 0.14, arboard
  main.rs         App (Document, appunti, barra di ricerca), Message, update/view,
                  subscription per i tasti globali
  keymap.rs       tasti → Action / Global; unico punto per il modificatore primario
  search_bar.rs   barra cerca/sostituisci (widget iced normali), conteggio asincrono
  widget/mod.rs   EditorView: widget custom (disegno, input, scroll, IME)
  widget/layout.rs TextStyle (font, metriche), LineLayout, LineCache
```

## Core

### Unità di misura (non confonderle)
- **char**: tutti gli offset del core (`Range`, `Change`, `Command::SetCursor`).
- **grafema**: il cursore si muove e cancella per grafemi (`é` combinata, emoji ZWJ,
  bandiere = un passo). `grapheme.rs` usa `GraphemeCursor` sui chunk del rope.
- **colonna visiva**: celle monospace (unicode-width, tab stop `TAB_WIDTH = 4`). Serve
  solo per la colonna desiderata su/giù.
- **byte**: solo verso cosmic-text (e in futuro tree-sitter/LSP); si converte con
  `Rope::char_to_byte`, `line_to_byte` & co. (O(log n)).

### Modello
- `Buffer`: in memoria il testo usa **solo `\n`**. ropey è compilato senza
  `unicode_lines`/`cr_lines`, quindi solo LF conta come fine riga. In apertura lo stile
  (LF/CRLF, il più frequente vince) è rilevato e i CRLF diventano LF; i CR isolati
  restano caratteri. Al salvataggio si riscrive con lo stile originale.
- File mancante → buffer vuoto legato a quel percorso (lo crea il primo salvataggio).
  File non UTF-8 o illeggibile → l'app esce con errore (non lo apre: salvarlo lo
  distruggerebbe).
- Salvataggio (`save.rs`): `.<nome>.<pid>.tmp` nella stessa cartella → `sync_all` →
  sostituzione dell'originale; il tmp viene rimosso se qualcosa fallisce. La
  sostituzione è `rename` su Unix e per i file nuovi; su Windows, se il file esiste,
  è `ReplaceFileW` (`save/windows.rs`), che conserva ACL esplicite, attributi
  (nascosto, sistema...), alternate data streams e data di creazione. Sui file system
  che non lo supportano (`ERROR_INVALID_FUNCTION`/`ERROR_NOT_SUPPORTED`: FAT, alcune
  condivisioni di rete) si ripiega sul `rename`. Prima della sostituzione:
  - i **symlink** sono risolti (anche relativi, catene e link pendenti, max 40 livelli):
    si salva sul file reale e il link resta un link;
  - si verifica che il file sia scrivibile aprendolo in scrittura senza troncarlo:
    file in sola lettura o ACL che negano la scrittura → `PermissionDenied`, file intatto
    (su Unix il rename riuscirebbe comunque, perché conta solo la cartella);
  - su Unix permessi (modo completo), proprietario e gruppo dell'originale sono
    copiati sul tmp con `chown` + `set_permissions`.
  - **Fallback sul posto** (troncare e riscrivere il file, non atomico) quando il rename
    romperebbe qualcosa: hard link su Unix (`nlink > 1`), oppure proprietario/gruppo
    che non possiamo ripristinare (file di un altro utente in una cartella scrivibile).
- `Selection`: range ordinati e disgiunti, normalizzati in `Selection::new` dopo ogni
  comando: si uniscono i range che si **sovrappongono o si toccano** (anche due
  selezioni non vuote adiacenti) e i cursori nella stessa posizione; resta primario
  quello che contiene il primario di prima. `Range::horiz` è la colonna desiderata,
  per range. `with_primary(r)` aggiunge un range e lo rende primario.
- `Transaction`: `Vec<Change { at, deleted, inserted }>`, ordinati e disgiunti, in
  coordinate del documento **prima** della transazione; si applicano dall'ultimo al
  primo. `deleted` è salvato per rendere `invert` banale. `map_pos(pos, Assoc)` sposta
  posizioni attraverso una transazione (cursori, futuri marker/diagnostiche).
  `Transaction::replace` taglia i range sovrapposti o fuori dal testo.
  Più modifiche possono iniziare nello stesso punto (inserimenti puri, poi al più una
  cancellazione): `map_pos` con `Before` finisce prima di tutte, con `After` dopo
  tutto il testo inserito lì.
- **Multi-cursore senza offset a mano**: `Document::edit(kind, f)` chiama
  `f(rope, indice, range)` per ogni range sul testo **prima** della modifica, costruisce
  **una** transazione con tutte le modifiche, la applica una volta e rimette un cursore
  dopo ogni sostituzione con `map_pos(fine, After)`. Per modifiche non legate ai cursori
  (sostituisci) `Selection::map(&txn)`: estremo sinistro `After`, destro `Before`, così
  il testo inserito ai bordi non allarga la selezione; un range dentro un'occorrenza
  sostituita diventa un cursore dopo di essa.
- `History`: due stack di `Entry { txns: Vec<Transaction>, sel_before, sel_after, id }`.
  Raggruppare = accodare una transazione alla voce corrente, **non** comporle (niente
  algebra di composizione da mantenere). L'undo applica le inverse in ordine inverso.
- Raggruppamento: stessa `EditKind` (Insert o Delete; `Other` mai) entro
  `GROUP_TIMEOUT = 1 s`. Chiudono il gruppo: movimenti e click, testo solo-spazi o a capo
  (che resta nel gruppo che chiude), sostituzione di una selezione, undo/redo,
  salvataggio. Il tempo arriva da `Ctx::now`, così i test sono deterministici.
- "Modificato": `History::state_id()` (id dell'ultima voce di undo, 0 = come caricato)
  confrontato con quello salvato. Ogni accodamento assegna un **id nuovo**, altrimenti
  digitare dopo un salvataggio dentro lo stesso gruppo non risulterebbe modificato.
  Annullare fino al punto di salvataggio toglie il `●`.
- `Document::execute(Command, &Ctx)`: tutti i comandi passano di qui.
  `Document::revision()` cresce a ogni modifica del testo (per la UI).
- Un comando = una transazione = una voce di undo (salvo raggruppamento della
  digitazione): l'undo ripristina il testo su tutti i cursori e le selezioni di prima.

### Ricerca (`search.rs`)
- Una sola `regex::Regex` per tutte le modalità: testo normale con `regex::escape`,
  maiuscole/minuscole con `case_insensitive` (case folding Unicode semplice).
- Si cerca **riga per riga** senza il `\n` finale: `rope.line(i)` → `Cow<str>` (presa
  in prestito se la riga sta in un chunk, copiata solo se ne attraversa due). Mai una
  `String` dell'intero file. Byte → char contando i char della riga in modo incrementale.
- Quindi un'occorrenza non attraversa mai un fine riga, e le query con `\n` non
  trovano niente. Le occorrenze vuote (`^`, `a*`) sono ignorate.
- Parola intera = filtro a posteriori: l'occorrenza non deve continuare una parola
  (stesse classi di Ctrl+←/→, lettere accentate comprese) su nessuno dei due lati.
  Se un'occorrenza è scartata si riprova un char dopo, non dalla sua fine.
- API: `find_in_lines` (righe visibili), `find_all(is_cancelled)` (controlla ogni 1024
  righe), `find_next(pos, forward)` con wrap, `replace_edits`/`replace_all_edits` con
  `Captures::expand` (`$1`, `${nome}`; in modalità normale il testo è letterale).
- Tempi su 100.000 righe (release): righe visibili 15–40 µs, `find_all` 23–32 ms,
  `find_next` ≤ 23 ms (nessun risultato), sostituisci tutto con 500.000 occorrenze 290 ms.

### Multi-cursore: comandi
- `AddCursor { pos }` (Alt+click): aggiunge un cursore primario; su un range esistente
  lo toglie (mai l'ultimo).
- `AddCursorVertical { down }` (Ctrl+Alt+↑/↓, Cmd+Alt su macOS): un cursore sulla riga
  sopra il range più alto / sotto il più basso, con la colonna desiderata.
- `SelectNextOccurrence` (Ctrl+D): cursore vuoto → seleziona la parola (`word_at`);
  altrimenti cerca il testo del primario dopo il primario, con wrap, saltando quelle già
  selezionate. Ricerca esatta (maiuscole, non parola intera). `SelectAllOccurrences`
  (Ctrl+Shift+L): tutte. Selezioni su più righe: niente.
- `CollapseToPrimary` (Esc), `SetSelection` (ricerca), `ReplaceRanges` (sostituisci).
- `Paste(text)`: se il testo ha tante righe quanti i range (più di uno) una riga per
  cursore, altrimenti tutto su ognuno; un `\n` finale in più è tollerato.
  `copy_text()` = una riga per range (vuota per i cursori), `None` se tutto è vuoto.

### Comportamenti scelti
- Home "intelligente": primo carattere non blank, poi colonna 0 (alterna).
- Su dalla prima riga → inizio documento; giù dall'ultima → fine documento (la colonna
  desiderata resta).
- Ctrl+←/→: classi word (alfanumerici e `_`, anche accentati), spazi, punteggiatura;
  a inizio/fine riga attraversano il `\n`.
- Sinistra/destra senza Shift su una selezione la chiudono sul bordo.
- Backspace/Canc cancellano un grafema intero (anche `e` + accento combinante).
- Tab inserisce `TAB_TEXT` (4 spazi). Il testo inserito (incolla, IME) è normalizzato:
  CRLF e CR → LF.
- `SetCursor` (click) riduce la selezione a un solo range e aggancia la posizione al
  confine di grafema.

## App

### Perché iced + cosmic-text (decisione presa prima di M1)
iced 0.14 permette a un widget custom di disegnare **`cosmic_text::Buffer` nostri**:
`iced::advanced::graphics::text::Renderer::fill_raw(Raw { buffer: Weak<Buffer>, .. })`,
usando il `FontSystem` globale di iced (`graphics::text::font_system()`). Così abbiamo
controllo completo di shaping, posizione dei glifi e hit-test (e in futuro attributi per
span = highlighting), senza riscrivere finestra, eventi, focus, IME e clipboard come
servirebbe con winit + wgpu + glyphon. Da riconsiderare solo se servirà un rendering che
iced non permette.

### Flusso e focus
1. `EditorView` è costruito in `view(&self)` con `&Document` (sola lettura) e una
   callback `Fn(Edit) -> Message`.
2. Gli eventi diventano `keymap::Action` (`Edit(Command)`, `Save`, `Copy`, `Cut`,
   `Paste`) e sono pubblicati come `widget::Edit { action, page_lines }`.
3. `App::update` chiama `Document::execute` o gestisce file e appunti.
   **Nessuna logica di editing nel widget.**
4. Al `RedrawRequested` successivo, se `(revision, head primario)` è cambiato, lo
   scroll segue il cursore e il lampeggio riparte.
5. `view` è sempre `column![barra o space(0), editor]`: con due figli fissi l'editor
   conserva il suo stato (scroll) quando la barra si apre o si chiude.
- Focus: `EditorView::operate` registra lo stato come `Focusable` con `EDITOR_ID`, così
  `widget::operation::focus(id)` sposta il focus tra editor e campi della barra
  (toglie il focus agli altri). Un click fuori dall'editor lo toglie comunque.
- **Tasti globali** (`keymap::global`): Ctrl+F, Ctrl+H, Esc, Invio. L'editor non li
  cattura (Invio sì: inserisce un a capo); arrivano all'app con
  `event::listen_with`, che riceve anche lo `Status`:
  - Esc `Captured` = l'ha usato il `text_input` della ricerca (che lo cattura e perde il
    focus) → chiude la barra e ridà il focus all'editor. Esc `Ignored` = editor: con più
    cursori `CollapseToPrimary`, altrimenti chiude la barra.
  - Invio `Ignored` con la barra aperta = dal campo di ricerca (che non ha `on_submit`)
    → successiva, Maiusc+Invio precedente. Il campo sostituisci ha `on_submit` =
    Sostituisci.

### Barra di ricerca (`search_bar.rs`)
- Evidenziazione: il widget riceve `Option<&Searcher>` e chiama `find_in_lines` sulle
  sole righe visibili a ogni `draw` (microsecondi: nessuna cache).
- Ricerca incrementale: a ogni modifica della query si seleziona la prima occorrenza da
  `origin` (inizio della selezione all'apertura, poi l'ultima occorrenza raggiunta).
  Aprendo la barra la query parte dal testo selezionato, se è su una riga.
- Contatore: `recount` clona il rope (O(1)) e lancia `find_all` in un thread; il
  risultato torna con `Task::perform` su un `oneshot`. Una generazione in un
  `AtomicU64` annulla i conteggi superati; il risultato vale solo per la `revision` con
  cui è partito ("…" finché non arriva). "i di N" con ricerca binaria del primario
  nella lista. L'app ricalcola dopo ogni messaggio che cambia la `revision`.
- Sostituisci: se il primario è un'occorrenza la sostituisce (`ReplaceRanges` con una
  modifica) e seleziona la successiva, altrimenti va solo alla successiva.
  Sostituisci tutto: `replace_all_edits` → una transazione, un undo.

### Widget (`widget/mod.rs`)
- Stato in `tree::State`: `TextStyle` (inizializzato in `layout`, il primo metodo con
  `&mut Tree`), `RefCell<LineCache>`, scroll in pixel logici, modificatori, focus del
  widget e della finestra, lampeggio, trascinamento, preedit IME.
- Disegno: solo le righe visibili (`visible_lines`). Per ogni riga un `fill_raw` del
  testo e uno del numero nel gutter. Occorrenze, selezioni, righe dei cursori e
  cursori sono quad. I range visibili si trovano con due ricerche binarie
  (`visible_ranges`: range ordinati e disgiunti), anche con migliaia di cursori.
  Posizioni arrotondate al pixel (altrimenti i glifi sfocano).
- `Geometry`: gutter (cifre del numero di righe, minimo 3, + 3 colonne), area testo,
  `origin_x` (mezza colonna di margine dopo il gutter).
- Click → `pos_at` (hit-test con `Buffer::hit` → byte → char) → `SetCursor`; il
  trascinamento estende con `SetCursor { extend: true }` (e torna a un solo range).
  Alt+click → `AddCursor`, senza trascinamento.
- PageUp/PageDown spostano anche la vista di una pagina, prima di pubblicare il comando.
- Rotella: `Lines` × 3 righe (winit su Windows manda 1.0 per tacca), Shift+rotella =
  orizzontale.
- Scroll verticale fino all'ultima riga in alto; orizzontale fino alla riga **visibile**
  più larga + 4 colonne (misurare tutto il file costerebbe troppo).
- IME: a ogni `RedrawRequested` si chiama `shell.request_input_method` con il rettangolo
  del cursore e il preedit; iced disegna da solo il testo in composizione. `Commit` →
  `InsertText`.

### `LineCache` (`widget/layout.rs`)
- Chiave = **contenuto** della riga, non il numero: la cache sopravvive a scroll e a
  modifiche che spostano le righe, e i numeri del gutter si condividono tra righe.
- `end_frame()` scarta le voci non usate nel frame precedente. Il renderer tiene solo
  `Weak`: ciò che è stato disegnato deve restare vivo fino al frame dopo.
- `TextStyle::new` sceglie il primo font installato tra Cascadia Mono, Consolas, SF Mono,
  Menlo, JetBrains Mono, DejaVu Sans Mono, Liberation Mono (`Family::Monospace` di
  fontdb su Windows è Courier New). `char_width` è misurata su "0000000000".

### Keymap (`keymap.rs`)
- `primary()` = `Modifiers::command()` (Ctrl, Cmd su macOS): **unico punto** in cui si
  decide. Salto di parola con `jump()` (Ctrl, Alt su macOS); Cmd+frecce su macOS =
  inizio/fine riga e documento.
- Le scorciatoie usano `Key::to_latin(physical_key)` (minuscolo), così Ctrl+Z resta sul
  tasto Z anche con layout non latini.
- AltGr su Windows arriva come Ctrl+Alt e deve produrre testo (es. `[` = AltGr+è sulla
  tastiera italiana): è scorciatoia solo Ctrl **senza** Alt, o Cmd.
- Ctrl+Alt non è mai una scorciatoia con lettere (AltGr+E = € deve scrivere); fanno
  eccezione Ctrl+Alt+↑/↓, che non producono testo.
- Scorciatoie: Ctrl+Z, Ctrl+Shift+Z, Ctrl+Y, Ctrl+S, Ctrl+C/X/V, Ctrl+D, Ctrl+Shift+L,
  Ctrl+Alt+↑/↓; globali (app) Ctrl+F, Ctrl+H, Esc, Invio.

### Varie
- `arboard` senza feature di default (solo testo, niente crate `image`). Su Linux
  quindi niente `wayland-data-control`: funziona via X11/XWayland.
- Release su Windows: `windows_subsystem = "windows"` (niente console). In debug la
  console resta perché gli errori vanno su stderr.

## Limiti di iced / cosmic-text / winit scoperti
- **iced 0.14 dipende da cosmic-text 0.15** (l'ultima è la 0.19). cosmic-text non è
  una dipendenza diretta: usare il re-export `iced::advanced::graphics::text::cosmic_text`,
  altrimenti i tipi non coincidono. Si aggiorna solo insieme a iced.
- `Text::Raw` non ha cache nel renderer (il suo `PartialEq` restituisce sempre false):
  i glifi si ripreparano a ogni frame. Va bene perché disegniamo solo le righe visibili.
- `fill_raw` riceve un `Weak<Buffer>`: se l'`Arc` muore prima del render, la riga non
  si vede (da qui la politica di `LineCache::end_frame`).
- `Widget::draw` riceve `&Tree`: per la cache serve `RefCell` nello stato.
- `font_system()` è un `RwLock` globale condiviso con il renderer: prenderlo per tempi
  brevi e **mai** tenerlo mentre si chiama codice che lo riprende (`State::caret_x` e
  `pos_at` lo prendono da soli).
- Nello stesso layer iced disegna i quad **sotto** il testo: selezioni e riga corrente
  vanno bene così; il cursore (2 px) finisce sotto i glifi. Per disegnare sopra il
  testo servirà un layer separato (`renderer.with_layer`).
- winit (Windows) scarta le emoji che arrivano come coppie di surrogati in tasti
  sintetici `VK_PACKET` (`SendInput`/SendKeys): `text: None`. Il pannello Win+. passa
  dall'IME e funziona (verificato a mano), l'incolla anche.
- L'IME va richiesto a ogni `RedrawRequested` (come fa il `text_editor` di iced): la richiesta vale per un solo ciclo.

## Verificare a mano
Non ci sono test automatici per la UI. Per provarla `cargo run -p editor -- <file>`;
per i file grandi la build release. Su Windows l'app si può pilotare da PowerShell con
`SendKeys`/`SendInput` (tastiera), `mouse_event` (click, trascinamento, rotella) e
`Graphics.CopyFromScreen` sul rettangolo client della finestra per gli screenshot,
dopo `SetForegroundWindow`.
- Controllare `GetForegroundWindow() == hwnd` prima di ogni tasto: se l'utente sta
  usando il PC Windows rifiuta il primo piano e i tasti finirebbero in un'altra
  finestra; anche i tasti dell'utente possono arrivare all'editor durante il test.
- Ctrl+Alt+frecce e Alt+click vanno inviati con `keybd_event`/`mouse_event`. Con
  `SendKeys` una stringa come `"^z^z"` è rifiutata ("non valida"): un `^x` per chiamata.
  In `SendKeys` `+ ^ % ( ) { }` sono speciali (`{+}`, `{(}`...), e in PowerShell le
  stringhe con `$1` vanno tra apici singoli, altrimenti `$1_x` sparisce come variabile.

## TODO e limiti noti
Da fare quando serve (non sono stub nel codice):
- **Errori visibili nella UI**: apertura e salvataggio scrivono solo su stderr, che in
  release non si vede. Serve una barra di stato o un messaggio.
- **Salva con nome**: un buffer senza percorso non si può salvare (errore su stderr).
- `ReplaceFileW` non accetta percorsi oltre `MAX_PATH` senza prefisso `\\?\`: per
  file con percorsi molto lunghi il salvataggio può fallire (non verificato).
- **Codice `cfg(unix)` di `save.rs` non verificato**: su questa macchina mancano sia il
  target Linux (`rustup target add x86_64-unknown-linux-gnu`) sia Rust in WSL, quindi
  `copy_metadata`/`needs_in_place` Unix e i test `unix_mode_is_preserved` e
  `hard_links_stay_linked` non sono mai stati compilati né eseguiti.
- File non UTF-8 (Latin-1, UTF-16) rifiutati; nessun rilevamento della codifica.
- La colonna desiderata usa unicode-width (emoji = 2 celle), ma il font può disegnarle
  più strette: su/giù attraverso le emoji può spostarsi di poco.
- Scroll orizzontale limitato alla riga visibile più larga; nessuna barra di scroll.
- Trascinando fuori dalla finestra lo scroll avanza solo quando il mouse si muove (niente
  auto-scroll a timer).
- Righe molto lunghe (file minificati): `line_text` e `visual_col` copiano la riga in una
  `String` a ogni frame o movimento; lo shaping è di tutta la riga.
- Nessun doppio/triplo click (parola/riga), Ctrl+A, Ctrl+Backspace, Shift+Tab,
  copia della riga intera senza selezione: non erano nel perimetro.
- Ricerca: niente occorrenze su più righe (servirebbe `regex-automata` con un cursore
  sui chunk del rope), occorrenze vuote ignorate, nessuna ricerca su più file.
- Le selezioni che si toccano si uniscono: Ctrl+Shift+L su `a` in `aaaa` dà **una**
  selezione `0..4` (VS Code le terrebbe separate).
- Ctrl+D è sempre esatto (maiuscole, non parola intera); non usa le opzioni della barra.
- Il trascinamento con il mouse riduce a un solo range; niente Alt+trascinamento
  (selezione a colonna).
- Su Linux alcuni window manager usano Alt+click per spostare le finestre.
- `find_next` è sincrono: con una query senza risultati su un file molto grande ogni
  tasto nella barra costa una scansione completa (23 ms su 100.000 righe).
- Testato solo su Windows; macOS e Linux, HiDPI e cambio di DPI non verificati.
- M2 verificato a mano (Windows): Ctrl+Alt+↓, Ctrl+D, digitazione su più cursori,
  undo, Esc; Alt+click (aggiunge e toglie), copia/incolla multipli con gli appunti di
  sistema (una riga per cursore, testo intero se il numero non coincide); barra con
  Ctrl+F/Ctrl+H, ricerca incrementale, contatore, Invio/Maiusc+Invio con wrap, Esc che
  chiude la barra e ridà il focus all'editor, regex con `${1}`, Sostituisci tutto
  annullato da un solo Ctrl+Z, anche sul file da 100.000 righe (release).

### Agganci per le prossime milestone
- **M3 tree-sitter**: lavora in byte (conversione dal rope). L'highlighting passerà
  attributi per span a `TextStyle::shape` (`set_rich_text`); la chiave di `LineCache`
  dovrà includere gli span, non solo il testo. L'evidenziazione delle occorrenze
  resta fatta di quad sotto il testo. Più buffer: `App` oggi ha un solo `Document`
  (e una sola barra di ricerca, che andrà legata al documento attivo).
- **M4 LSP utf-8**: posizioni = (riga, byte nella riga), da convertire con
  `line_to_byte`/`byte_to_char`. Le modifiche in arrivo diventano `Transaction`.

## Convenzioni
- Niente `unwrap()` fuori dai test (lint `clippy::unwrap_used`, `allow` solo in
  `cfg(test)`); nessun `unwrap` sui percorsi di I/O.
- `unsafe_code = "deny"` (non `forbid`, che non si può sbloccare localmente). Unica
  eccezione, decisa con l'utente: `crates/core/src/save/windows.rs`, con
  `#![allow(unsafe_code)]` e un commento `SAFETY` per ogni blocco. Non aggiungere altro
  `unsafe` senza chiedere.
- Commenti brevi, solo dove la scelta non è ovvia. Doc e commenti in italiano o
  inglese, codice in inglese.
- Un commit per passo verificabile; clippy, fmt e test puliti prima di ogni commit.
- Fine riga nel repository: LF (`.gitattributes`).
- Verificare le API sulla versione installata (sorgenti in `~/.cargo/registry/src`),
  non a memoria.
- Se un limite di iced o cosmic-text costringe a cambiare approccio, fermarsi e
  chiedere prima di aggirarlo.
- Non aggiungere stub per funzioni fuori dalla milestone corrente.
