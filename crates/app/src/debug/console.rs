//! La console del debug: quello che scrivono cargo, il programma e il
//! debugger, riga per riga.

use editor_dap::Output;

/// Kept at most; the oldest go.
const MAX_LINES: usize = 10_000;
/// Longer lines are cut.
const MAX_CHARS: usize = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Console,
    Stdout,
    Stderr,
    Error,
}

impl From<Output> for Source {
    fn from(output: Output) -> Self {
        match output {
            Output::Console => Self::Console,
            Output::Stdout => Self::Stdout,
            Output::Stderr => Self::Stderr,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub source: Source,
    pub text: String,
}

#[derive(Debug, Default)]
pub struct Console {
    lines: Vec<Line>,
    /// The last line has no end yet: what comes from the same source goes on.
    unfinished: bool,
}

impl Console {
    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    /// The last lines that are complete, at least those with a piece of
    /// `text`, just added.
    pub fn completed(&self, text: &str) -> impl Iterator<Item = &str> {
        let end = self.lines.len() - usize::from(self.unfinished && !self.lines.is_empty());
        let start = end.saturating_sub(text.matches('\n').count());
        self.lines[start..end].iter().map(|l| l.text.as_str())
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// A piece of output, which may end in the middle of a line.
    pub fn push(&mut self, source: Source, text: &str) {
        let text = plain(text);
        for piece in text.split_inclusive('\n') {
            let words = piece.trim_end_matches(['\n', '\r']);
            match self.lines.last_mut() {
                Some(last) if self.unfinished && last.source == source => {
                    let room = MAX_CHARS.saturating_sub(last.text.chars().count());
                    last.text.extend(words.chars().take(room));
                }
                _ => self.lines.push(Line {
                    source,
                    text: words.chars().take(MAX_CHARS).collect(),
                }),
            }
            self.unfinished = !piece.ends_with('\n');
        }
        // Not one at a time: each time all the others move.
        if self.lines.len() > MAX_LINES + MAX_LINES / 10 {
            self.lines.drain(..self.lines.len() - MAX_LINES);
        }
    }

    pub fn text(&self) -> String {
        let lines = self.lines.iter().map(|l| format!("{}\n", l.text));
        lines.collect()
    }
}

/// Without the escape sequences for colors, and with spaces for tabs.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' if chars.peek() == Some(&'[') => {
                chars.next();
                // Up to the letter that ends it.
                chars.by_ref().find(|c| ('@'..='~').contains(c));
            }
            '\t' => out.push_str("    "),
            c if c.is_control() && c != '\n' => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(console: &Console) -> Vec<(Source, &str)> {
        let lines = console.lines().iter();
        lines.map(|l| (l.source, l.text.as_str())).collect()
    }

    #[test]
    fn pieces_become_lines() {
        let mut console = Console::default();
        console.push(Source::Stdout, "uno\r\ndu");
        assert!(console.completed("uno\r\ndu").eq(["uno"]));
        console.push(Source::Stdout, "e\n\n");
        assert!(console.completed("e\n\n").eq(["due", ""]));
        console.push(Source::Stdout, "a met\u{e0}");
        console.push(Source::Stderr, "\x1b[1;31merrore\x1b[0m\tqui\n");
        assert_eq!(
            shown(&console),
            [
                (Source::Stdout, "uno"),
                (Source::Stdout, "due"),
                (Source::Stdout, ""),
                (Source::Stdout, "a metà"),
                (Source::Stderr, "errore    qui"),
            ]
        );
    }

    #[test]
    fn it_does_not_grow_for_ever() {
        let mut console = Console::default();
        console.push(Source::Stdout, &"x\n".repeat(3 * MAX_LINES));
        console.push(Source::Stdout, "ultima\n");
        assert!(console.lines().len() <= MAX_LINES + MAX_LINES / 10);
        assert_eq!(console.lines().last().unwrap().text, "ultima");
        console.push(Source::Stdout, &"y".repeat(3 * MAX_CHARS));
        assert_eq!(console.lines().last().unwrap().text.len(), MAX_CHARS);
    }
}
