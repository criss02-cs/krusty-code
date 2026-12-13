//! Markdown semplice per l'hover: paragrafi, titoli (in grassetto), elenchi,
//! `codice` in linea, blocchi di codice (colorati con tree-sitter se il
//! linguaggio è noto), grassetto e corsivo. Link, immagini e HTML restano
//! testo.

use std::path::Path;

use editor_core::ropey::Rope;
use editor_lsp::lsp_types::{Documentation, MarkupKind};
use editor_syntax::{Syntax, language};
use iced::Color;
use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag, TagEnd};

use crate::theme::SyntaxTheme;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Piece {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    /// Inline code: monospace.
    pub code: bool,
}

/// A line of a code block: pieces with their syntax color.
pub type CodeLine = Vec<(String, Option<Color>)>;

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Text(Vec<Piece>),
    Code(Vec<CodeLine>),
    Rule,
}

/// Plain text (`MarkupKind::PlainText`): one paragraph per block of lines.
/// The documentation of a completion item, a signature or a parameter.
pub fn documentation(doc: &Documentation, theme: &SyntaxTheme) -> Vec<Block> {
    match doc {
        Documentation::String(s) => plain(s),
        Documentation::MarkupContent(m) => match m.kind {
            MarkupKind::Markdown => parse(&m.value, theme),
            MarkupKind::PlainText => plain(&m.value),
        },
    }
}

pub fn plain(text: &str) -> Vec<Block> {
    text.split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| {
            Block::Text(vec![Piece {
                text: p.to_owned(),
                ..Piece::default()
            }])
        })
        .collect()
}

pub fn parse(markdown: &str, theme: &SyntaxTheme) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut pieces: Vec<Piece> = Vec::new();
    let (mut bold, mut italic) = (0u32, 0u32);
    // Inside a code block: its language and text.
    let mut code: Option<(String, String)> = None;
    // Numbers of the open ordered lists (None: bullets).
    let mut lists: Vec<Option<u64>> = Vec::new();

    let flush = |pieces: &mut Vec<Piece>, blocks: &mut Vec<Block>| {
        if pieces.iter().any(|p| !p.text.trim().is_empty()) {
            blocks.push(Block::Text(std::mem::take(pieces)));
        }
        pieces.clear();
    };
    let push = |pieces: &mut Vec<Piece>, text: &str, bold: u32, italic: u32, code: bool| {
        let piece = Piece {
            text: text.to_owned(),
            bold: bold > 0,
            italic: italic > 0,
            code,
        };
        match pieces.last_mut() {
            Some(last)
                if (last.bold, last.italic, last.code) == (piece.bold, piece.italic, code) =>
            {
                last.text.push_str(text);
            }
            _ => pieces.push(piece),
        }
    };

    for event in Parser::new(markdown) {
        if let Some((_, text)) = &mut code {
            match event {
                Event::Text(t) => text.push_str(&t),
                Event::End(TagEnd::CodeBlock) => {
                    if let Some((lang, text)) = code.take() {
                        blocks.push(Block::Code(highlight(&text, &lang, theme)));
                    }
                }
                _ => {}
            }
            continue;
        }
        match event {
            Event::Start(Tag::CodeBlock(kind)) => {
                flush(&mut pieces, &mut blocks);
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split([',', ' ']).next().unwrap_or("").to_owned()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
                code = Some((lang, String::new()));
            }
            Event::Start(Tag::Heading { .. }) => {
                flush(&mut pieces, &mut blocks);
                bold += 1;
            }
            Event::End(TagEnd::Heading(_)) => {
                bold = bold.saturating_sub(1);
                flush(&mut pieces, &mut blocks);
            }
            Event::Start(Tag::Strong) => bold += 1,
            Event::End(TagEnd::Strong) => bold = bold.saturating_sub(1),
            Event::Start(Tag::Emphasis) => italic += 1,
            Event::End(TagEnd::Emphasis) => italic = italic.saturating_sub(1),
            Event::Start(Tag::List(start)) => {
                flush(&mut pieces, &mut blocks);
                lists.push(start);
            }
            Event::End(TagEnd::List(_)) => {
                flush(&mut pieces, &mut blocks);
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                flush(&mut pieces, &mut blocks);
                let indent = "  ".repeat(lists.len().saturating_sub(1));
                let marker = match lists.last_mut() {
                    Some(Some(n)) => {
                        *n += 1;
                        format!("{indent}{}. ", *n - 1)
                    }
                    _ => format!("{indent}• "),
                };
                push(&mut pieces, &marker, 0, 0, false);
            }
            Event::End(TagEnd::Paragraph | TagEnd::Item | TagEnd::BlockQuote(_)) => {
                flush(&mut pieces, &mut blocks);
            }
            Event::Text(t) | Event::Html(t) | Event::InlineHtml(t) => {
                push(&mut pieces, &t, bold, italic, false);
            }
            Event::Code(t) => push(&mut pieces, &t, bold, italic, true),
            Event::SoftBreak => push(&mut pieces, " ", bold, italic, false),
            Event::HardBreak => push(&mut pieces, "\n", bold, italic, false),
            Event::Rule => {
                flush(&mut pieces, &mut blocks);
                blocks.push(Block::Rule);
            }
            _ => {}
        }
    }
    flush(&mut pieces, &mut blocks);
    blocks
}

/// The lines of a code block, colored if `lang` is a known language
/// (by name, like `rust`, or by extension, like `rs`).
fn highlight(code: &str, lang: &str, theme: &SyntaxTheme) -> Vec<CodeLine> {
    let code = code.strip_suffix('\n').unwrap_or(code);
    let config = language::by_name(lang)
        .or_else(|| language::for_path(Path::new(&format!("x.{lang}"))))
        .filter(|_| !lang.is_empty());
    let rope = Rope::from_str(code);
    let spans = config.and_then(Syntax::new).map(|mut syntax| {
        syntax.parse(&rope, None);
        syntax.highlight_lines(&rope, 0..rope.len_lines())
    });
    code.split('\n')
        .enumerate()
        .map(|(i, line)| {
            let line_spans = spans.as_ref().and_then(|s| s.get(i));
            let Some(line_spans) = line_spans.filter(|s| !s.is_empty()) else {
                return vec![(line.to_owned(), None)];
            };
            let mut out = Vec::new();
            let mut at = 0;
            for span in line_spans {
                let (start, end) = (span.start.min(line.len()), span.end.min(line.len()));
                if start > at
                    && let Some(gap) = line.get(at..start)
                {
                    out.push((gap.to_owned(), None));
                }
                if let Some(text) = line.get(start.max(at)..end) {
                    let color = theme
                        .color(span.highlight)
                        .map(|c| Color::from_rgba8(c.r(), c.g(), c.b(), f32::from(c.a()) / 255.0));
                    out.push((text.to_owned(), color));
                }
                at = at.max(end);
            }
            if let Some(rest) = line.get(at..).filter(|r| !r.is_empty()) {
                out.push((rest.to_owned(), None));
            }
            out
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(blocks: &[Block]) -> Vec<String> {
        blocks
            .iter()
            .map(|b| match b {
                Block::Text(pieces) => pieces.iter().map(|p| p.text.as_str()).collect(),
                Block::Code(lines) => lines
                    .iter()
                    .map(|l| l.iter().map(|(t, _)| t.as_str()).collect::<String>())
                    .collect::<Vec<_>>()
                    .join("\n"),
                Block::Rule => "---".to_owned(),
            })
            .collect()
    }

    #[test]
    fn paragraphs_styles_lists_and_code() {
        let md = "```rust\nfn main() {}\n```\n\n---\n\nUn **grassetto** e *corsivo*\ncon `codice`.\n\n# Titolo\n\n- uno\n- due\n\n1. primo\n2. secondo\n";
        let blocks = parse(md, &SyntaxTheme::dark());
        assert_eq!(
            text(&blocks),
            [
                "fn main() {}",
                "---",
                "Un grassetto e corsivo con codice.",
                "Titolo",
                "• uno",
                "• due",
                "1. primo",
                "2. secondo",
            ]
        );
        let Block::Text(pieces) = &blocks[2] else {
            panic!()
        };
        let styled: Vec<_> = pieces
            .iter()
            .map(|p| (p.text.as_str(), p.bold, p.italic, p.code))
            .collect();
        assert_eq!(
            styled,
            [
                ("Un ", false, false, false),
                ("grassetto", true, false, false),
                (" e ", false, false, false),
                ("corsivo", false, true, false),
                (" con ", false, false, false),
                ("codice", false, false, true),
                (".", false, false, false),
            ]
        );
        let Block::Text(title) = &blocks[3] else {
            panic!()
        };
        assert!(title[0].bold);
        // The Rust block is colored (`fn` is a keyword).
        let Block::Code(lines) = &blocks[0] else {
            panic!()
        };
        assert!(lines[0].iter().any(|(t, c)| t == "fn" && c.is_some()));
    }

    #[test]
    fn unknown_languages_and_plain_text_are_not_colored() {
        let blocks = parse("```xyz\na b\nc\n```", &SyntaxTheme::dark());
        assert_eq!(
            blocks,
            [Block::Code(vec![
                vec![("a b".into(), None)],
                vec![("c".into(), None)]
            ])]
        );
        let blocks = parse("    indentato\n", &SyntaxTheme::dark());
        assert_eq!(text(&blocks), ["indentato"]);
        assert_eq!(text(&plain("a\nb\n\n\nc")), ["a\nb", "c"]);
    }
}
