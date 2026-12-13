# editor

Editor di codice in Rust con GUI, da usare ogni giorno (obiettivo a lungo termine: un
piccolo Zed/Lapce). Si lavora per milestone.

- **M1 (fatto):** un buffer, un cursore lato UI: apertura da riga di comando, rendering
  con gutter e scroll, movimento, editing, selezione, undo/redo raggruppato, salvataggio
  atomico, clipboard. Fluido su file da 100.000 righe.
- M2: multi-cursore, cerca/sostituisci · M3: tree-sitter, più buffer, fuzzy file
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
  movement.rs     Movement e move_head (grafemi, parole, righe, pagine)
  command.rs      enum Command
  document.rs     Document::execute: unico punto con logica di editing
crates/app   (editor, bin) iced 0.14, arboard
  main.rs         App (Document + clipboard), Message, update/view/title
  keymap.rs       tasti → Action; unico punto per il modificatore primario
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
- `Selection`: range ordinati e disgiunti (normalizzati in `Selection::new`, che
  unisce le sovrapposizioni e conserva l'indice del primario). `Range::horiz` è la
  colonna desiderata, **per range** (pronta per il multi-cursore).
- `Transaction`: `Vec<Change { at, deleted, inserted }>`, ordinati e disgiunti, in
  coordinate del documento **prima** della transazione; si applicano dall'ultimo al
  primo. `deleted` è salvato per rendere `invert` banale. `map_pos(pos, Assoc)` sposta
  posizioni attraverso una transazione (cursori, futuri marker/diagnostiche).
  `Transaction::replace` taglia i range sovrapposti o fuori dal testo.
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
- `Document::execute(Command, &Ctx)`: tutti i comandi passano di qui; `edit()` costruisce
  la transazione per ogni range e mette un cursore dopo ogni sostituzione.
  `Document::revision()` cresce a ogni modifica del testo (per la UI).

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

### Flusso
1. `EditorView` è costruito in `view(&self)` con `&Document` (sola lettura) e una
   callback `Fn(Edit) -> Message`.
2. Gli eventi diventano `keymap::Action` (`Edit(Command)`, `Save`, `Copy`, `Cut`,
   `Paste`) e sono pubblicati come `widget::Edit { action, page_lines }`.
3. `App::update` chiama `Document::execute` o gestisce file e appunti.
   **Nessuna logica di editing nel widget.**
4. Al `RedrawRequested` successivo, se `(revision, head primario)` è cambiato, lo
   scroll segue il cursore e il lampeggio riparte.

### Widget (`widget/mod.rs`)
- Stato in `tree::State`: `TextStyle` (inizializzato in `layout`, il primo metodo con
  `&mut Tree`), `RefCell<LineCache>`, scroll in pixel logici, modificatori, focus del
  widget e della finestra, lampeggio, trascinamento, preedit IME.
- Disegno: solo le righe visibili (`visible_lines`). Per ogni riga un `fill_raw` del
  testo e uno del numero nel gutter. Selezioni, riga corrente e cursore sono quad.
  Posizioni arrotondate al pixel (altrimenti i glifi sfocano).
- `Geometry`: gutter (cifre del numero di righe, minimo 3, + 3 colonne), area testo,
  `origin_x` (mezza colonna di margine dopo il gutter).
- Click → `pos_at` (hit-test con `Buffer::hit` → byte → char) → `SetCursor`; il
  trascinamento estende con `SetCursor { extend: true }`.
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
- Scorciatoie: Ctrl+Z, Ctrl+Shift+Z, Ctrl+Y, Ctrl+S, Ctrl+C/X/V.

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
- Testato solo su Windows; macOS e Linux, HiDPI e cambio di DPI non verificati.

### Agganci per le prossime milestone
- **M2 multi-cursore**: selezioni, transazioni, `map_pos`, history e `horiz` sono già
  multi-range, e il widget disegna tutte le selezioni. Mancano: disegnare un cursore per
  range (oggi solo il primario), `SetCursor` che oggi riduce a un range, comandi per
  aggiungere cursori, e scroll che segue il primario (già così).
- **M3 tree-sitter**: lavora in byte (conversione dal rope). L'highlighting passerà
  attributi per span a `TextStyle::shape` (`set_rich_text`); la chiave di `LineCache`
  dovrà includere gli span, non solo il testo. Più buffer: `App` oggi ha un solo
  `Document`.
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
