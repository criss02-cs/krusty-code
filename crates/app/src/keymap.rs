//! Traduzione dei tasti in comandi. Unico punto in cui si decide il
//! modificatore primario (Ctrl, o Cmd su macOS).

use editor_core::{Command, Movement};
use iced::keyboard::{Key, Modifiers, key::Named};

/// Ctrl su Windows/Linux, Cmd su macOS.
pub fn primary(m: Modifiers) -> bool {
    m.command()
}

/// Modificatore per i salti di parola: Ctrl su Windows/Linux, Alt su macOS.
fn word_jump(m: Modifiers) -> bool {
    m.jump()
}

/// Cmd da solo su macOS (Cmd+frecce = inizio/fine riga e documento).
fn macos_line_jump(m: Modifiers) -> bool {
    m.macos_command()
}

/// Maps a key press to an editor command. `text` is the text the key
/// would produce, as reported by the platform.
pub fn map(key: &Key, modifiers: Modifiers, text: Option<&str>) -> Option<Command> {
    if let Key::Named(named) = key {
        let command = match named {
            Named::Enter => Some(Command::InsertNewline),
            Named::Backspace => Some(Command::DeleteBackward),
            Named::Delete => Some(Command::DeleteForward),
            Named::Tab if !modifiers.shift() && !primary(modifiers) => Some(Command::InsertTab),
            _ => movement(*named, modifiers).map(|movement| Command::Move {
                movement,
                extend: modifiers.shift(),
            }),
        };
        if command.is_some() {
            return command;
        }
    }
    insert_text(modifiers, text)
}

fn insert_text(m: Modifiers, text: Option<&str>) -> Option<Command> {
    // Shortcuts (Ctrl+X, Cmd+X) are not text. AltGr arrives as Ctrl+Alt on
    // Windows and must still type, e.g. AltGr+è = '[' on Italian layouts.
    let is_shortcut = (m.control() && !m.alt()) || m.macos_command();
    if is_shortcut {
        return None;
    }
    let text: String = text?.chars().filter(|c| !c.is_control()).collect();
    (!text.is_empty()).then_some(Command::InsertText(text))
}

fn movement(key: Named, m: Modifiers) -> Option<Movement> {
    Some(match key {
        Named::ArrowLeft if macos_line_jump(m) => Movement::LineStart,
        Named::ArrowRight if macos_line_jump(m) => Movement::LineEnd,
        Named::ArrowUp if macos_line_jump(m) => Movement::DocStart,
        Named::ArrowDown if macos_line_jump(m) => Movement::DocEnd,
        Named::ArrowLeft if word_jump(m) => Movement::WordLeft,
        Named::ArrowRight if word_jump(m) => Movement::WordRight,
        Named::ArrowLeft => Movement::Left,
        Named::ArrowRight => Movement::Right,
        Named::ArrowUp => Movement::Up,
        Named::ArrowDown => Movement::Down,
        Named::Home if primary(m) => Movement::DocStart,
        Named::End if primary(m) => Movement::DocEnd,
        Named::Home => Movement::LineStart,
        Named::End => Movement::LineEnd,
        Named::PageUp => Movement::PageUp,
        Named::PageDown => Movement::PageDown,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(c: &str) -> Key {
        Key::Character(c.into())
    }

    #[test]
    fn typing_and_shortcuts() {
        let none = Modifiers::empty();
        assert_eq!(
            map(&ch("a"), none, Some("a")),
            Some(Command::InsertText("a".into()))
        );
        assert_eq!(map(&ch("a"), Modifiers::CTRL, Some("\u{1}")), None);
        // AltGr on Windows = Ctrl+Alt: still text.
        assert_eq!(
            map(&ch("["), Modifiers::CTRL | Modifiers::ALT, Some("[")),
            Some(Command::InsertText("[".into()))
        );
        assert_eq!(
            map(&Key::Named(Named::Space), none, Some(" ")),
            Some(Command::InsertText(" ".into()))
        );
    }

    #[test]
    fn named_keys() {
        let none = Modifiers::empty();
        let named = |n| Key::Named(n);
        assert_eq!(
            map(&named(Named::Enter), none, Some("\r")),
            Some(Command::InsertNewline)
        );
        assert_eq!(
            map(&named(Named::Tab), none, Some("\t")),
            Some(Command::InsertTab)
        );
        assert_eq!(map(&named(Named::Tab), Modifiers::SHIFT, Some("\t")), None);
        assert_eq!(
            map(&named(Named::ArrowLeft), Modifiers::SHIFT, None),
            Some(Command::Move {
                movement: Movement::Left,
                extend: true
            })
        );
    }
}
