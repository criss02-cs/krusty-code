//! Il parsing incrementale deve dare lo stesso albero e gli stessi highlight
//! di un parse da zero, dopo ogni modifica (anche multibyte, multi-cursore,
//! undo/redo, sostituzioni in blocco).

use std::time::Instant;

use editor_core::byte_edit::byte_edits;
use editor_core::ropey::Rope;
use editor_core::{Command, Ctx, Document, Range, Selection};
use tree_sitter::Node;

use crate::language::{LanguageConfig, by_name};
use crate::{Span, Syntax};

const RUST: &str = "// Commento con accenti: àèìòù 😀\n\
fn main() {\n    let s = \"ciao 👋 mondo\";\n    let n = 42; // résumé\n    \
println!(\"{s} {n}\");\n}\n\n/// Un punto.\nstruct Punto { x: f64, y: f64 }\n";

struct Fixture {
    lang: &'static LanguageConfig,
    doc: Document,
    syntax: Syntax,
}

impl Fixture {
    fn new(lang: &str, text: &str) -> Self {
        let lang = by_name(lang).unwrap();
        let mut doc = Document::from_text(text);
        doc.track_changes();
        let mut syntax = Syntax::new(lang).unwrap();
        assert!(syntax.parse(doc.rope(), None));
        Self { lang, doc, syntax }
    }

    fn run(&mut self, cmd: Command) -> &mut Self {
        let ctx = Ctx {
            page_lines: 10,
            now: Instant::now(),
        };
        self.doc.execute(editor_core::PaneId::default(), cmd, &ctx);
        self.syntax.edit(&byte_edits(&self.doc.take_changes()));
        self
    }

    fn select(&mut self, ranges: Vec<Range>) -> &mut Self {
        let primary = ranges.len() - 1;
        self.run(Command::SetSelection(Selection::new(ranges, primary)))
    }

    fn pos(&self, needle: &str) -> usize {
        let text = self.doc.rope().to_string();
        let byte = text.find(needle).unwrap_or_else(|| panic!("{needle:?}"));
        self.doc.rope().byte_to_char(byte)
    }

    fn all_spans(&self, syntax: &Syntax) -> Vec<Vec<Span>> {
        syntax.highlight_lines(self.doc.rope(), 0..self.doc.rope().len_lines())
    }

    /// Incremental parse, then the same as a parse from scratch.
    fn check(&mut self) -> &mut Self {
        let rope = self.doc.rope().clone();
        assert!(self.syntax.parse(&rope, None));
        let fresh = fresh(self.lang, &rope);
        assert_same_tree(
            self.syntax.tree().unwrap().root_node(),
            fresh.tree().unwrap().root_node(),
        );
        assert_eq!(self.all_spans(&self.syntax), self.all_spans(&fresh));
        self
    }
}

fn fresh(lang: &'static LanguageConfig, rope: &Rope) -> Syntax {
    let mut syntax = Syntax::new(lang).unwrap();
    assert!(syntax.parse(rope, None));
    syntax
}

fn assert_same_tree(a: Node, b: Node) {
    assert_eq!(
        (
            a.kind(),
            a.byte_range(),
            a.start_position(),
            a.end_position()
        ),
        (
            b.kind(),
            b.byte_range(),
            b.start_position(),
            b.end_position()
        ),
        "{}\n{}",
        a.to_sexp(),
        b.to_sexp()
    );
    assert_eq!(a.child_count(), b.child_count(), "{}", a.to_sexp());
    for i in 0..a.child_count() {
        assert_same_tree(a.child(i).unwrap(), b.child(i).unwrap());
    }
}

#[test]
fn highlights_are_found() {
    let f = Fixture::new("Rust", RUST);
    let spans = f.all_spans(&f.syntax);
    let names =
        |line: usize| -> Vec<&str> { spans[line].iter().map(|s| s.highlight.name()).collect() };
    assert_eq!(names(0), vec!["comment"]);
    // The comment covers the whole line, emoji included (bytes).
    assert_eq!(spans[0][0].end, "// Commento con accenti: àèìòù 😀".len());
    assert!(names(1).contains(&"keyword"));
    assert!(names(1).contains(&"function"));
    assert!(names(2).contains(&"string"));
    assert!(names(8).contains(&"type"));
}

#[test]
fn typing_a_quote_reparses_like_from_scratch() {
    let mut f = Fixture::new("Rust", RUST);
    let at = f.pos("let n");
    f.run(Command::SetCursor {
        pos: at,
        extend: false,
    })
    .run(Command::InsertText("\"".into()))
    .check()
    .run(Command::InsertText("é😀\"".into()))
    .check()
    .run(Command::DeleteBackward)
    .check();
}

#[test]
fn multi_cursor_and_multiline_edits() {
    let mut f = Fixture::new("Rust", RUST);
    let ends: Vec<Range> = ["mondo\";", "résumé", "{n}\");"]
        .iter()
        .map(|n| Range::point(f.pos(n) + n.chars().count()))
        .collect();
    f.select(ends)
        .run(Command::InsertText("😀".into()))
        .check()
        .run(Command::InsertNewline)
        .check()
        .run(Command::InsertText("x".into()))
        .check();
    // A deletion across lines starting inside a string with an emoji.
    let (from, to) = (f.pos("👋"), f.pos("= 42"));
    f.select(vec![Range::new(from, to)])
        .run(Command::DeleteSelection)
        .check()
        .run(Command::Undo)
        .check()
        .run(Command::Undo)
        .check()
        .run(Command::Redo)
        .check()
        .run(Command::Redo)
        .check();
}

#[test]
fn unterminated_block_comment_and_back() {
    let mut f = Fixture::new("Rust", RUST);
    f.run(Command::SetCursor {
        pos: 0,
        extend: false,
    })
    .run(Command::Paste("/* à\n".into()))
    .check()
    .run(Command::Undo)
    .check();
}

#[test]
fn replace_all_with_many_matches() {
    let text = "fn f() {\n".to_owned() + &"    let a = \"è\";\n".repeat(150) + "}\n";
    let mut f = Fixture::new("Rust", &text);
    let edits = (0..150)
        .map(|i| {
            let line = f.doc.rope().line_to_char(1 + i);
            (line + 8, line + 9, "ü😀".to_owned())
        })
        .collect();
    f.run(Command::ReplaceRanges(edits))
        .check()
        .run(Command::Undo)
        .check();
}

#[test]
fn other_languages_reparse_correctly() {
    let cases = [
        ("TOML", "[package]\nname = \"é\"\n", "name"),
        ("JSON", "{\"a\": [1, \"😀\"]}\n", "[1"),
        ("Python", "def f():\n    return 'à'\n", "return"),
        ("TypeScript", "let a: number = 1;\n", "number"),
        ("Markdown", "# Titolo è\n\ntesto\n", "testo"),
    ];
    for (lang, text, needle) in cases {
        let mut f = Fixture::new(lang, text);
        let at = f.pos(needle);
        f.run(Command::SetCursor {
            pos: at,
            extend: false,
        })
        .run(Command::InsertText("\"😀 x\n".into()))
        .check();
    }
}

#[test]
fn markdown_has_inline_colors_and_reparses_them() {
    let mut f = Fixture::new(
        "Markdown",
        "# Titolo\n\nUn *corsivo*, **forte**, `codice` e [link](a.md).\n",
    );
    let spans = f.all_spans(&f.syntax);
    let line = "Un *corsivo*, **forte**, `codice` e [link](a.md).";
    let at = |needle: &str| -> Vec<&str> {
        let byte = line.find(needle).unwrap();
        spans[2]
            .iter()
            .filter(|s| s.start <= byte && byte < s.end)
            .map(|s| s.highlight.name())
            .collect()
    };
    assert_eq!(at("corsivo"), ["text.emphasis"]);
    assert_eq!(at("forte"), ["text.strong"]);
    assert_eq!(at("codice"), ["text.literal"]);
    assert_eq!(at("a.md"), ["text.uri"]);
    // Typing inside and around the inline parts, like from scratch.
    let at = f.pos("forte");
    f.run(Command::SetCursor {
        pos: at,
        extend: false,
    })
    .run(Command::InsertText("molto *".into()))
    .check()
    .run(Command::InsertText("\n\n- `x".into()))
    .check();
}

#[test]
fn interpolated_tree_keeps_highlights_in_place() {
    let mut f = Fixture::new("Rust", RUST);
    let before = f.all_spans(&f.syntax);
    // A new first line, not parsed yet: lines move down, spans follow.
    f.run(Command::SetCursor {
        pos: 0,
        extend: false,
    })
    .run(Command::InsertNewline);
    assert!(f.syntax.needs_parse());
    let after = f.all_spans(&f.syntax);
    assert_eq!(after[1..], before[..]);
    // Typing inside a line shifts the spans after it by the bytes typed. A
    // node starting where the text is inserted moves after it: the new text
    // stays plain until the next parse.
    let mut f = Fixture::new("Rust", RUST);
    let at = f.pos("main");
    f.run(Command::SetCursor {
        pos: at,
        extend: false,
    })
    .run(Command::InsertText("é".into()));
    let line = f.all_spans(&f.syntax)[1].clone();
    let function = line
        .iter()
        .find(|s| s.highlight.name() == "function")
        .unwrap();
    assert_eq!(
        (function.start, function.end),
        (3 + "é".len(), 3 + "émain".len())
    );
}

#[test]
fn background_job_with_edits_meanwhile() {
    let mut f = Fixture::new("Rust", RUST);
    let at = f.pos("let n");
    f.run(Command::SetCursor {
        pos: at,
        extend: false,
    })
    .run(Command::InsertText("\"".into()));
    let job = f.syntax.start_job(f.doc.rope());
    assert!(!f.syntax.needs_parse(), "one job at a time");
    // More edits while the job runs.
    f.run(Command::InsertText("😀\n".into()));
    let parsed = std::thread::spawn(move || job.run()).join().unwrap();
    f.syntax.finish_job(parsed);
    assert!(f.syntax.needs_parse(), "the text changed during the job");
    f.check();
    // Without edits meanwhile the job's tree is current.
    let job = f.syntax.start_job(f.doc.rope());
    f.run(Command::Undo).run(Command::Redo);
    let parsed = job.run();
    f.syntax.finish_job(parsed);
    f.check();
}

#[test]
fn an_abandoned_job_is_not_repeated_until_the_text_changes() {
    let mut f = Fixture::new("Rust", RUST);
    f.run(Command::InsertText("// ".into()));
    drop(f.syntax.start_job(f.doc.rope()));
    f.syntax.abandon_job();
    assert!(!f.syntax.needs_parse());
    f.run(Command::InsertText("x".into()));
    assert!(f.syntax.needs_parse());
    f.check();
    // Changed while the job ran: the new text is tried.
    f.run(Command::InsertText("y".into()));
    drop(f.syntax.start_job(f.doc.rope()));
    f.run(Command::InsertText("z".into()));
    f.syntax.abandon_job();
    assert!(f.syntax.needs_parse());
    f.check();
}

#[test]
fn budget_gives_up_and_keeps_the_old_tree() {
    let text = "fn f() { let x = [1, 2, 3]; }\n".repeat(20_000);
    let mut f = Fixture::new("Rust", "");
    f.run(Command::Paste(text));
    let generation = f.syntax.generation();
    assert!(
        !f.syntax
            .parse(f.doc.rope(), Some(std::time::Duration::ZERO))
    );
    assert_eq!(f.syntax.generation(), generation);
    assert!(f.syntax.needs_parse());
    f.check();
}

/// After a parse that gave up the next one starts again: it does not resume
/// the old one, on a text that has changed since.
#[test]
fn a_parse_after_giving_up_starts_over() {
    let text = "fn f() { let x = [1, 2, 3]; }\n".repeat(2_000);
    let mut f = Fixture::new("Rust", "");
    f.run(Command::Paste(text));
    assert!(
        !f.syntax
            .parse(f.doc.rope(), Some(std::time::Duration::ZERO))
    );
    let job = f.syntax.start_job(f.doc.rope());
    f.syntax.finish_job(job.run());
    f.run(Command::InsertText("x".into()));
    let started = Instant::now();
    assert!(f.syntax.parse(f.doc.rope(), None));
    let incremental = started.elapsed();
    let started = Instant::now();
    fresh(f.lang, f.doc.rope());
    // Resuming, it parsed the whole text again (and slower).
    assert!(incremental * 4 < started.elapsed(), "{incremental:?}");
    f.check();
}

#[test]
fn matching_brackets() {
    let text = "fn f(x: [u8; 2]) { g(\"(\", x[0]); }\n";
    let f = Fixture::new("Rust", text);
    let at = |needle: &str| text.find(needle).unwrap();
    let pair = |b| f.syntax.bracket_pair(b);
    // Before "(x": the parameters' parentheses.
    assert_eq!(pair(at("(x")), Some((at("(x"), at(") {"))));
    // After ")": the same pair, seen from the closing one.
    assert_eq!(pair(at(") {") + 1), Some((at(") {"), at("(x"))));
    assert_eq!(pair(at("[u8")), Some((at("[u8"), at("])"))));
    assert_eq!(pair(at("{ g")), Some((at("{ g"), text.rfind('}').unwrap())));
    // A parenthesis inside a string is not a bracket.
    assert_eq!(pair(at("\"(\"") + 1), None);
    assert_eq!(pair(at("fn") + 1), None);
}
