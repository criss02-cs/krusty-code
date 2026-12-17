# Krusty Code e VS Code a confronto

Misure del 17 dicembre 2026 su un MacBook con Apple M2 Pro (10 core, 16 GB), macOS 27.3, alimentazione
collegata. Krusty Code in release (commit `9d6ca95`), VS Code 1.151.0. Valori mediani; tra
parentesi minimo e massimo.

## Come

- **Stesse condizioni per tutti e due.** VS Code con un profilo vuoto (`--user-data-dir`), nessuna
  estensione, niente benvenuto, telemetria e aggiornamenti. Krusty con una `HOME` vuota.
  Nessuno dei due ha un language server: rust-analyzer non è nel `PATH`.
- **Avvio** (`launch.swift`): dal lancio del processo, la finestra viene catturata con
  ScreenCaptureKit ogni 20–30 ms, sempre allo stesso modo per entrambi.
  - *finestra*: la prima volta che è sullo schermo;
  - *testo*: la prima cattura in cui l'85% dei pixel del testo finale è già disegnato;
  - *stabile*: da lì in poi l'immagine non cambia più del 4% (per Krusty comprende probabilmente
    il primo lampeggio del cursore, quindi va presa con cautela).
- **CPU e memoria** (`bench.py`): somma su tutti i processi dell'editor (`proc_pid_rusage`). La
  memoria è il *footprint*, la stessa colonna "Memoria" di Monitoraggio Attività. La CPU a
  riposo è la media di 10 s con il file aperto, in percentuale di un core.
- **Digitazione** (`type.py`): 300 tasti, uno ogni 100 ms, in cima al file. In Krusty arrivano
  come messaggi di modifica (`docs/bench/krusty-typing.patch`, da applicare con `git apply`): manca solo il passaggio
  dal tasto fisico al comando. In VS Code arrivano dal protocollo DevTools (`cdp.mjs`) come
  tasti veri. Due testi: prosa (codice non valido) e la stessa prosa dentro un commento `//`. In
  VS Code i suggerimenti automatici sono spenti, perché Krusty senza server non ne ha.
- Scenari: *progetto* = questa repository aperta con `crates/core/src/document.rs`; *100k* = un
  `.rs` di 100.000 righe (3,6 MB); *50 MB* = un log di 48 MB con 700.000 righe.
- Ogni giro alterna l'ordine dei due editor. Il primo lancio di Krusty (2 s: controllo di
  Gatekeeper sul binario nuovo) è escluso. Alcuni giri sono falliti per un errore di cattura
  dello schermo e sono stati scartati: restano 4–5 giri per scenario e 2 di digitazione.

## Avvio

| | Krusty | VS Code |
|---|---|---|
| **Progetto**: finestra | 334 ms (294–376) | 445 ms (436–452) |
| testo visibile | **369 ms** (327–560) | **936 ms** (905–1289) |
| stabile | 560 ms | 1248 ms |
| CPU spesa all'avvio | 1,5 s | 12,9 s |
| memoria | **148 MB** | **1,94 GB** (1,74–2,06) |
| processi | 1 | 14 |
| CPU a riposo | 0,9% | 3,0% |
| **100k righe**: testo visibile | 348 ms | 1021 ms |
| memoria | 300 MB | 1,49 GB |
| **50 MB**: testo visibile | 376 ms | 1127 ms |
| CPU spesa all'avvio | 0,35 s | 8,5 s |
| memoria | 143 MB | 1,58 GB |

## Digitazione

CPU per tasto: tutto il lavoro di tutti i processi, meno quello a riposo. È la misura più
equa tra i due.

| CPU per tasto | Krusty | VS Code |
|---|---|---|
| file piccolo, commento | 24,5 ms | 37,7 ms |
| file piccolo, prosa | 22,3 ms | 40,5 ms |
| 100k righe, commento | 30,9 ms | 38,9 ms |
| 100k righe, prosa | 31,0 ms | 40,4 ms |
| 50 MB | **5,6 ms** | **71,3 ms** |

Il tempo prima che il tasto sia a schermo non si misura allo stesso modo nei due. Ecco i dati
più vicini:

- **Krusty**, dal messaggio alla fine del disegno, senza GPU né attesa dello schermo: file
  piccolo 1,1 ms (95° percentile 5,4); 100k righe 6,4 ms (8,7); 50 MB 1,8 ms (2,3).
- **VS Code**, lavoro del thread principale per tasto: file piccolo 14,5 ms; 100k righe 14,1
  ms; 50 MB 51,6 ms. Dal `keydown` al frame dopo, attesa dello schermo compresa: 10–13 ms.

Memoria durante la digitazione: Krusty 105–120 MB (file piccolo), 530–580 MB (100k), 143 MB
(50 MB); VS Code 940–980 MB, 1,03–1,06 GB, 1,28–1,38 GB.

## In sintesi

- Krusty mostra il testo **2,5–3 volte prima**, con **8–13 volte meno memoria** e un solo
  processo.
- A riposo consuma un terzo della CPU di VS Code.
- Scrivendo spende il 20–40% di CPU in meno per tasto, e 13 volte meno sul file da 50 MB:
  sui file enormi spegne la sintassi, VS Code no.

## Cose da guardare in Krusty (corrette)

- **24 ms di CPU per tasto su un file di 1500 righe.** Il parse all'apertura sfora il budget di
  3 ms e tree-sitter, senza `Parser::reset`, fa **riprendere** quel parse interrotto alla
  richiesta dopo, sul testo vecchio: ogni tasto sforava di nuovo e finiva in un parse completo
  in un thread. Il parse incrementale vero costa 15–70 µs per tasto su quel file. Corretto con
  `reset()` dopo un parse interrotto (test `a_parse_after_giving_up_starts_over`).
- **100k righe: 6,4 ms per frame.** Non era la sintassi ma l'elenco STRUTTURA della barra
  laterale: migliaia di simboli, tutti costruiti come pulsanti a ogni frame. Ora si
  costruiscono solo le righe visibili.

Dopo le due correzioni (stesso metodo, 300 tasti):

| | prima | dopo |
|---|---|---|
| file piccolo: CPU per tasto | 24,5 ms | 9,7 ms |
| file piccolo: frame (mediana) | 1,1 ms | 1,3 ms |
| 100k righe: CPU per tasto | ~31 ms | ~20 ms |
| 100k righe: frame (mediana / 95°) | 6,4 / 8,7 ms | 1,0 / 5,4 ms |
| 100k righe: memoria | 300 MB | 255 MB |

Quello che resta per tasto sono soprattutto i lavori previsti dopo ogni modifica: il diff di
git del documento (~10 ms su 100.000 righe) e i simboli della struttura, entrambi in un thread.

## Limiti

- Un solo Mac. Windows e Linux non misurati.
- Krusty non riceve tasti veri: senza il permesso di Accessibilità non si possono simulare.
  Manca la conversione da tasto a comando, che costa microsecondi.
- La latenza dal tasto allo schermo (fotoni) non è misurata per nessuno dei due.
- VS Code con estensioni, o tutti e due con un language server, darebbero numeri diversi: questo
  confronta i due editor "nudi".
- Rifare le misure: `docs/bench/` (script e patch; `bench.py` prende la radice del repository dalla sua posizione, i file di prova e la build con la patch vanno messi dove li cerca). Richiede il permesso di Registrazione
  schermo per il terminale.
