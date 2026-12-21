//! Incollare più righe nel rientro del punto in cui finiscono: si spostano
//! tutte insieme, quindi la forma del testo resta quella.

use ropey::Rope;

use super::typing::{is_blank, leading, open_tag};
use crate::editing::{Editing, closing, opening};
use crate::grapheme::{line_end, line_start};
use crate::indent::{Indent, Settings, detect};

/// Longer texts are pasted as they are.
const MAX_TEXT: usize = 1_000_000;

/// How far up a blank line looks for the line it follows.
const MAX_LINES_UP: usize = 1000;

/// Columns of the spaces and tabs `line` starts with.
fn width(line: &str, tab: usize) -> usize {
    line.chars()
        .take_while(|c| is_blank(*c))
        .fold(0, |w, c| if c == '\t' { w + tab - w % tab } else { w + 1 })
}

/// Whether what is below `line` belongs in it.
fn opens(line: &str, editing: &Editing) -> bool {
    let line = line.trim_end();
    line.ends_with(|c| closing(c).is_some() || (editing.colon_indents && c == ':'))
        || (line.ends_with('>') && {
            let rope = Rope::from_str(line);
            open_tag(&rope, rope.len_chars() - 1, editing.tags).is_some()
        })
}

fn closes(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("</") || line.starts_with(|c| opening(c).is_some())
}

/// The indentation of what is pasted in column 0 of `line`, before the text
/// it has; `None`: only the user knows.
fn at_line_start(
    rope: &Rope,
    line: usize,
    rest: &str,
    unit: &str,
    editing: &Editing,
) -> Option<String> {
    if !rest.trim().is_empty() {
        let own: String = rest.chars().take_while(|c| is_blank(*c)).collect();
        return Some(if closes(rest) { own + unit } else { own });
    }
    // Where a block ends, only the indentation says it.
    if editing.colon_indents {
        return None;
    }
    let above = (line.saturating_sub(MAX_LINES_UP)..line).rev();
    let text = above
        .map(|l| {
            rope.slice(line_start(rope, l)..line_end(rope, l))
                .to_string()
        })
        .find(|t| !t.trim().is_empty())
        .unwrap_or_default();
    let own: String = text.chars().take_while(|c| is_blank(*c)).collect();
    Some(if opens(&text, editing) {
        own + unit
    } else {
        own
    })
}

/// `text`, that replaces `from..to`, indented for that place; `None`: as it
/// is.
pub(super) fn adapt(
    rope: &Rope,
    from: usize,
    to: usize,
    text: &str,
    settings: &Settings,
    editing: &Editing,
) -> Option<String> {
    if !editing.paste_indent || text.len() > MAX_TEXT || text.trim().is_empty() {
        return None;
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let line = rope.char_to_line(from);
    let start = line_start(rope, line);
    let before = leading(rope, line, from);
    let after = rope
        .slice(to..line_end(rope, rope.char_to_line(to)))
        .to_string();
    let after_code = start + before.chars().count() < from;
    if after_code && lines.len() == 1 {
        return None;
    }
    let unit = settings.indent.unit();
    // `target`: where the lines go; `first`: what the first one lacks.
    let (target, first) = if from == start {
        // The rest of the line would follow the last one, with its own.
        if !after.trim().is_empty() && !text.ends_with('\n') {
            return None;
        }
        let target = at_line_start(rope, line, &after, &unit, editing)?;
        (target.clone(), target)
    } else if after_code {
        (leading(rope, line, line_end(rope, line)), String::new())
    } else {
        (before.clone(), String::new())
    };

    // How the text is indented: a tab is one level.
    let level = match detect(&Rope::from_str(text)) {
        Some(Indent::Spaces(n)) => Some(n as usize),
        _ => None,
    };
    let own = match settings.indent {
        Indent::Spaces(n) => n as usize,
        Indent::Tabs => settings.tab_width as usize,
    }
    .max(1);
    let level = level.unwrap_or(own).max(1);
    let tab = if text.contains('\t') { own } else { level };
    let least = |lines: &[&str]| {
        let full = lines.iter().filter(|l| !l.trim().is_empty());
        full.map(|l| width(l, tab)).min()
    };
    let whole = least(&lines).unwrap_or(0);
    let mut base = whole;
    // The first line, copied from its text on, does not say where it was: the
    // others do.
    let cut = !lines[0].trim().is_empty() && width(lines[0], tab) == 0;
    if cut && let Some(rest) = least(&lines[1..]).filter(|w| *w > 0) {
        let back = lines[1..]
            .iter()
            .any(|l| !l.trim().is_empty() && width(l, tab) == rest && closes(l));
        let ended = lines[0].trim_end().ends_with([';', ',', '}', ')']);
        let deeper = opens(lines[0], editing) || !(ended || editing.colon_indents);
        base = if deeper && !back {
            rest.saturating_sub(level)
        } else {
            rest
        };
    }
    let mut out = String::with_capacity(text.len());
    let last = lines.len() - 1;
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        if line.trim().is_empty() {
            // What follows the cursor stays where it was.
            if i == last && i > 0 && from > start && !after.trim().is_empty() {
                out.push_str(&target);
            } else {
                out.push_str(line);
            }
            continue;
        }
        out.push_str(if i == 0 { &first } else { &target });
        let columns = if i == 0 && (cut || after_code) {
            0
        } else {
            width(line, tab).saturating_sub(base)
        };
        match settings.indent {
            Indent::Spaces(_) => out.push_str(&" ".repeat(columns)),
            Indent::Tabs => {
                let level = if text.contains('\t') { tab } else { level };
                out.push_str(&"\t".repeat(columns / level));
                out.push_str(&" ".repeat(columns % level));
            }
        }
        out.push_str(line.trim_start_matches(is_blank));
    }
    (out != text).then_some(out)
}
