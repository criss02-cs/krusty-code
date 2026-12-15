//! Tempi di parse e highlight su un file Rust di ~10.000 righe (i sorgenti
//! del core ripetuti). `cargo run --release -p editor-syntax --example timings`

use std::time::{Duration, Instant};

use editor_core::byte_edit::byte_edits;
use editor_core::{Command, Ctx, Document, PaneId};
use editor_syntax::Syntax;
use editor_syntax::language::by_name;

fn main() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../core/src");
    let mut source = String::new();
    for entry in std::fs::read_dir(dir).expect("core sources") {
        let path = entry.expect("entry").path();
        if path.extension().is_some_and(|e| e == "rs") {
            source += &std::fs::read_to_string(path).expect("read");
        }
    }
    let mut text = String::new();
    while text.lines().count() < 10_000 {
        text += &source;
    }
    let mut doc = Document::from_text(&text);
    doc.track_changes();
    println!("righe: {}", doc.rope().len_lines());

    let lang = by_name("Rust").expect("rust");
    let mut syntax = Syntax::new(lang).expect("syntax");
    let t = Instant::now();
    syntax.parse(doc.rope(), None);
    println!("parse completo: {:?}", t.elapsed());

    let middle = doc.rope().line_to_char(doc.rope().len_lines() / 2);
    let mut worst_parse = Duration::ZERO;
    let mut worst_hl = Duration::ZERO;
    let mut total = Duration::ZERO;
    let n = 200;
    for i in 0..n {
        let ctx = Ctx {
            page_lines: 50,
            now: Instant::now(),
        };
        if i == 0 {
            doc.execute(
                PaneId::default(),
                Command::SetCursor {
                    pos: middle,
                    extend: false,
                },
                &ctx,
            );
        }
        let cmd = if i % 10 == 9 {
            Command::InsertNewline
        } else {
            Command::InsertText("x".into())
        };
        doc.execute(PaneId::default(), cmd, &ctx);
        let t = Instant::now();
        syntax.edit(&byte_edits(&doc.take_changes()));
        assert!(syntax.parse(doc.rope(), None));
        let p = t.elapsed();
        let line = doc
            .rope()
            .char_to_line(doc.selection(PaneId::default()).primary().head);
        let t = Instant::now();
        let spans = syntax.highlight_lines(doc.rope(), line.saturating_sub(25)..line + 25);
        let h = t.elapsed();
        assert_eq!(spans.len(), 50);
        worst_parse = worst_parse.max(p);
        worst_hl = worst_hl.max(h);
        total += p;
    }
    println!(
        "parse incrementale per tasto: medio {:?}, peggiore {:?}",
        total / n,
        worst_parse
    );
    println!("highlight di 50 righe: peggiore {worst_hl:?}");

    // A quote that turns the rest of the file into a string.
    let ctx = Ctx {
        page_lines: 50,
        now: Instant::now(),
    };
    doc.execute(
        PaneId::default(),
        Command::SetCursor {
            pos: middle,
            extend: false,
        },
        &ctx,
    );
    doc.execute(PaneId::default(), Command::InsertText("\"".into()), &ctx);
    let t = Instant::now();
    syntax.edit(&byte_edits(&doc.take_changes()));
    syntax.parse(doc.rope(), None);
    println!("parse dopo un \" a metà file: {:?}", t.elapsed());
}
