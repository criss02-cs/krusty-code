# editor

Editor di codice in Rust con GUI (obiettivo a lungo termine: un piccolo Zed/Lapce).
Si lavora per milestone; ora siamo al **Milestone 1** (singolo buffer, un cursore lato UI).

## Comandi

```powershell
cargo run -p editor -- <file>        # apre un file (senza argomenti: buffer vuoto)
cargo test --workspace               # test (quasi tutti nel core)
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

## Architettura

```
crates/core  (editor-core)  nessuna dipendenza di UI
crates/app   (editor, bin)  iced: widget editor, keymap, event loop
```

### core
- `Buffer`: `ropey::Rope` (1.6, solo `\n` come fine riga, feature `unicode_lines`
  disattivata) + path + `LineEnding`. CRLF è normalizzato in apertura e
  ripristinato al salvataggio. Il salvataggio è atomico (tmp nella stessa
  cartella + rename).
- `Selection`: `Vec<Range { anchor, head, horiz }>` ordinati e disgiunti + indice del
  primario. `horiz` è la colonna visiva desiderata per su/giù. Il modello supporta
  già più cursori (M2).
- `Transaction`: `Vec<Change { at, deleted, inserted }>` in coordinate pre-transazione;
  `apply`, `invert`, `map_pos`.
- `History`: stack undo/redo di voci; ogni voce è una `Vec<Transaction>` (il
  raggruppamento accoda invece di comporre). Si raggruppano modifiche dello stesso
  `EditKind` entro 1 s; movimenti, spazi/a capo, undo e salvataggio chiudono il gruppo.
  `state_id()` serve per il flag "modificato".
- `Command` + `Document::execute(cmd, &Ctx)`: unico punto con logica di editing.
  `Ctx` porta `now` (iniettato, così i test sono deterministici) e `page_lines`.

### Unità di misura (non confonderle)
- **char**: tutti gli offset del core (`Range`, `Change`, `SetCursor`).
- **grafema**: il cursore si muove e cancella per grafemi (`grapheme.rs`).
- **colonna visiva**: celle monospace (unicode-width, tab stop = 4), solo per la
  colonna desiderata.
- **byte**: solo dentro cosmic-text (la UI converte con `Rope::char_to_byte` & co.).

### app
- iced 0.14 + widget custom. Il testo è disegnato con `cosmic_text::Buffer` nostri
  tramite `iced::advanced::graphics::text::Renderer::fill_raw` e il `FontSystem`
  condiviso di iced (`graphics::text::font_system()`).
- **cosmic-text NON è una dipendenza diretta**: usare il re-export
  `iced::advanced::graphics::text::cosmic_text` (iced 0.14 → cosmic-text 0.15).
  Una versione diversa avrebbe tipi incompatibili.
- Il widget non contiene logica di editing: traduce input in `keymap::Action`
  (`Edit(Command)`, `Save`, `Copy`, `Cut`, `Paste`) e le pubblica come
  `widget::Edit { action, page_lines }`; `App::update` chiama `Document::execute` o
  gestisce file e appunti (`arboard`, senza feature di default).
- Il modificatore primario (Ctrl / Cmd su macOS) si decide solo in `keymap::primary`;
  le scorciatoie usano `Key::to_latin` per funzionare con layout non latini. AltGr
  (= Ctrl+Alt su Windows) produce testo, non scorciatoie.
- `widget/layout.rs`: `TextStyle` (font monospace preferito installato, metriche) e
  `LineCache`, cache dei layout per **contenuto** della riga, svuotata dalle voci non
  usate a ogni frame. Il renderer tiene solo `Weak`, quindi ciò che è disegnato in un
  frame deve restare vivo fino al successivo.
- Stato del widget (`tree::State`): scroll, focus, lampeggio, trascinamento, preedit IME.
  Lo scroll segue il cursore quando `(revision, head)` cambia, al `RedrawRequested`.
- Lo scroll orizzontale è limitato dalla riga visibile più larga (misurare tutte le
  righe di un file grande costerebbe troppo).

## Verificare a mano (Windows)
Nessun test automatico per la UI. Per provarla:
`cargo run -p editor -- <file>` oppure `cargo build --release -p editor` per i file
grandi (le dipendenze sono già ottimizzate anche in dev, `opt-level = 2`).

## Limiti noti (M1)
- Emoji inviate come tasti sintetici (`SendInput`/SendKeys con coppie di surrogati,
  `VK_PACKET`): winit le scarta (`text: None`). Il pannello emoji di Windows (Win+.)
  passa dall'IME e funziona (verificato a mano), come l'incolla dagli appunti.
- La colonna desiderata usa unicode-width (emoji = 2 celle), ma il font può disegnarle
  più strette: su/giù attraverso emoji può sembrare spostato di poco.
- Gli errori di apertura e salvataggio vanno su stderr; un buffer senza nome non si
  può salvare (manca "Salva con nome").

## Convenzioni
- Niente `unwrap()` fuori dai test (lint `clippy::unwrap_used`); nessun `unwrap` sui
  percorsi di I/O.
- Commenti brevi, solo dove la scelta non è ovvia. Doc e commenti in italiano o
  inglese, codice in inglese.
- Un commit per passo verificabile; clippy e fmt puliti prima di ogni commit.
- Fuori perimetro M1 (non aggiungere stub): highlighting, LSP, tab/buffer multipli,
  split, ricerca, multi-cursore lato UI, configurazione, temi, plugin.
