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
        (
            "HTML",
            "<p class=\"è\">a</p>\n<script>let a = 1;</script>\n",
            "let",
        ),
        ("CSS", ".è { color: red; }\n", "color"),
        ("SCSS", "$a: 1px;\n.è { .b { color: $a; } }\n", "color"),
        ("YAML", "è:\n  - uno\n  - \"due\"\n", "uno"),
        ("Shell", "if [ -f \"$è\" ]; then\n  echo ok\nfi\n", "echo"),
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

/// The highlight of each `(line, needle)`.
fn names(f: &Fixture, needles: &[(usize, &str)]) -> Vec<&'static str> {
    let spans = f.all_spans(&f.syntax);
    let name = |&(line, needle): &(usize, &str)| {
        let byte = f.doc.rope().line(line).to_string().find(needle).unwrap();
        let span = spans[line].iter().find(|s| s.start <= byte && byte < s.end);
        span.map_or("", |s| s.highlight.name())
    };
    needles.iter().map(name).collect()
}

#[test]
fn html_colors_its_scripts_and_styles() {
    let mut f = Fixture::new(
        "HTML",
        "<!-- x -->\n<style>\n.a { color: red; }\n</style>\n<script>\nconst f = (x) => \"s\";\n\
         </script>\n<b title=\"t\">let</b>\n<script>f(1)</script>\n",
    );
    let needles = [
        (0, "x"),
        (1, "style"),
        (2, "a"),
        (2, "red"),
        (5, "const"),
        (5, "\"s"),
        (7, "title"),
        (7, "let"),
        (8, "1"),
    ];
    let expected = [
        "comment",
        "tag",
        "type",
        "constant.builtin",
        "keyword",
        "string",
        "attribute",
        "",
        "number",
    ];
    assert_eq!(names(&f, &needles), expected);
    // The brackets of a script too.
    let byte = |f: &Fixture, needle| f.doc.rope().char_to_byte(f.pos(needle));
    let open = byte(&f, "(x)");
    assert_eq!(f.syntax.bracket_pair(open), Some((open, open + 2)));
    // A script that begins, one that ends, the only style that goes away.
    let at = f.pos("let");
    f.run(Command::SetCursor {
        pos: at,
        extend: false,
    })
    .run(Command::InsertText("<script>".into()))
    .check()
    .run(Command::InsertText("</script>".into()))
    .check();
    let at = f.pos(".a {");
    let edit = |from: usize, to: usize, text: &str| {
        Command::ReplaceRanges(vec![(from, to, text.to_owned())])
    };
    f.run(edit(at - 8, at, ""))
        .check()
        .run(Command::Undo)
        .check();
}

#[test]
fn html_colors_the_expressions_of_the_templates() {
    let text = "\
<p *ngFor=\"let u of utenti\" (click)=\"apri('x', 1)\" title=\"Ciao {{ nome }}\" class=\"let\">
@if (attivo && n === 2) {
  <b>{{ saluta(u) | date:'short' }}</b> let
} @else {
  a@if.it { let }
}
@for (x of xs; track x.id) { <i [a]=\"!b\">x</i> }
@let y = 3;
</p>
<!-- {{ 1 }} --><button onclick=\"f(1)\" one=\"f(1)\">{{ 2</button>
";
    let mut f = Fixture::new("HTML", text);
    let needles = [
        (0, "let u"),
        (0, "of"),
        (0, "utenti"),
        (0, "apri"),
        (0, "'x'"),
        (0, "1)"),
        (0, "Ciao"),
        (0, "{{"),
        (0, "nome"),
        (1, "@if"),
        (1, "attivo"),
        (1, "&&"),
        (1, "2"),
        (1, "{"),
        (2, "saluta"),
        (2, "'short'"),
        (2, "let"),
        (3, "}"),
        (3, "@else"),
        (4, "@if"),
        (4, "let"),
        (4, "}"),
        (6, "@for"),
        (6, "of"),
        (6, "track"),
        (6, "!"),
        (7, "@let"),
        (7, "3"),
        (9, "1"),
        (9, "f(1)\" one"),
        (9, "f(1)\">"),
        (9, "{{ 2"),
    ];
    let expected = [
        "keyword",
        "keyword",
        "variable",
        "function",
        "string",
        "number",
        "string",
        "punctuation.special",
        "variable",
        "keyword.control",
        "variable",
        "operator",
        "number",
        "punctuation.bracket",
        "function",
        "string",
        "",
        "punctuation.bracket",
        "keyword.control",
        "",
        "",
        "",
        "keyword.control",
        "keyword",
        "keyword",
        "operator",
        "keyword",
        "number",
        "comment",
        "function",
        "string",
        "",
    ];
    let found = names(&f, &needles);
    for ((needle, found), expected) in needles.iter().zip(found).zip(expected) {
        assert_eq!(found, expected, "{needle:?}");
    }
    // Typing in and around them, like from scratch.
    let at = f.pos("attivo");
    f.run(Command::SetCursor {
        pos: at,
        extend: false,
    })
    .run(Command::InsertText("!".into()))
    .check()
    .run(Command::InsertText(") {{ è }} (".into()))
    .check();
    let at = f.pos("@else");
    f.run(Command::ReplaceRanges(vec![(at - 2, at, String::new())]))
        .check()
        .run(Command::Undo)
        .check();
}

#[test]
fn a_big_page_does_not_go_over_the_budget() {
    let text = "<p>{{ a }}</p>\n".repeat(3000);
    let rope = editor_core::ropey::Rope::from_str(&text);
    let mut syntax = Syntax::new(by_name("HTML").unwrap()).unwrap();
    assert!(!syntax.parse(&rope, Some(std::time::Duration::ZERO)));
    let job = syntax.start_job(&rope);
    syntax.finish_job(job.run());
    let spans = syntax.highlight_lines(&rope, 2999..3000);
    let names: Vec<_> = spans[0].iter().map(|s| s.highlight.name()).collect();
    assert!(names.contains(&"punctuation.special"), "{names:?}");
}

#[test]
fn the_language_of_a_place() {
    let f = Fixture::new(
        "HTML",
        "<b>x</b><style>a {}</style>\n<script>\n  f()\n</script>\n",
    );
    let at = |needle: &str| {
        let pos = f.pos(needle);
        f.syntax.language_at(f.doc.rope().char_to_byte(pos))
    };
    assert_eq!(at("x</b>"), "HTML");
    assert_eq!(at("a {}"), "CSS");
    assert_eq!(at("f()"), "JavaScript");
    assert_eq!(at("/script"), "HTML");
    let f = Fixture::new("Markdown", "un *testo*\n");
    assert_eq!(f.syntax.language_at(4), "Markdown");
}

#[test]
fn javascript_names_its_functions() {
    let text = "function a() {}\nconst b = () => c(1);\nnew D().e(F_G);\nconsole.h;\n";
    let needles = [
        (0, "a("),
        (1, "b ="),
        (1, "c("),
        (2, "D"),
        (2, "e("),
        (2, "F_G"),
        (3, "console"),
        (3, "h"),
    ];
    let mut expected = [
        "function",
        "function",
        "function",
        "constructor",
        "function.method",
        "constant",
        "variable.builtin",
        "property",
    ];
    assert_eq!(names(&Fixture::new("JavaScript", text), &needles), expected);
    // For its grammar every capitalized name is a type.
    (expected[3], expected[5]) = ("type", "type");
    assert_eq!(names(&Fixture::new("TypeScript", text), &needles), expected);
    assert_eq!(names(&Fixture::new("TSX", text), &needles), expected);
}

#[test]
fn colors_of_the_configuration_languages() {
    let f = Fixture::new("YAML", "a: b\n\"c\": 1 # x\n");
    assert_eq!(
        names(&f, &[(0, "a"), (0, "b"), (1, "c"), (1, "1"), (1, "#")]),
        [
            "string.special.key",
            "string",
            "string.special.key",
            "number",
            "comment"
        ]
    );
    let f = Fixture::new("Shell", "export A=1 # x\nls -l \"$A\"\n");
    assert_eq!(
        names(
            &f,
            &[
                (0, "export"),
                (0, "1"),
                (0, "A"),
                (0, "#"),
                (1, "ls"),
                (1, "-l"),
                (1, "\"")
            ]
        ),
        [
            "keyword", "number", "property", "comment", "function", "constant", "string"
        ]
    );
    let text = "$a: 1px;\n@mixin m($b) { width: $b; }\n.x { @include m(1); // y\n&:hover { color: #fff; } }\n";
    let f = Fixture::new("SCSS", text);
    assert_eq!(
        names(
            &f,
            &[
                (0, "$a"),
                (0, "1"),
                (1, "@mixin"),
                (1, "width"),
                (2, "x"),
                (2, "//"),
                (3, "hover"),
                (3, "#fff")
            ]
        ),
        [
            "variable",
            "number",
            "keyword.control",
            "property",
            "type",
            "comment",
            "attribute",
            "string.special"
        ]
    );
}

#[test]
fn comments_and_newlines_of_the_new_languages() {
    let typed = |lang: &str, text: &str, command: Command| {
        let mut f = Fixture::new(lang, text);
        f.doc.set_editing(crate::language::editing(Some(lang)));
        let end = f.doc.rope().len_chars() - 1;
        f.run(Command::SetCursor {
            pos: end,
            extend: false,
        })
        .run(command)
        .check();
        f.doc.rope().to_string()
    };
    let comment = |lang, text| typed(lang, text, Command::ToggleComment);
    assert_eq!(comment("HTML", "<b>x</b>\n"), "<!-- <b>x</b> -->\n");
    assert_eq!(comment("CSS", "a { b: c }\n"), "/* a { b: c } */\n");
    assert_eq!(comment("SCSS", "$a: 1;\n"), "// $a: 1;\n");
    assert_eq!(comment("YAML", "  a: b\n"), "  # a: b\n");
    assert_eq!(comment("Shell", "# ls\n"), "ls\n");
    // One level more after the colon.
    let newline = typed("YAML", "a:\n    b:\n", Command::InsertNewline);
    assert_eq!(newline, "a:\n    b:\n        \n");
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

#[test]
fn a_comparison_in_a_template_is_not_a_tag() {
    let mut text = "\
@if (a < b && c<d) {
  <b title=\"x\">{{ i <n ? 'è' : '<i>' }}</b>
} @else {
  <i>no</i>
}
<p>1 < 2, {{ aperta <b>x</b></p>
"
    .to_owned();
    let html = by_name("HTML").unwrap();
    let mut syntax = Syntax::new(html).unwrap();
    let mut rope = Rope::from_str(&text);
    syntax.parse(&rope, None);
    let colors = |syntax: &Syntax, rope: &Rope| -> Vec<(String, &'static str)> {
        let lines = syntax.highlight_lines(rope, 0..rope.len_lines());
        let lines = lines.iter().enumerate();
        lines
            .flat_map(|(i, spans)| {
                let line = rope.line(i).to_string();
                spans
                    .iter()
                    .map(move |s| (line[s.start..s.end].to_owned(), s.highlight.name()))
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    let found = colors(&syntax, &rope);
    let count = |word: &str, name: &str| {
        found
            .iter()
            .filter(|(w, n)| w == word && *n == name)
            .count()
    };
    assert_eq!(count("<", "operator"), 3, "{found:?}");
    assert_eq!(count("@else", "keyword.control"), 1);
    assert_eq!(count("b", "tag"), 4, "{found:?}");
    assert_eq!(count("i", "tag"), 2, "{found:?}");
    assert_eq!(count("title", "attribute"), 1);

    // Writing one, char by char, is the same as reading it.
    let at = text.find(" && c").unwrap();
    for (i, c) in " < zeta".char_indices() {
        let mut doc = Document::from_text(&text);
        doc.track_changes();
        let pos = text[..at + i].chars().count();
        let mut b = [0; 4];
        let edit = (pos, pos, c.encode_utf8(&mut b).to_owned());
        doc.replace(vec![edit], std::time::Instant::now());
        let changes = doc.take_changes();
        syntax.edit(&editor_core::byte_edit::byte_edits(&changes));
        text = doc.rope().to_string();
        rope = doc.rope().clone();
        syntax.parse(&rope, None);
        let mut fresh = Syntax::new(html).unwrap();
        fresh.parse(&rope, None);
        assert_eq!(colors(&syntax, &rope), colors(&fresh, &rope), "{text}");
    }
}

#[test]
fn numbers_of_rust_are_not_constants() {
    let f = Fixture::new("Rust", "const A: (i32, f64, bool) = (42, 1.5, true);\n");
    assert_eq!(
        names(&f, &[(0, "42"), (0, "1.5"), (0, "true")]),
        ["number", "number", "constant.builtin"]
    );
}

/// Without a server: the first rule of the grammar makes every name a variable.
#[test]
fn names_of_c_sharp() {
    let f = Fixture::new(
        "C#",
        "using System.Text;\n\
         [Flags] enum E { Uno }\n\
         interface I<T> {}\n\
         struct S { const int Max = 1; }\n\
         class C : B { void F(List<A> a) { a.G(); H<int>(); goto fine; fine: ; } }\n\
         class D { string N(object o) => o is not null ? nameof(o) : null; }\n",
    );
    for (line, text, name) in [
        (0, "using", "keyword"),
        (0, "System", "variable.module"),
        (0, "Text", "variable.module"),
        (1, "Flags", "type"),
        (1, "E", "type.enum"),
        (1, "Uno", "constructor.member"),
        (2, "I", "type.interface"),
        (2, "T", "type.parameter"),
        (3, "S", "type.struct"),
        (3, "int", "type.builtin.keyword"),
        (3, "Max", "constant"),
        (4, "C", "type"),
        (4, "B", "type"),
        (4, "F", "function.method"),
        (4, "List", "type"),
        (4, "A", "type"),
        (4, "G", "function.method"),
        (4, "H", "function"),
        (4, "fine", "label"),
        (5, "not", "keyword"),
        (5, "nameof", "keyword"),
    ] {
        assert_eq!(names(&f, &[(line, text)]), [name], "{text}");
    }
}

#[test]
fn control_words_have_their_own_name() {
    let check = |lang: &str, text: &str, control: &[(usize, &str)], plain: &[(usize, &str)]| {
        let f = Fixture::new(lang, text);
        let all = |n: &'static str, len| vec![n; len];
        assert_eq!(
            names(&f, control),
            all("keyword.control", control.len()),
            "{lang}"
        );
        assert_eq!(names(&f, plain), all("keyword", plain.len()), "{lang}");
    };
    check(
        "Rust",
        "impl A for B {}\nfn f() {\nfor x in y { if x { return; } }\n}\n",
        &[(2, "for"), (2, "in"), (2, "if"), (2, "return")],
        &[(0, "impl"), (0, "for"), (1, "fn")],
    );
    check(
        "Python",
        "def f():\n  for x in y:\n    if x: return 1\n",
        &[(1, "for"), (2, "if"), (2, "return")],
        &[(0, "def")],
    );
    let script = "function f() {\nfor (const x of y) { if (x) return; }\n}\n";
    for lang in ["JavaScript", "TypeScript", "TSX"] {
        check(
            lang,
            script,
            &[(1, "for"), (1, "if"), (1, "return")],
            &[(0, "function"), (1, "const"), (1, "of")],
        );
    }
    check(
        "C#",
        "#if DEBUG\n#endif\nclass A { int F() {\nforeach (var x in y) { if (x) return default(int); }\n\
         switch (z) { default: break; }\n} }\n",
        &[
            (3, "foreach"),
            (3, "in"),
            (3, "if"),
            (3, "return"),
            (4, "switch"),
            (4, "default"),
        ],
        &[(0, "if"), (2, "class"), (3, "default")],
    );
    check(
        "Shell",
        "f() {\nfor x in a; do\nif true; then return 1; fi\ndone\n}\nexport A=1\n",
        &[(1, "for"), (1, "do"), (2, "if"), (2, "return"), (3, "done")],
        &[(5, "export")],
    );
    check(
        "SCSS",
        "@function f($a) {\n@if $a { @return 1; }\n}\n@media print { }\n",
        &[(0, "@function"), (1, "@if"), (1, "@return"), (3, "@media")],
        &[],
    );
}

/// The levels of the brackets of `text`: `-` without one, `x` without a partner.
fn levels(f: &Fixture, lines: std::ops::Range<usize>) -> String {
    let rope = f.doc.rope();
    let spans = f.syntax.highlight_lines(rope, lines.clone());
    let mut out = String::new();
    for (line, spans) in lines.zip(spans) {
        let text = rope.line(line).to_string();
        for (i, _) in text.match_indices(['(', ')', '[', ']', '{', '}', '<', '>']) {
            let span = spans.iter().find(|s| s.start <= i && i < s.end);
            let level = span.and_then(|s| s.highlight.name().strip_prefix("punctuation.bracket."));
            out += match level {
                Some("unmatched") => "x",
                Some(level) => level,
                None => "-",
            };
        }
    }
    out
}

#[test]
fn brackets_have_the_level_they_are_nested_at() {
    let check = |lang: &str, text: &str, expected: &str| {
        let f = Fixture::new(lang, text);
        let all = 0..f.doc.rope().len_lines();
        assert_eq!(levels(&f, all), expected, "{lang}: {text}");
    };
    check("Rust", "fn f() { g([(1, (2))]); }", "111231221321");
    // Not in strings and comments, nor the `<` of Rust.
    check("Rust", "fn f(a: Vec<u8>) { g(\"(\"); } // (", "1--112-21-");
    // Without a partner.
    check("Rust", "fn f() { ) }", "111x1");
    check("Rust", "fn f() { g(1; }\nfn h() {}\n", "111x11111");
    check("Rust", "fn f() {\nfn h() { g([1]); }\n", "11x22231132");
    check("JSON", "[1, {\"a\": 2]", "1x1");
    check("TypeScript", "f(`${a}`, [1);\n", "1--x1");
    check("Python", "f(f\"{x}\"\n", "x--");
    check("Shell", "case $a in\nx) b ;;\nesac\n(c\n", "-x");
    check("SCSS", "a { b: #{$c}; }\n}\n", "1--1x");
    check("HTML", "<p>(a</p><script>f([)</script>", "-------1x1--");
    check("JSON", "{\"a\": [[1], {}]}", "12333321");
    check("Python", "f([1], f\"{x}\")", "122--1");
    check(
        "TypeScript",
        "let a: Map<string, (x: A<B>) => void> = f(a < b);",
        "12332-11-1",
    );
    check(
        "C#",
        "class A { List<int> F() { return a < b; } }",
        "122222-21",
    );
    check("Shell", "a=$(b $(c))\n", "1221");
    check("SCSS", "a { b { c: d(1); } }", "123321");
    check("Markdown", "a [b](c)\n", "----");
    check("HTML", "<p>(a)</p><script>f([])</script>", "--------1221--");
}

#[test]
fn levels_do_not_depend_on_the_lines_asked() {
    let row = "  [1, {\"a\": 2}],\n";
    let f = Fixture::new("JSON", &format!("[\n{}  0\n]\n", row.repeat(5000)));
    assert_eq!(levels(&f, 0..2), "12332");
    assert_eq!(levels(&f, 2500..2502), "23322332");
    assert_eq!(levels(&f, 5000..5003), "23321");
    let mut f = Fixture::new("Rust", RUST);
    let pos = f.pos("let n");
    f.run(Command::SetCursor { pos, extend: false })
        .run(Command::InsertText("{ (".into()))
        .check()
        .run(Command::InsertText(") }".into()))
        .check();
}
