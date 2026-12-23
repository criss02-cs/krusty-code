//! Semantic tokens (`textDocument/semanticTokens/full`): quello che ogni nome
//! è per il server (un tipo, un parametro, una funzione...). Il widget ne
//! mette i colori sopra quelli di tree-sitter, che restano per il resto.

use std::sync::Arc;

use editor_core::ropey::{Rope, RopeSlice};
use editor_core::transaction::Transaction;
use editor_core::{AppliedTxn, DocId};
use editor_lsp::Encoding;
use editor_lsp::lsp_types::request::SemanticTokensFullRequest;
use editor_lsp::lsp_types::{
    Position, SemanticToken, SemanticTokensFullOptions, SemanticTokensLegend, SemanticTokensParams,
    SemanticTokensResult, SemanticTokensServerCapabilities, ServerCapabilities,
    TextDocumentIdentifier,
};
use editor_lsp::position::from_lsp;
use editor_syntax::{Highlight, Span};
use iced::Task;

use crate::pull::{Key, Pull, is_outdated};
use crate::{App, Message};

/// A name, in chars; never on two lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token {
    pub start: usize,
    pub end: usize,
    pub highlight: Highlight,
}

#[derive(Debug, Clone)]
pub enum Msg {
    /// The text has been still for a while.
    Due(Key),
    Response(Key, Result<Arc<Vec<Token>>, editor_lsp::Error>),
}

/// The color of a type of token. None: the one of tree-sitter, which knows
/// more about what depends on the text alone (strings, comments); a keyword
/// counts only for what is a name to it (see `over`).
fn highlight(token_type: &str) -> Option<Highlight> {
    Highlight::resolve(match token_type {
        "type" | "class" | "typeAlias" | "union" | "derive" => "type",
        "enum" => "type.enum",
        "interface" => "type.interface",
        "struct" => "type.struct",
        "typeParameter" => "type.parameter",
        "builtinType" => "type.builtin",
        "parameter" => "variable.parameter",
        "variable" => "variable",
        "const" | "static" | "constParameter" | "constant" => "constant",
        // `field`, `constant`: csharp-ls.
        "property" | "event" | "field" => "property",
        "enumMember" => "constructor.member",
        "namespace" => "variable.module",
        "keyword" => "keyword",
        "function" => "function",
        // `member`: typescript-language-server.
        "method" | "member" => "function.method",
        "macro" => "function.macro",
        "decorator" => "attribute",
        "lifetime" => "label",
        _ => return None,
    })
}

/// While it loads the project, rust-analyzer calls `const` any name used as a
/// value: one in lower case is a variable, until the right tokens come.
fn guessed(highlight: Highlight, name: RopeSlice) -> Option<Highlight> {
    if highlight.name() != "constant" || !name.chars().any(char::is_lowercase) {
        Some(highlight)
    } else if name == "self" {
        None
    } else {
        Highlight::resolve("variable")
    }
}

fn legend(caps: &ServerCapabilities) -> Option<&SemanticTokensLegend> {
    use SemanticTokensServerCapabilities as C;
    let options = match caps.semantic_tokens_provider.as_ref()? {
        C::SemanticTokensOptions(options) => options,
        C::SemanticTokensRegistrationOptions(o) => &o.semantic_tokens_options,
    };
    match options.full.as_ref()? {
        SemanticTokensFullOptions::Bool(false) => None,
        _ => Some(&options.legend),
    }
}

/// From the numbers of the server, each relative to the one before.
fn decode(
    data: &[SemanticToken],
    colors: &[Option<Highlight>],
    guesses: bool,
    rope: &Rope,
    encoding: Encoding,
) -> Vec<Token> {
    let (mut line, mut character) = (0_u32, 0_u32);
    let mut tokens: Vec<Token> = Vec::new();
    for t in data {
        if t.delta_line > 0 {
            character = 0;
        }
        line = line.saturating_add(t.delta_line);
        character = character.saturating_add(t.delta_start);
        let Some(&Some(highlight)) = colors.get(t.token_type as usize) else {
            continue;
        };
        // Past the end of the line is its end.
        let char = |character| from_lsp(rope, Position::new(line, character), encoding);
        let start = char(character);
        let end = char(character.saturating_add(t.length));
        if start < end
            && tokens.last().is_none_or(|last| last.end <= start)
            && let Some(highlight) = if guesses {
                guessed(highlight, rope.slice(start..end))
            } else {
                Some(highlight)
            }
        {
            tokens.push(Token {
                start,
                end,
                highlight,
            });
        }
    }
    tokens
}

/// The tokens after an edit, without those it changes: tree-sitter already
/// knows their new text.
fn moved(tokens: &[Token], txn: &Transaction) -> Vec<Token> {
    struct Edit {
        at: usize,
        end: usize,
        inserted: usize,
        /// It starts and ends with a char that can be in a name.
        word: (bool, bool),
    }
    let is_word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let edits: Vec<Edit> = txn
        .changes()
        .iter()
        .map(|c| Edit {
            at: c.at,
            end: c.at + c.deleted.chars().count(),
            inserted: c.inserted.chars().count(),
            word: (
                is_word(c.inserted.chars().next()),
                is_word(c.inserted.chars().next_back()),
            ),
        })
        .collect();
    let mut passed = 0;
    // Chars added and removed before the token.
    let (mut added, mut removed) = (0, 0);
    let mut out = Vec::with_capacity(tokens.len());
    'tokens: for t in tokens {
        while let Some(e) = edits.get(passed).filter(|e| e.end < t.start) {
            added += e.inserted;
            removed += e.end - e.at;
            passed += 1;
        }
        let mut here = 0;
        for e in edits[passed..].iter().take_while(|e| e.at <= t.end) {
            let beside =
                e.at == e.end && ((e.at == t.start && !e.word.1) || (e.at == t.end && !e.word.0));
            if !beside {
                continue 'tokens;
            }
            if e.at == t.start {
                here += e.inserted;
            }
        }
        let place = |pos: usize| pos + added + here - removed;
        out.push(Token {
            start: place(t.start),
            end: place(t.end),
            ..*t
        });
    }
    out
}

/// `spans` of a line with those of `tokens` over them (sorted, in bytes).
///
/// Not all: a keyword only where the grammar sees a variable (`value` in C#),
/// a variable not over a label, and a module not over a primitive type
/// (`usize`, while rust-analyzer loads the project).
pub fn over(spans: &[Span], tokens: &[Span]) -> Vec<Span> {
    let counts = |t: &&Span| {
        let below = spans.get(spans.partition_point(|s| s.end <= t.start));
        let below = below
            .filter(|s| s.start <= t.start)
            .map(|s| s.highlight.name());
        match t.highlight.name() {
            "keyword" => below == Some("variable"),
            "variable" => below != Some("label"),
            "variable.module" => below != Some("type.builtin"),
            _ => true,
        }
    };
    let tokens: Vec<Span> = tokens.iter().filter(counts).copied().collect();
    let mut out = Vec::with_capacity(spans.len() + tokens.len());
    let mut first = 0;
    for s in spans {
        while tokens.get(first).is_some_and(|t| t.end <= s.start) {
            first += 1;
        }
        let mut start = s.start;
        for t in tokens[first..].iter().take_while(|t| t.start < s.end) {
            if start < t.start {
                out.push(Span {
                    start,
                    end: t.start,
                    ..*s
                });
            }
            start = start.max(t.end);
        }
        if start < s.end {
            out.push(Span { start, ..*s });
        }
    }
    out.extend_from_slice(&tokens);
    out.sort_by_key(|s| s.start);
    out
}

pub(crate) fn map(pull: &mut Pull<Token>, doc: DocId, changes: &[AppliedTxn]) {
    for change in changes {
        pull.update(doc, |tokens| moved(tokens, &change.txn));
    }
}

fn due(key: Key) -> Message {
    Message::Semantic(Msg::Due(key))
}

impl App {
    pub(crate) fn sync_semantic(&mut self) -> Task<Message> {
        if !self.settings.config.editor.semantic_tokens {
            self.semantic.clear();
            return Task::none();
        }
        self.pull(
            |app| &mut app.semantic,
            |caps| legend(caps).is_some(),
            Self::ask_semantic,
            due,
        )
    }

    fn ask_semantic(&mut self, key: Key) -> Task<Message> {
        if !self.semantic.is_current(key) {
            return Task::none();
        }
        let request = self.lsp.manager().and_then(|m| {
            let target = m.target(key.doc)?;
            let legend = legend(m.server_of(key.doc)?.capabilities.as_ref()?)?;
            let types = legend.token_types.iter().map(|t| t.as_str());
            let colors: Vec<_> = types.clone().map(highlight).collect();
            // Only rust-analyzer has it.
            let guesses = types.into_iter().any(|t| t == "const");
            let rope = m.versions(key.doc)?.0.text()?.clone();
            let params = SemanticTokensParams {
                text_document: TextDocumentIdentifier { uri: target.uri },
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            };
            let (id, result) = target.client.request::<SemanticTokensFullRequest>(params);
            // Not on the UI thread: a large file has 100,000 of them.
            let tokens = async move {
                let data = match result.await? {
                    Some(SemanticTokensResult::Tokens(t)) => t.data,
                    Some(SemanticTokensResult::Partial(t)) => t.data,
                    None => Vec::new(),
                };
                Ok(Arc::new(decode(
                    &data,
                    &colors,
                    guesses,
                    &rope,
                    target.encoding,
                )))
            };
            Some((id, tokens))
        });
        let Some((id, tokens)) = request else {
            return Task::none();
        };
        self.semantic.sent(key, id);
        Task::perform(tokens, move |r| Message::Semantic(Msg::Response(key, r)))
    }

    pub(crate) fn semantic_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Due(key) => return self.ask_semantic(key),
            Msg::Response(key, Ok(tokens)) => self.semantic.answered(key, tokens),
            // The next is on its way.
            Msg::Response(key, Err(_)) if !self.semantic.is_current(key) => {}
            Msg::Response(key, Err(e)) if is_outdated(&e) => return self.pull_later(key, due),
            Msg::Response(_, Err(e)) => tracing::warn!("semantic tokens: {e}"),
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use editor_core::Command;

    use super::*;
    use crate::code_action::tests::{use_fake_server, wait};
    use crate::ui_test::{TempDir, Ui};

    const A: Highlight = Highlight(1);
    const B: Highlight = Highlight(2);

    fn token(start: usize, end: usize, highlight: Highlight) -> Token {
        Token {
            start,
            end,
            highlight,
        }
    }

    #[test]
    fn numbers_become_chars() {
        let rope = Rope::from_str("😀 è uno\n\ndue tre");
        let t = |delta_line, delta_start, length, token_type| SemanticToken {
            delta_line,
            delta_start,
            length,
            token_type,
            token_modifiers_bitset: 0,
        };
        let colors = [Some(A), None, Some(B)];
        // utf-16: the emoji counts 2. One without a color, one unknown, one
        // too long.
        let data = [
            t(0, 3, 1, 0),
            t(0, 2, 3, 2),
            t(2, 0, 3, 1),
            t(0, 0, 3, 9),
            t(0, 4, 50, 0),
        ];
        let tokens = decode(&data, &colors, false, &rope, Encoding::Utf16);
        assert_eq!(tokens, [token(2, 3, A), token(4, 7, B), token(13, 16, A)]);
    }

    /// What rust-analyzer sends before it has read the project.
    #[test]
    fn a_constant_in_lower_case_is_a_variable() {
        let rope = Rope::from_str("MAX da_1 self");
        let data = [(0, 3), (4, 4), (5, 4)].map(|(delta_start, length)| SemanticToken {
            delta_line: 0,
            delta_start,
            length,
            token_type: 0,
            token_modifiers_bitset: 0,
        });
        let tokens = decode(&data, &[highlight("const")], true, &rope, Encoding::Utf8);
        let names: Vec<_> = tokens
            .iter()
            .map(|t| (t.start, t.highlight.name()))
            .collect();
        // `self` keeps the color of tree-sitter.
        assert_eq!(names, [(0, "constant"), (4, "variable")]);
    }

    #[test]
    fn edited_names_lose_their_color_and_the_others_move() {
        let rope = Rope::from_str("uno due tre");
        let tokens = [token(0, 3, A), token(4, 7, B), token(8, 11, A)];
        let edit = |edits: &[(usize, usize, &str)]| {
            let edits = edits.iter().map(|&(a, b, s)| (a, b, s.to_owned()));
            moved(&tokens, &Transaction::replace(&rope, edits))
        };
        let (uno, tre) = (token(0, 3, A), token(9, 12, A));
        // Inside, at the end, at the start.
        assert_eq!(edit(&[(5, 5, "x")]), [uno, tre]);
        assert_eq!(edit(&[(7, 7, "x")]), [uno, tre]);
        assert_eq!(edit(&[(4, 4, "x")]), [uno, tre]);
        // Beside: it is the same name.
        assert_eq!(edit(&[(7, 7, "(")]), [uno, token(4, 7, B), tre]);
        assert_eq!(edit(&[(4, 4, "(")]), [uno, token(5, 8, B), tre]);
        // Two joined, and more edits at once.
        assert_eq!(edit(&[(3, 4, "")]), [token(7, 10, A)]);
        assert_eq!(
            edit(&[(0, 0, "\n"), (5, 6, ""), (11, 11, ";")]),
            [token(1, 4, A), token(8, 11, A)]
        );
    }

    #[test]
    fn tokens_cover_the_colors_below() {
        let span = |start, end, highlight| Span {
            start,
            end,
            highlight,
        };
        // A name in a string, one across two colors, one where there is none.
        let below = [span(0, 10, A), span(12, 14, A), span(14, 16, A)];
        let above = [span(3, 5, B), span(13, 15, B), span(20, 22, B)];
        assert_eq!(
            over(&below, &above),
            [
                span(0, 3, A),
                span(3, 5, B),
                span(5, 10, A),
                span(12, 13, A),
                span(13, 15, B),
                span(15, 16, A),
                span(20, 22, B),
            ]
        );
        assert_eq!(over(&below, &[]), below);

        let named = |start, end, name| span(start, end, Highlight::resolve(name).unwrap());
        // `value` and `if` in C#, a label, `usize` in Rust.
        let below = [
            named(0, 5, "variable"),
            named(6, 8, "keyword.control"),
            named(9, 13, "label"),
            named(14, 19, "type.builtin"),
        ];
        let above = [
            named(0, 5, "keyword"),
            named(6, 8, "keyword"),
            named(9, 13, "variable"),
            named(14, 19, "variable.module"),
        ];
        assert_eq!(
            over(&below, &above),
            [above[0], below[1], below[2], below[3]]
        );
    }

    #[test]
    fn the_server_colors_the_names() {
        let dir = TempDir::new("semantic");
        let file = dir.write("a.toml", "let nome = esempio(uno);\nfine\n");
        let mut ws = editor_core::Workspace::new(&dir.0);
        ws.open(&file).unwrap();
        let mut ui = Ui::new(ws);
        let doc = ui.app.ws.active_id();
        let events = &mut use_fake_server(&mut ui);
        let function = highlight("function").unwrap();
        let tokens = |app: &App| app.semantic.of(doc).to_vec();
        wait(&mut ui, events, "token", |app| !tokens(app).is_empty());
        let keyword = highlight("keyword").unwrap();
        assert_eq!(
            tokens(&ui.app),
            [token(0, 3, keyword), token(11, 18, function)]
        );
        ui.frame();
        ui.shot("semantic");

        ui.type_text("(");
        assert_eq!(
            tokens(&ui.app),
            [token(1, 4, keyword), token(12, 19, function)]
        );
        ui.app.execute(Command::SetCursor {
            pos: 26,
            extend: false,
        });
        ui.type_text("esempio ");
        wait(&mut ui, events, "due token", |app| tokens(app).len() == 3);

        ui.app.settings.config.editor.semantic_tokens = false;
        ui.send(Message::Fs(Vec::new()));
        assert!(tokens(&ui.app).is_empty());
    }

    /// With the real rust-analyzer, on 12,000 lines.
    #[test]
    #[ignore = "vuole rust-analyzer e i sorgenti di std"]
    fn rust_analyzer_colors_names() {
        let dir = TempDir::new("semantic-rust");
        dir.write(
            "Cargo.toml",
            "[package]\nname = \"prova\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        let mut code = "use std::fmt::Write as _;\n\nconst MAX: usize = 3;\n\n\
                        enum Forma {\n    Tonda,\n    Quadra { lato: u8 },\n}\n\n\
                        fn main() {\n    let nome = \"x\";\n    let f = |n: u8| n + 1;\n    \
                        println!(\"{nome} {}\", f(MAX as u8));\n    \
                        let q = Forma::Quadra { lato: 2 };\n    \
                        assert!(matches!(q, Forma::Quadra { lato } if lato > 1));\n}\n"
            .to_owned();
        for i in 0..2000 {
            code += &format!(
                "\nfn f{i}(primo: u8) -> Vec<u8> {{\n    let a = primo + 1;\n    \
                 let b = vec![a, primo];\n    b.iter().map(|x| x + a).collect()\n}}\n"
            );
        }
        let file = dir.write("src/main.rs", &code);
        let mut ws = editor_core::Workspace::new(&dir.0);
        ws.open(&file).unwrap();
        let mut ui = Ui::new(ws);
        let doc = ui.app.ws.active_id();
        let events = &mut ui.app.lsp.take_events().unwrap();
        ui.shot("semantic-rust-prima");
        let start = std::time::Instant::now();
        // In a macro and in a string, where tree-sitter sees only tokens.
        let at = |app: &App, text: &str, skip: usize| {
            let pos = code.find(text).unwrap() + skip;
            let tokens = app.semantic.of(doc);
            let found = tokens.iter().find(|t| t.start == pos);
            found.map(|t| t.highlight.name())
        };
        wait(&mut ui, events, "token", |app| {
            at(app, "f(MAX", 2) == Some("constant") && at(app, "{nome}", 1) == Some("variable")
        });
        let n = ui.app.semantic.of(doc).len();
        eprintln!("{n} token in {:?}", start.elapsed());
        assert!(n > 20_000);
        assert_eq!(at(&ui.app, "primo + 1", 0), Some("variable.parameter"));
        assert_eq!(at(&ui.app, "Quadra { lato }", 0), Some("constructor"));
        ui.shot("semantic-rust");
        let asked = std::time::Instant::now();
        ui.type_text(" ");
        eprintln!("un tasto: {:?}", asked.elapsed());
        let before = ui.app.semantic.of(doc);
        wait(&mut ui, events, "di nuovo", |app| {
            !Arc::ptr_eq(&before, &app.semantic.of(doc))
        });
        eprintln!("dopo il tasto: {:?}", asked.elapsed());
        assert_eq!(ui.app.semantic.of(doc).len(), n);
    }
}
