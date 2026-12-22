//! Digitazione (rientro, coppie) e comandi sulle righe. Nei testi `|` è un
//! cursore, `<`…`>` una selezione con il cursore in fondo.

use std::time::Instant;

use super::*;
use crate::command::Unit;
use crate::editing::Tags;

const PANE: PaneId = PaneId(1);

const RUST: Editing = Editing {
    comment: Some(("//", "")),
    colon_indents: false,
    quotes: "\"",
    auto_close: true,
    paste_indent: true,
    tags: Tags::None,
};

fn doc(marked: &str) -> Document {
    let mut text = String::new();
    let mut ranges = Vec::new();
    let (mut at, mut from) = (0, 0);
    for c in marked.chars() {
        match c {
            '|' => ranges.push(Range::point(at)),
            '<' => from = at,
            '>' => ranges.push(Range::new(from, at)),
            _ => {
                text.push(c);
                at += 1;
            }
        }
    }
    let mut doc = Document::from_text(&text);
    doc.set_editing(RUST);
    run(&mut doc, Command::SetSelection(Selection::new(ranges, 0)));
    doc
}

fn run(doc: &mut Document, cmd: Command) {
    let ctx = Ctx {
        page_lines: 10,
        now: Instant::now(),
    };
    doc.execute(PANE, cmd, &ctx);
}

fn marked(doc: &Document) -> String {
    let mut marks: Vec<(usize, char)> = Vec::new();
    for r in doc.selection(PANE).ranges() {
        if r.is_empty() {
            marks.push((r.head, '|'));
        } else {
            marks.extend([(r.from(), '<'), (r.to(), '>')]);
        }
    }
    let mut out = String::new();
    for (i, c) in doc.rope().chars().chain(['\0']).enumerate() {
        out.extend(marks.iter().filter(|m| m.0 == i).map(|m| m.1));
        out.push(c);
    }
    out.pop();
    out
}

/// Runs `cmd` on `before`, and checks that one undo brings it back.
#[track_caller]
fn check(before: &str, cmd: Command, after: &str) {
    let mut d = doc(before);
    let text = d.rope().to_string();
    run(&mut d, cmd);
    assert_eq!(marked(&d), after);
    if d.is_modified() {
        run(&mut d, Command::Undo);
        assert_eq!(d.rope().to_string(), text);
        assert_eq!(marked(&d), before);
    }
}

fn typed(d: &mut Document, text: &str) {
    for c in text.chars() {
        run(d, Command::InsertText(c.to_string()));
    }
}

#[test]
fn enter_keeps_the_indentation() {
    use Command::InsertNewline as Enter;
    check("    a|b", Enter, "    a\n    |b");
    check("\ta|", Enter, "\ta\n\t|");
    // Only what is before the cursor.
    check("  |  a", Enter, "  \n  |  a");
    check("|  a", Enter, "\n|  a");
    // A line of spaces only is left empty.
    check("a\n    |\nb", Enter, "a\n\n    |\nb");
    // One level more after an opening bracket.
    check("  f(|", Enter, "  f(\n      |");
    check("f() { |\n}", Enter, "f() { \n    |\n}");
    // The closing one goes on its own line.
    check("  {|}", Enter, "  {\n      |\n  }");
    check("a { | }", Enter, "a {\n    |\n}");
    check("{|]", Enter, "{\n    |]");
    // Every cursor by its own line.
    check("  a|\nb|", Enter, "  a\n  |\nb\n|");
    // A colon only where it opens a block.
    check("if x:|", Enter, "if x:\n|");
    let mut d = doc("  if x:|");
    d.set_editing(Editing {
        colon_indents: true,
        ..RUST
    });
    run(&mut d, Enter);
    assert_eq!(marked(&d), "  if x:\n      |");
}

#[test]
fn closing_bracket_goes_back_to_its_line() {
    let close = |c: &str| Command::InsertText(c.into());
    check(
        "  if x {\n    (a);\n    |",
        close("}"),
        "  if x {\n    (a);\n  }|",
    );
    // Nested ones are skipped; without an opening one nothing moves.
    check("{\n  {\n  }\n  |", close("}"), "{\n  {\n  }\n}|");
    check("a\n    |", close("}"), "a\n    }|");
}

#[test]
fn brackets_and_quotes_come_in_pairs() {
    let mut d = doc("|");
    typed(&mut d, "f(");
    assert_eq!(marked(&d), "f(|)");
    typed(&mut d, "\"a");
    assert_eq!(marked(&d), "f(\"a|\")");
    // Typing the closing ones skips them.
    typed(&mut d, "\")");
    assert_eq!(marked(&d), "f(\"a\")|");
    // One not inserted by the editor is not skipped.
    let mut d = doc("(|)");
    typed(&mut d, ")");
    assert_eq!(marked(&d), "()|)");
    // Nor after the cursor went elsewhere.
    let mut d = doc("|\nx");
    typed(&mut d, "(");
    for down in [true, false] {
        let movement = if down { Movement::Down } else { Movement::Up };
        run(
            &mut d,
            Command::Move {
                movement,
                extend: false,
            },
        );
    }
    typed(&mut d, ")");
    assert_eq!(marked(&d), "()|)\nx");
    // Not before a word, nor for an apostrophe.
    let mut d = doc("|a");
    typed(&mut d, "(");
    assert_eq!(marked(&d), "(|a");
    let mut d = doc("l|");
    typed(&mut d, "\"");
    assert_eq!(marked(&d), "l\"|");
    // Every cursor.
    let mut d = doc("|\n|");
    typed(&mut d, "[1]");
    assert_eq!(marked(&d), "[1]|\n[1]|");
    // Off.
    let mut d = doc("|");
    d.set_editing(Editing::default());
    typed(&mut d, "(\"");
    assert_eq!(marked(&d), "(\"|");
}

#[test]
fn tags_are_closed_and_indented() {
    let typed = |tags: Tags, before: &str, text: &str, after: &str| {
        // `<>` here are not a selection.
        let cursors: Vec<usize> = before.match_indices('|').map(|(i, _)| i).collect();
        let mut d = Document::from_text(&before.replace('|', ""));
        d.set_editing(Editing { tags, ..RUST });
        let points = cursors
            .iter()
            .enumerate()
            .map(|(i, at)| Range::point(at - i));
        let selection = Selection::new(points.collect(), 0);
        run(&mut d, Command::SetSelection(selection));
        for c in text.chars() {
            let c = c.to_string();
            let newline = c == "\n";
            run(
                &mut d,
                if newline {
                    Command::InsertNewline
                } else {
                    Command::InsertText(c)
                },
            );
        }
        let mut found = d.rope().to_string();
        for r in d.selection(PANE).ranges().iter().rev() {
            found.insert(r.head, '|');
        }
        assert_eq!(found, after, "{before:?} {text:?}");
    };
    let html = |before: &str, text: &str, after: &str| typed(Tags::Html, before, text, after);
    html("<div|", ">", "<div>|</div>");
    html("<p a=\"x > y\" b='<i'|", ">", "<p a=\"x > y\" b='<i'>|</p>");
    html("<p *ngIf=\"a <b\"|", ">", "<p *ngIf=\"a <b\">|</p>");
    html("<my-tag\n  a|", ">", "<my-tag\n  a>|</my-tag>");
    // Not these.
    html("<br|", ">", "<br>|");
    html("<a /|", ">", "<a />|");
    html("</a|", ">", "</a>|");
    html("<p a=\"x |\"", ">", "<p a=\"x >|\"");
    html("<p>a |", ">", "<p>a >|");
    html("|", ">", ">|");
    html("<b|x</b>", ">", "<b>|x</b>");
    html("<b|\n<i|", ">", "<b>|</b>\n<i>|</i>");
    html("  <ul|", ">\n", "  <ul>\n      |\n  </ul>");
    html("<ul>|", "\n", "<ul>\n    |");
    html("<ul></ul>|", "\n", "<ul></ul>\n|");
    html("<br>|</p>", "\n", "<br>\n|</p>");

    let jsx = |before: &str, text: &str, after: &str| typed(Tags::Jsx, before, text, after);
    jsx("return <div|", ">", "return <div>|</div>");
    jsx("(<|", ">", "(<>|</>");
    jsx(
        "<Foo.Bar a=\"x > y\" b={x > 1 ? '}' : <i/>}|",
        ">",
        "<Foo.Bar a=\"x > y\" b={x > 1 ? '}' : <i/>}>|</Foo.Bar>",
    );
    jsx("<Link to={a}|", ">", "<Link to={a}>|</Link>");
    jsx("<p>Ciao <b|</p>", ">", "<p>Ciao <b>|</b></p>");
    jsx("<A x={<b|} />", ">", "<A x={<b>|</b>} />");
    jsx("<A x={y <b} c|", ">", "<A x={y <b} c>|</A>");
    jsx("  <ul>|</ul>", "\n", "  <ul>\n      |\n  </ul>");
    // Not these.
    jsx("useState<string|", ">", "useState<string>|");
    jsx("Map<A, Set<b|", ">", "Map<A, Set<b>|");
    jsx("= <T extends A|", ">", "= <T extends A>|");
    jsx("= <T,|", ">", "= <T,>|");
    jsx("a <b && c|", ">", "a <b && c>|");
    jsx("a <|", ">", "a <>|</>");
    // `</` closes the innermost one still open.
    html("<div><p>uno</p><|", "/", "<div><p>uno</p></div>|");
    html(
        "<ul><li>uno<li>due</ul><|",
        "/",
        "<ul><li>uno<li>due</ul></|",
    );
    html(
        "<ul><li>uno<br><|\n</ul>",
        "/",
        "<ul><li>uno<br></li>|\n</ul>",
    );
    html("<div><!-- <b> --><|", "/", "<div><!-- <b> --></div>|");
    html("<b><|b>", "/", "<b></|b>");
    html("<|", "/", "</|");
    jsx(
        "<Foo.Bar a={() => 1}><|",
        "/",
        "<Foo.Bar a={() => 1}></Foo.Bar>|",
    );
    jsx("<><A /><|", "/", "<><A /></>|");
    jsx(
        "const a = x as Array<string>; b <|",
        "/",
        "const a = x as Array<string>; b </|",
    );
    jsx("<A f={() =|}", ">", "<A f={() =>|}");
    jsx("<A f={x =>|}", "\n", "<A f={x =>\n|}");
    jsx("<br|", ">", "<br>|");
    jsx("<A /|", ">", "<A />|");
    jsx("<A b=\"<i x|\"", ">", "<A b=\"<i x>|\"");
    jsx("</A|", ">", "</A>|");
    jsx("x => a|", ">", "x => a>|");
}

#[test]
fn an_empty_pair_is_deleted_whole() {
    let mut d = doc("|");
    typed(&mut d, "([");
    run(&mut d, Command::DeleteBackward);
    assert_eq!(marked(&d), "(|)");
    run(&mut d, Command::DeleteBackward);
    assert_eq!(marked(&d), "|");
    // Written by hand: only the first.
    check("(|)", Command::DeleteBackward, "|)");
    // The closing one deleted: the next is not taken for it.
    let mut d = doc("|)");
    typed(&mut d, "(");
    run(&mut d, Command::DeleteForward);
    typed(&mut d, ")");
    assert_eq!(marked(&d), "()|)");
}

#[test]
fn an_opening_bracket_surrounds_the_selections() {
    let open = |c: &str| Command::InsertText(c.into());
    check("<ab> <c>", open("("), "(<ab>) (<c>)");
    check("<ab>", open("\""), "\"<ab>\"");
    check("<ab>", open("x"), "x|");
}

#[test]
fn tab_indents_the_selected_lines() {
    use Command::{BackTab, InsertTab};
    check("<a\n\n  b>", InsertTab, "<    a\n\n    b>");
    check("a<b\nc>\nd", InsertTab, "    a<b\n    c>\nd");
    // The line where the selection only ends is not touched.
    check("<a\n>b", InsertTab, "<    a\n>b");
    // Within a line the selection is replaced.
    check("a<b>c", InsertTab, "a   |c");
    check("<     a\n  b\nc>", BackTab, "<    a\nb\nc>");
    check("    a|", BackTab, "a|");
    check("\ta|", BackTab, "a|");
    check("a|", BackTab, "a|");
    check("a|b", Command::IndentLines, "    a|b");
}

#[test]
fn comments_toggle() {
    use Command::ToggleComment as Toggle;
    check("  a|", Toggle, "  // a|");
    check("  // a|", Toggle, "  a|");
    check("//a|", Toggle, "a|");
    // The column of the least indented; blank lines are left alone.
    check("<  a\n\n    b>", Toggle, "<  // a\n\n  //   b>");
    // One line without: all get one.
    check("<// a\nb>", Toggle, "<// // a\n// b>");
    check("|", Toggle, "// |");
    let mut d = doc("  a b|");
    d.set_editing(Editing {
        comment: Some(("<!--", "-->")),
        ..RUST
    });
    run(&mut d, Toggle);
    assert_eq!(d.rope().to_string(), "  <!-- a b -->");
    run(&mut d, Toggle);
    assert_eq!(d.rope().to_string(), "  a b");
    // No comments in the language: nothing.
    let mut d = doc("a|");
    d.set_editing(Editing::default());
    run(&mut d, Toggle);
    assert!(!d.is_modified());
}

#[test]
fn comments_are_added_and_removed() {
    use Command::{AddComment as Add, RemoveComment as Remove};
    check("  a|", Add, "  // a|");
    // Already commented: once more, as in VS Code.
    check("// a|", Add, "// // a|");
    check("// // a|", Remove, "// a|");
    // Only the commented ones; the others stay.
    check("<// a\nb\n\n  //c>", Remove, "<a\nb\n\n  c>");
    check("a|", Remove, "a|");
    check("|", Remove, "|");
}

#[test]
fn lines_move() {
    let mv = |down| Command::MoveLines { down };
    check("a|\nb\nc", mv(true), "b\na|\nc");
    check("a\nb|", mv(false), "b|\na");
    check("a|\nb", mv(true), "b\na|");
    check("x\n<a\nb\n>c\nd", mv(true), "x\nc\n<a\nb\n>d");
    check("x\n<a\nb\n>c", mv(false), "<a\nb\n>x\nc");
    // At the edges nothing happens.
    check("|a\nb", mv(false), "|a\nb");
    check("a\nb|", mv(true), "a\nb|");
    // Blocks move on their own, empty lines included.
    check("a|\nb\n|\nd", mv(true), "b\na|\nd\n|");
    check("a\n|\nc\nd|", mv(false), "|\na\nd|\nc");
}

#[test]
fn lines_duplicate() {
    let dup = |down| Command::DuplicateLines { down };
    check("a|b\nc", dup(true), "ab\na|b\nc");
    check("a|b\nc", dup(false), "a|b\nab\nc");
    check("<a\nb>", dup(true), "a\nb\n<a\nb>");
    check("a|\nb\nc|", dup(true), "a\na|\nb\nc\nc|");
    check("a|\nb\nc|", dup(false), "a|\na\nb\nc|\nc");
}

#[test]
fn lines_are_cut_and_pasted_whole() {
    let d = doc("a|\nb\nc|");
    assert_eq!(d.copy_lines(PANE), "a\nc\n");
    check("a|\nb\nc|", Command::DeleteLines, "|b|");
    check("ab|", Command::DeleteLines, "|");
    check("a\nb|c\nd", Command::DeleteLines, "a\n|d");
    let paste = |t: &str| Command::PasteLines(t.into());
    check("a\nb|c", paste("x\n"), "a\nx\nb|c");
    check("a|\nb|", paste("x\ny\n"), "x\na|\ny\nb|");
    check("a|\nb|", paste("x\n"), "x\na|\nx\nb|");
    check("a<b>", paste("x\n"), "ax\n|");
}

#[test]
fn words_are_deleted_and_selected() {
    let word = |forward| Command::DeleteWord { forward };
    check("foo bar|", word(false), "foo |");
    check("foo| bar", word(true), "foo|");
    check("a\n|b", word(false), "a|b");
    check("a <b> c", word(false), "a | c");
    check("  ab|c", Command::DeleteToLineStart, "|c");
    check("a\n|b", Command::DeleteToLineStart, "a|b");
    check("a|\nb", Command::SelectAll, "<a\nb>");

    let mut d = doc("|foo bar\n  baz");
    let mut select = |unit, origin, pos| {
        run(&mut d, Command::SelectUnits { unit, origin, pos });
        let r = d.selection(PANE).primary();
        (r.anchor, r.head)
    };
    assert_eq!(select(Unit::Word, 1, 1), (0, 3));
    assert_eq!(select(Unit::Word, 1, 5), (0, 7));
    assert_eq!(select(Unit::Word, 5, 1), (7, 0));
    assert_eq!(select(Unit::Word, 8, 8), (8, 10));
    assert_eq!(select(Unit::Line, 1, 1), (0, 8));
    assert_eq!(select(Unit::Line, 9, 1), (13, 0));
}

#[test]
fn pasted_lines_take_the_indentation_of_their_place() {
    let paste = |t: &str| Command::Paste(t.into());
    let lines = |t: &str| Command::PasteLines(t.into());
    // Copied from the first column, onto an indented line.
    let block = "if a {\n    b();\n}\n";
    check(
        "{\n    |\n}",
        paste(block.trim_end()),
        "{\n    if a {\n        b();\n    }|\n}",
    );
    check(
        "{\n    |c\n}",
        paste(block),
        "{\n    if a {\n        b();\n    }\n    |c\n}",
    );
    // From a deeper one: whole lines, or from the text of the first on.
    let deep = "        if a {\n            b();\n        }";
    check(
        "{\n    |\n}",
        paste(deep),
        "{\n    if a {\n        b();\n    }|\n}",
    );
    let cut = deep.trim_start();
    check(
        "{\n    |\n}",
        paste(cut),
        "{\n    if a {\n        b();\n    }|\n}",
    );
    check("|", paste(cut), "if a {\n    b();\n}|");
    check("|", paste("a();\n        b();"), "a();\nb();|");
    check(
        "|",
        paste("let a = b\n            .c();"),
        "let a = b\n    .c();|",
    );
    // After code, the first line goes on.
    check(
        "    x = |;",
        paste("f(\n    1,\n)"),
        "    x = f(\n        1,\n    )|;",
    );
    // In the first column: of the text there, or of the lines above.
    check("{\n    a\n|\n}", paste("b\n"), "{\n    a\n    b\n|\n}");
    check("{\n|\n}", paste("b"), "{\n    b|\n}");
    check("{\n|}", paste("b\n"), "{\n    b\n|}");
    check("|    a", paste("b"), "b|    a");
    // Whole lines.
    check("{\n    a|\n}", lines("b\n"), "{\n    b\n    a|\n}");
    check("{\n    a\n}|", lines("b\n"), "{\n    a\n    b\n}|");
    // Blank lines stay empty; only spaces, or one line in the text: as is.
    check("    |", paste("a;\n\nb;"), "    a;\n\n    b;|");
    check("  |", paste("   "), "     |");
    check("  a|", paste("  b"), "  a  b|");

    // With tabs, from a text with spaces, and the other way round.
    let typed = |text: &str, pasted: &str, editing: Editing, after: &str| {
        let mut d = doc(text);
        d.set_prefs(Prefs::default());
        d.set_editing(editing);
        run(&mut d, paste(pasted));
        assert_eq!(marked(&d), after);
    };
    typed(
        "{\n\ta\n\t|\n}",
        "b {\n  c\n}",
        RUST,
        "{\n\ta\n\tb {\n\t\tc\n\t}|\n}",
    );
    typed(
        "{\n  a\n  |\n}",
        "b {\n\tc\n}",
        RUST,
        "{\n  a\n  b {\n    c\n  }|\n}",
    );
    // In Python the first column may be the end of the block.
    let python = Editing {
        colon_indents: true,
        ..RUST
    };
    typed(
        "if a:\n    b\n|",
        "def f():\n    c",
        python,
        "if a:\n    b\ndef f():\n    c|",
    );
    typed(
        "if a:\n    |",
        "def f():\n    c",
        python,
        "if a:\n    def f():\n        c|",
    );
    // Off.
    typed("{\n    |\n}", "a\nb", Editing::default(), "{\n    a\nb|\n}");
}
