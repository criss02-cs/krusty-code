//! Le operazioni che l'utente aspetta, su tre testi: 100.000 righe, 50 MB e
//! una riga sola da 10 MB. `cargo bench -p editor-core`

use std::hint::black_box;
use std::time::{Duration, Instant};

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use editor_core::byte_edit::byte_edits;
use editor_core::{Command, Ctx, Document, Movement, PaneId, SearchQuery, Searcher};

fn ctx() -> Ctx {
    Ctx {
        page_lines: 50,
        now: Instant::now(),
    }
}

fn lines(n: usize) -> String {
    (0..n)
        .map(|i| format!("    let valore_{i} = calcola(\"è {i}\", {i}); // commento\n"))
        .collect()
}

/// The three texts, each with the cursor in the middle.
fn documents() -> Vec<(&'static str, Document)> {
    let hundred_thousand = lines(100_000);
    let repeat = 50_000_000 / hundred_thousand.len() + 1;
    let fifty_mb = hundred_thousand.repeat(repeat);
    let one_line = "{\"chiave\":[1,2,3],\"è\":\"valore\"},".repeat(10_000_000 / 33);
    [
        ("100k_righe", hundred_thousand),
        ("50MB", fifty_mb),
        ("riga_10MB", one_line),
    ]
    .into_iter()
    .map(|(name, text)| {
        let mut doc = Document::from_text(&text);
        doc.track_changes();
        let pos = doc.rope().len_chars() / 2;
        doc.execute(
            PaneId::default(),
            Command::SetCursor { pos, extend: false },
            &ctx(),
        );
        (name, doc)
    })
    .collect()
}

fn run(doc: &mut Document, cmd: Command) {
    doc.execute(PaneId::default(), cmd, &ctx());
}

fn benches(c: &mut Criterion) {
    let docs = documents();

    let mut g = c.benchmark_group("apertura");
    g.sample_size(10);
    for (name, doc) in &docs {
        let text = doc.rope().to_string();
        g.bench_function(*name, |b| b.iter(|| Document::from_text(black_box(&text))));
    }
    g.finish();

    let commands = [
        ("carattere", Command::InsertText("x".into())),
        ("a_capo", Command::InsertNewline),
        ("backspace", Command::DeleteBackward),
        ("tab", Command::InsertTab),
        (
            "destra",
            Command::Move {
                movement: Movement::Right,
                extend: false,
            },
        ),
        (
            "giu",
            Command::Move {
                movement: Movement::Down,
                extend: false,
            },
        ),
        (
            "fine_riga",
            Command::Move {
                movement: Movement::LineEnd,
                extend: false,
            },
        ),
    ];
    for (op, cmd) in commands {
        let mut g = c.benchmark_group(op);
        g.sample_size(10).measurement_time(Duration::from_secs(1));
        for (name, doc) in &docs {
            g.bench_function(*name, |b| {
                b.iter_batched_ref(
                    || doc.clone(),
                    |doc| {
                        run(doc, cmd.clone());
                        // What the app hands to tree-sitter after each change.
                        black_box(byte_edits(&doc.take_changes()));
                    },
                    BatchSize::SmallInput,
                );
            });
        }
        g.finish();
    }

    let query = |text: &str| Searcher::new(SearchQuery::literal(text)).expect("query");
    let mut g = c.benchmark_group("cerca_tutto");
    g.sample_size(10);
    for (name, doc) in &docs {
        let searcher = query("valore");
        g.bench_function(*name, |b| {
            b.iter(|| searcher.find_all(doc.rope(), || false))
        });
    }
    g.finish();

    let mut g = c.benchmark_group("mille_cursori");
    g.sample_size(10);
    let (_, doc) = &docs[0];
    let mut many = doc.clone();
    for _ in 0..1000 {
        run(&mut many, Command::AddCursorVertical { down: true });
    }
    g.bench_function("carattere", |b| {
        b.iter_batched_ref(
            || many.clone(),
            |doc| run(doc, Command::InsertText("x".into())),
            BatchSize::SmallInput,
        );
    });
    g.finish();
}

criterion_group!(all, benches);
criterion_main!(all);
