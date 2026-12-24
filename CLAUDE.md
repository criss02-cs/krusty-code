# editor (KrustyCode)

**KrustyCode**: editor di codice in Rust con GUI, da usare ogni giorno (obiettivo a lungo termine: un
piccolo Zed/Lapce). Si lavora per milestone.

- **M1 (fatto):** un buffer, un cursore lato UI: apertura da riga di comando, rendering
  con gutter e scroll, movimento, editing, selezione, undo/redo raggruppato, salvataggio
  atomico, clipboard. Fluido su file da 100.000 righe.
- **M2 (fatto):** multi-cursore (Alt+click, Ctrl+Alt+↑/↓, Ctrl+D, Ctrl+Shift+L, Esc),
  copia/incolla per cursore, barra cerca/sostituisci (Ctrl+F/Ctrl+H) con regex e gruppi.
- **M3 (fatto):** workspace con più documenti e tab, dialoghi di sistema (`rfd`),
  syntax highlighting con tree-sitter (parse incrementale, anche in background),
  parentesi corrispondente, fuzzy file picker (Ctrl+P, `ignore` + `nucleo`).
- **M4a (fatto):** client LSP generico (rust-analyzer, pyright, typescript-language-server),
  barra di stato, diagnostiche (squiggle, gutter, tooltip, F8), go-to-definition (F12,
  Ctrl+click), cronologia delle posizioni (Alt+←/→), hover con Markdown.
- **M4b (fatto):** completamento (popup con documentazione lazy, filtro locale con
  nucleo, `isIncomplete`, snippet con tab stop, import automatici, multi-cursore),
  formattazione (Shift+Alt+F e al salvataggio), riferimenti (Shift+F12), rename (F2,
  anche su file non aperti), signature help.
- **M5a (fatto):** configurazione TOML (globale + progetto, ricaricata a caldo), temi,
  command palette con scorciatoie configurabili, albero dei file (Ctrl+B), file
  watcher (ricarica, conflitti, file eliminati, `didChangeWatchedFiles`), ricerca e
  sostituzione nel progetto (Ctrl+Shift+F).
- **M5b (fatto):** split (pannelli annidati con le loro tab, stesso documento in più
  viste), terminale integrato, git (modifiche nel gutter con "Ripristina", colori di
  albero e tab, branch). Il resto di git è arrivato dopo (vedi Git).
- **M6 (in corso, branch `m6-solidita`):** solidità, nessuna funzione nuova. Fatto: audit
  (`docs/audit.md`) e correzioni A1–A6, B1–B6, C1, C2; hot exit, backup e recupero dei
  crash; prestazioni (vedi Prestazioni); log (vedi Log). CI, release e installer ci sono (vedi Comandi); manca la firma.
- **Restyling (fatto, branch `restyling-carapace`):** nuovo aspetto "Carapace" (vedi Aspetto):
  finestra senza decorazioni, pannelli a gusci, struttura del file, breadcrumb, omnibar (Ctrl+Shift+K).
- **Editing di base (fatto):** rientro automatico, parentesi a coppie, commenti, comandi sulle
  righe, doppio/triplo click, Ctrl+A, Ctrl+Backspace, "Salva con nome" (vedi Digitazione e righe).
- **Code action (fatto):** correzioni, import e refactoring del server (Ctrl+.), comandi del
  server e `workspace/applyEdit` (vedi Code action).
- **Inlay hint (fatto):** tipi e nomi dei parametri del server in mezzo al codice (vedi Inlay hint).
- **Semantic tokens (fatto):** i nomi colorati secondo il server (vedi Semantic tokens).
- **Impostazioni dei server (fatto):** `[lsp.<nome>]` nella configurazione (vedi Impostazioni dei server).
- **Nuovi linguaggi (fatto):** HTML (con script e stili), CSS, SCSS, YAML, shell (vedi Linguaggi).
- **Angular e JSX (fatto):** il server di Angular accanto agli altri (vedi Server accanto), tag
  chiusi da soli in JSX/TSX.
- **Rifiniture (fatto):** formattare la selezione, correzioni e import al salvataggio, hover che
  scorre, rientro di ciò che si incolla, tab da riordinare e sempre in vista.
- **Git completo (fatto):** staging di file e righe, amend, conteggi accanto alle frecce, stash,
  avviso al cambio di branch, blame della riga (vedi Git).
- **Editor e git (fatto, branch `editor-e-git`):** blocchi da comprimere, occorrenze del simbolo,
  ricerca su più righe, `</` che chiude il tag, fine riga e codifica da `.editorconfig`; conflitti,
  merge e rebase da continuare o interrompere, fetch automatico, branch da eliminare e rinominare,
  contenuto degli stash.
- **Debug (fatto, 0.3.0):** client DAP per Rust, Python e C# (vedi Debug).
- **Tra la 0.2.2 e la 0.3.0 (fatto):** CI, istanza unica, file non UTF-8, impostazioni in un
  dialogo, tastiera ed esclusioni nella ricerca del progetto, lampadina, riavvio dei server, link e
  ricerca nel terminale, selezione a colonna, undo che sopravvive al riavvio, trascinamento, selezione
  multipla e file raggruppati nell'albero.
- **Feedback, release firmate, aggiornamenti (fatto, 0.4.0):** "Segnala un problema…", changelog e
  manifest firmato, aggiornamenti scaricati in background e installati all'avvio (vedi
  Aggiornamenti e feedback).
- **Lingue (fatto, 0.5.0):** interfaccia in inglese e in italiano, scelta nell'installer e
  nelle impostazioni (vedi Lingue).
- Da fare: firma del codice, aggiornamenti automatici su macOS, versioni di Node (nvm), debug di
  TypeScript.

## Comandi

```powershell
cargo run -p editor -- <file>           # file; radice = repo git che lo contiene o la sua cartella
cargo run -p editor -- <cartella>       # workspace con quella radice; senza argomenti vedi Workspace; `-n` finestra nuova
cargo run --release -p editor-syntax --example timings   # tempi di parse/highlight su ~12.000 righe
cargo bench -p editor-core              # criterion: 100.000 righe, 50 MB, una riga da 10 MB
cargo build --release -p editor         # target\release\krustycode.exe (niente console)
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
$env:EDITOR_LSP_LOG = "lsp.log"; cargo run -p editor -- <file>   # log LSP con il traffico, in un file a scelta
```

- **CI** (`.github/workflows/ci.yml`): a ogni push su `main` e a ogni pull request `fmt` (Linux), poi
  clippy e test su Windows e macOS, con `--locked`: dopo un cambio di versione serve il `Cargo.lock`
  aggiornato (`cargo update --workspace --offline`).
- **Runtime di Visual C++** dentro l'exe (`.cargo/config.toml`, `crt-static`): altrimenti l'editor non
  parte dove manca `VCRUNTIME140.dll`. Una variabile `RUSTFLAGS` sostituirebbe quell'opzione; la
  release lo controlla.
- `tree-sitter-scss` viene da un commit del suo repository (`[patch.crates-io]`): la 1.0.0 su
  crates.io non compila con MSVC. Da togliere con la prossima versione.
- **Release**: alzare `version` nel `Cargo.toml` del workspace e nelle dipendenze `editor-*` dei
  `crates/*/Cargo.toml` (altrimenti cargo non risolve), aggiungere la sezione di `CHANGELOG.md` (in
  inglese: è il testo della release e quello che mostra l'editor), commit, poi
  `git tag -a vX.Y.Z -m "Krusty Code X.Y.Z"` e `git push origin main --tags`. Il workflow
  `.github/workflows/release.yml` controlla che tag e versione coincidano, compila macOS
  arm64 e x86_64 (`cargo bundle`, `--target` sullo stesso runner: zip dell'`.app` e `.dmg`)
  e Windows x64 (zip dell'exe e installer), firma `latest.json` e pubblica la release, in bozza
  finché non c'è tutto. Un tag con `-` è una pre-release, che l'editor non propone.
  Lanciato a mano (Run workflow) fa lo stesso con una chiave usa e getta e lascia solo gli artifact.
  Le licenze di terzi (`packaging/release/licenses.sh`, cargo-about) finiscono in tutti i pacchetti:
  una licenza nuova tra le dipendenze va accettata in `about.toml`. App non firmate: Gatekeeper e
  SmartScreen avvisano. Linux non è compreso (mai provato).
- **Installer di Windows** (`packaging/windows/krustycode.iss`, Inno Setup 6): `cargo build
  --release -p editor`, poi `iscc /DAppVersion=X.Y.Z packaging\windows\krustycode.iss` →
  `dist\KrustyCode-setup.exe` (`dist/` è ignorata). Per l'utente senza amministratore
  (`%LOCALAPPDATA%\Programs\Krusty Code`), o per tutti dal dialogo iniziale (`HKA`). Opzioni:
  `krustycode` nel PATH (codice Pascal nello script: aggiunge e alla disinstallazione toglie la
  cartella; lingua: vedi Lingue), "Apri con Krusty Code" nel menu di file (`*\shell`), cartelle e sfondo delle
  cartelle (`Directory\shell`, `Directory\Background\shell`), "Apri con" per ~70 estensioni
  (`OpenWithProgids` → `KrustyCode.File`, più `Applications\krustycode.exe`). Su Windows 11 le
  voci sono sotto "Mostra altre opzioni": il menu nuovo vuole un pacchetto MSIX firmato. Provato
  qui (installazione silenziosa, verbo del menu su cartella e file). I test di un'installazione
  vanno lanciati nel terminale vero: dentro l'app di Claude registro HKCU e `%LOCALAPPDATA%`
  sono una copia privata.
- **macOS**: "Apri con" del Finder per file e cartelle da `packaging/macos/document-types.plist`
  (`osx.info_plist_exts` di cargo-bundle, che inserisce il **frammento** così com'è nel `<dict>`
  dell'Info.plist: niente intestazione; il workflow lo tiene fermo alla 0.12.0, che ha cambiato i
  nomi dei metadati). I file arrivano con `application:openURLs:`
  (`dock_menu.rs`); il comando "Shell: installa il comando krustycode" scrive
  `/usr/local/bin/krustycode` (`shell_command.rs`; password chiesta con `osascript` se serve).
- `cargo test`/`cargo clippy` **non** aggiornano `target\debug\krustycode.exe`: prima di
  provare l'app a mano serve `cargo build -p editor` (o `cargo run`).
- Su Windows un `krustycode.exe` in esecuzione blocca la ricompilazione di quel profilo
  ("failed to remove file"): va chiuso prima.
- In dev le dipendenze sono compilate con `opt-level = 2` (`Cargo.toml` del workspace),
  altrimenti lo shaping di cosmic-text è troppo lento anche per l'uso normale.
- Le grammatiche tree-sitter sono C compilato con `cc` (serve MSVC su Windows): la
  prima build di `editor-syntax` è lenta, poi resta in cache.

## Struttura

```
Cargo.toml                 workspace (resolver 3, edition 2024, lint condivisi)
packaging/windows/krustycode.iss  installer di Windows (Inno Setup: PATH, menu, "Apri con")
packaging/release/         latest.json (manifest.py), firma (sign.sh), licenze di terzi
packaging/macos/document-types.plist  tipi di documento per l'Info.plist ("Apri con" del Finder)
crates/i18n  (editor-i18n) sys-locale, toml; usato da tutti i crate che hanno testi per l'utente
  lib.rs          LANGUAGES, lingua in uso, macro t!, tf!, n!
  ../locales/     it.toml: inglese = italiano
crates/core  (editor-core) nessuna dipendenza di UI: ropey, regex, unicode-segmentation,
                           unicode-width
  buffer.rs       Buffer: Rope + path + LineEnding; open, serializzazione
  save.rs         salvataggio sicuro: symlink, permessi, fallback sul posto
  save/windows.rs ReplaceFileW (unsafe, vedi Convenzioni)
  line_ending.rs  rilevamento LF/CRLF, normalizzazione
  encoding.rs     Encoding: UTF-8, UTF-16 con BOM, Windows-1252
  columns.rs      Columns: colonne visive di una riga lunghissima, un segno ogni 256 char
  grapheme.rs     confini di grafema su Rope, righe, colonne visive
  selection.rs    Range { anchor, head, horiz }, Selection
  transaction.rs  Change, Transaction (apply, invert, map_pos), Assoc, AppliedTxn
  history.rs      undo/redo con raggruppamento, EditKind, state_id
  movement.rs     Movement e move_head (grafemi, parole, righe, pagine), word_at
  snippet.rs      Snippet LSP: testo con i valori di default, tab stop, $0, rientro
  diff.rs         minimize: modifiche ridotte al minimo (diff di righe, poi di char)
  indent.rs       Indent, Settings (rientro e opzioni di formattazione del documento),
                  detect (dal testo)
  editorconfig.rs proprietà di .editorconfig per un file (sezioni, glob, root)
  search.rs       SearchQuery, Searcher: ricerca riga per riga sul rope (regex)
  folding.rs      Folds (blocchi compressi di una vista), Rows (riga del testo ↔ riga che si vede)
  conflict.rs     conflitti lasciati da git nel testo: trovarli, tenerne una parte
  command.rs      enum Command
  document.rs     Document::execute: unico punto con logica di editing
  document/view.rs  PaneId, View (selezione e tab stop di un pannello)
  editing.rs      Editing: commenti, virgolette e due punti del linguaggio
  document/typing.rs  Invio con rientro, coppie, cancellazione di parole, edit_at
  document/paste.rs   incollare nel rientro del punto (adapt)
  document/lines.rs   rientro, commenti, sposta/duplica/elimina/copia righe
  document/lines_tests.rs  i loro test (`|` cursore, `<>` selezione)
  document/disk.rs  check_disk, reload_from_disk, keep_mine: file cambiato sul disco
  byte_edit.rs    ByteEdit/Point (byte, riga+colonna in byte) da Transaction
  workspace.rs    Workspace (documenti, pannelli con le loro tab, radice, recenti,
                  etichette), find_root
crates/syntax (editor-syntax) tree-sitter 0.27 + grammatiche
  outline.rs      simboli di un file con una query per linguaggio
  language.rs     registro LANGUAGES (estensioni, grammatica, query), for_path
  highlight.rs    NAMES, Highlight (capture → nome con fallback), Span
  brackets.rs     parentesi colorate per livello (`punctuation.bracket.1..3`)
  template.rs     espressioni nell'HTML (`{{ }}`, `@if`, binding) colorate come TypeScript
  syntax.rs       Syntax: edit, parse (budget), ParseJob, highlight_lines,
                  bracket_pair
  tests.rs        incrementale = parse da zero dopo ogni tipo di modifica
  examples/timings.rs  misure su ~12.000 righe di Rust
crates/lsp   (editor-lsp) lsp-types 0.97, serde_json, tokio (runtime proprio)
  transport.rs    framing Content-Length: FrameReader, write_frame
  jsonrpc.rs      Incoming (richiesta, risposta, notifica), builder dei messaggi
  position.rs     Encoding (utf-8/utf-16), to_lsp/from_lsp/advance sul Rope
  uri.rs          percorso ↔ URI file:// (lettere di unità, UNC, percent-encoding)
  log.rs          log dei server (stderr, avvii, traffico se chiesto)
  client.rs       Client: processo o stream, richieste con ID, risposte al server,
                  cancel, initialize, shutdown
  sync.rs         SyncOptions, content_changes (didChange), Versions (risposte vecchie)
  shell_env.rs    PATH della shell di login (app avviata dal Finder); su Windows quello del registro
  watch.rs        Watchers: registrazioni di didChangeWatchedFiles (globset)
  servers.rs      registro SERVERS (comando, linguaggi → languageId), find_program
  install.rs      installazione guidata dei server (rustup, npm, dotnet), find_installed
  manager.rs      Manager: un server per linguaggio e radice, documenti aperti, stato
  bin/fake-lsp.rs server finto per i test (e per provare l'app a mano): anche
                  completamento, firma, formattazione, riferimenti, rename
  tests/process.rs  test con il server finto come processo
crates/config (editor-config) serde, toml 1, directories; nessuna dipendenza di UI
  config.rs       Config tipizzata con default (editor, languages, lsp, files, keys)
  load.rs         lettura, validazione per file, merge globale + progetto, ConfigError
  last_folder.rs  ultima cartella aperta, cartelle recenti, elenco delle finestre aperte
  keys.rs         combinazioni di tasti: Binding, Chord, parsing e Display
  theme.rs        temi: Rgba, Ui/Diagnostics (macro `colors!`), integrati, inherits
  ../themes/      carapace.toml, light.toml ("Light"), vscode.toml ("VS Code") e
                  visualstudio.toml ("Visual Studio 2026"), con include_str!
crates/project (editor-project) ignore, notify-debouncer-full; nessuna dipendenza di UI
  tree.rs         Tree: albero dei file (cartelle lette quando si aprono, ignorati
                  marcati, tastiera, reveal, refresh, rename di cartelle)
  watcher.rs      Watcher (notify con debounce), FsEvent, Filter (.gitignore, .git,
                  file temporanei dei salvataggi; `FsEvent::Git`)
  search.rs       ricerca nei file: overrides (include/escludi), search (ignore
                  parallelo + grep-searcher + Searcher del core), MAX_MATCHES
  kind.rs         tipo di progetto dai file della radice (Cargo.toml, package.json...)
  nest.rs         file che nell'albero stanno sotto un altro (package-lock.json...)
crates/terminal (editor-terminal) portable-pty 0.9, alacritty_terminal 0.26; nessuna
                           dipendenza di UI
  lib.rs          Terminal: shell nel PTY, thread, avvisi (Notice), selezione, mouse
  frame.rs        Frame: istantanea dello schermo con i colori risolti, Palette
  keys.rs         tasti, mouse e incolla nel formato di xterm
  links.rs        indirizzi e percorsi di file nel testo
crates/dap   (editor-dap)  client DAP su tokio; usa framing, log e find_program di editor-lsp
  adapters.rs     adattatori noti (codelldb, lldb-dap, debugpy, netcoredbg), dove trovarli
  build.rs        compilazione prima del debug (cargo, dotnet) e programma prodotto
  targets.rs      programmi di Cargo; dotnet.rs: progetti C# e `launchSettings.json`
  client.rs       richieste ed eventi; types.rs: le parti del protocollo usate
  session.rs      Session: dalla compilazione alla fine del programma
  bin/fake-dap.rs adattatore finto per i test
crates/git   (editor-git) gix 0.91 (sola lettura), similar; nessuna dipendenza di UI
  branch.rs       Branches (locali e remoti, con gix), switch: `git switch` (il programma),
                  delete_branch, rename_branch
  lib.rs          Snapshot (branch, stato dei file), base (testo di riferimento), git_dirs
  diff.rs         Hunk: differenze per righe; revert
  log.rs          Log: ultimi commit con branch, tag e colonne del grafo
  remote.rs       commit (anche amend), push, pull, fetch, discard di un file, l'esecuzione
                  del programma `git` (run, run_with, turn)
  index.rs        staging di file, di tutto e di singole righe (part, stage_hunks)
  stash.rs        modifiche messe da parte: stash, stashes, stash_files, unstash, drop_stash
  operation.rs    Operation (merge, rebase, cherry-pick, revert a metà): proceed, abort
  blame.rs        Blame: da che commit viene ogni riga (`git blame --porcelain`)
  commit.rs       CommitFiles: file cambiati da un commit e i loro due testi
crates/session (editor-session) serde_json; nessuna dipendenza di UI
  lib.rs          Session (formato di session.json), Snapshot (sessione + testi)
  store.rs        Store: la cartella di una sessione, con lock; scrittura atomica
  saver.rs        Saver: il thread che scrive dopo 2 s di inattività (o ogni 10)
crates/log   (editor-log)  tracing, tracing-subscriber; nessuna dipendenza di UI
  lib.rs          init, set_level, recent (ultime righe, per i resoconti)
  file.rs         RotatingFile: `a.log` → `a.1.log` → `a.2.log`, per dimensione
crates/update (editor-update) minisign-verify, ureq (TLS del sistema), semver; nessuna dipendenza di UI
  manifest.rs     latest.json: firma controllata prima di leggerlo, solo versioni più nuove
  fetch.rs        richieste con limiti di tempo e dimensione, hash del pacchetto
  store.rs        Store: la cartella comune alle finestre (scaricato, provato, da riaprire)
  ../keys/        chiavi pubbliche (in uso e di riserva)
crates/app   (editor, bin `krustycode`) iced 0.14, arboard, rfd, nucleo, ignore, trash
  build.rs        su Windows icona e nome del prodotto nell'exe (winresource, rc.exe)
  assets/         icon.png (512), krustycode.ico (PNG 16..256), window.rgba (64×64
                  RGBA grezzo per l'icona della finestra, senza il crate `image`),
                  logo.png (64, il granchio nella barra del titolo: `ui::mark`)
  main.rs         App (Workspace, Syntax per documento, appunti, barra di ricerca,
                  omnibar, chiusure, dialoghi), Message, update/view, subscription
  background.rs   thread con nome: run (None se va in panic), guard, report
  logs.rs         avvio dei log, livello, "Apri log" e "Apri log LSP"
  crash.rs        panic hook: avviso (altri thread) o resoconto e copie (UI)
  session.rs      istantanea dopo ogni messaggio, ripristino, cambio di cartella
  mac_menu.rs     macOS: toglie "Quit" dal menu di sistema (Cmd+Q passa dall'app)
  dock_menu.rs    macOS: cartelle recenti nel menu del Dock e file aperti dal Finder
                  (`application:openURLs:`; runtime ObjC, unsafe)
  shell_command.rs  il comando `krustycode` su macOS (script in /usr/local/bin)
  jump_list.rs    Windows: cartelle recenti nella jump list (COM, unsafe)
  frame_times.rs  tempi di disegno a schermo (comando `view.frame_times`)
  huge.rs         file enormi: quali sono, niente colori né LSP
  commands.rs     registro dei comandi: Cmd, id, etichetta, ambito, tasti di default
  keymap.rs       Keymap (default + [keys]), chord, risoluzione; modificatore primario
  ui/             kit dell'interfaccia: font e misure (tokens), icone, comandi, superfici
  titlebar.rs     finestra senza decorazioni: barra del titolo, bordi per ridimensionare
  mac_window.rs   macOS: nasconde i tre pulsanti nativi
  omnibar.rs      omnibar (Ctrl+Shift+K): file, comandi, simboli, righe; temi e posizioni
  outline.rs      struttura del file (LSP o tree-sitter), breadcrumb
  tabs.rs         barra delle tab di un pannello
  panes.rs        split: griglia dei pannelli (pane_grid), focus, trascinamento tab
  terminal.rs     pannello dei terminali: tab, avvio delle shell, focus, copia/incolla
  ui_test.rs      solo test: l'App vera senza finestra (eventi, focus, screenshot)
  editing_test.rs solo test: digitazione, click, Ctrl+A, Salva con nome
  files_test.rs   solo test: salvare, chiudere, uscire senza perdere lavoro
  git.rs          stato del repository, modifiche dei documenti, popup "Ripristina"
  git/log.rs      elenco dei commit nella vista GIT, con il grafo e i loro file
  git/past.rs     confronto di un file di un commit con il genitore
  git/branch.rs   cambio di branch: elenco nell'omnibar, `git switch` in un thread; elimina, rinomina
  git/conflicts.rs  file in conflitto: barra sopra l'editor, scelta della versione
  git/operation.rs  merge o rebase a metà: Continua e Interrompi in cima alla vista GIT
  git/auto_fetch.rs  fetch automatico (`[git] fetch_every`)
  git/remote.rs   commit e amend (in cima alla vista GIT), push, pull, fetch, stash; git_task
  git/blame.rs    autore della riga del cursore nella barra di stato, e il suo commit
  git/menu.rs     menu di un file modificato nella vista GIT (scarta, staging, HEAD...)
  watch.rs        file watcher nell'app: albero, tab, conflitti, config, LSP
  problems.rs     tab "Problemi" del pannello in basso: diagnostiche di tutti i file
  preview.rs      anteprima del Markdown a lato (Ctrl+K Ctrl+V): blocchi, link, immagini
  project_search.rs  vista "Cerca" della barra laterale: risultati in streaming,
                  anteprima della sostituzione, Sostituisci tutto
  file_tree.rs    barra laterale: albero, splitter, menu contestuale, operazioni
                  sui file (nuovo, rinomina, cestino, copia percorso)
  file_tree/undo.rs  annullare eliminazioni, spostamenti e rinomine nell'albero
  dialog.rs       dialoghi di file rfd asincroni con la finestra come parent
  modal.rs        modale disegnato dall'app: conferma di chiusura, errori, resoconti
  menu.rs         menu disegnati dall'app (logo, progetto, "⋯" dei pannelli)
  picker.rs       i file per l'omnibar: scan con ignore, matching con nucleo
  theme.rs        AppTheme: palette di iced, colori di UI e diagnostiche, SyntaxTheme
  search_bar.rs   barra cerca/sostituisci (widget iced normali), conteggio asincrono
  widget/mod.rs   EditorView: widget custom (disegno, input, scroll, IME)
  widget/long.rs  Piece: il layout di una riga, o del solo pezzo visibile se è lunghissima
  widget/diff.rs  DiffView: due testi affiancati in sola lettura (confronto di git)
  widget/inlay.rs Slots: gli inlay hint nello shaping di una riga, byte ↔ byte
  widget/fold.rs  Fold: la parte sotto un titolo si apre e chiude con un'animazione e si ridimensiona
                  (commit, struttura)
  widget/row_tools.rs  righe strette: testo che finisce con "…", pulsanti sotto il mouse
  widget/terminal.rs TerminalView: disegno della griglia, tasti e mouse → TermEvent
  widget/layout.rs TextStyle (font, metriche, shaping colorato), LineLayout, LineCache
  lsp.rs          Lsp: Manager, eventi dei server, progress, messaggi; sync_lsp
  status_bar.rs   barra di stato (linguaggio, riga:col, server, conteggi, messaggio)
  diagnostics.rs  Diagnostics: salvate in char per documento, mappate a ogni modifica
  popup.rs        popup dell'editor: diagnostiche e hover
  hover.rs        richiesta hover, annullamento, contenuti → Markdown
  markdown.rs     Markdown semplice (pulldown-cmark) → blocchi per rich_text
  goto.rs         go-to-definition, Ticket, salto centrato, cronologia
  link.rs         Ctrl sopra un simbolo: richiesta di definizione, range del link
  nav.rs          cronologia delle posizioni (Alt+←/→)
  swipe.rs        macOS: pulsanti laterali mandati come swipe (AppKit, unsafe)
  completion.rs   completamento: Session, filtro nucleo, resolve, accettazione
  format.rs       formattazione (Shift+Alt+F, al salvataggio)
  references.rs   riferimenti (Shift+F12) nell'elenco di posizioni
  rename.rs       rename (F2): campo in linea
  occurrences.rs  altre occorrenze del simbolo sotto il cursore (LSP o parole uguali)
  code_action.rs  code action (Ctrl+.): elenco, resolve, comandi, workspace/applyEdit
  pull.rs         Pull: dati del server per documento visibile, richiesti quando cambiano
  inlay_hints.rs  inlay hint: etichette, spostate dalle modifiche
  semantic.rs     semantic tokens: decodifica, colori, sopra quelli di tree-sitter
  workspace_edit.rs  WorkspaceEdit su più file (rename, code action, applyEdit)
  signature.rs    signature help: popup con il parametro attivo
  settings.rs     configurazione nell'app: caricamento, rientro per documento,
                  server da config, "Apri il file delle impostazioni" (con file di esempio)
  settings_ui.rs  impostazioni con controlli (Ctrl+,) in un dialogo
  single.rs       istanza unica: un percorso passa a una finestra già aperta
  debug.rs        debug nell'app: breakpoint, avvio, passi, tab "Debug" (e debug/)
  lightbulb.rs    lampadina nel gutter: code action al cursore
  update.rs       aggiornamenti: quando cercarli, pillola, riavvio, installazione all'avvio
  feedback.rs     "Segnala un problema…": modulo di GitHub, resoconto di un crash ripulito
  welcome.rs      pagina di benvenuto e pannello vuoto (niente tab untitled)
```

## Core

### Unità di misura (non confonderle)
- **char**: tutti gli offset del core (`Range`, `Change`, `Command::SetCursor`).
- **grafema**: il cursore si muove e cancella per grafemi (`é` combinata, emoji ZWJ,
  bandiere = un passo). `grapheme.rs` usa `GraphemeCursor` sui chunk del rope.
- **colonna visiva**: celle monospace (unicode-width, tab stop `TAB_WIDTH = 4`). Serve
  solo per la colonna desiderata su/giù.
- **byte**: verso cosmic-text, tree-sitter (e in futuro LSP); si converte con
  `Rope::char_to_byte`, `line_to_byte` & co. (O(log n)). Le colonne di tree-sitter
  (`Point`) sono **byte dall'inizio della riga**, non char.

### Modello
- `Buffer`: in memoria il testo usa **solo `\n`**. ropey è compilato senza
  `unicode_lines`/`cr_lines`, quindi solo LF conta come fine riga. In apertura lo stile
  (LF/CRLF, il più frequente vince) è rilevato e i CRLF diventano LF; i CR isolati
  restano caratteri. Al salvataggio si riscrive con lo stile originale.
- File mancante → buffer vuoto legato a quel percorso (lo crea il primo salvataggio).
  File illeggibile o binario → errore, non si apre.
- **Codifica** (`encoding.rs`): UTF-16 (con il BOM), UTF-8, altrimenti, se il contenuto sembra testo,
  Windows-1252, che dà un carattere a ogni byte: salvare riscrive gli stessi byte anche se la
  codifica vera era un'altra. Si salva nella codifica del file; un carattere che non ha ferma il
  salvataggio, con il file intatto ("File: converti in UTF-8", `file.convert_to_utf8`). È nella
  barra di stato e nelle copie della sessione. Lo staging di singole righe vuole UTF-8.
- Salvataggio (`save.rs`): `.<nome>.<pid>.tmp` nella stessa cartella → `sync_all` →
  sostituzione dell'originale; il tmp viene rimosso se qualcosa fallisce. La
  sostituzione è `rename` su Unix e per i file nuovi; su Windows, se il file esiste,
  è `ReplaceFileW` (`save/windows.rs`), che conserva ACL esplicite, attributi
  (nascosto, sistema...), alternate data streams e data di creazione. Sui file system
  che non lo supportano (`ERROR_INVALID_FUNCTION`/`ERROR_NOT_SUPPORTED`: FAT, alcune
  condivisioni di rete) si ripiega sul `rename`. Se l'originale o il temporaneo è aperto da un
  altro programma (antivirus, indicizzatore: succede subito dopo la scrittura;
  `ERROR_SHARING_VIOLATION`, `ERROR_UNABLE_TO_REMOVE_REPLACED`) si riprova fino a 10 volte ogni 50 ms. Se si ferma a
  metà (`ERROR_UNABLE_TO_MOVE_REPLACEMENT(_2)`: l'originale non c'è più e il testo nuovo è
  solo nel temporaneo, che verrebbe cancellato) il temporaneo va al suo posto con `rename`. Prima della sostituzione:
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
    Prima di troncare si copia il file accanto (o nella cartella temporanea): se la
    scrittura fallisce il contenuto torna com'era; se non si riesce, l'errore dice dov'è
    la copia. Senza copia il file non viene toccato.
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

### Documento e viste (`document/view.rs`)
- `Document` = testo, undo, stato del disco. Quello che dipende da **chi guarda** sta in
  `View { selection, tab_stops }`, una per `PaneId` (`views: BTreeMap`); lo scroll è nel
  widget. `selection(pane)`, `execute(pane, cmd, ctx)`.
- Tutte le modifiche passano da una sola `apply`, che sposta con `map_pos` le selezioni e
  i tab stop di **tutte** le altre viste. L'undo è del documento: ripristina la selezione
  salvata solo nella vista che lo esegue, le altre vengono mappate. Cambiare vista chiude
  il gruppo di undo.
- `Document::replace(edits, now)`: modifiche che non vengono da una vista (rename,
  formattazione, sostituisci nel progetto, ricarica dal disco).
- `revision` cresce di uno per transazione; `map_line(revision, riga)` porta una riga da
  una revisione vecchia (ultime 64) a quella attuale: serve a tenere ferma una vista
  inattiva mentre si scrive in un'altra.

### Workspace (`workspace.rs`)
- `Workspace { root, entries, panes: Vec<Pane { id, tabs, active }>, focused, recent }`.
  Un documento resta aperto finché una tab di un pannello lo mostra. C'è sempre almeno
  un pannello con almeno un documento: chiudendo l'ultimo ne nasce uno vuoto. `DocId` e
  `PaneId` non sono riusati.
- **Pannello vuoto** (`welcome.rs`, solo nell'app: il core non cambia): se l'unica tab di un
  pannello è un buffer `is_pristine` non chiesto con Ctrl+N (`Welcome::asked`), il pannello
  non mostra tab, breadcrumb, editor (`Edit`/`Pointer` scartati) né riga/colonna nella barra
  di stato, e il titolo è senza `untitled`. Al suo posto la pagina di benvenuto
  (`Welcome::over`, aperta all'avvio se il pannello è vuoto; Esc o × la chiudono; "Aiuto:
  benvenuto" la riapre sopra qualsiasi pannello) o, chiusa, qualche suggerimento. La pagina
  si chiude da sola quando nel pannello arriva un altro documento. Ctrl+N mostra quel
  buffer invece di crearne un secondo. Nei test della UI: Ctrl+N prima di scrivere in un
  workspace senza file.
- `split()` apre un pannello con il documento attivo (stessa selezione); chiudere
  l'ultima tab di un pannello lo chiude, se ce ne sono altri; `move_tab` sposta una tab
  con la sua vista. La conferma per un documento modificato serve solo chiudendo la sua
  **ultima** tab.
- `open(path)`: percorsi resi assoluti con `std::path::absolute` (niente `\\?\` di
  `canonicalize` su Windows, per la UI), confrontati per **percorso canonico**: un file
  già aperto viene attivato. Un buffer vuoto mai toccato (`Document::is_pristine`)
  nella tab attiva viene sostituito invece di restare.
- Nuove tab subito dopo quella attiva; chiudendo la tab attiva si attiva quella a
  destra, altrimenti quella a sinistra.
- `close(id)` → `NeedsConfirmation` se `Document::needs_saving` (modificato, o file
  eliminato dal disco: è l'unica copia), e non chiude; `force_close` scarta.
- `labels()`: nome del file; percorso relativo alla radice (con `/`) se due tab hanno
  lo stesso nome; buffer senza file `untitled`, `untitled-2`... (il numero libero più
  basso).
- `recent`: percorsi aperti o attivati, il più recente prima (max 100).
- `set_root(cartella)` (Apri cartella, Ctrl+K Ctrl+O): cambia solo la radice; le
  tab aperte restano, con etichette relative alla nuova radice (o percorso
  completo se ne sono fuori). L'omnibar aperta viene chiusa.
- **Nessuna cartella** (`Workspace::without_root`, `root()` → `None`): senza
  argomenti `start_root` prende la cartella corrente solo se l'ha scelta l'utente (un terminale):
  non la radice del disco (il Finder avvia le app in `/`, e osservarla la leggeva tutta) né, su
  Windows, la cartella dell'exe o una di sistema (`is_chosen`: barra delle applicazioni, menu
  Start). Altrimenti riapre l'ultima cartella usata, o nessuna: la barra laterale mostra "Apri
  cartella", Ctrl+P e le impostazioni del progetto un messaggio nella barra di stato,
  l'LSP usa `find_root` del file. L'ultima cartella è in `data_local_dir()/last_folder`
  (`config/src/last_folder.rs`), scritta all'avvio e da "Apri cartella".
- `find_root(path)`: l'antenato più vicino con `.git` (cartella o file, per i
  worktree), altrimenti la cartella stessa.

### Da transazioni a `ByteEdit` (`byte_edit.rs`)
- `ByteEdit { start/old_end/new_end _byte, _point }` = `tree_sitter::InputEdit` (e il
  formato delle posizioni LSP utf-8). Nessuna dipendenza da tree-sitter nel core.
- `Transaction::byte_edits(old_rope)`: le `Change` sono in coordinate di prima e
  disgiunte, quindi si emettono **dall'ultima alla prima**: ognuna è valida nel testo
  in cui quelle più avanti sono già applicate, senza accumulare spostamenti (la stessa
  regola di `apply`). Inizio con `char_to_byte`/`byte_to_line`; le fini vecchia e
  nuova si calcolano dai testi `deleted`/`inserted` (byte e `\n` contati), senza
  rileggere il rope. Più modifiche nello stesso punto (inserimenti + cancellazione)
  funzionano perché anche lì si va all'indietro.
- `apply_with_edits`: oltre `MAX_FINE_EDITS = 64` modifiche (sostituisci tutto) una
  sola modifica che le copre tutte; la fine nuova è `map_pos(fine_vecchia, After)` sul
  rope dopo l'applicazione.
- `Document::track_changes()` attiva la registrazione; **tutte** le modifiche del testo
  passano dalla funzione `apply` di `document.rs` (edit, replace, undo e redo tramite
  `History::undo_with`/`redo_with`); `take_changes()` le consegna in ordine come
  `AppliedTxn { before, after, txn }` (rope prima e dopo: cloni O(1)). Da qui
  `byte_edits(&changes)` per tree-sitter, `didChange` per LSP, la mappatura di
  diagnostiche e cronologia: **un solo consumatore** (`App::sync_docs`) le distribuisce.

### Ricerca (`search.rs`)
- Una sola `regex::Regex` per tutte le modalità: testo normale con `regex::escape`,
  maiuscole/minuscole con `case_insensitive` (case folding Unicode semplice).
- Si cerca **riga per riga** senza il `\n` finale: `rope.line(i)` → `Cow<str>` (presa
  in prestito se la riga sta in un chunk, copiata solo se ne attraversa due). Mai una
  `String` dell'intero file. Byte → char contando i char della riga in modo incrementale.
- Quindi un'occorrenza non attraversa un fine riga, tranne se la query lo contiene (`\n` in una
  regex, o un testo su più righe: `is_multiline`): solo allora si cerca in una copia di tutto il
  testo. `find_in_lines` in quel caso non trova niente: il widget disegna le occorrenze del
  contatore (`search_marks`). `^` e `$` valgono per riga; in ciò che sostituisce una regex `\n`,
  `\t` e `\\` si traducono. Le occorrenze vuote (`^`, `a*`) sono ignorate.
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

### Completamento e snippet (`snippet.rs`, `Command::Complete`)
- `Snippet::parse`: `$1`, `${1:default}`, `${1|a,b|}` (prima scelta), variabili e
  trasformazioni (testo di default), `\$ \} \\`; i mirror (`$1` ripetuto)
  prendono il default del segnaposto. Una parte malformata resta testo. Il testo
  inserito prende il rientro della riga del cursore (`indented`).
- `Completion { before, after, snippet, extra }`: su **ogni cursore** si tolgono
  `before` char prima e `after` dopo (sui cursori secondari solo se il testo coincide
  con quello del primario, come VS Code) e si inserisce lo snippet; `extra` (gli
  `additionalTextEdits`, es. import) entrano nella **stessa transazione** se non
  toccano le modifiche dei cursori. Una voce di undo.
- Tab stop: `Document::tab_stops` (range di ogni stop su tutti i cursori, mappati
  con inizio `Before` e fine `After`). Tab va allo stop successivo (all'ultimo lo
  snippet finisce), Shift+Tab al precedente, Esc (`LeaveSnippet`) esce; esce anche
  quando il cursore primario lascia lo snippet o con un comando che non è di
  editing o movimento. Uno snippet dentro uno snippet sostituisce il primo (se non
  ha stop, il primo resta).
- `diff::minimize(rope, modifiche)`: per la formattazione; diff di righe con
  `similar` (Myers, scadenza 100 ms), poi di char nei blocchi sostituiti. Così i
  cursori fuori dal testo cambiato non si muovono.

### Digitazione e righe (`document/typing.rs`, `document/lines.rs`)
- `Editing` (commento, virgolette, `colon_indents`, `auto_close`) lo dà l'app con `set_editing` in
  `sync_prefs`, da `language::editing(nome)`: un linguaggio nuovo va aggiunto anche lì. Il default
  non chiude niente (così i test del core).
- Invio: il rientro della riga **prima del cursore**, un livello in più dopo `( [ {` (o `:` in
  Python); la chiusura subito dopo va su una riga sua; una riga di soli spazi resta vuota.
  Una chiusura scritta per prima sulla riga torna al rientro della riga che apre (al più
  100.000 char indietro; contano anche le parentesi in stringhe e commenti).
- Coppie: niente prima di una parola, e per le virgolette neanche dopo (apostrofi). Le chiusure
  inserite dall'editor sono in `View::auto_closed` finché il cursore resta prima di loro sulla
  riga: solo quelle si saltano scrivendole e si cancellano con Backspace. Con tutte le
  selezioni non vuote la coppia le circonda. `[editor] auto_close_brackets`.
- Tag (`Editing::tags`, HTML): `>` che chiude un tag di apertura inserisce anche quello di chiusura
  (non per `br`, `input`..., né se è già sulla riga); Invio dopo un tag rientra, e tra i due tag va
  su tre righe. Dipende da `auto_close_brackets`, tranne il rientro. `</` si completa con il
  nome del tag più interno ancora aperto (`unclosed`).
- `Tags::Jsx` (JavaScript, TSX): un `<` subito dopo un nome è un tipo o un confronto, non un tag;
  si saltano le `{}` e i valori degli attributi; `<>` si chiude con `</>`. Niente tag in stringhe e
  commenti (`Syntax::in_literal`, chiesto da `edit_in_language`). `a <b>` con lo spazio inganna.
- **Incollare** (`paste.rs`, `Editing::paste_indent`: linguaggi noti tranne il Markdown, e
  `[editor] indent_on_paste`): le righe si spostano tutte insieme nel rientro prima del cursore (o
  della riga, dopo del codice; in colonna 0 quello del testo che c'è, o delle righe sopra). La
  prima riga copiata a metà non dice dov'era: si deduce dalle altre. Tab e spazi si convertono, la
  larghezza dei livelli no. In colonna 0 di una riga vuota Python e YAML restano com'erano (lì il
  rientro dice a che blocco si appartiene). Con una riga per cursore, o oltre 1 MB, niente.
- I comandi sulle righe lavorano su `blocks` (righe toccate, blocchi adiacenti uniti; una
  selezione che finisce a inizio riga non la tocca), una transazione e un undo. Tab rientra se
  la selezione tocca più righe, altrimenti la sostituisce; Shift+Tab (`BackTab`) fuori da uno
  snippet toglie un livello.
- Copia e taglia senza selezione: le righe dei cursori; `App::copied_lines` ricorda il testo, e
  incollarlo (`PasteLines`) lo mette sopra la riga del cursore.
- `SelectUnits { unit, origin, pos }`: doppio/triplo click e trascinamento per parole o righe.
  Dopo Ctrl+A il widget non segue il cursore (`State::hold`) finché tutto resta selezionato.

### Blocchi compressi (`folding.rs`)
- Un blocco è deciso dal **rientro**, quindi vale per ogni linguaggio: le righe più rientrate sotto
  una riga; quella che chiude resta visibile, e una `{` da sola (C#) appartiene alla riga prima.
- `Folds` sta nella `View` (range in char, seguono le modifiche): uno split lo copia, la sessione
  no. `Document::rows(pane)` dà `Rows`: chi disegna o misura in verticale passa sempre da lì
  (`row_of`, `line_of`), mai dal numero di riga.
- I cursori saltano i blocchi compressi; tutto ciò che finisce dentro (salto, ricerca, undo) li
  apre, tranne Ctrl+A. Spostare, duplicare o eliminare una riga compressa agisce solo su quella.
- Freccia nel gutter (quelle aperte solo con il mouse sopra) e `…` dopo la riga compressa. Tasti:
  Ctrl+Shift+[ / ], Ctrl+K Ctrl+L (alterna), Ctrl+K Ctrl+0 (tutti), Ctrl+K Ctrl+J (riapre tutti).

### Comportamenti scelti
- Home "intelligente": primo carattere non blank, poi colonna 0 (alterna).
- Su dalla prima riga → inizio documento; giù dall'ultima → fine documento (la colonna
  desiderata resta).
- Ctrl+←/→: classi word (alfanumerici e `_`, anche accentati), spazi, punteggiatura;
  a inizio/fine riga attraversano il `\n`.
- Sinistra/destra senza Shift su una selezione la chiudono sul bordo.
- Backspace/Canc cancellano un grafema intero (anche `e` + accento combinante).
- Tab (senza più righe selezionate) inserisce il rientro del documento (`Document::settings`): una tabulazione,
  oppure spazi fino al livello successivo della colonna visiva (2 spazi a colonna 3
  con rientro 2 → 1 spazio), come VS Code; su una selezione la sostituisce.
  Il testo inserito (incolla, IME) è normalizzato: CRLF e CR → LF.
- Rientro del documento (`indent::Settings::for_file`), calcolato in
  `Document::open` e a ogni `save_as`: `.editorconfig` (`indent_style`,
  `indent_size`, anche `tab`, `tab_width`) dove lo dice, il resto dal testo
  (`indent::detect`: tab se prevalgono, altrimenti la variazione di rientro più
  frequente tra righe consecutive, 2..8 spazi, a pari merito 4; senza righe
  rientrate 4 spazi). Con solo `indent_size` lo stile viene dal testo. Lo usano Tab,
  il rientro delle righe degli snippet e la formattazione.
- `.editorconfig` (`editorconfig.rs`): file letti dalla cartella del file verso
  l'alto fino a `root = true`, i più vicini vincono, nello stesso file l'ultima
  sezione; glob `*` `**` `?` `[..]` `[!..]` `{a,b}` `{1..3}` tradotti in `Regex`
  (senza `/` valgono a ogni livello; maiuscole ignorate su Windows); `unset`
  toglie una proprietà. `end_of_line` vale al salvataggio; `charset` solo per i file nuovi o di soli
  caratteri ASCII: gli altri tengono la loro codifica. Letti solo all'apertura: modificarli vale per i file
  aperti dopo.
- `SetCursor` (click) riduce la selezione a un solo range e aggancia la posizione al
  confine di grafema.

## Configurazione (`crates/config`, `app/src/settings.rs`)
- File: globale in `ProjectDirs::config_dir()` (`%APPDATA%\krustycode\config\config.toml`
  su Windows, `~/.config/krustycode/` su Linux), di progetto `.krustycode/config.toml`
  nella radice. Il nome è `editor_config::APP_NAME` (un solo punto).
- Migrazione dal nome vecchio (`editor`): `editor_config::migrate`, chiamata da
  `load_settings`, rinomina la cartella globale (con i temi; su Windows toglie anche
  `%APPDATA%\editor` se resta vuota) e `.editor/` della radice, solo se contengono
  `config.toml` o `themes/` e la nuova non esiste. Messaggio nella barra di stato,
  albero riletto. Il test copre solo quella di progetto (la globale toccherebbe la
  configurazione vera); la globale non è stata provata a mano (su questa macchina
  non esisteva).
- Ogni file è validato **da solo** con `toml::from_str::<Config>` (così l'errore ha
  file, riga, colonna, la riga incriminata e il campo: `deny_unknown_fields`, i range
  con `deserialize_with`, le combinazioni di tasti parsate in deserializzazione). Un
  file con errori è ignorato per intero; poi le tabelle TOML valide si uniscono
  (tabelle chiave per chiave, array sostituiti: il progetto vince) e si deserializza
  il risultato. Errori → modale all'avvio e su stderr.
- Rientro (`indent::Prefs`, `Document::set_prefs`): `.editorconfig` > testo (se
  `detect_indentation` e ci sono righe rientrate) > `[languages.x]` > `[editor]`.
  `App::sync_prefs` li ricalcola per (generazione della config, percorso).
- `format_on_save`: linguaggio > editor > default (solo Rust). Server LSP:
  `[languages.x] lsp = { command, args }` messi **prima** dei default
  (`servers::defaults()`, ora `ServerConfig` di proprietà in `Arc`); i server già
  avviati con la stessa configurazione restano (`Manager::set_registry`).
- `Config::language` ignora le maiuscole e accetta `sharp` per `#`: `[languages.csharp]`
  vale per C# (altrimenti servirebbe `[languages."C#"]`).
- Font: `widget::Font` passato a `EditorView::font`; se cambia, il widget rifà il
  `TextStyle` e svuota la `LineCache`. Una famiglia non installata ricade su
  quello incluso.
- **Impostazioni con controlli** (`settings_ui.rs`, Ctrl+, = `settings.open`, anche nel
  menu): un dialogo al centro della finestra, sopra un velo; Esc, ×, Ctrl+, o un clic fuori lo
  chiudono e la tastiera torna a chi l'aveva. Finché è aperto i tasti non arrivano a ciò che sta
  dietro; un comando lo chiude prima di partire. Il campo in cima ha la tastiera all'apertura e filtra
  (`SettingsUi::sections`): tutte le parole, in titolo, descrizione, scelte, sezione o nome nel file. Globali / Progetto: i
  valori mostrati sono quelli che valgono in quell'ambito (il file globale da solo, oppure
  unito al progetto). Ogni scelta (`segmented`) o campo (Invio) scrive **una chiave** nel
  file dell'ambito con `toml_edit` (`set_key`: commenti e resto restano; un file mancante
  nasce da `example()`), dopo aver validato il risultato con `from_sources`: un errore resta
  sotto il controllo e il file non cambia. Poi `load_settings` subito. ↺ toglie la chiave
  dal file; nel globale una nota dice quali chiavi il progetto sovrascrive. Il tema apre
  l'elenco dell'omnibar (sempre globale). Linguaggi, server e scorciatoie restano nel file
  ("Apri il file").
- "Apri il file delle impostazioni" (`settings.open_file`) e quello del progetto: aprono il
  file, creandolo con `settings::example()`, nella lingua in uso (tutto commentato; un test verifica che resti
  valido anche scommentato).

## Aspetto (`ui/`, temi, `docs/design/`)
Regole per ogni vista nuova:
- **Nessun colore fuori dal tema**: `theme::color(theme.ui.…)`. Lo verifica il test
  `no_color_is_written_by_hand`; le conversioni stanno solo in `app/src/theme.rs`.
- **Solo componenti del kit** (`ui::`): `action`, `icon_button`, `pill`, `chip`, `segmented`,
  `tab`, `field`, `list_row`, `kbd`, `badge`, `caption`, `matched`, `pane`, `popover`,
  `divider`, `scrim`, `tip`, `clipped`, `fold_title`; le liste che scorrono usano `list_bar` (la barra accanto alle
  righe, non sopra). Se manca qualcosa si aggiunge al kit, non nella vista.
- **Spazi multipli di `GRID` (4 px)** o della sua metà; `GAP` (8) tra i gusci e intorno. Raggi: 8
  comandi, 12 gusci e popup, 16 omnibar, pillole. Ombre solo su ciò che galleggia.
- Arancio = attivo, focus, marchio; **mai uno stato**. Sull'arancio pieno solo `on_accent`
  (scuro). `accent_deep` mai sotto o come testo. Testo con contrasto ≥ 4,5:1 in tutti i temi integrati
  (test `text_is_readable`).
- Font inclusi: Inter (interfaccia: 11/12/13/14) e JetBrains Mono (codice 13,5/22). Mai
  widget, decorazioni, icone o emoji di sistema: l'aspetto è lo stesso ovunque. Icone = Lucide
  in `assets/icons`, nell'elenco di `ui/icon.rs`. Quelle dei file (albero, tab, ricerca, git, problemi,
  omnibar: `ui::file_mark`) sono di Seti, come in VS Code: SVG in `assets/icons/files`, scelti dal nome
  in `ui/file_icon.rs`, colori in `[icons]` dei temi; le cartelle hanno solo la freccia. Unica immagine a colori: il marchio
  (`ui::mark`, `assets/logo.png`) nella barra del titolo; `Icon::Logo` (le graffe) resta nella
  pagina di benvenuto.
- Niente transizioni: i `button` di iced 0.14 non ne hanno e servirebbero widget nostri.

Finestra (`titlebar.rs`): Windows e Linux `decorations: false`, con bordi nostri per ridimensionare;
su macOS la finestra resta "titled" ma con barra trasparente e pulsanti nativi nascosti, perché
winit non ridimensiona quelle senza bordi. Il menu File si apre dal logo.

Struttura (`outline.rs`): `documentSymbol` del server, altrimenti la query di tree-sitter; i simboli
seguono le modifiche fino alla risposta dopo. L'elenco costruisce solo le righe visibili (`Outline::top`,
aggiornato da `on_scroll`): con migliaia di simboli costava ~6 ms per frame. Barra laterale STRUTTURA (sotto l'albero; il titolo la chiude con `Fold::below`, che limita la parte sotto invece di quella sopra, e la stessa animazione dei commit) e breadcrumb. Messaggi delle
diagnostiche a fine riga: `[editor] inline_diagnostics`.

## Lingue (`crates/i18n`)
- Nel codice c'è il testo in **inglese**, che è anche la chiave; ogni altra lingua è un file di
  `locales/`. Ciò che vi manca si vede in inglese.
- Ogni testo per l'utente passa da `t!("Open File")`, o da `tf!("{n} results", n)` (nomi e mai `{}`: chi
  traduce può cambiare l'ordine; un nome sbagliato non compila). Nelle costanti `n!("…")`, tradotto con
  `editor_i18n::text` quando si mostra. Mai comporre una frase con pezzi tradotti. Restano fuori
  log, nomi di tasti, id e l'errore di serde sui colori dei temi (`expecting` vuole una costante).
- Due sensi con le stesse parole inglesi: un contesto che non si vede, `t!("Update##title")`. Attenzione
  anche al contrario: "Annulla" è `Undo` nei comandi e `Cancel` nei dialoghi.
- Il test `catalogs_are_complete` legge i sorgenti: frasi mancanti, non più usate, segnaposto diversi.
- **Lingua in uso** (`settings::choose_language`, all'avvio e a ogni `load_settings`): `language` del
  file globale, `language.txt` accanto all'exe (lo scrive l'installer), sistema, inglese. Cambia
  subito, perché i testi si chiedono a ogni `view`.
- Finché nessuno la imposta è l'italiano: solo nei test, che cercano i testi italiani. Per guardare gli
  screenshot in un'altra lingua `KRUSTY_LANG=en` (i test che cercano un testo falliscono).
- Una lingua nuova: il suo file, una voce in `LANGUAGES`, in `[Languages]` e `[CustomMessages]`
  dell'installer e, se si vuole, il file di impostazioni di esempio (`app/assets/settings/`). I plurali
  sono solo "uno" e "molti", con frasi separate: russo o polacco vorrebbero altro.

## Temi (`config/src/theme.rs`, `app/src/theme.rs`)
- Un tema è `name`, `inherits` (default "Carapace"), `[ui]`, `[syntax]` (capture →
  colore, fallback al genitore), `[diagnostics]`, `[terminal]`, `[git]`, `[icons]`; colori `#rrggbb`/`#rrggbbaa`.
  `Ui`/`Diagnostics` e le loro versioni parziali (tutto `Option`, come nel file)
  nascono da una sola lista di campi (macro `colors!`). I temi integrati devono
  essere completi (test); quelli dell'utente (`config_dir/themes/*.toml`, in ordine
  di nome: un tema può ereditare da quelli prima) prendono le chiavi mancanti dal
  tema di `inherits`; uno con il nome di un integrato lo sostituisce.
- `AppTheme`: `ui`, `diagnostics`, `git`, `syntax` sono i colori da usare. `iced::Theme` è
  costruito dagli stessi valori, ma solo per i default dei widget: non leggerne la palette.
  "Scuro" e "Chiaro" sono i nomi vecchi di "Carapace" e "Light" e valgono ancora (`shown_name`: in
  italiano si vede "Chiaro"). Le chiavi di `[ui]` non più usate sono
  accettate e ignorate (`colors!`, "no longer used").
- Le `LineCache` contengono layout già colorati: `AppTheme::generation` cambia a
  ogni tema e il widget svuota la cache. I blocchi Markdown di hover e
  documentazione sono colorati quando arrivano (un cambio di tema vale dai
  successivi).
- Tema sconosciuto nella configurazione → errore con l'elenco dei temi, e "Carapace".

## Syntax (`crates/syntax`)

### Linguaggi (`language.rs`)
- Versioni: `tree-sitter 0.27`, grammatiche `tree-sitter-rust 0.24`, `-toml-ng 0.7`
  (`tree-sitter-toml` è ferma a una versione vecchia), `-json 0.24`, `-md 0.5`,
  `-python 0.25`, `-javascript 0.25`, `-typescript 0.23`, `-c-sharp 0.25`, `-html 0.23`, `-css 0.25`,
  `-scss 1.0`, `-yaml 0.7`, `-bash 0.25`. Le grammatiche dipendono solo da `tree-sitter-language`
  (tranne `-scss`, che dipende da `tree-sitter`: aggiornandolo ce ne deve restare una sola versione): sono compatibili se la loro ABI (14 o 15) è in
  `MIN_COMPATIBLE_LANGUAGE_VERSION..=LANGUAGE_VERSION` (13..=15). Il test
  `every_language_loads` lo verifica.
- Aggiungere un linguaggio = una voce in `LANGUAGES` (nome, estensioni, nomi di file,
  `fn() -> Language`, query concatenate). Query compilata alla prima apertura
  (`OnceLock`); se non compila, errore su stderr e nessun highlighting.
- **Rilevamento** (`language::detect`, nell'app `doc_language`): nome del file o estensione,
  altrimenti il contenuto: shebang della prima riga (`python3.12`, `env -S node`, `deno` →
  TypeScript) o modeline di vim (`vim: ft=`) o Emacs (`-*- mode: x -*-`) nelle prime o ultime
  5 righe (solo i primi 512 char). Lo usano syntax, LSP, barra di stato, rientro, formattazione
  e anteprima, e si ricalcola dopo ogni messaggio: un buffer senza nome prende il linguaggio
  appena compare una modeline o uno shebang. `DocSyntax` è legata al linguaggio, non al
  percorso. Niente rilevamento "statistico" (JSON incollato in un buffer senza nome resta testo).
- TypeScript/TSX: query di TS **prima** di quelle di JS (e JSX): vince il primo pattern.
- **Strati** (`LanguageConfig::with_layers`): un linguaggio dentro certi nodi di un altro, con un
  albero suo analizzato solo lì (`set_included_ranges`) dopo ogni parse del primo e modificato
  con le stesse `ByteEdit`; i suoi colori vincono, e le sue parentesi si abbinano. Rientra nel
  budget del parse. Markdown: la grammatica inline nei nodi `inline`. HTML: JavaScript in
  `<script>` e CSS in `<style>`; `containers` sono i nodi in cui cercarli, senza visitare i tag.
- `Syntax::language_at(byte)`: il linguaggio del punto (CSS dentro `<style>`). `edit_in_language`
  (`main.rs`) lo usa prima di Invio, testo e commenti: decide il cursore primario.
- **Template** (`template.rs`): `{{ }}` (anche negli attributi), i blocchi `@if`, `@for`... di
  Angular, `[x]`, `(x)`, `*x`, `:x`, `@x`, `v-`, `onclick`. Uno scanner nostro sui nodi dell'HTML;
  ogni espressione è analizzata da sola come TypeScript e restano solo i colori (cache per testo),
  spostati da `edit`. Il crate `tree-sitter-angular` vuole tree-sitter 0.25: due versioni non
  possono stare insieme.
- I `<` delle espressioni nel testo (`@if (a < b)`) per la grammatica aprirebbero un tag:
  `template::comparisons` li trova prima del parse e `parse_first` li toglie da ciò che la
  grammatica legge (`set_included_ranges`). ~3 ms su 12.000 righe, dentro il budget.
- Regole nostre **prima** di quelle della grammatica dove servono (`JAVASCRIPT_FIRST`: funzioni e
  classi, che altrimenti sono variabili; `CSS_FIRST`, `SCSS_FIRST`,
  `YAML_KEYS`, `SHELL_FIRST`): vince il primo pattern. "Shell" è la grammatica di bash, anche per
  zsh e per `.env`.
- `keyword.control` (`if`, `for`, `return`, `import`...): i `*_CONTROL`, `RUST_FIRST` e `SHELL_FIRST`, con le
  parole delle grammatiche di VS Code. Solo i temi "VS Code" e "Visual Studio 2026" gli danno un
  colore; negli altri vale quello di `keyword`.
- C#: la grammatica comincia con "ogni nome è una variabile", che vince sul resto: `C_SHARP_FIRST` dice
  cos'è un nome da dove sta. Nomi che ricadono sul genitore dove un tema non li ha: `type.struct`,
  `type.interface`, `type.enum`, `type.parameter`, `type.builtin.keyword` (`int`), `constructor.member`
  (voci di un enum), `variable.module`. I colori vengono dai file di VS Code (grammatica e token di
  Roslyn, `keyword` e `controlKeyword`) e di Visual Studio 2026 (`*.pkgdef`).
- Markdown: Corsivo e grassetto sono `text.emphasis` (corsivo nel tema) e `text.strong`
  (un colore: cosmic-text sceglie il font per parola). Il codice nei blocchi resta senza
  colori nell'editor.

### Parse (`syntax.rs`)
- Parse dai chunk del rope (`chunk_at_byte`), mai una `String` del file. I predicati
  delle query (`#match?`, `#eq?`) leggono il testo del nodo con un `TextProvider` sui
  chunk.
- `edit(&[ByteEdit])` chiama subito `Tree::edit`: fino al prossimo parse si usa
  l'albero **interpolato**, le cui posizioni sono già spostate sul testo nuovo (è
  questo "l'highlighting precedente mappato"). Un nodo che inizia esattamente nel
  punto d'inserimento viene spostato dopo il testo inserito: il testo appena digitato
  resta senza colore fino al parse.
- `parse(rope, budget)`: `progress_callback` interrompe il parse oltre il budget e
  l'albero precedente resta. `start_job` → `ParseJob` (`Send`: clone O(1) del rope e
  dell'albero) → `run` in un thread → `finish_job`, che applica al nuovo albero le
  modifiche arrivate nel frattempo e, se ce n'erano, lascia `needs_parse()`. Al più
  un job per documento.
- Un parse interrotto dal budget va seguito da `Parser::reset`: altrimenti il parse dopo
  **riprende** quello vecchio (sul testo di allora) invece di essere incrementale, e
  sfora il budget a sua volta. Senza, dopo l'apertura ogni tasto faceva un parse completo
  in un thread (~10 ms di CPU su 1500 righe).
- L'albero sostituito si libera in un thread (`discard`): farlo sul thread della UI costava
  20 ms per parse su 100.000 righe, oltre 100 su 50 MB.
- Tempi (12.000 righe di Rust, release; in debug sono simili perché le dipendenze
  sono a `opt-level = 2`): parse completo 42 ms, parse incrementale per tasto 0,4 ms
  in media (peggiore 1,2 ms), highlight di 50 righe ≤ 0,6 ms.

### Highlight
- `highlight_lines(rope, righe)`: `QueryCursor::set_byte_range` sulle sole righe
  chieste. Precedenza: capture ordinate per (inizio, fine decrescente, pattern) e
  dipinte su un array di byte, così il nodo interno vince su quello esterno; per lo
  stesso nodo resta il primo pattern. Risultato: `Span { start, end, highlight }` per
  riga, in **byte relativi alla riga**.
- `Highlight` = indice in `NAMES` (i nomi che un tema può colorare); una capture si
  risolve nel nome più lungo che ne è prefisso per componenti
  (`function.method.call` → `function.method`), una volta sola al caricamento.
- Parentesi per livello (`brackets.rs`): `punctuation.bracket.1`, `.2`, `.3` e da capo, dall'albero e non
  dalle query; una senza compagna è `punctuation.bracket.unmatched`: dove l'albero ha errori si abbinano
  nell'ordine del testo, saltando ciò che errori non ne ha (al più `MAX_NODES` nodi, poi niente rosso). Tutti i tipi contano insieme, `<>` solo per
  i tipi di C# e TypeScript; niente in HTML e Markdown, come in VS Code. Solo i temi "VS Code" e "Visual
  Studio 2026" danno loro un colore. Di un nodo con molti figli si guardano solo i primi, gli ultimi e i visibili.
- `bracket_pair(byte)`: la parentesi subito dopo il cursore (o prima) e la sua
  compagna tra i figli dello stesso nodo padre. Le parentesi dentro stringhe e
  commenti non sono nodi `(`/`)` e quindi sono ignorate.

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
1. `EditorView` è costruito in `view(&self)` con il `DocId` e il `&Document` attivi
   (sola lettura), la `Syntax` e il tema, e una callback `Fn(Edit) -> Message`.
2. Gli eventi diventano `keymap::Action` (`Edit(Command)`, `Save`, `Copy`, `Cut`,
   `Paste`) e sono pubblicati come `widget::Edit { action, page_lines }`.
3. `App::update` chiama `Document::execute` o gestisce file e appunti.
   **Nessuna logica di editing nel widget.**
4. Al `RedrawRequested` successivo, se `(revision, head primario)` è cambiato, lo
   scroll segue il cursore e il lampeggio riparte.
5. `view` è uno `stack` con sempre lo stesso numero di figli (omnibar, menu e modale, `space`
   quando sono chiusi): così l'editor conserva il suo stato quando si aprono.
6. Dopo ogni messaggio `App::sync_docs`: per ogni documento prende le
   `AppliedTxn` e le passa a syntax, diagnostiche, cronologia e LSP (`didChange`);
   poi `sync_lsp` (apre/chiude i documenti sui server) e `sync_syntax` (documento
   attivo, vedi sotto). Se `(documento attivo, revision)` è cambiato, la barra di
   ricerca ricalcola il conteggio.
- Focus: `EditorView::operate` registra lo stato come `Focusable` con `EDITOR_ID`, così
  `widget::operation::focus(id)` sposta il focus tra editor e campi della barra
  (toglie il focus agli altri). Un click fuori dall'editor lo toglie comunque.
- **Tasti dell'app** (`Message::Key` → `App::key`, vedi Comandi): le scorciatoie di
  ambito App più Esc, Invio, ↑/↓. L'editor non li cattura (Invio sì: inserisce un a
  capo); arrivano all'app con `event::listen_with`, che riceve anche lo `Status`:
  - Esc `Captured` = l'ha usato il `text_input` della ricerca (che lo cattura e perde il
    focus) → chiude la barra e ridà il focus all'editor. Esc `Ignored` = editor: con più
    cursori `CollapseToPrimary`, altrimenti chiude la barra.
  - Invio `Ignored` con la barra aperta = dal campo di ricerca (che non ha `on_submit`)
    → successiva, Maiusc+Invio precedente. Il campo sostituisci ha `on_submit` =
    Sostituisci.
  - Con l'omnibar aperta Esc, Invio, ↑/↓ e Tab sono suoi (`App::omnibar_key`).

### Tab, chiusura e dialoghi
- Lo scroll appartiene al documento: lo stato del widget tiene
  `views: HashMap<DocId, (scroll, last_seen)>` e in `layout` (che iced chiama dopo
  ogni ricostruzione della vista, prima di `update`/`draw`) scambia quello corrente
  se il `DocId` è cambiato. Un documento mai visto parte da zero senza seguire il
  cursore.
- Chiusura: `App::closing = Closing { queue, exit }`. Per le tab si chiudono in ordine
  quelle senza modifiche e si chiede per la prima modificata: Salva (con Salva con
  nome se non ha file), Non salvare = chiudi, Annulla = ferma tutto. "Chiudi tutte le tab"
  (Ctrl+K Ctrl+W, anche nei menu) mette in coda le tab di tutti i pannelli, quelle dei documenti
  modificati per ultime: si chiude tutto il resto e poi si chiede per quelli. Chiudendo la
  **finestra** (`exit_on_close_request(false)` + `CloseRequested` nella
  subscription) si esce senza domande, perché la sessione torna al prossimo avvio (vedi
  Sessione); solo se le copie non si possono scrivere si chiede, e non si chiude niente finché non si è risposto per tutti: Annulla
  lascia aperte tutte le tab. Poi `iced::exit()`.
- Menu (`menu.rs`): iced non ha menu nativi (con `muda` servirebbe codice
  `unsafe` per agganciarlo all'HWND), quindi è un overlay disegnato dall'app sotto la
  barra del titolo (logo e progetto) o al mouse ("⋯" di un pannello). Ogni voce è un `Cmd` del registro (con la
  scorciatoia attuale) eseguito da `App::run`; Esci = chiusura della finestra. Click
  fuori o Esc lo chiudono, qualsiasi tasto dell'app anche.
- Conferma ed errori (`modal.rs`): `App::modal: Option<Modal>`, disegnato
  dall'app (tema scuro, sfondo oscurato che assorbe i click). Mentre è aperto
  `update` lascia passare solo i suoi pulsanti, Invio (pulsante evidenziato: Salva,
  OK) ed Esc (Annulla). Scelto al posto delle MessageBox di sistema, che con rfd
  avrebbero Sì/No/Annulla (etichette proprie solo con comctl32 v6 e un manifest) e
  il tema chiaro. Si apre **solo** con `App::show_modal`: se ce n'è già uno il nuovo
  aspetta in `App::modals` (una domanda sostituita lascerebbe `closing` bloccato).
- Dialoghi di file (`dialog.rs`): `AsyncFileDialog` di sistema con `set_parent`
  della finestra (`window::latest` + `window::run`). Girano in un altro thread e
  **non disabilitano** la finestra: `App::dialogs` conta quelli aperti e `update`
  scarta l'input dell'utente (non i risultati asincroni) finché sono aperti.
- Errori di apertura (Ctrl+O, omnibar) e di salvataggio: modale di errore.

### Sessione, copie di sicurezza e crash (`crates/session`, `session.rs`, `crash.rs`)
- Tutto sta in `editor_config::backup_dir()` (`data_local_dir()/backup`): `sessions/`,
  `crashes/` (resoconti), `aside/` (sessioni messe da parte). Su macOS è dentro la cartella
  della configurazione, che è osservata: `watch.rs` scarta quegli eventi.
- `App::sync_session`, dopo ogni messaggio: se l'istantanea è cambiata va al `Saver`. Contiene
  tab, pannelli, selezioni, scroll, barra laterale, terminale (non le shell) e il testo
  (clone del rope) dei documenti con `needs_saving`. Lo scroll è del widget, che lo scrive in
  `Scrolls` a ogni frame: scorrere soltanto si salva con il messaggio dopo.
- `session.json` è il punto di conferma: prima le copie nuove, con nomi mai riusati, poi lui,
  poi si tolgono le vecchie. Un'interruzione lascia la sessione di prima o la nuova, intere.
- Una sessione per cartella, tenuta con un lock: un secondo editor usa `<nome>-2`, e quando è
  chiuso i suoi documenti non salvati passano al prossimo che apre la cartella.
- **Uscire non chiede niente** se `flush_session` riesce; altrimenti la domanda di sempre. Da
  lì `App::quitting` scarta l'input. Chiudere una tab chiede ancora.
- Ripristino (`App::restore`): il file della riga di comando resta davanti. Un documento
  recuperato (`Document::recovered`) è modificato e senza undo; se il file è cambiato nel
  frattempo (`disk_hash`) c'è il solito conflitto.
- "Apri cartella": i documenti aperti passano nella sessione nuova e quella vecchia tiene solo
  le tab; una finestra mai toccata prende tutta la sessione, altrimenti solo i suoi testi non
  salvati.
- Panic sul thread della UI: resoconto con backtrace, `Saver::crashed` (scrive e lascia il
  segno `crash`), poi il processo finisce. Il prossimo avvio chiede (`Modal::Restore`) e fino
  alla risposta non scrive niente; "Mettila da parte" sposta in `aside/`, non cancella. Anche
  un crash durante il ripristino (segno `restoring`) fa chiedere. Dopo un `kill` o un
  blackout si ripristina senza chiedere.
- Panic su un altro thread: l'editor continua, il messaggio va nella barra di stato. I thread
  si avviano solo con `background::run`/`start`: chi aspetta riceve `None`, mai silenzio.
- Messaggi all'utente: `App::notice` (barra di stato), o un modale se serve una risposta.

### Log (`crates/log`, `lsp/src/log.rs`, `logs.rs`)
- `editor_config::log_dir()` (`data_local_dir()/log`): `krustycode.log` (2 MB) e `lsp.log`
  (10 MB), più due vecchi ciascuno. Rotazione nostra: `tracing-appender` gira solo per data.
  Niente buffer: quello che precede un crash è nel file. Orari in UTC.
- Si scrive con `tracing::{error,warn,info,debug}!` da qualsiasi crate; mai `eprintln!` (resta
  solo per gli argomenti sbagliati e se il log non si apre). Avvisi ed errori vanno anche su
  stderr. Mai il testo dei documenti.
- `App::log_notice` e `show_modal` registrano già ogni messaggio della barra di stato e ogni
  modale di errore: non ripeterli dove nascono.
- `[log] level` vale per i nostri crate, anche a caldo; gli altri (wgpu, iced...) al più `warn`.
  `[log] lsp_messages` aggiunge a `lsp.log` i messaggi JSON-RPC, con il testo dei file.
  `EDITOR_LSP_LOG` vince: altro file, traffico compreso, senza rotazione.
- La cartella dei log non è osservata (`watch.rs`): su macOS sta in quella della
  configurazione e ogni riga ne genererebbe altre. "Apri log" rilegge il file.
- I test non chiamano `init`: non scrivono niente.

### Split (`panes.rs`)
- La disposizione (albero, proporzioni, separatori) è `pane_grid::State<PaneId>`; cosa
  contiene ogni pannello è nel `Workspace`. `sync_panes` toglie dalla griglia i pannelli
  chiusi dal core. `pane_grid` conserva lo stato dei widget per pannello, quindi lo scroll
  sopravvive agli split.
- Ctrl+\ a destra, Ctrl+K Ctrl+\ sotto, Ctrl+1/2/3 = pannelli nell'ordine in cui si
  vedono (`order`: visita dell'albero). Solo l'editor attivo ha `EDITOR_ID`, il cursore,
  i popup, la barra di ricerca, hover e link; click (anche sulla scrollbar) e Ctrl+click
  danno prima il focus al pannello. La rotella scorre quello sotto il mouse.
- Un editor non attivo non segue il cursore: resta sulle sue righe (`stay_on_lines`).
- Tab trascinata: `Panes::drag`; un livello sopra ogni pannello (tranne la sua barra) riceve il
  mouse e colora la destinazione. Sopra un'altra tab un segno dice dove andrà (`drop_place`):
  prima di lei, o dopo se si viene da sinistra. Rilasciata altrove o Esc: niente. Anche
  Ctrl+Shift+PagSu/PagGiù.
- La tab attiva resta in vista: `reveal_tabs` dopo ogni messaggio, se (tab attiva, posto, numero)
  è cambiato, manda `Msg::Reveal`, cioè un messaggio dopo, quando la barra ha già le tab nuove; lo
  scroll è un'`Operation` nostra (iced non sa portare in vista un widget).

### Terminale (`crates/terminal`, `terminal.rs`, `widget/terminal.rs`)
- Non si usa l'event loop di alacritty ma `portable-pty` con quattro thread per
  terminale: lettura dal PTY → canale limitato → interprete (`vte` + `Term` dietro
  `FairMutex`), scrittura, attesa della fine del processo.
- **Frequenza limitata**: l'interprete manda alla UI al più un `Notice::Redraw` ogni 16 ms,
  e il successivo solo dopo che la UI ha preso l'istantanea (`Terminal::frame`, che lo
  risveglia con `Output::Taken`). Così l'output di `cat` non si accoda mai in iced e un
  terminale nascosto, a cui nessuno chiede l'istantanea, non costa niente.
- Gli avvisi arrivano con `Task::run` su un canale `futures`, come quelli dell'LSP.
  `App::update` gestisce `Message::Term` **prima** di `sync_docs` e ritorna subito.
- `Frame`: per riga, sfondi e tratti di testo dello stesso stile (ASCII insieme, ogni altro
  carattere da solo nella sua cella, così un font di ripiego non sposta il resto). Linee e
  blocchi (U+2500.., U+2580..) sono disegnati come quad: il glifo è più basso della cella e
  lascerebbe fessure. Lo shaping è in cache per testo e stile, il colore no.
- La shell parte quando il widget ha detto quante celle ci stanno (`TermEvent::Resize`):
  ridimensionata appena partita ridisegnerebbe il prompt. Senza `[terminal] shell` è
  PowerShell su Windows (la 7 se c'è), altrove quella di sistema come shell di login. La cartella è la radice del workspace (senza cartella, la home).
  "Apri cartella" (su un'altra cartella) chiude le shell della vecchia e, se il pannello è
  visibile, ne apre una nella nuova.
- **Conferma**: chiudere una tab, la finestra o cambiare cartella chiede prima, se un programma è in
  esecuzione (`Terminal::busy`; su Windows i figli della shell con `sysinfo`).
  `[terminal] confirm_close`.
- **Link** (`links.rs`): Ctrl+click (Cmd su macOS) apre indirizzi e file del progetto, anche con riga e
  colonna (`src/a.rs:12:5`, `a.ts(12,5)`). Ctrl+Shift+F nel terminale cerca nella cronologia
  (`terminal.find`).
- **Tasti**: con il focus il widget cattura tutto, tranne i comandi di `[terminal] app_keys`
  (id del registro; di default terminale, omnibar, file, comandi e impostazioni) e quelli di ambito `Scope::Terminal` (Ctrl+Shift+C/V, su macOS anche
  Cmd+C/V). `App::update` ignora i `Key` catturati mentre il terminale ha il focus. Su
  macOS Option scrive i caratteri del layout (`[`, `{`, `@`), non è Meta; Option+←/→ sono
  Esc b / Esc f.
- Ctrl+` mostra il pannello, ci porta il focus, o lo nasconde se ce l'ha già. Seconda
  scorciatoia Ctrl+J (Cmd+J): sul layout italiano il backtick non ha un tasto.
- Mouse: ai programmi che lo chiedono (Shift seleziona comunque); rotella = cronologia, o
  frecce nei programmi a schermo intero che non usano il mouse (`less`). Doppio/triplo
  click = parola/riga. OSC 52 può scrivere negli appunti, mai leggerli.
- La fine della shell chiude la tab (con un messaggio se il codice non è 0), l'ultima il
  pannello. Chiudere una tab manda l'hangup ai suoi programmi.
- Colori: `[terminal]` nei temi (base e 16 ANSI).

### Git (`crates/git`, `git.rs`)
- **Cambio di branch** (`git/branch.rs`, click sul branch nella barra del titolo o "Git: cambia
  branch"): l'elenco è un `Fixed` dell'omnibar (attuale, locali per data, remoti senza un locale
  omonimo); un nome che non c'è diventa "Crea il branch «x»". Come commit, push e pull (sotto),
  la scrittura nel repository la fa il programma `git` (`remote::run`: `git switch`, `--track`
  per i remoti, `-c` per i nuovi; PATH della shell se noto, `GIT_TERMINAL_PROMPT=0`, senza
  console su Windows), che rifiuta se si perderebbero
  modifiche: il suo messaggio va in un modale, che propone di metterle da parte e riprovare
  (`Modal::SwitchBlocked`; se il cambio fallisce ancora si riprendono). Con documenti della
  cartella non salvati si chiede prima (`SwitchUnsaved`: salva e cambia, cambia senza salvare),
  tranne creando un branch. I file cambiati arrivano dal watcher (le tab si
  ricaricano; un documento con modifiche non salvate va in conflitto). Serve git installato.
- **gix e non git2**: ha tutto quello che serve in lettura (stato, indice, HEAD, esclusioni),
  è Rust puro (niente libgit2 in C da compilare) e non scrive mai nel repository. Feature:
  `status`, `sha1`, `parallel` (niente rete).
- `Snapshot::read(cartella, aperti)`: branch (o id corto) e stati rispetto a HEAD (indice +
  disco). Le cartelle prendono lo stato di ciò che contengono (conflitto > modificato >
  nuovo); i file nuovi sono elencati uno per uno. I percorsi di git sono canonici:
  `Names` li riporta alla forma usata dall'editor.
- `base(file)`: il testo nell'indice, altrimenti in HEAD (conflitto), con `\n`. `None` per
  file non tracciati, non UTF-8, puntatori LFS, oltre 16 MB: nessun segno nel gutter.
- `App::sync_git` (in `sync_docs`, dopo ogni messaggio): una lettura dello stato e un diff
  per documento visibile alla volta, in un thread; quello che cambia intanto ne fa partire
  un altro alla fine. Il diff è tra base e **testo in memoria**; nell'attesa i segni vecchi
  seguono il testo con `Document::map_line`. ~10 ms su 100.000 righe, stato ~3 ms qui.
- Si rilegge lo stato a ogni evento del watcher; la base quando arriva `FsEvent::Git`:
  `HEAD`, `index`, `refs/{heads,remotes,tags}/**`, `packed-refs`, `MERGE_HEAD`, `rebase-merge`... (mai i `.lock`: git scrive
  lì e poi rinomina). Se `.git` è fuori dalla radice (worktree, sottocartella) si osservano
  anche quelle cartelle, senza `objects`.
- Gutter: barre (aggiunte, modificate) e triangolo (rimosse) sul bordo destro. Click →
  `Pointer::Change` → popup (ultimo in `popups()`: ha stato), "Ripristina" = una
  `ReplaceRanges`, un undo. Si chiude con Esc (che non fa altro), con un tasto, un click
  nell'editor o una modifica. Colori: `[git]` nei temi.

- **Staging**: la vista GIT ha due gruppi, "In staging" (`Snapshot::staged`) e "Modifiche"
  (`unstaged`; un file può stare in entrambi, un conflitto solo nel secondo), con `+`/`−` sulla
  riga sotto il mouse e nel titolo per tutti. Le righe: "Metti in staging" nel popup del gutter
  (la modifica intera) o `git.stage_lines` (le righe selezionate; `part` divide una modifica solo
  se ha tante righe quante prima, o se sono tutte aggiunte). `stage_hunks` scrive nell'indice il
  testo che c'era con solo quelle righe (`hash-object -w` + `update-index --cacheinfo`), con i
  suoi fine riga e il suo modo, e rifiuta se l'indice è cambiato rispetto al diff. Entra il testo
  **in memoria**, anche non salvato. Un file che git non conosce si aggiunge solo intero.
- I comandi che scrivono si aspettano a vicenda (`remote::turn`): in due sull'indice il secondo
  fallirebbe. `GIT_LITERAL_PATHSPECS` (nomi come `[id].tsx`) solo con un percorso (`--`): con
  `git stash` lascerebbe i file nuovi sul disco.
- **Amend** ("Correggi l'ultimo", `git.amend`): il messaggio dell'ultimo commit va nel campo; entra
  solo ciò che è in staging (mai `add -A`: può servire solo per il messaggio). Se è già sul remoto
  lo dice; il push forzato resta al terminale. Si spegne se l'ultimo commit cambia (`check_amend`).
- **Conteggi** (`Snapshot::away`): commit da mandare e da prendere rispetto al branch remoto seguito,
  com'era all'ultimo fetch, al più 999. Il fetch si fa a mano (⟳, `git.fetch`) o da solo.
- **Fetch automatico** (`git/auto_fetch.rs`, `[git] fetch_every` in minuti): di default 0, cioè spento,
  perché usa la rete e le credenziali. Uno all'apertura e poi a intervalli, se c'è un remoto;
  `fetch_quietly` non apre mai finestre per la password e un errore va solo nel log.
- **Stash**: "Metti tutto da parte" (icona accanto a "Modifiche", `git.stash`; file nuovi compresi, il
  messaggio è quello del campo) e "Da parte: n" (`git.unstash`), un elenco nell'omnibar; Invio su
  una voce mostra cosa farne (riprenderla con `pop`, eliminarla dopo una conferma) e i suoi file:
  ognuno apre il confronto, come quelli di un commit (`Compare::past`; i file nuovi stanno nel terzo
  genitore dello stash). La voce è ritrovata per id e non per posto. Se non ci sta, git lo dice e la
  tiene.
- **Conflitti** (`git/conflicts.rs`, `core/src/conflict.rs`): solo nei file che git dice in conflitto
  (i marcatori in un Markdown qualsiasi non contano). Click nella vista GIT = il file al primo
  conflitto, non il confronto. Le due versioni sono colorate nell'editor e una barra sopra il
  pannello attivo ha ↑/↓, "Tieni <nome>" (il nome scritto da git nei marcatori: con un rebase le parti
  sono scambiate) e "Tieni entrambe": una `ReplaceRanges`, un undo, e si va al prossimo. Senza più
  marcatori, "Segna come risolto" salva e mette in staging. Comandi senza tasti:
  `git.next_conflict`, `git.keep_first`, `git.keep_second`, `git.keep_both`.
- **Merge o rebase a metà** (`git/operation.rs`, `Snapshot::operation`; anche cherry-pick e revert): un
  riquadro in cima alla vista GIT. "Continua" (`git.continue`) solo senza file in conflitto, con il
  messaggio preparato da git (`GIT_EDITOR=true`); un rebase che si ferma al conflitto dopo non è un
  errore (`Proceeded::Stopped`). "Interrompi" (`git.abort`) chiede conferma e fa `--abort`.
- **Eliminare e rinominare un branch** (`git.delete_branch`, `git.rename_branch`): solo locali. Se git
  rifiuta `branch -d` (commit non uniti) si chiede prima di forzare; la barra di stato dice
  l'ultimo commit del branch eliminato, per poterlo riprendere.
- **Blame** (`git/blame.rs`, `[editor] blame`): una pillola nella barra di stato per la riga del cursore
  (autore, quanto tempo fa, messaggio; il resto nel tooltip). Un `git blame HEAD` per documento attivo
  e commit, uno alla volta; le righe di adesso si riportano a quelle con le differenze da HEAD
  (`Against::Head`, calcolate quindi anche senza confronto). Click o `git.line_commit` = il
  confronto di quel commit sulla riga (`show_past`).

- Vista **GIT** della barra laterale (Ctrl+Shift+G, `view.git`; `Git::view`): i file diversi
  dall'ultimo commit (`Snapshot::changes`; A aggiunto, U non tracciato, M modificato, D eliminato, ! conflitto),
  il loro numero nell'etichetta. Click = confronto affiancato (un file nuovo si apre e
  basta).
- **Commit, push e pull** (`git/remote.rs`, `editor_git::{commit, push, pull}`): in cima alla
  vista GIT, fuori dalla parte che cambia quando arrivano i commit (lì il campo perdeva il
  focus), il messaggio (Invio = commit), "Commit" e i pulsanti ⟳ fetch, ↓ pull e ↑ push; comandi "Git:
  commit/push/pull" (commit senza messaggio porta il focus nel campo, con un messaggio
  `FocusMessage` perché il campo esiste solo dopo la vista). Commit come VS Code: con file in
  staging solo quelli, altrimenti `git add -A` e tutto (file nuovi compresi); entra il testo
  sul **disco** (la barra di stato dice quanti documenti della cartella non sono salvati).
  Push: un branch senza upstream riprova con `--set-upstream origin HEAD`. Pull: `git pull`
  con la configurazione dell'utente (merge o rebase). Uno alla volta (`Git::busy`), in un
  thread; errore = le parole di git in un modale, poi si rileggono stato e commit. Provati a
  mano su Windows (comando, Invio, push su un remoto locale).
- **Menu di un file** (`git/menu.rs`, click destro su una riga delle modifiche; voci di VS
  Code): Apri le modifiche (il confronto), Apri il file, Apri il file (HEAD) (il testo
  dell'ultimo commit in una tab: `Buffer::version`, un documento senza file che si chiama
  "nome (HEAD)" e prende il linguaggio dal percorso; `Workspace::add_tab`), Scarta le
  modifiche (conferma `Modal::ConfirmDiscard`, poi `editor_git::discard`: `checkout HEAD --`,
  o `rm --cached` per un file che l'ultimo commit non ha, che poi va nel cestino come Canc
  nell'albero, annullabile con Ctrl+Z lì), Metti in staging (`git add -A -- file`) o Togli dallo staging (`git reset -- file`), Aggiungi a
  .gitignore (`/percorso` in fondo a quello della radice; solo non tracciati), Mostra in
  Esplora file / nel Finder (`explorer /select,`, `open -R`; su Linux la cartella), Mostra
  nell'albero. Le voci che non valgono per lo stato del file non ci sono.
- **Altezze** di COMMIT e STRUTTURA (`Fold::resizable`): si trascina il bordo sopra il titolo, con il
  doppio click tornano quelle di sempre; almeno 2 righe per parte. Stanno nella sessione.
- **Commit** (`git/log.rs`), sotto le modifiche (al più 280 px, poi scorrono, o l'altezza scelta): quelli del
  branch attuale e del remoto che segue, per data (gli ordinamenti topologici leggono prima
  tutta la storia), 200 alla volta ("Mostra altri"). Letti solo con la vista aperta, di nuovo
  quando cambia `(folder, commits, limite)`. Anello = HEAD, ↑ = in nessun branch remoto
  (niente se non ci sono remoti), un'etichetta e `+n`; tooltip con messaggio, data e id.
  `Lanes` assegna le colonne: ogni colonna aspetta un commit, il genitore di uno già visto.
  Il titolo chiude la sezione, con un'animazione (`widget/fold.rs`: lo stato è del widget,
  avanza a ogni `RedrawRequested`, 220 ms). Click su un commit = i suoi file (`CommitFiles`, rispetto al
  **primo** genitore, rinominati con `R` e il percorso vecchio), tenuti finché non si richiude.
- **File di un commit** (`git/past.rs`): `Compare::past`, lo stesso confronto tra genitore e
  commit, senza frecce. Sta sopra la tab attiva, che è un documento qualsiasi: undo e doppio
  click non lo toccano, e se cambia (testo o cursore) il confronto si chiude.
- **Confronto** (`widget/diff.rs`, `Git::compare`, uno alla volta): ultimo commit a sinistra
  (`Against::Head`; il gutter invece usa `Against::Index`), testo attuale a destra, righe
  allineate in `Block`, parte cambiata della riga più scura, scroll comune. La freccia
  rimette il testo del commit (un undo), ↑/↓ passano tra le modifiche; doppio click, "Apri
  nell'editor" o Esc tornano all'editor. Sta in uno `stack` **sopra** l'editor, che così
  conserva lo stato, e prende `EDITOR_ID`: chi ridà il focus all'editor lo dà al confronto.
  Si chiude anche quando un salto sposta il cursore (`sync_compare`). `Diff` tiene il testo
  con cui è stato calcolato, quindi righe e modifiche sono sempre coerenti.

### Highlighting nell'app
- `App::syntaxes: HashMap<DocId, DocSyntax { path, syntax }>`. `sync_syntax` dopo
  ogni messaggio: se il percorso è cambiato (Salva con nome) ricrea la `Syntax`
  dall'estensione; passa le `ByteEdit` all'albero; se serve,
  parse con `PARSE_BUDGET = 3 ms` sul thread della UI, oltre il quale (o all'apertura
  di un file grande) un `ParseJob` in un thread → `Message::Parsed` (il risultato in
  `Arc<Mutex<Option<_>>>` perché `Message` è `Clone`). Solo il documento attivo viene
  analizzato; gli altri al loro ritorno.
- Cache, tre livelli: (1) albero interpolato durante il parse in background;
  (2) `HighlightCache` nello stato del widget: span delle righe visibili ±30, validi
  per `(DocId, revision, generation)`, riusati da scroll e lampeggio; (3) `LineCache`
  con chiave testo + span (relativi alla riga): una riga che non cambia, anche se si
  sposta, non si rifà lo shaping.
- `draw` prepara prima i layout colorati delle righe visibili; `LineCache::get`
  (per x del cursore, hit-test, selezioni) restituisce un layout qualsiasi dello
  stesso testo, perché il colore non cambia la posizione dei glifi: niente shaping
  doppio.
- Le parentesi corrispondenti hanno un riquadro (quad con bordo, colore `ui.bracket`).

### Albero dei file (`project/src/tree.rs`, `app/src/file_tree.rs`)
- Barra laterale a sinistra (Ctrl+B, `view.toggle_sidebar`), visibile all'avvio,
  larghezza 150–600 px trascinando lo splitter: durante il trascinamento un layer
  dello `stack` (sopra tutto) segue il mouse con `on_move`. La `view` ha sempre gli
  stessi figli (`row![pannello o space, splitter o space, colonna dell'editor]`).
- `Tree`: le cartelle si leggono quando si aprono (`list_dir`: `read_dir` per tutto,
  `ignore::WalkBuilder` a profondità 1 per sapere cosa è ignorato, con i
  `.gitignore` dei genitori; `.git` escluso). Prima le cartelle, poi i file, per
  nome senza maiuscole. Ignorati con un colore loro (`[git] ignored` nei temi) o nascosti
  (`[files] ignored = "dim"|"hide"`). Cambiando tab il file attivo viene rivelato e selezionato.
- **Raggruppati** (`nest.rs`, `[files] nest`): `package-lock.json` sotto `package.json`,
  `appsettings.Development.json` sotto `appsettings.json`, template, stili e test sotto il `.ts` di
  un componente Angular, `.razor.cs` e `.razor.css` sotto il `.razor`. Regole fisse, solo per nomi
  che dicono da soli di chi sono; la freccia apre il gruppo.
- **Più righe**: Ctrl+click, Shift+click, Shift+↑/↓; eliminare, copiare i percorsi e spostare valgono
  per tutte. Un clic fuori dalle righe toglie la selezione, il file resta aperto. Trascinando su una
  cartella si sposta.
- Tastiera: l'albero ha la tastiera dopo un click su di esso (`Sidebar::focused`,
  tolto da un click nell'editor, Esc, Ctrl+F/P...). I tasti arrivano come
  `Global` (↑/↓, ←/→ = `Global::Side`, Invio, F2 = `Cmd::Rename`, Esc) solo se
  nessun campo li ha usati (`Status::Ignored`); Invio apre il file e passa
  all'editor, il click apre il file e lascia la tastiera all'albero. Il click sull'albero
  toglie il focus all'editor con `focus(KEYBOARD_ID)` (un id che nessun widget ha): lo
  `stack` di iced ferma un evento già catturato, e il click non arriverebbe all'editor.
- **Canc** (Cmd+Backspace su macOS, `Global::Delete`) manda nel cestino senza chiedere e
  **Ctrl+Z** (con l'albero che ha la tastiera: `App::key` trasforma l'undo dell'editor in
  `TreeKey::Undo`) lo ripristina (`file_tree/undo.rs`): prima del cestino si legge una copia
  in memoria (file o cartella intera, al più 64 MB, niente link), che Ctrl+Z riscrive se al
  suo posto non c'è niente; gli ultimi 20 passi. Annulla anche spostamenti e rinomine. Oltre i 64 MB Canc chiede come il menu. Il cestino
  tiene comunque la sua copia (su macOS il crate `trash` non dice dove la mette). Nei test
  `to_trash` cancella e basta, per non toccare il cestino dell'utente.
- Menu contestuale (click destro su una riga o sul vuoto = radice): overlay dello
  `stack` alla posizione del mouse, che la subscription salva in un `AtomicU64`
  (un messaggio per ogni movimento ricostruirebbe la vista). Nuovo file/cartella
  (campo nella cartella, anche `a/b.rs`), Rinomina (campo al posto della riga,
  anche F2), Elimina (modale, poi nel cestino, annullabile come Canc), "Apri l'anteprima" sui
  file Markdown, copia percorso assoluto o
  relativo.
- Rinomina e spostamento: prima `workspace/willRenameFiles` ai server che lo dichiarano (con i loro
  filtri), e le modifiche al codice che propongono (gli import); poi `fs::rename` (rifiutato se la destinazione esiste, a meno che sia
  lo stesso file scritto con altre maiuscole: `is_same_entry`),
  `Workspace::rename_path` sposta i documenti aperti sotto il vecchio percorso
  (anche una cartella intera) e i recenti, `sync_lsp` vede il percorso nuovo e fa
  didClose + didOpen; `workspace/didRenameFiles` ai server che lo dichiarano
  (`fileOperations.didRename`). `Tree::renamed` sposta cartelle aperte e selezione.

### File watcher (`project/src/watcher.rs`, `core/src/document/disk.rs`, `app/src/watch.rs`)
- `Watcher::new(radice, extra, callback)`: `notify-debouncer-full` (200 ms) sulla
  radice e sulla cartella della configurazione globale (se esiste: viene aggiunta
  quando l'app la crea). Parte in un thread (`App::start_watcher`): su macOS e
  Windows legge tutta la radice, e una cartella enorme bloccava la finestra; le
  modifiche fatte intanto arrivano alla fine. Cambiando cartella la scansione vecchia
  non si può fermare: finisce e il suo watcher viene scartato. Eventi semplificati in `FsEvent` (creato, cambiato,
  eliminato, rinominato con i due percorsi, `Rescan` se se ne sono persi). Il
  `Filter` scarta `.git/`, i file ignorati (il `.gitignore` più profondo che ha
  un'opinione decide; un `.gitignore` cambiato si rilegge) e i nostri file
  temporanei `.<nome>.<pid>.tmp`; `.krustycode/` passa sempre. Arrivano all'app da
  un canale `futures` con `Subscription::run_with` (`Message::Fs`). Un osservatore a parte segue i
  file aperti fuori dalla radice, uno per uno.
- **Salvataggi nostri**: `Buffer` tiene l'hash (FNV-1a) dei byte letti o scritti
  (`HashWriter` attorno allo scrittore di `save`). `Document::check_disk`: hash
  uguale → niente; testo uguale (anche con altri fine riga) → aggiorna l'hash;
  documento senza modifiche → ricarica; altrimenti `Conflict(hash)`. File
  mancante → `Deleted` (tab "(eliminato)" in rosso; il documento resta, salvarlo
  lo ricrea). La ricarica è `diff::minimize` + una transazione (un undo, cursori
  fuori dalle parti cambiate fermi), poi segnata come salvata.
- Conflitto: modale "Mantieni la mia" (Esc; l'hash diventa quello noto, non si
  richiede per lo stesso contenuto) / "Ricarica" (Invio, annullabile). I
  conflitti aspettano in coda finché non ci sono altri modali o dialoghi, e prima di
  chiedere si ricontrolla il disco.
- **Prima di salvare** `save_now` guarda il disco (`Document::disk_conflict`), perché il
  watcher può arrivare dopo o non osservare il file: se il contenuto non è quello noto,
  modale `SaveConflict` con Sovrascrivi / Annulla (Esc) / Ricarica (Invio). Annulla e
  Ricarica fermano anche la chiusura in corso.
- Rinominati: le tab seguono il file (`Workspace::rename_path`). Albero: si rilegge
  la cartella. Config globale, di progetto o un tema cambiati → `load_settings`.
  Omnibar: riscansiona già a ogni apertura.
- LSP: `client/registerCapability` è inoltrato come evento al `Manager`
  (`register_capability`), che tiene i watcher per server (`watch.rs`: glob con
  `globset`, `*` non attraversa `/`, pattern relativi a `baseUri`, `kind`);
  `did_change_watched_files` manda a ogni server solo gli eventi che ha chiesto
  (anche quelli dei nostri salvataggi, come VS Code). Capability
  `didChangeWatchedFiles` con `dynamicRegistration` e `relativePatternSupport`.

### Ricerca nel progetto (`project/src/search.rs`, `app/src/project_search.rs`)
- La barra laterale ha tre viste (`file_tree::Mode`): ESPLORA (albero), CERCA e GIT.
  Ctrl+Shift+F apre CERCA con il testo selezionato (se è su una riga) e il focus
  sul campo; Ctrl+Shift+E torna all'albero.
- Campi: query con Aa / parola intera / regex (stessa `SearchQuery` della barra di
  ricerca), sostituisci, file da includere, file da escludere (glob separati da
  virgole, sintassi gitignore relativa alla radice; un include `src` vale anche
  `src/**`, perché le override di `ignore` non guardano le cartelle genitrici).
- `search(root, query, aperti, cancel, on_file)`: `WalkBuilder::build_parallel`
  (`.gitignore`, `hidden(false)`, `.git` escluso, override), poi per ogni file
  `grep-searcher` (rilevamento binari: si ferma al primo NUL; UTF-8 lossy) con un
  `RegexMatcher` costruito da `Searcher::pattern()`, solo per trovare le righe
  candidate; le occorrenze vere vengono da `Searcher::find_in_line` (parola intera
  come nella barra, colonne in char). I documenti aperti si cercano nel loro rope
  (testo non salvato). Il matcher è in modalità CRLF (`$` prima di `\r\n`) e
  `multi_line`, altrimenti `$` non vale più nei file LF. `Outcome::unreadable` conta file
  e cartelle non letti (mostrati accanto ai risultati). Si ferma a `MAX_MATCHES` = 10.000 occorrenze; righe oltre
  1000 char tagliate nell'anteprima.
- Nell'app: un thread per ricerca; i file trovati arrivano su un canale `futures`
  letto con `Task::run(rx.ready_chunks(256))` (un messaggio per gruppo pronto) e
  ordinati per percorso. Ogni modifica di query, opzioni o filtri riparte:
  la precedente viene fermata (`AtomicBool` + `Handle::abort`) e i messaggi con
  una generazione vecchia scartati. Al più 1000 righe mostrate.
- Click su una riga: apre il file, seleziona l'occorrenza, vista centrata, posizione
  di partenza nella cronologia (Alt+←).
- Sostituisci: con il campo pieno l'elenco mostra l'anteprima (vecchio barrato in
  rosso, nuovo in `accent`, con `$1` espansi). "Tutto" → modale di conferma →
  per ogni file dei risultati `open_background` e `Searcher::replace_all_edits` sul
  testo attuale come una `ReplaceRanges` (un undo per file); niente viene salvato;
  riepilogo in un modale e nuova ricerca.
- Tastiera: ↑/↓ dai campi all'elenco, Invio apre, ←/→ chiude e apre i file; F4 e Shift+F4 passano tra
  i risultati anche dall'editor. × su una riga o un file, o Canc, li esclude da "Tutto". Quando i
  file cambiano si cerca di nuovo, e l'elenco cambia solo alla fine.

### Omnibar (`omnibar.rs`, `picker.rs`)
- Ctrl+Shift+K (Cmd su macOS): ambiti Tutto, File (Ctrl+P), Comandi (`>`, Ctrl+Shift+P), Simboli (`@`, Ctrl+Shift+O),
  Riga (`:`, Ctrl+G; anche `riga:colonna`). Il prefisso digitato per primo cambia ambito e
  sparisce dal campo; Tab passa al successivo. La scorciatoia dell'ambito già aperto chiude.
- Lo stesso pannello (`Fixed`) mostra i temi (anteprima con ↑/↓, Esc torna a quello di prima) e le
  posizioni di definizioni e riferimenti.
- **Ctrl+K è solo l'inizio degli accordi** (come in VS Code): prima apriva anche l'omnibar,
  che lampeggiava a ogni Ctrl+K Ctrl+O/T/W/V/I/\\. `Resolved::RunPending` (un comando da
  solo che è anche l'inizio di un accordo) resta per chi lo configura così: apre subito e,
  se il tasto dopo completa l'accordo e il campo è vuoto, chiude l'omnibar e lancia quello.
- Invio apre, Ctrl+Invio (Cmd su macOS) apre a lato: in un pannello nuovo, o nell'altro.
- File (`picker::Files`): scansione con `ignore` (parallela, `hidden(false)`,
  `require_git(false)`, `.git/` e `target/` esclusi) a ogni apertura, percorsi in un
  `nucleo::Injector`. `notify` è chiamato per ogni elemento: un `AtomicBool` lo riduce a un solo
  `Msg::Tick` in coda. Query vuota: prima i recenti, escluso il file attivo.
- Simboli: quelli del file (`outline`) e `workspace/symbol` del server, richiesto a ogni tasto
  (la richiesta superata è annullata). Il resto si filtra con `Fuzzy` (nucleo).
- Nel terminale Ctrl+K resta alla shell (taglia la riga); Ctrl/Cmd+Shift+K apre l'omnibar.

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
- Scrollbar (`State::scrollbars`, `Scrollbar`): 12 px sopra il bordo del testo,
  disegnate in un layer sopra il testo con `ui.muted` trasparente, più chiare
  sotto il mouse. La verticale compare se il documento è più alto della vista (o è
  già scorso; contenuto = ultima riga in cima + una vista); l'orizzontale se le
  righe **visibili** sono più larghe del testo (o la vista è già scorsa). Cursore
  proporzionale, minimo 24 px; trascinarlo scorre, un click sul binario lo centra
  lì e si continua a trascinare; il cursore di testo non si muove. Seguendo il
  cursore la riga in fondo resta sopra la barra orizzontale.
- Segni sulla barra verticale (`draw_marks`): occorrenze della ricerca a sinistra
  (le stesse del contatore, `SearchBar::matches`, valide solo per la `revision`
  contata: durante il ricalcolo spariscono), diagnostiche a destra (errori sopra,
  hint esclusi). Per le occorrenze una ricerca binaria per riga di pixel, quindi il
  costo non dipende dal loro numero.
- Rotella: `Lines` × 3 righe (winit su Windows manda 1.0 per tacca), Shift+rotella =
  orizzontale.
- Scroll verticale fino all'ultima riga in alto; orizzontale fino alla riga **visibile**
  più larga + 4 colonne (misurare tutto il file costerebbe troppo).
- IME: a ogni `RedrawRequested` si chiama `shell.request_input_method` con il rettangolo
  del cursore e il preedit; iced disegna da solo il testo in composizione. `Commit` →
  `InsertText`.

### Prestazioni
- **Righe oltre 10.000 char** (`LONG_LINE`, `widget/long.rs`): shaping del solo pezzo visibile,
  a blocchi di 256 char, senza colori. `Piece` dà le x rispetto all'inizio del pezzo: dentro
  vengono dai glifi, fuori da `Columns` × larghezza di una cella, quindi con emoji e caratteri
  larghi sono approssimate. Le posizioni a schermo si calcolano in `f64` (`Piece::left`): in un
  `f32` la fine di una riga da 10 MB non ha più i singoli pixel. Chi deve misurare una riga
  passa da `State::piece`, mai da `cache.get(line_text(..))`. Il confronto di git mostra solo
  i primi 10.000 char.
- **File enormi** (`huge.rs`): oltre 20 MB, o con una riga oltre 1 MB, niente albero di
  tree-sitter né LSP; lo dice la barra di stato accanto al linguaggio. Si decide
  all'apertura, quando cambia il percorso e dopo un inserimento oltre 1 MB; resta così
  finché il documento non si chiude.
- **Tempi a schermo**: "Vista: mostra/nascondi i tempi di disegno". `App::timed_update` e
  `timed_view` avvolgono `update` e `view`; il riquadro è l'ultimo figlio dello `stack` e
  chiude il frame. Non comprende la GPU. Le parti sono sommate se arrivano più messaggi.
- Misure (M2 Pro, release, dal tasto alla fine del disegno, mediana): file piccolo 1,0 ms;
  100.000 righe 1,4 ms (.rs 0,8, con 3 ms di parse, 330 MB che salgono fino a ~670
  scrivendo a lungo); 50 MB 1,3 ms e 250 MB; una riga da 10 MB 16 ms e 130 MB (prima 7 s
  e 3 GB). Primo disegno 0,2–0,3 s, quasi tutto finestra e GPU.

### `LineCache` (`widget/layout.rs`)
- Chiave = **contenuto** della riga, non il numero: la cache sopravvive a scroll e a
  modifiche che spostano le righe, e i numeri del gutter si condividono tra righe.
- `end_frame()` scarta le voci non usate nel frame precedente. Il renderer tiene solo
  `Weak`: ciò che è stato disegnato deve restare vivo fino al frame dopo.
- Il font di default è JetBrains Mono, incluso; una famiglia configurata ma non installata
  ricade su quello. `char_width` è misurata su "0000000000".

### Comandi, scorciatoie e palette (`commands.rs`, `keymap.rs`)
- `commands::COMMANDS`: **unico registro** (`Cmd`, id per `[keys]`, etichetta per la
  palette, ambito, scorciatoie di default scritte come in configurazione, `mod` =
  Ctrl/Cmd). Lo usano palette, menu File e `Keymap`. `App::run(cmd)` è l'unico
  punto che esegue un comando (scorciatoia, palette, menu).
- `Keymap::new(&config.keys)`: per ogni comando i default, o quelli configurati che
  li sostituiscono (`""` = nessuna); una combinazione configurata toglie la stessa
  ai default degli altri comandi. Id sconosciuti → errore di configurazione.
- Risoluzione: i comandi di ambito **Editor** (undo/redo, copia/taglia/incolla, righe,
  Ctrl+A, Ctrl+D, Ctrl+Shift+L, cursori sopra/sotto) li risolve il widget, solo con il
  focus: i campi (ricerca, rename) tengono i loro Ctrl+C/V. Quelli di ambito
  **App** e tutti gli accordi su due tasti li risolve l'app: la subscription
  (`listen_with` accetta solo un `fn`, senza il keymap) manda `Message::Key`, e
  `App::key` → `Keymap::resolve(pending, chord)` → `Global::Run(cmd)`, oppure
  `Pending` (primo tasto di un accordo, in `App::chord`; il widget ignora i tasti
  finché è armato), oppure i tasti fissi (`keymap::fixed`: Esc, Invio, ↑/↓, Other).
- Nel widget (`keymap::map`): comando di editor → `Action::Run`; un tasto che
  inizia una qualsiasi scorciatoia non è mai testo né tasto di editing (Alt+←/→,
  Shift+Alt+F, Ctrl+Tab); poi i tasti fissi (frecce, Home/End, PagSu/Giù, Invio,
  Backspace/Canc, Tab, Shift+Tab = segnaposto precedente) e il testo.
- `keymap::chord`: le lettere vengono da `Key::to_latin(physical_key)` (minuscole),
  così Ctrl+Z resta sul tasto Z con layout non latini. Ctrl+Alt con un carattere è
  AltGr su Windows (es. `[` = AltGr+è, € = AltGr+E): mai una scorciatoia.
  Ctrl+Alt+↑/↓ sì (non producono testo).
- Default notevoli: Ctrl+Shift+K omnibar, Ctrl+Shift+P/F1 comandi, Ctrl+P file, Ctrl+G riga, Ctrl+K Ctrl+O apri
  cartella, Ctrl+K Ctrl+W chiudi tutte le tab, Ctrl+K Ctrl+I hover, Ctrl+K Ctrl+T tema, Ctrl+K Ctrl+V anteprima del Markdown, Ctrl+, impostazioni,
  Ctrl+Tab (Ctrl anche su macOS), Ctrl+Space, Ctrl+Shift+Space, Shift+Alt+F,
  F2/F8/F12, Ctrl+. correzioni e refactoring, Alt+←/→ cronologia (su macOS Ctrl+- / Ctrl+Shift+-), Ctrl+B barra
  laterale, Ctrl+Shift+E esplora file, Ctrl+Shift+F cerca nel progetto.
  Ctrl+/ o Ctrl+Shift+7 (il `/` italiano) commenta, Alt+↑/↓ sposta le righe, Shift+Alt+↑/↓ le
  duplica, Ctrl+] / Ctrl+[ rientro, Ctrl+Shift+S salva con nome; `edit.delete_lines` non ha tasti
  (Ctrl+Shift+K è l'omnibar).
  Ctrl+Shift+O simboli: sul PC Windows usato per i test è anche un tasto rapido globale di un
  altro programma (`RegisterHotKey` → errore 1409) e lì non arriva all'app.
- Il tema scelto si scrive in `theme` della configurazione globale con `toml_edit` (commenti e
  resto del file restano; il file nasce dall'esempio se manca; se non è leggibile o non è TOML
  valido, errore e file intatto).

## Debug (`crates/dap`, `app/src/debug.rs`)
- `Session` ha un runtime tokio suo, che finisce con lei: compila, avvia l'adattatore, manda i
  breakpoint, segue il programma. La UI non aspetta mai: eventi su un canale, variabili ed
  espressioni come future. Ciò che si chiede vale finché il programma è fermo lì (`turn`).
- Adattatori (`adapters.rs`), nessuno scaricato da noi: Rust con CodeLLDB (nel `PATH` o tra le
  estensioni di VS Code) o `lldb-dap`; Python con `debugpy` (il Python di `.venv`/`venv` del
  progetto, poi quello del `PATH`); C# con `netcoredbg` (`PATH` o winget). Altri con `[dap.<nome>]`.
- F5 (`debug/launch.rs`): continua, o riavvia l'ultima cosa avviata, o propone le voci
  `[debug.<nome>]`, i programmi di Cargo, i `.csproj` eseguibili, il file Python attivo (l'elenco solo
  se ce n'è più di una). `options` va all'adattatore com'è, con i nomi di `launch.json`; `attach`
  per un programma già in esecuzione.
- C#: `dotnet build`, poi argomenti, ambiente e indirizzo di `launchSettings.json`. Il browser si apre
  una volta, quando ASP.NET scrive "Now listening on" (`launchBrowser`, `launchUrl`). La copia dei
  messaggi verso il debugger si spegne, altrimenti in console sarebbero doppi (`dotnet::ONCE`).
- Breakpoint: F9 o click nel gutter, per file e riga; seguono il testo e tornano con la sessione.
  Tasti: F10, F11, Shift+F11 i passi, F6 pausa, Shift+F5 ferma, Ctrl+Shift+F5 riavvia, Ctrl+Shift+D
  il pannello.
- Tab "Debug" del pannello in basso: stack e thread, variabili (i figli si chiedono aprendo un nodo),
  breakpoint, console con le espressioni. Con il programma fermo il popup del mouse mostra il
  valore: mai una chiamata, guardare non deve eseguire niente.
- Test: `fake-dap`; quelli con gli adattatori veri sono ignorati (`codelldb`, `debugpy` con
  `KRUSTY_PYTHON`, `netcoredbg` con `KRUSTY_DOTNET`), eseguiti su Windows.

## LSP (`crates/lsp`)

### Modello asincrono
- iced usa il suo executor (`thread-pool`, non tokio): il crate ha un **runtime tokio
  proprio** (multi-thread, 2 worker "lsp") dentro `Manager`. La UI non aspetta mai:
  le scritture passano da un canale `unbounded`, le risposte sono future su `oneshot`
  da dare a `Task::perform`. Gli eventi dei server (notifiche, chiusure) arrivano
  all'app con `Subscription::run_with` su un `UnboundedReceiver` (preso una volta:
  `Arc<Mutex<Option<_>>>` con `Hash` costante).
- Edition 2024: un `impl Future` restituito da un metodo cattura `&self`; i metodi del
  client dichiarano `+ use<>` (future indipendenti dal client).
- `Client`: task di scrittura (canale → `write_frame`), task di lettura
  (`FrameReader` → risposte alle richieste in attesa per ID, notifiche come `Event`,
  richieste del server con risposta immediata), task che legge stderr (log; l'ultima
  riga va nel messaggio di crash). `connect` funziona su qualsiasi stream (i test usano
  `tokio::io::duplex`).
- Richieste del server: `workspace/configuration` → le impostazioni di ogni sezione chiesta
  (vedi Impostazioni dei server), `null` se non ci sono,
  `workDoneProgress/create`, `client/(un)registerCapability`, `showMessageRequest` →
  `null` (il messaggio è mostrato), `workspaceFolders`, il resto `MethodNotFound`.
  `workspace/inlayHint/refresh` e `semanticTokens/refresh` → `null`, e passano all'app come
  notifiche.
  `workspace/applyEdit` va all'app (`Event::Request`), che risponde con `Client::respond`
  dopo aver mandato i `didChange`.
- Si dichiarano **solo** le capability implementate (sincronizzazione con didSave,
  publishDiagnostics, definition con linkSupport, hover markdown/plaintext,
  completion con snippet, insertReplace, labelDetails, contesto e `resolveSupport`
  per documentation, detail e **additionalTextEdits** (senza, rust-analyzer non
  propone le voci da importare), formatting, references, rename con prepareSupport,
  signatureHelp con labelOffsetSupport e activeParameterSupport,
  codeAction con resolve di `edit`, `dataSupport` nelle diagnostiche, applyEdit,
  inlayHint (senza resolve) e semanticTokens (solo `full`) con refreshSupport,
  `workspaceEdit.documentChanges`, workDoneProgress, showMessage, configuration,
  workspaceFolders) e
  `positionEncodings: ["utf-8", "utf-16"]`: si usa quella scelta dal server (assente
  = utf-16).
- Timer: l'executor di iced non ne ha; `Manager::sleep` e `Manager::timeout` creano
  il timer **dentro** il runtime tokio (`rt.spawn`), altrimenti panic "no reactor".
- Spegnimento: `shutdown` (timeout 2 s) poi `exit`; dopo 1 s (`EXIT_TIMEOUT`) il processo
  viene ucciso. Il future finisce quando il processo non c'è più.
- `Server::process` cresce a ogni avvio ed è in ogni `ServerEvent`: gli eventi di un
  processo già sostituito si ignorano (`Manager::is_stale`).
- `initialize` ha una scadenza di 60 s (`INIT_TIMEOUT`); le altre richieste no. Dopo un
  avvio fallito lo stato resta `Failed` con il suo motivo.
- `Manager::stop_unused(radice)`: i server di altre cartelle si spengono quando non hanno
  più documenti; quelli della cartella aperta restano.
  Chiudendo la finestra l'app aspetta `shutdown_all` e poi esce.

### Impostazioni dei server (`servers.rs`, `Manager::set_settings`, `Settings::server_settings`)
- Per **nome del server**, non per linguaggio (TypeScript, TSX e JavaScript ne hanno uno solo):
  `[lsp.rust-analyzer.settings.rust-analyzer] check.command = "clippy"`. Dentro `settings` ci sono
  le sezioni di VS Code, senza controlli: le conosce solo il server. Il nome di un server
  configurato è quello del programma senza estensione. Un nome sconosciuto è un errore di
  configurazione. Una chiave tra virgolette con i punti resta una chiave sola.
- Le stesse impostazioni arrivano in tre modi, perché ogni server ne usa uno: risposta a
  `workspace/configuration` (`section`: `python.analysis` scende nelle tabelle),
  `workspace/didChangeConfiguration` (dopo `initialized`, prima dei `didOpen`, e a ogni
  cambiamento), `initializationOptions`. Queste ultime sono `init_options` se c'è, altrimenti la
  sezione con il nome del server (come fa l'estensione di rust-analyzer).
- Una modifica vale subito, senza riavviare; `init_options` dal prossimo avvio (lo dice la barra
  di stato). `ServerConfig` non le contiene: cambiarle non deve far nascere un altro server.
- `default_settings`: typescript-language-server dà gli inlay hint solo se li chiediamo (i nomi dei
  parametri solo davanti ai valori letterali, altrimenti `...data:` in ogni `console.log`); le chiavi
  dell'utente vanno sopra le nostre una per una (`merge`).

### Posizioni e sincronizzazione
- `position.rs`: `to_lsp(rope, char, enc)` e `from_lsp(rope, Position, enc)`; utf-16
  conta le unità (emoji fuori dal BMP = 2), utf-8 i byte. Una posizione a metà di un
  carattere o oltre la riga viene agganciata. `advance(start, testo, enc)` calcola la
  fine di un testo senza rileggere il rope.
- `didChange` (`sync::content_changes`): dall'ultima `Change` alla prima di ogni
  transazione (stessa regola di `byte_edits`): inizio con `to_lsp(before, at)`, fine
  con `advance(inizio, deleted)`. Oltre 64 modifiche, o con un server a sync `Full`,
  il testo intero.
- **Versioni**: `Versions` tiene le ultime 64 versioni inviate (testo a quella versione
  e transazioni successive). Una posizione del server con versione `v` si converte con
  il testo di `v` e si sposta con `map_pos` attraverso le transazioni dopo (inizio
  `After`, fine `Before`); versione sconosciuta o dimenticata → risposta **scartata**.
  Le diagnostiche senza versione valgono per quella corrente.
- Le richieste (definition, hover) non hanno versione: l'app le scarta se il documento
  attivo o la sua `revision` sono cambiati (`goto::Ticket`) o se ne è partita una più
  recente; un hover superato viene annullato con `$/cancelRequest`.

### Server
- `SERVERS` (`servers.rs`): `rust-analyzer` (Rust), `pyright-langserver --stdio`
  (Python), `typescript-language-server --stdio` (TypeScript, TSX → `typescriptreact`,
  JavaScript, `.jsx` → `javascriptreact`), `csharp-ls server --stdio` (C#; `dotnet tool
  install -g csharp-ls`; le versioni senza il sottocomando `server` vogliono `args = []` in
  `[languages.csharp] lsp`). Aggiungere un server = una voce con il nome
  del linguaggio di `editor-syntax` e il `languageId`.
- `vscode-html` e `vscode-css` (`vscode-langservers-extracted`: due comandi, installati ognuno
  nella sua cartella), `yaml-language-server` (scarica da solo gli schemi da schemastore.org),
  `bash-language-server` (gli errori solo con `shellcheck` nel PATH). Ai due di VS Code servono
  `init_options` (`default_init_options`: formattazione, linguaggi incorporati) e sezioni non
  vuote (`default_settings`): con `null` il controllo degli stili va in errore.
- **Server accanto** (`ServerConfig::beside`, per ora solo Angular): un documento può averne più
  d'uno, prima quello del suo linguaggio. Ricevono lo stesso testo con gli stessi numeri di
  versione (un solo `Versions`). `angular` (`ngserver`, HTML e TypeScript) c'è se, salendo dal file,
  si trova `node_modules/@angular/core` o `angular.json` (`Framework::project_of`: per documento,
  così va anche con Angular in una sottocartella); `install::found_args` gli dice dove sono
  TypeScript e il suo servizio.
  - Una risposta sola (hover, definizione, firma, riferimenti, rename): `Manager::ask` chiede a
    tutti e vale il primo, nell'ordine, che ha trovato qualcosa (`PATIENCE` = 20 s per gli altri).
    Nei template e per riferimenti e rename (`First::Beside`) viene prima quello accanto, che vede
    anche gli usi nei template.
  - Completamento e code action uniscono le voci man mano che arrivano, ognuna con il suo server
    (resolve e comandi tornano a lui); le diagnostiche si tengono per server.
  - Formattazione, struttura, semantic tokens, inlay hint e `workspace/symbol`: solo il principale.
  - La barra di stato ha una pillola per server.
- Un server per (configurazione, radice del workspace), avviato al primo documento del
  linguaggio, oppure **all'apertura della cartella** (avvio e "Apri cartella"): `sync_lsp`
  chiede a `editor_project::kind::languages` il tipo di progetto (`Cargo.toml` → Rust;
  `pyproject.toml`, `setup.py`, `requirements.txt`... → Python; `package.json`,
  `tsconfig.json`, `deno.json`... → TypeScript, che è anche il server di JavaScript;
  `*.sln`, `*.slnx`, `*.csproj` → C#) e
  `Manager::prepare` li avvia senza documenti, una volta per cartella (`Lsp::prepared`).
  Solo la radice, non le sottocartelle; si avviano sempre, senza chiedere. Cambiando
  cartella `stop_unused` spegne quelli della vecchia senza documenti. `find_program` cerca nel PATH con PATHEXT (gli shim `.cmd` di npm); su
  Windows i server partono con `CREATE_NO_WINDOW`.
- **PATH** (`shell_env.rs`): un'app aperta dal Finder ha solo
  `/usr/bin:/bin:/usr/sbin:/sbin`. Su Unix, senza `TERM` (cioè non da un terminale),
  all'avvio si chiede alla shell (`$SHELL -l -i -c … env`, al più 5 s, sul runtime
  dell'LSP); `sync_lsp` non avvia server finché non risponde (`Lsp::waiting_path`).
  Il risultato serve a trovare i server ed è il loro `PATH` (lanciano `cargo`, `node`).
  Su Windows un'app ha il `PATH` di chi l'ha avviata, che può essere vecchio: all'avvio e prima di
  un'installazione si aggiungono le cartelle del registro; se manca ancora Node.js si chiede a
  PowerShell, il cui profilo può aggiungerlo (fnm).
- "LSP: riavvia i server del file" (`lsp.restart`) riavvia anche un server in esecuzione, con il
  `PATH` di adesso.
- Programma mancante → stato `NotFound` (nessun nuovo tentativo, l'editor funziona);
  crash → `Failed(messaggio)` con "Riavvia" nella barra di stato, che riapre tutti i
  documenti di quel server.
- **TypeScript 7** non ha `tsserver`, la parte che usa typescript-language-server: con solo quello
  il server non parte. Si installa quindi `typescript@6`, e la barra di stato propone
  l'installazione anche se il server c'è ma non trova un TypeScript adatto (`missing_part`).
  Quello nella nostra cartella è `tsserver.fallbackPath` (`with_tsserver`): vale anche per un
  server nel `PATH`, e solo se il progetto non ha un TypeScript usabile. Il server LSP nativo di
  TypeScript 7 (`tsc --lsp`) non è usato.
- Un server fallito riprova da solo quando le sue impostazioni cambiano (`Manager::try_again`).
- **Installazione guidata** (`install.rs`, nell'app `lsp.rs`): per i server predefiniti
  (`install::recipe`, per programma: un percorso nella configurazione non ce l'ha) la barra di
  stato dice "non installato: clic per installarlo", e così il comando "LSP: installa il
  server del linguaggio" (`lsp.install`). Anche un proxy di rustup senza il componente
  (`Failed` con "is not installed for the toolchain"/"rustup component add",
  `missing_part`). La installano i programmi che li distribuiscono, mai un download
  nostro: `rustup component add rust-analyzer`; `npm install --prefix <dir>` (typescript@6 e
  typescript-language-server, pyright); `dotnet tool install --tool-path <dir> csharp-ls`.
  `<dir>` = `editor_config::servers_dir()/<programma>` (`data_local_dir()/servers`, non
  osservata da `watch.rs`); `Manager::start` cerca lì dopo il `PATH`
  (`install::find_installed`: `node_modules/.bin` o la cartella stessa). Strumento mancante →
  modale con cosa installare (Node.js, rustup, .NET SDK) e dove; altrimenti
  `Modal::ConfirmInstall` con la riga di comando, poi un thread (`background::run`), uno alla
  volta (`Lsp::installing`, "installazione…" nella barra). Riuscita → `Manager::retry`
  riavvia i server di quel programma (`NotFound`/`Failed`), che riaprono i loro documenti;
  errore → le ultime righe dello strumento in un modale.
- `lsp.log`: `err` stderr, `log` `window/logMessage`, `!!` avvii, chiusure ed errori; con il
  traffico anche `-->` inviato e `<--` ricevuto (vedi Log).
- Test: `fake-lsp` è un `[[bin]]` del crate (`test = false`), usato da
  `tests/process.rs` tramite `CARGO_BIN_EXE_fake-lsp`: pubblica come diagnostica il
  testo che ha ricostruito dai `didChange` (così i test verificano la
  sincronizzazione), risponde a hover e definition, `--utf8` sceglie utf-8. Per il
  M4b: completamento (`esempio` snippet con import, `voce_00..29`, `isIncomplete`
  per le parole che iniziano con `x`, resolve con documentazione), firma di
  `esempio` (parametro = virgole dopo l'ultima `(` della riga), formattazione (spazi
  finali, tab iniziali → 4 spazi), riferimenti e rename per parola intera
  (`documentChanges` con versioni; i `.rs` della radice non aperti con versione
  `null`; `--changes` usa la forma `changes`), code action (una con resolve, una
  disattivata, un comando che chiede `applyEdit`, una correzione per diagnostica),
  inlay hint (`: tipo` dopo `let nome`, `primo: ` dopo `esempio(`),
  semantic tokens (`let` parola chiave, `esempio` funzione).
  Per provare l'app senza rust-analyzer: copiarlo come `rust-analyzer.exe` in una
  cartella messa in testa al PATH.

### Nell'app
- Barra di stato: messaggio (`window/showMessage` errori e avvisi, chiudibile),
  stato del server o `$/progress` (titolo, messaggio, %), errori e avvisi del
  documento, riga e colonna (in grafemi, da 1), linguaggio.
- Diagnostiche: convertite in **char** all'arrivo (con la versione) e poi mappate a
  ogni modifica, così restano al loro posto mentre si scrive. Squiggle = quad di 1 px
  a onda triangolare, colorati per severità (gli hint non si disegnano); un punto nel
  gutter per riga (la più grave). F8/Shift+F8: successiva/precedente con wrap, hint
  esclusi.
- **Problemi** (`problems.rs`, Cmd/Ctrl+Shift+M o click sui contatori della barra di stato):
  prima tab del pannello in basso, sopra il terminale (che resta sotto con il suo stato).
  Errori, avvisi e info (hint esclusi) di tutti i file, per file e posizione: per i documenti
  aperti le posizioni mappate sul testo, per gli altri quelle pubblicate (`Diagnostics::files`,
  con l'encoding del server). Click = salto, con la posizione di partenza nella cronologia.
  Niente tastiera, filtri né raggruppamenti chiudibili; al più 1000 righe.
- **Anteprima del Markdown** (`preview.rs`, Ctrl+K Ctrl+V, "Markdown: anteprima a lato", anche
  nel menu "⋯"): per pannello (`Previews::shown`, un `Show`), a destra dell'editor dentro il
  pannello (`Side`) o al suo posto (`Only`: un livello dello `stack` sopra l'editor, che
  conserva il suo stato e non riceve `Edit`/`Pointer`, come sotto la pagina di benvenuto),
  solo mentre la tab attiva è un file Markdown; il modo è del pannello, non della tab.
  `Only` arriva da "Apri l'anteprima" nel menu dell'albero (solo sui file Markdown) e dal
  comando "Markdown: apri l'anteprima". Sulla barra delle tab, a destra e solo per i file
  Markdown, la scelta come in VS Code (`tabs::show_choice`, un `segmented` con le icone
  Testo / Testo e anteprima / Anteprima, `tabs::Msg::Show`); tornando al testo l'editor
  riprende la tastiera. `pulldown-cmark` (tabelle, barrato, caselle)
  → `Block` (titoli, paragrafi, voci con profondità, citazioni, codice colorato con
  `markdown::highlight`, tabelle, immagini, righe), rifatti per `(revision, generazione del
  tema)` e disegnati con `rich_text`. Lo scroll segue l'editor **in proporzione**
  (`EditorView::on_scroll` → `snap_to`), quindi con immagini o blocchi alti è approssimato.
  Link http/https/mailto col programma del sistema (`open`, `xdg-open`, `rundll32`), gli
  altri come file relativi al documento nell'editor. Immagini locali con la feature
  `image` di iced (al più larghe quanto l'anteprima); quelle remote sono il loro testo.
- Popup (`popup.rs`): overlay di `EditorView` (`Widget::overlay`), sopra la riga se
  c'è spazio, altrimenti sotto; al più 640×360, il resto scorre (`scrollable` nel popup dell'hover).
  Si apre dopo 500 ms di mouse fermo sul testo (`Pointer::Rest`) o con Ctrl+K Ctrl+I
  (al cursore); sparisce muovendo il mouse oltre 4 px, a ogni tasto o click,
  ma non mentre il mouse ci va o ci sta sopra (`Popup::reachable`, `on_the_way`).
- Go-to-definition: F12 o Ctrl+click (il click sposta prima il cursore). Un risultato:
  apre o attiva il file, cursore sulla posizione (`targetSelectionRange` per i link),
  vista centrata (`EditorView::center(n)`: il widget centra quando `n` cambia). Più
  risultati: elenco nel pannello dell'omnibar (`App::open_locations`),
  filtrabile, con la riga di anteprima (dal documento aperto o dal disco).
- Link con Ctrl (Cmd su macOS) premuto (`link.rs`): il widget manda
  `Pointer::Link { pos }` quando il carattere sotto il mouse cambia con il
  modificatore premuto (anche premendolo o rilasciandolo da fermi; `None` quando
  finisce). Per ogni parola nuova (`word_at`) parte `textDocument/definition`
  (quella superata annullata con `$/cancelRequest`); se c'è un risultato il range
  (`originSelectionRange` dei `LocationLink`, altrimenti la parola) torna al
  widget con `EditorView::link`, valido solo per il documento e la `revision`
  della richiesta. Il widget lo colora con `ui.link` del tema (`theme::LINK`, una
  `Highlight` fuori da `NAMES` aggiunta agli span della riga, quindi anche la
  `LineCache` lo distingue), lo sottolinea con un quad di 1 px e mostra il cursore
  a mano (`mouse_interaction`).
- Cronologia (`nav.rs`): Alt+←/→ o i pulsanti laterali del mouse (Indietro/Avanti,
  `mouse::Button::Back`/`Forward` nella subscription → `Cmd::NavBack`/`NavForward`;
  su macOS Logi Options+ manda invece uno swipe orizzontale, che winit ignora:
  `swipe.rs` lo legge con un monitor locale di `NSEvent`, `deltaX` > 0 = indietro);
  ogni salto salva la posizione di partenza; le posizioni
  seguono le modifiche (`map_pos`), un documento chiuso viene riaperto dal percorso,
  quelli irraggiungibili (senza file) vengono saltati. Al più 100 posizioni.
- Hover: `markdown.rs` con `pulldown-cmark` → paragrafi, titoli (grassetto), elenchi,
  codice in linea (monospace colorato), blocchi di codice colorati con `editor-syntax`
  se il linguaggio è noto (nome o estensione), grassetto, corsivo. Link e HTML
  restano testo.
- Popup dell'editor: `EditorView::popups(Vec<Popup { anchor, below, content }>)`,
  disegnati in un `overlay::Group`, sotto o sopra la riga dell'ancora (si scambiano
  se manca spazio). Ordine fisso: rename (ha stato: deve restare primo), completamento,
  code action, firma, hover. L'overlay inoltra `operate` (focus), eventi e cursore del mouse e
  cattura click e rotella sopra di sé, così l'editor non perde il focus.

### Completamento (`completion.rs`)
- Si apre sui caratteri di trigger del server (subito), digitando una parola (dopo
  `DELAY` = 80 ms dal primo carattere) o con Ctrl+Space. Prima della richiesta
  `sync_docs` manda il `didChange` del testo appena scritto.
- Le posizioni delle voci valgono per la versione della richiesta: il range della
  voce si converte nel testo di quella versione (`Versions::text_at`) e si applica
  **relativo** alla parola e al cursore di allora (inizio parola → cursore, più
  l'eventuale parte dopo per un replace). Gli `additionalTextEdits` si mappano con
  `map_range`. `REPLACE_WORD = false`: di un `InsertReplaceEdit` si usa `insert`.
- Filtro e ordinamento locali con nucleo (`filterText` o label; punteggio, poi
  `sortText`, poi label; `preselect` con la parola vuota). Si richiede di nuovo solo
  se la lista è `isIncomplete` e la parola è cambiata (`TriggerForIncompleteCompletions`);
  una lista incompleta resta aperta (nascosta) anche se niente corrisponde.
- Si chiude cambiando documento, con una selezione, uscendo dalla parola (o
  cancellandola, se era aperta digitando), con Esc, con i tasti globali, con i
  comandi che non sono digitazione, Backspace/Canc o ←/→. Le richieste superate e
  i resolve vengono annullati con `$/cancelRequest`.
- La documentazione della voce selezionata arriva con `completionItem/resolve`
  (lazy, una alla volta). Invio/Tab/click accettano: se la voce non è ancora
  risolta si aspetta il resolve (`accepting`), perché gli import di rust-analyzer
  arrivano solo lì; poi `Command::Complete` (vedi Core). Un `command` che finisce
  con `triggerParameterHints` apre la firma.
- Popup sotto la parola: icona del tipo, label con i caratteri trovati, dettaglio a
  destra, pannello della documentazione; 10 righe visibili con scroll da tastiera.

### Formattazione (`format.rs`)
- Shift+Alt+F → `textDocument/formatting` con il rientro **del documento** (vedi
  Core) e, da `.editorconfig`, `trimTrailingWhitespace` e `insertFinalNewline`.
  Con un valore fisso typescript-language-server rientrava a 4 un progetto a 2
  (rustfmt invece ignora queste opzioni e usa la sua configurazione). Le `TextEdit` sono convertite
  con `map_range` dalla versione della richiesta, ridotte con `diff::minimize` e
  applicate con `ReplaceRanges` (una transazione, selezioni mappate). Una risposta
  per un documento cambiato nel frattempo è scartata.
- Ctrl+K Ctrl+F: solo le righe selezionate (o quella del cursore), con `rangeFormatting` o, se il
  server non lo offre, formattando tutto; in ogni caso `diff::minimize_lines` tiene solo le
  modifiche che toccano quelle righe (un gruppo che cambia più degli spazi si prende intero).
- Al salvataggio (`BEFORE_SAVE`), un passo alla volta, ognuno sul testo lasciato dal precedente:
  `source.fixAll` (`fix_on_save`), import (`organize_imports_on_save`), formattazione
  (`format_on_save`, di default solo Rust; nelle impostazioni un pulsante per linguaggio). Le tre
  chiavi valgono in `[editor]` e in `[languages.x]`. Solo modifiche al documento stesso, mai
  comandi. typescript-language-server con `organizeImports` ordina soltanto: prima si chiede
  `source.removeUnusedImports`, se il server lo dichiara e il file non ha errori.
  Poi si salva;
  dopo `SAVE_TIMEOUT` = 1,5 s, o con un errore, salva com'è. Una richiesta in attesa **per
  documento** (`format::Waiting`): salvare un altro file non annulla il primo. Chiudendo (Salva del
  modale) non si formatta.

### Occorrenze (`occurrences.rs`)
- `[editor] occurrences` (di default sì): cursore fermo da 200 ms su una parola, senza selezione →
  `textDocument/documentHighlight`; senza un server che lo offra, le parole uguali tra le righe
  visibili. Spostandosi da un'occorrenza all'altra restano; una modifica le toglie. Colore
  `ui.occurrence`.

### Riferimenti e rename
- Shift+F12 (`references.rs`): `includeDeclaration`, risultati ordinati per file e
  riga nell'elenco di posizioni (file, riga, anteprima; i file non aperti letti una
  volta); Invio salta.
- F2 (`rename.rs`): `prepareRename` se il server lo supporta (range, placeholder o
  comportamento di default = `word_at`), altrimenti la parola al cursore; campo
  `text_input` in un popup sotto il simbolo, con il testo selezionato. Invio manda
  `textDocument/rename`, Esc o un click nell'editor chiudono.
- `WorkspaceEdit` (`workspace_edit.rs`): `documentChanges` (con versioni) o `changes`; le operazioni sui
  file (create/rename/delete) rifiutano tutto. Prima si convertono **tutte** le
  modifiche in char: per i documenti aperti con la versione della modifica o, se
  manca, con quella che il server aveva alla richiesta (salvata per ogni documento);
  se una versione non è più nota non si applica niente. I file non aperti si aprono
  con `Workspace::open_background` (in fondo, senza attivarli). Una `ReplaceRanges`
  per file; i file restano modificati e non salvati. Riepilogo nella barra di stato
  (un file già aperto) o in un modale con l'elenco dei file.

### Code action (`code_action.rs`)
- Ctrl+. ("Correzioni e refactoring", `lsp.code_action`): `textDocument/codeAction` per la
  selezione, con le diagnostiche che tocca (`Diagnostic::raw`, com'erano arrivate, `data`
  compreso, con il range di adesso). Elenco sotto il cursore: correzioni (prima le
  `isPreferred`), refactoring, azioni sul file, resto; quelle `disabled` non ci sono. ↑/↓,
  Invio/Tab o click, Esc; qualsiasi altro tasto, o un cambio di testo, cursore o pannello, lo
  chiude e annulla la richiesta.
- Scelta: senza `edit` si chiede `codeAction/resolve` (se il server lo offre); prima le
  modifiche, poi l'eventuale `command` con `workspace/executeCommand`, solo se è tra quelli
  dichiarati dal server (gli altri sono dell'estensione di VS Code: messaggio). Il comando
  parte dopo i `didChange` (`sync_docs`).
- `workspace/applyEdit` si accetta in qualsiasi momento, tranne mentre si esce. Le posizioni
  senza versione valgono per l'ultima inviata.
- La barra di stato nomina i file modificati oltre a quello davanti; un errore è un modale.

### Lampadina (`lightbulb.rs`)
- Cursore fermo da 400 ms: si chiedono le code action; se ci sono, una lampadina nel gutter, colorata per
  una correzione, spenta per i soli refactoring (le azioni sul file intero non contano). Un click
  apre l'elenco di Ctrl+. `[editor] lightbulb`.

### Inlay hint (`inlay_hints.rs`, `widget/inlay.rs`)
- `[editor] inlay_hints` (di default sì, anche nelle impostazioni); "Vista: mostra/nascondi i
  suggerimenti nel codice" (`view.inlay_hints`, senza tasti) li nasconde fino al riavvio.
- `App::pull` (`pull.rs`, comune ai semantic tokens), dopo ogni messaggio: la richiesta è per
  **tutto** il documento, per quelli visibili nei pannelli, quando cambia `Key` (revisione,
  processo del server, `refresh`): subito all'apertura, 400 ms dopo l'ultima modifica; quella
  superata è annullata, `ContentModified` e `ServerCancelled` fanno riprovare. Nell'attesa gli
  hint di prima seguono il testo (`moved`); uno il cui testo intorno è cancellato sparisce.
- L'etichetta **entra nella stringa** di cui si fa lo shaping (`inlay::weave`), e `Slots` traduce
  tra i byte della riga e quelli con le etichette. Quindi testo con e senza hint sono voci
  diverse della `LineCache`, e chi misura una riga passa sempre da `State::piece`. Un `Hint` di
  parametro è `leads` (il cursore sta dopo l'etichetta), un tipo no (il cursore sta prima).
  Per disegnare un tratto di testo si usa `Piece::span`, che lascia fuori gli hint ai bordi; il
  cursore è `x_for_byte`. Un click sull'etichetta va accanto. Colore: `theme::INLAY`
  (`ui.muted`) su un riquadro `ui.tab_active`.
- Etichette oltre 40 char tagliate. Niente hint nelle righe oltre `LONG_LINE`, nei file enormi
  (non hanno LSP) e nel confronto di git.
- 9000 hint su 12.000 righe con rust-analyzer (debug): ~1 s dal tasto ai nuovi, pausa compresa.

### Semantic tokens (`semantic.rs`)
- `[editor] semantic_tokens` (di default sì, anche nelle impostazioni). Si chiedono con
  `App::pull` (vedi Inlay hint), sempre `full`; decodificati in char fuori dal thread della UI.
- Solo i **nomi** (`highlight`: tipo del server → nome di `NAMES`; i modificatori sono ignorati; una
  parola chiave solo dove tree-sitter vede una variabile, come `value` in C#): stringhe, commenti,
  numeri e operatori restano a tree-sitter, che li distingue meglio (`augmentsSyntaxTokens`). Un tipo di token sconosciuto non colora niente.
- Mentre carica il progetto rust-analyzer chiama `const` ogni nome usato come valore: uno con lettere
  minuscole diventa una variabile (`guessed`), finché con `semanticTokens/refresh` arrivano quelli giusti.
- Una modifica sposta i token e toglie quelli che tocca (`moved`, un solo passaggio): fino alla
  risposta vale il colore di tree-sitter, che ha già il testo nuovo.
- `semantic::over` li mette sopra gli span di tree-sitter in `HighlightCache`, che vale finché
  l'`Arc` dei token è lo stesso. Senza linguaggio di tree-sitter o su righe lunghe, niente.
- 38.000 token su 12.000 righe con rust-analyzer (debug): ~1,7 s dal tasto ai nuovi, pausa compresa.

### Signature help (`signature.rs`)
- Sui caratteri di trigger del server, con Ctrl+Shift+Space o dopo un completamento
  che lo chiede. Mentre è aperto ogni modifica o movimento rifà la richiesta
  (`ContentChange`, `isRetrigger`, `activeSignatureHelp`), annullando quella
  superata; si chiude quando il server non ha più una firma, con Esc o cambiando
  documento. Funziona anche con una selezione (un segnaposto dello snippet).
- Popup sopra il cursore (sotto se non c'è spazio), ancorato dove si è aperto e
  spostato dalle modifiche; `n/m` con più firme, parametro attivo colorato e
  sottolineato (sottostringa dopo la `(` oppure offset UTF-16), documentazione del
  parametro e della firma. Nascosto mentre la lista del completamento è visibile
  (finivano uno sopra l'altro).

### Aggiornamenti e feedback (`crates/update`, `update.rs`, `feedback.rs`)
- Tutto si appoggia a GitHub: nessun server, nessun token, nessuna telemetria. `latest.json` e la sua
  firma stanno tra i file dell'ultima release; ci si fida **solo della firma** (minisign 2,
  chiavi SLH-DSA: il minisign di Ubuntu, 0.x, non le conosce; chiavi in
  `crates/update/keys` ed elencate in `KEYS`: un test controlla che coincidano), ricontrollata a ogni
  uso anche per ciò che è sul disco. Il formato si può solo ampliare: lo leggono le versioni vecchie.
- 10 s dopo l'avvio, poi al più ogni 24 ore per tutte le finestre insieme; mai in debug né nei test.
  `[updates] mode`: `auto`, `notify`, `off`, solo nel file globale. Gli errori vanno nel log, tranne
  con "Aiuto: controlla gli aggiornamenti", che dice sempre com'è andata.
- **Installazione da soli** solo su Windows, installato per l'utente: lo dice `self-update.txt`,
  scritto dall'installer accanto all'exe con la sua cartella dentro. Altrove la pillola apre la pagina.
- Si installa **all'avvio** (`at_start`, prima della finestra e solo se non ce ne sono altre), o con
  "Aggiorna": prima tutte le finestre dicono se possono chiudersi (`single::Other`: sessione scritta,
  nessuna domanda, nessun programma nel terminale), poi si chiudono. **Un tentativo per versione**
  (`State::attempted`, scritto prima di partire): un installer rotto non impedisce di aprire l'editor.
- L'installer (`/SILENT /WAITPID /LOCK /REOPEN`) aspetta la fine del processo e tiene aperto
  `installing.lock`: il processo finisce solo dopo averlo visto, e chi parte intanto aggiunge i suoi
  argomenti a `reopen.json` ed esce. Alla fine, riuscito o no, avvia `krustycode --updated`, che riapre
  tutte le finestre. Il suo log è `updates/install.log`.
- Segnalazioni: nell'indirizzo solo versione, sistema e linguaggio. Dal resoconto di un crash
  `clean` toglie log, cartella dell'utente e testo dei documenti; si copia, non si invia.

### Varie
- **Istanza unica** (`single.rs`): ogni finestra è un processo, con un file in `instances_dir()`
  (cartella, porta su 127.0.0.1, token). `krustycode <percorso>` passa un file alla finestra della sua
  cartella, o all'ultima usata, e una cartella solo a quella che la mostra già; poi finisce. Senza
  risposta, o con `-n`/`--new-window`, apre una finestra sua; così anche se quella aperta ha un
  modale. Le build di debug hanno un elenco a parte.
- **Cartelle recenti sull'icona** (`editor_config::recent_folders`, al più 10). Windows
  (`jump_list.rs`): categoria "Cartelle recenti" della jump list (`ICustomDestinationList`),
  riscritta in un thread a ogni `remember_folder` (avvio e "Apri cartella"); ogni voce è un
  collegamento a `krustycode.exe "<cartella>"`, quindi apre un'altra finestra, se nessuna mostra già quella cartella. Le voci tolte
  dall'utente non si riscrivono (la shell rifiuterebbe la categoria), ma solo quella volta. Il
  titolo va in un `PROPVARIANT` allocato con `SHStrDupW` e liberato con `PropVariantClear`
  (come `InitPropVariantFromString`): con un buffer nostro il property store lo liberava e il
  processo finiva in `STATUS_HEAP_CORRUPTION`. Provato a mano (menu e clic). macOS
  (`dock_menu.rs`): winit non gestisce il menu del Dock, quindi `applicationDockMenu:` e
  l'azione delle voci si aggiungono alla classe del suo delegate con `class_addMethod`; il menu
  si costruisce a ogni richiesta e la voce apre la cartella **nella stessa finestra**
  (`FolderPicked`). Solo compilato (clippy con `--target aarch64-apple-darwin` su un crate di
  prova con il solo modulo): mai provato.
- **File aperti dal Finder** (macOS, `dock_menu.rs`): "Apri con" e il trascinamento sull'icona
  non passano argomenti ma `application:openURLs:` al delegate, aggiunto come il menu del Dock.
  Va aggiunto prima che AppKit finisca l'avvio (è lì che arrivano i file con cui l'app è stata
  aperta): `dock_folders()` è chiamata in `boot`, che iced esegue dopo aver creato l'event loop
  e prima di farlo girare. Una cartella diventa la cartella della finestra, un file una tab.
  Lanciata da "Apri con", l'app apre prima l'ultima cartella (avvio dal Finder) e poi il file.
  Solo compilato (stesso crate di prova): mai provato.
- **Comando `krustycode` su macOS** (`shell_command.rs`): uno script `sh` che rende assoluto il
  percorso (l'app parte in `/`) e fa `open -n -a "<app>" --args`, quindi un processo nuovo a
  ogni chiamata, che può passare il percorso a una finestra aperta (vedi Istanza unica); senza argomenti la cartella corrente. Solo da un `.app`. Un test esegue lo
  script con un `open` finto (anche con lo `sh` di Git per Windows). Mai provato su macOS.
- Nome e icona: il pacchetto resta `editor` (`cargo run -p editor`), l'eseguibile è
  `krustycode`, il titolo "file — cartella — KrustyCode". Le icone vengono da
  un'immagine 1024×1024 ritagliata sul riquadro arrotondato (angoli trasparenti);
  rigenerarle = rifare i quattro file di `assets/` (anche `logo.png`). Anche le cartelle della
  configurazione si chiamano `krustycode` (vedi Configurazione, migrazione).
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
- Il renderer software (`tiny-skia`, usato senza GPU) **ignora `clip_bounds`** del testo
  `Raw`: il testo va disegnato in un `with_layer` grande quanto la sua area.
- `fill_text` **ignora `wrapping`**: il testo va a capo alla larghezza di `bounds`. Per tenerlo su una
  riga la larghezza è infinita, e il testo si accorcia prima (`row_tools::Cuts`, con "…").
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
- **cosmic-text 0.15 sceglie il font per parola**: un pezzo in grassetto a metà parola
  rende grassetta tutta la parola (il colore invece è per glifo). Per questo
  l'highlighting usa solo colori e `ui::matched` spezza il testo in più widget.
- `Rich` di iced non intercetta i click se non ci sono link: le righe degli elenchi
  sono `button` con dentro un `rich_text`.
- I dialoghi asincroni di rfd non disabilitano la finestra parent (vedi sopra).
- iced ritaglia solo a rettangoli: gli angoli tondi di un guscio non tagliano il contenuto.
- `container::clip` restringe solo il viewport: il testo lo rispetta, i quad no (sottolineature e
  barrati di `rich_text`, evidenziazioni). Per ritagliare davvero `ui::clipped` (`widget/clip.rs`,
  un `with_layer`).
- iced non ha la spaziatura tra lettere: le etichette maiuscole sono un widget (`ui::caption`).
- tree-sitter: con `Tree::edit` un nodo che inizia nel punto d'inserimento si
  sposta dopo il testo inserito (vedi Syntax). Una virgolette isolata in Rust non
  trasforma il resto del file in stringa: l'errore resta locale (anche da zero).

## Test della UI (`ui_test.rs`)
`Ui::new(workspace)` esegue l'`App` vera senza finestra: eventi del mouse e della
tastiera, focus, `Task`; i file di prova in un `TempDir`, mai `.rs`/`.py`/`.ts` (farebbero
partire un server). Per guardare quello che disegna: `KRUSTY_SHOTS=<cartella> cargo test
-p editor panes` scrive gli screenshot di `ui.shot(nome)` in RGBA grezzo
(`<nome>.<larghezza>x<altezza>.rgba`). Usa il renderer software, non quello della GPU, e
non esegue le `Subscription` (eventi LSP, file watcher: mandare `Message::Fs` a mano). Il test `vim` (ignorato di default:
`-- --ignored`) prova il terminale con un programma a schermo intero.

## Verificare a mano
Per provare l'app `cargo run -p editor -- <file>`;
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
- Sessione: l'undo torna solo uscendo normalmente, se il testo è lo stesso e fino a 4 MB per
  documento; la sessione non si può disattivare; resoconti e sessioni
  messe da parte non si cancellano mai;
  i file si riaprono tutti prima della finestra. Crash (panic vero, `kill -9`) provati solo
  su macOS.
- Log: due editor aperti insieme scrivono nello stesso file, e le righe non dicono quale dei due.
- M4b: snippet annidati: vale
  l'ultimo; le choice (`${1|a,b|}`) inseriscono la prima senza menu; il popup del
  completamento ha altezza fissa (10 righe) anche con poche voci; un'accettazione
  che aspetta il resolve si perde se nel frattempo arriva una nuova lista; la
  formattazione della selezione guarda solo il range primario; rename senza annullamento unico tra più file (un undo per file);
  l'elenco delle posizioni non scorre fino alla riga selezionata con ↑/↓; con molti
  riferimenti tutte le anteprime sono costruite subito. Del `.editorconfig` si usano
  rientro, `trim_trailing_whitespace` e `insert_final_newline` (questi due solo
  verso il server, non al salvataggio), `end_of_line` e `charset`;
  `max_line_length` è ignorato. La larghezza visiva della tabulazione resta 4
  (`TAB_WIDTH`) anche con `tab_width` diverso.
- Debug: niente breakpoint con condizioni o messaggi, niente modifica dei valori, niente TypeScript;
  al più 500 righe della console mostrate. Provato con gli adattatori veri solo su Windows.
- Installazione dei server: niente download diretti (senza Node.js, rustup o .NET SDK si
  spiega solo cosa installare), niente aggiornamenti né disinstallazione, niente scadenza
  (un npm bloccato dalla rete resta "installazione…"); npm prende l'ultima
  typescript-language-server, che può volere un Node più nuovo di quello installato. Provata
  dai test con un npm finto e un server finto, non a mano con i programmi veri.
- Impostazioni dei server: `init_options` vale dopo "LSP: riavvia i server del file"; niente controlli nella vista delle impostazioni; un server senza
  `inlayHint/refresh` mostra gli hint nuovi alla prossima modifica. Provate con rust-analyzer e
  typescript-language-server 6.1 + TypeScript 5 su macOS (test ignorati
  `rust_analyzer_follows_the_configuration` e `typescript_hints_follow_the_configuration`), non
  con pyright (che comunque non dà inlay hint) e csharp-ls.
- LSP: documenti fuori dalla radice usano comunque il
  server della radice; le diagnostiche dei file non aperti
  si vedono solo nella tab Problemi; un server bloccato dopo l'avvio accumula i `didChange` in memoria finché non lo si riavvia; uccidendo un server non si uccidono i processi
  che ha lanciato (gli shim `.cmd` di npm su Windows).
- Semantic tokens: niente `full/delta` né `range` (a ogni pausa arrivano tutti quelli del file; un
  server con il solo `range` non li dà), niente stili per i modificatori (deprecato, mutabile);
  nei temi integrati parametri e variabili hanno lo stesso colore (`variable.parameter` si può
  impostare in un tema). Provati solo con rust-analyzer su macOS (test ignorato
  `rust_analyzer_colors_names`).
- Inlay hint: niente tooltip, click sulle parti (vai al tipo) né doppio click per inserirli;
  su/giù usa le colonne del testo, senza contare le etichette, quindi il cursore può spostarsi in
  orizzontale. Provati con rust-analyzer su macOS (test ignorato
  `rust_analyzer_gives_types_and_parameters`); e con
  typescript-language-server; gli altri server li danno solo se configurati.
- Code action: contano solo le diagnostiche toccate
  dalla selezione, non quelle sulla stessa riga; un'azione che crea, rinomina o elimina file è
  rifiutata; dopo un'estrazione il nome nuovo non entra subito in rename. Provate con
  rust-analyzer 1.100.1 su macOS (test ignorato `rust_analyzer_imports_a_type`), non con gli
  altri server.
- La conversione utf-16 di `from_lsp` legge la riga dal rope: costa O(lunghezza della
  riga) (righe enormi).
- Errori: apertura e salvataggio dalla UI mostrano un dialogo; gli errori all'avvio
  (`editor <file>` non leggibile) vanno ancora solo su stderr.
- Salva con nome (Ctrl+Shift+S) rifiuta il nome di un file già aperto in un'altra tab.
- Digitazione: le coppie non guardano se si è in una stringa o in un commento; niente commenti nei file senza linguaggio (Makefile, Dockerfile): lo dice la barra di
  stato; `///` si decommenta in `/`.
- `ReplaceFileW` non accetta percorsi oltre `MAX_PATH` senza prefisso `\\?\`: per
  file con percorsi molto lunghi il salvataggio può fallire (non verificato).
- Il codice `cfg(unix)` di `save.rs` è provato dai test su macOS, mai su Linux. La copia di
  sicurezza della scrittura sul posto resta sul disco dopo un crash, ma nessuno la cerca.
- Codifica: ciò che non è UTF-8 né UTF-16 con il BOM si legge come Windows-1252, anche se è altro
  (Shift-JIS, Latin-2...): i byte si conservano, ma i caratteri si vedono sbagliati; niente scelta a mano.
- La colonna desiderata usa unicode-width (emoji = 2 celle), ma il font può disegnarle
  più strette: su/giù attraverso le emoji può spostarsi di poco.
- Scroll orizzontale limitato alla riga visibile più larga: anche la barra orizzontale
  cambia scorrendo in verticale.
- Trascinando fuori dalla finestra lo scroll avanza solo quando il mouse si muove (niente
  auto-scroll a timer).
- Righe molto lunghe: ogni modifica ricalcola le colonne di tutta la riga (~15 ms su 10 MB);
  su/giù e Tab la copiano in una `String` (`visual_col`, 30–50 ms su 10 MB), la ricerca
  anche. Appena sotto i 10.000 char una riga colorata costa ancora ~12 ms per tasto.
- Ricerca: su più righe si copia tutto il testo a ogni ricerca; occorrenze vuote ignorate.
- Blocchi compressi: si decidono dal rientro, quindi una stringa su più righe poco rientrata spezza il
  blocco; non tornano al riavvio.
- Ricerca nel progetto: i file fuori dalla radice e i buffer senza file non sono cercati; Esc in un
  campo della barra laterale torna all'editor ma chiude anche la barra di ricerca
  se è aperta.
- Terminale: niente doppie linee (`═`) senza fessure,
  protocollo di tastiera kitty, immagini; le tab non scorrono se sono troppe. Usato
  su macOS e Windows, mai su Linux.
- Git: stato e branch solo del repository che contiene la cartella aperta (non di quelli in
  sottocartelle); senza cartella, o per file di altri repository, la base si legge
  all'apertura e non segue i commit. I colori dei file seguono il disco, non le modifiche non salvate.
  Il confronto di un commit non ha una tab sua; la tab "(HEAD)" si può modificare (non si
  salva: Ctrl+S chiede un nome) e non torna al riavvio come versione; nell'elenco dei commit niente altri branch.
  Nel confronto non si scrive, non si seleziona e non si cerca; niente barra di scroll
  orizzontale (trackpad, Shift+rotella, ←/→). Un file con modifiche solo in staging non ha
  segni nel gutter. Niente filtri (`working-tree-encoding`, LFS).
  Su Linux mai provato. Dei branch: si eliminano
  e rinominano solo quelli locali. Di merge e rebase: si iniziano dal terminale (tranne con un pull),
  niente `--skip`; un file eliminato da una parte non ha marcatori e si risolve a mano. Del commit: niente firma
  interattiva; credenziali solo senza domande (`GIT_TERMINAL_PROMPT=0`: una chiave SSH con
  passphrase senza agent o HTTPS senza credential manager falliscono con un errore); i
  conteggi valgono all'ultimo fetch, che di default non parte da solo. Dello staging: non si tolgono singole
  righe (solo il file), e il popup del gutter non mostra ciò che è già in staging. Dello stash:
  `pop` rimette tutto come non in
  staging. Del blame: solo la riga del cursore (niente colonna con tutto il file), niente
  `.git-blame-ignore-revs`. Conflitti, merge e rebase, stash e fetch automatico su Windows solo con i test.
- Le selezioni che si toccano si uniscono: Ctrl+Shift+L su `a` in `aaaa` dà **una**
  selezione `0..4` (VS Code le terrebbe separate).
- Ctrl+D è sempre esatto (maiuscole, non parola intera); non usa le opzioni della barra.
- Il trascinamento con il mouse riduce a un solo range; Alt+trascinamento seleziona a colonna, un
  range per riga (le righe che finiscono prima restano fuori).
- Su Linux alcuni window manager usano Alt+click per spostare le finestre.
- `find_next` è sincrono: con una query senza risultati su un file molto grande ogni
  tasto nella barra costa una scansione completa (23 ms su 100.000 righe).
- M1–M4 provati a mano su Windows; da M5 lo sviluppo è stato su macOS, poi di nuovo su Windows. Linux e cambio
  di DPI non verificati.
- Anteprima del Markdown: niente HTML (resta testo), note a piè di pagina, ancore (`#titolo`
  non fa niente), immagini remote; non si seleziona né si copia; lo scroll va solo
  dall'editor all'anteprima.
- HTML: gli script sono sempre JavaScript (anche `lang="ts"`) e
  senza typescript-language-server; il titolo nella struttura si ferma alla prima entità o al primo
  tag. Niente Less, Vue, Svelte, XML, Dockerfile. Server provati solo su macOS (test ignorati
  `web_servers_find_mistakes`, con `KRUSTY_SERVERS`, e `angular_works_beside_the_other_servers`,
  anche con `KRUSTY_ANGULAR` = un progetto con `@angular/core` installato).
- Angular: provato solo con `@angular/language-server` 22 e Angular 22; un server accanto con
  un'altra codifica delle posizioni non riceve domande; `@angular/core` installato dopo aver aperto
  un file conta quando il file si riapre.
- Highlighting: niente altre injection (codice nei blocchi del Markdown, regex, SQL...),
  nessun highlighting per i documenti inattivi finché non si torna su di loro; righe
  enormi (file minificati) costano: l'array dei colori è per byte delle righe visibili.
- Il parse in background non è annullabile: su un file enorme il thread lavora fino
  alla fine anche se la tab viene chiusa.
- Omnibar: al più 200 righe per elenco; riscansione dei file a ogni apertura (aperta, non vede i
  file creati nel frattempo); file fuori dalla radice non compaiono; rust-analyzer in
  `workspace/symbol` dà di norma solo i tipi, non le funzioni.
- Installazione: niente firma del codice; su Linux niente. Aggiornamenti: su macOS, con lo zip e con
  l'installazione per tutti gli utenti solo un avviso; niente ritorno alla versione di prima.
- Finestra senza decorazioni: usata su macOS e Windows, mai su Linux. Su Windows
  ridimensionamento, snap, menu di sistema e ombra non sono stati verificati a fondo.
- File watcher: un file
  modificato mentre la sua tab è in conflitto aggiorna solo l'hash da chiedere;
  nessuna ricarica dei `.editorconfig` modificati.
- Albero dei file: le regole dei file raggruppati non si configurano; Ctrl+Z non annulla le
  creazioni, e i permessi e le date dei file ripristinati non sono quelli di prima.
  Il crate `trash` è segnato "unmaintained" su crates.io (scelto con l'utente:
  l'alternativa era codice COM `unsafe` nostro).
- Barra delle tab: nessun menu; trascinando una tab verso il bordo la barra non scorre.
- Il click centrale chiude una tab solo se lo riceve la tab (non la barra vuota).
- Il modale non ha navigazione da tastiera tra i pulsanti (i `button` di iced non
  prendono il focus): solo Invio, Esc e il mouse.
- Chiudere la finestra mentre un dialogo è aperto non fa niente (va ripetuto dopo).
- M2 verificato a mano (Windows): Ctrl+Alt+↓, Ctrl+D, digitazione su più cursori,
  undo, Esc; Alt+click (aggiunge e toglie), copia/incolla multipli con gli appunti di
  sistema (una riga per cursore, testo intero se il numero non coincide); barra con
  Ctrl+F/Ctrl+H, ricerca incrementale, contatore, Invio/Maiusc+Invio con wrap, Esc che
  chiude la barra e ridà il focus all'editor, regex con `${1}`, Sostituisci tutto
  annullato da un solo Ctrl+Z, anche sul file da 100.000 righe (release).

- M3 verificato a mano (Windows): tab (apertura con Ctrl+O, Ctrl+N, Ctrl+Tab,
  scroll conservato per tab), dialogo alla chiusura di tab e finestra (Annulla non
  chiude niente, Non salvare esce; modale disegnato dall'app con Invio/Esc), Salva con nome che attiva il linguaggio, input bloccato
  durante i dialoghi, barra di ricerca che segue la tab attiva, highlighting e
  parentesi corrispondente, file da 12.000 righe in release, picker su questa repo e
  su 50.000 file (recenti, ↑/↓, Invio, click fuori).
- M4a verificato a mano (Windows) con rust-analyzer 1.100.1 su questa repo: progresso
  dell'indicizzazione nella barra di stato, hover con blocchi colorati, Ctrl+click
  verso un altro file (vista centrata), Alt+← indietro, errore di sintassi pubblicato
  e tolto mentre si scrive, errori di `cargo check` (che rust-analyzer lancia al
  salvataggio: un nome inesistente compare solo dopo Ctrl+S) con F8 e tooltip.
  rust-analyzer manda URI con l'unità minuscola (`file:///f:/...`): `uri::to_path`
  li normalizza.
- M4b verificato a mano (Windows) con il server finto (completamento, risposte
  incomplete, click, snippet con Tab/Shift+Tab/Esc, multi-cursore, formattazione con
  la selezione che resta, salvataggio formattato, riferimenti, rename su due file
  di cui uno non aperto, firma con parametro attivo) e con rust-analyzer 1.100.1 su
  un piccolo progetto cargo: firma, riferimenti tra file, rename su `util.rs` non
  aperto, `HashM` → `HashMap<>` con `use std::collections::HashMap;` aggiunto in
  cima, Ctrl+S formattato da rustfmt.
- C# verificato a mano (Windows) con csharp-ls 0.30.0 su un `dotnet new console`: server
  avviato aprendo la cartella, errore CS0029 in linea, hover con la documentazione `///`,
  completamento dopo `Console.` con la documentazione. Se una delle origini NuGet configurate
  non risponde, `dotnet tool install` fallisce: `--ignore-failed-sources`.
- M4b con typescript-language-server 4.4.1 (la 6.x vuole Node ≥ 22.22) su un
  progetto Angular, senza salvare: completamento su `.` con documentazione, firma
  con parametro opzionale, 13 riferimenti in 7 file, rename di una classe in 7 file
  (6 aperti in background) senza errori, formattazione che mantiene i 2 spazi.
- Nei test manuali SendKeys non produce `"` (e Maiusc+2 dà `@`): per inserire testo
  con simboli usare gli appunti e Ctrl+V. Nei campi dei dialoghi di sistema incollare
  i percorsi invece di digitarli (un carattere può andare perso).

### Agganci per le prossime milestone
- Le richieste LSP si aggiungono come le altre: capability in `initialize_params`, `Ticket`
  per scartare le risposte superate.

## Convenzioni
- Niente `unwrap()` fuori dai test (lint `clippy::unwrap_used`, `allow` solo in
  `cfg(test)`); nessun `unwrap` sui percorsi di I/O.
- `unsafe_code = "deny"` (non `forbid`, che non si può sbloccare localmente). Quattro sole
  eccezioni, decise con l'utente: `crates/core/src/save/windows.rs` e
  `crates/app/src/jump_list.rs` (Windows), `crates/app/src/swipe.rs` e
  `crates/app/src/dock_menu.rs` (macOS), con `#![allow(unsafe_code)]` e un commento
  `SAFETY` per ogni blocco. Non aggiungere altro `unsafe` senza chiedere.
- Commenti brevi, solo dove la scelta non è ovvia. Doc e commenti in italiano o
  inglese, codice in inglese.
- Un commit per passo verificabile; clippy, fmt e test puliti prima di ogni commit.
- Fine riga nel repository: LF (`.gitattributes`).
- Verificare le API sulla versione installata (sorgenti in `~/.cargo/registry/src`),
  non a memoria.
- Se un limite di iced o cosmic-text costringe a cambiare approccio, fermarsi e
  chiedere prima di aggirarlo.
- Non aggiungere stub per funzioni fuori dalla milestone corrente.
