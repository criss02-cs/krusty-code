# Audit di KrustyCode (inizio milestone 6)

Solo analisi, sul commit `a21fd20`: nessun file di codice è stato cambiato.

**Stato**: A2–A6, B1 e B3–B6 sono stati corretti dopo l'audit, sullo stesso branch. Il testo
sotto descrive il codice di prima. Di B1 resta aperto il caso di un server che si blocca dopo
l'avvio. Aperti: A1, B2, C1, C2, C3, D1, E1.

**Come leggere le prove**
- **riprodotto**: un test usa e getta, in una copia del repository, ha mostrato il problema (macOS);
- **sorgenti**: segue dal codice nostro o di una dipendenza, ma non l'ho visto accadere;
- **sospetto**: plausibile, da misurare o confermare prima di intervenire.

**Sforzo**: S = fino a un'ora circa di lavoro umano, M = mezza giornata, L = più giorni.

## Stato generale

- 302 test passano, 1 è ignorato (`vim`); clippy con `-D warnings` e fmt sono puliti (macOS).
- Nel codice di produzione non ci sono `unwrap()`, `expect()`, `panic!`, `todo!` o
  `unreachable!`. Possono ancora andare in panic gli indici (`panes[focused]`,
  `ranges[primary]`) e le conversioni di ropey fuori dai limiti.
- Non c'è nessun panic hook e nessun `catch_unwind`: un panic sul thread della UI chiude
  l'app e perde tutto il testo non salvato.
- La separazione dei crate regge: core, syntax, lsp, git, project e terminal non dipendono
  dalla UI. Il debito è concentrato in `crates/app`.

## Ordine proposto

| # | Problema | Prova | Impatto | Sforzo | Punto |
|---|---|---|---|---|---|
| **A1** | Cmd+Q su macOS esce senza chiedere delle modifiche | sorgenti | perdita di lavoro | S–M | 2 |
| **A2** | Un modale ne sostituisce un altro: l'app non si chiude più, un conflitto si perde | riprodotto | alto | S | ora |
| **A3** | Ctrl+S su due file di seguito: il primo può non essere salvato | riprodotto | perdita di lavoro | S | ora |
| **A4** | Il salvataggio sovrascrive le modifiche esterne senza chiedere | riprodotto | perdita di lavoro | M | ora |
| **A5** | Un file eliminato dal disco si chiude senza conferma | riprodotto | perdita di lavoro | S | ora |
| **A6** | Salvataggio sul posto (hard link): se fallisce a metà il file è perso | sorgenti | perdita di lavoro, raro | S | ora |
| **B1** | Server LSP: terminato, perso o mai chiuso in quattro casi | riprodotto | medio-alto | M | ora |
| **B2** | Un panic nel parse spegne i colori di quel file per sempre | riprodotto | medio | S | 2.4 |
| **B3** | Ricerca nel progetto: `$` non trova niente nei file CRLF | riprodotto | risultati mancanti | S | ora |
| **B4** | Ricerca nel progetto: i file illeggibili sono saltati in silenzio | sorgenti | medio-basso | S | ora |
| **B5** | Rinominare `a.txt` in `A.txt` è rifiutato su macOS (e Windows) | riprodotto | basso | S | ora |
| **B6** | "Salva tema" può sostituire la configurazione con l'esempio | sorgenti | basso, raro | S | ora |
| **C1** | Lavoro in background fatto in modi diversi, panic ed errori muti | sorgenti | alto (base del punto 2) | M | 2.4 |
| **C2** | Nessun posto per i messaggi: `lsp.message` e 25 `eprintln!` | sorgenti | medio | M | 2.4, 4 |
| **C3** | `main.rs`, `widget/mod.rs` e `git.rs` troppo grandi | sorgenti | manutenzione | L | a pezzi |
| **D1** | Costi lineari nella lunghezza della riga o del file a ogni tasto | sospetto | alto sui file enormi | M–L | 3 |
| **E1** | Flussi importanti senza test | sorgenti | alto | M | con ogni correzione |

**Consiglio**: A2–A6 e B1, B3–B6 subito, un commit ciascuno con il suo test. A1, B2, C1 e C2
all'inizio del punto 2, perché hot exit e recupero dei crash ci si appoggiano. D1 nel punto 3,
dopo le misure. C3 solo quando un pezzo va toccato comunque.

## A. Perdita di lavoro

### A1. Cmd+Q non chiede niente (macOS)
winit crea il menu predefinito di macOS, dove "Quit" con Cmd+Q chiama `terminate:`
(`winit-0.30.13/src/platform_impl/macos/menu.rs:67`). L'app riceve solo l'uscita del ciclo di
eventi, non `CloseRequested`: `request_quit` (`crates/app/src/main.rs:1271`) non viene chiamato,
quindi niente domanda e niente `shutdown` ai server LSP. iced non disattiva quel menu. Lo
stesso vale per "Esci" dal Dock e per la chiusura della sessione.
- *Da verificare a mano* prima di correggere.
- **Rimedio**: far arrivare Cmd+Q all'app come `app.quit` (oggi senza scorciatoia) togliendo la
  voce dal menu. Per il Dock e la chiusura della sessione la protezione vera è il backup del
  punto 2. Se servisse altro codice `unsafe` (AppKit), chiedo prima.

### A2. Un modale ne sostituisce un altro
`App::modal` è un solo `Option` e una ventina di punti lo scrivono senza guardare se è occupato
(per esempio `settings.rs:190`, `rename.rs:253`, `terminal.rs:239`, `project_search.rs:561`).
- **Riprodotto**: con aperta la domanda "Salvare le modifiche?", un errore nella configurazione
  ricaricata la sostituisce. Chiuso l'errore, `closing` resta occupato: Ctrl+W e la chiusura
  della finestra non fanno più niente, e restano fermi anche i modali dei conflitti.
- Se il modale sostituito è un conflitto con il disco, la domanda è persa e il salvataggio
  successivo sovrascrive (A4).
- **Rimedio**: una coda di modali con un solo `show_modal`.

### A3. Due salvataggi di seguito
`App::formatting` (`crates/app/src/format.rs:114`) tiene una sola richiesta. Se arriva Ctrl+S su un
secondo file mentre il primo aspetta la formattazione, il salvataggio del primo è dimenticato:
il codice conserva `save` solo se il documento è lo stesso.
- **Riprodotto** con il server finto: il primo file resta com'era su disco, senza messaggi. Il
  `●` resta, quindi alla chiusura la domanda arriva comunque.
- La finestra dura quanto la risposta del server, al più 1,5 s. Di default riguarda solo Rust.
- **Rimedio**: una richiesta in attesa per documento.

### A4. Salvare sopra le modifiche altrui
`Document::save` non confronta il disco con l'hash noto: il conflitto si scopre solo con il file
watcher, che arriva dopo 200 ms, può essere ancora in avvio e non osserva i file fuori dalla
radice.
- **Riprodotto**: file cambiato da fuori, Ctrl+S, contenuto esterno perso senza domande.
- **Rimedio**: rileggere l'hash prima di scrivere e, se è diverso, usare il modale di conflitto
  esistente. Costa una lettura del file a ogni salvataggio.
- Collegato: "Salva con nome" su un file già aperto in un'altra tab crea due documenti per lo
  stesso file (limite già noto).

### A5. File eliminato dal disco
`Document::is_modified` (`crates/core/src/document.rs:178`) non considera `deleted`.
- **Riprodotto**: la tab "(eliminato)", che può contenere l'unica copia del testo, si chiude con
  Ctrl+W senza conferma. Uscendo dall'app vale lo stesso controllo.
- **Rimedio**: conferma anche per i documenti eliminati, nel core.

### A6. Scrittura sul posto
`write_in_place` (`crates/core/src/save.rs:129`) tronca il file e poi lo riscrive. Serve con gli
hard link o un proprietario che non si può ripristinare. Disco pieno o crash a metà: file
perso, e nessuna copia.
- **Rimedio**: scrivere prima una copia accanto (o nella cartella dei backup) e toglierla alla
  fine.
- Minori: su macOS il salvataggio normale non conserva gli attributi estesi (tag del Finder) né
  le ACL; dopo il `rename` non c'è `fsync` della cartella; scrittura e `sync_all` sono sul
  thread della UI.

## B. Errori di comportamento

### B1. Ciclo di vita dei server LSP
1. **stderr non UTF-8 (riprodotto)**: il task che legge stderr si ferma alla prima riga non valida
   (`crates/lsp/src/client.rs:147`) e chiude la pipe; al messaggio successivo il server di prova
   muore con SIGPIPE. Rimedio: leggere byte e convertirli in modo tollerante. S
2. **Errore di avvio cancellato (riprodotto)**: se `initialize` fallisce lo stato è
   `Failed(motivo)`, ma la chiusura che segue lo trasforma in `Stopped` e il motivo sparisce
   (`crates/lsp/src/manager.rs:524`). S
3. **Riavvio annullato (riprodotto)**: premendo subito "Riavvia", la chiusura del processo vecchio
   arriva dopo e scarta quello nuovo, perché l'evento non dice a quale processo si riferisce.
   Rimedio: un numero di generazione negli eventi. S
4. **Processo mai terminato (riprodotto)**: un server che ignora `exit` resta vivo. `wait`, che lo
   ucciderebbe, parte solo quando il server chiude stdout (`client.rs:429`). Il CLAUDE.md dice che
   viene ucciso dopo 2 s: non è vero finché l'app resta aperta. S–M

Dai sorgenti:
- `initialize` e le richieste normali non hanno scadenza. Un server bloccato resta "avvio…" e
  `restart` rifiuta finché lo stato è `Starting` o `Running`. Intanto il canale di uscita, senza
  limite, accumula ogni `didChange`.
- "Apri cartella" non spegne i server della radice precedente, e nessuno spegne un server
  rimasto senza documenti.

### B2. Parse in background
`Message::Parsed` con risultato assente (`crates/app/src/main.rs:537`) non chiama `finish_job`:
`in_flight` resta vero.
- **Riprodotto** simulando il risultato mancante: il testo cambia, l'albero no, e non parte più
  nessun parse per quel documento.
- Sorgenti: se "Salva con nome" cambia linguaggio durante un parse, l'albero del linguaggio
  vecchio viene installato in quello nuovo (manca una generazione).

### B3. `$` nei file CRLF
`crates/project/src/search.rs:135`: il matcher che sceglie le righe candidate non toglie il `\r`.
- **Riprodotto**: `foo$` trova il file LF e non quello CRLF. La barra di ricerca e i file aperti
  lo trovano, quindi anche "Sostituisci tutto" salta dei file. Candidato: `.crlf(true)`.

### B4. Errori della ricerca ingoiati
Il primo errore di lettura è raccolto (`search.rs:143`) e mai usato. Rimedio: numero di file non
letti nella riga di stato della ricerca.

### B5. Rinomina di sole maiuscole
`rename_file` (`crates/app/src/file_tree.rs`) rifiuta se la destinazione esiste, e sui file system
che ignorano le maiuscole `A.txt` "esiste". **Riprodotto** su macOS. Rimedio: permetterla se i due
percorsi sono lo stesso file.

### B6. Salva tema
`save_theme` (`crates/app/src/settings.rs`) usa il file di esempio se la lettura fallisce per
**qualsiasi** motivo, non solo perché manca, e scrive senza file temporaneo. Una configurazione
non leggibile come UTF-8 verrebbe sostituita.

### Altri, minori
- Avvio da riga di comando con un file non leggibile o non UTF-8: l'app esce con un messaggio su
  stderr, invisibile dal Finder. Conta solo il primo argomento (serve al punto 5).
- Watcher: dopo un `Rescan` i `.gitignore` in cache non vengono riletti.
- Terminale: un panic nel thread `terminal-parse` lo congela senza avviso.

## C. Debito tecnico

### C1. Lavoro in background
Sei punti dell'app creano thread ognuno a modo suo: `git.rs:439` (`background`), `main.rs:664`,
`picker.rs:83`, `project_search.rs:126`, `search_bar.rs:149`, `watch.rs:88`. Un panic viene
scambiato per "nessun risultato":

| Dove | Effetto di un panic |
|---|---|
| parse | colori fermi (B2) |
| diff git | i segni nel gutter spariscono |
| ricerca nel progetto | resta su "Ricerca…" |
| conteggio | resta su "…" |
| picker | resta su "scansione…" |
| watcher | nessuna osservazione, nessun avviso |

**Rimedio**: un solo helper (nome, `catch_unwind`, log, notifica) usato da tutti. È il punto 2.4.

I canali senza limite (picker, ricerca, terminale, watcher, LSP) sono accettabili: i primi sono
limitati da chi scrive (un avviso alla volta, 10.000 occorrenze). Fa eccezione l'uscita verso un
server LSP bloccato (B1). I lock sono brevi; `font_system()` è tenuto durante lo shaping delle
righe visibili, e pesa solo con righe enormi (D1).

### C2. Messaggi e log
`lsp.message` è diventato il messaggio generale della barra di stato, scritto da una ventina di
punti anche estranei all'LSP ("Nessuna cartella aperta", codice d'uscita del terminale). 25
`eprintln!` non si vedono nell'app aperta dal Finder o nella release di Windows. Il log LSP non ha
rotazione e contiene il testo dei file. **Rimedio**: uno stato `notifications` nell'app, e
`tracing` (punto 4).

### C3. Moduli troppo grandi
- `app/src/main.rs` (1665 righe): `App` ha circa 45 campi, e `is_user_input` è un elenco da tenere
  allineato a mano con `Message`. Estrazione naturale: `files.rs` (apri, salva, chiudi, esci),
  utile subito perché A2–A5 lo toccano.
- `app/src/widget/mod.rs` (1922 righe, un test): separabili barre di scorrimento, disegno e
  popup senza cambiare il comportamento.
- `app/src/git.rs` (1215 righe): stato e sincronizzazione, vista laterale, confronto.

### Logica nella UI
Nessuna logica di editing è finita nei widget: tutto passa da `Document`. Restano nell'app due
pezzi di dominio senza UI: la conversione di `WorkspaceEdit` (`rename.rs`) e la sequenza di chiusura
(`main.rs`). Il secondo conviene portarlo nel core, dove si prova senza finestra.

### Piccole cose
- `core/src/document.rs:651`: i due rami di un `if` applicano entrambi la transazione.
- Commenti finiti sopra la funzione sbagliata: `widget/mod.rs:1541` e `:1693`, `search_bar.rs`
  (`matches`), `lsp/src/manager.rs:453`.
- Il nome vecchio "editor" resta nel `clientInfo` LSP e in alcuni messaggi.
- `block v0.1.6`, dipendenza indiretta, sarà rifiutata da una versione futura di Rust.
- CLAUDE.md da aggiornare: dice "Testato solo su Windows" e che il codice Unix di `save.rs` non è
  mai stato compilato; ora i suoi test girano su macOS.

## D. Prestazioni (da misurare nel punto 3)

Nessuna misura fatta qui: sono i posti in cui guarderei per primi.

1. **Riga enorme (JSON da 10 MB)**: la colonna della barra di stato scorre i grafemi dall'inizio
   della riga a ogni `view` (`main.rs:1462`); `line_text` la copia più volte per frame; shaping e
   array dei colori coprono tutta la riga.
2. **File da 50 MB**: diff git con `to_string()` di tutto il testo a ogni modifica (in un thread,
   ma il limite di 16 MB vale solo per la base); `didOpen` e sync completo copiano il testo sul
   thread della UI; apertura, hash e `check_disk` sono sincroni.
3. **Molti cursori o diagnostiche**: `Transaction::map_pos` (`core/src/transaction.rs:125`) è lineare
   nelle modifiche e viene chiamata per ogni posizione: costo quadratico con "Sostituisci tutto".
4. **Ogni messaggio**, anche un movimento del mouse, passa da `sync_docs`, che visita tutti i
   documenti. `find_path` rende canonici i percorsi di tutti i documenti a ogni apertura.
5. **Riferimenti**: i file non aperti sono letti sul thread della UI per le anteprime.
6. **Memoria**: undo senza limite; le ultime 64 versioni inviate all'LSP e le ultime 64 revisioni
   tengono vive copie del rope.

## E. Test che mancano

Il core è ben coperto (133 test). Nell'app `ui_test.rs` permette già di provare flussi interi, ma
è usato da git, pannelli e terminale. In ordine di utilità:

1. **Salva, chiudi, esci**: coda di chiusura, Annulla, salvataggio fallito, conflitti (A2–A5).
2. **File watcher nell'app** (`watch.rs`, nessun test proprio): ricarica, conflitto, eliminato,
   rinominato.
3. **Formattazione al salvataggio** (`format.rs`, nessuno): risposta tardiva, scadenza, due file.
   Si può fare con `fake-lsp`, come ho fatto per A3.
4. **Server LSP che si comportano male**: i quattro casi di B1.
5. **Ricerca e sostituzione nel progetto** nell'app, e operazioni dell'albero (`project_search.rs`,
   `file_tree.rs`, nessuno).
6. **Salti** (`goto.rs`, `references.rs`, `link.rs`): risposte superate scartate.
7. **Geometria dell'editor** (`widget/mod.rs`): click → posizione, scroll, barre.
8. `save/windows.rs` non ha test propri e non è mai stato eseguito in CI (punto 5).
