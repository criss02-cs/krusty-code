//! Traduzione dei tasti in comandi. Unico punto in cui si decide il
//! modificatore primario (Ctrl, o Cmd su macOS).

use editor_core::{Command, Movement};
use iced::keyboard::{Key, Modifiers, key::Named, key::Physical};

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
pub fn map(
    key: &Key,
    physical: Physical,
    modifiers: Modifiers,
    text: Option<&str>,
) -> Option<Command> {
    if let Some(command) = shortcut(key, physical, modifiers) {
        return Some(command);
    }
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

/// Ctrl/Cmd shortcuts. `to_latin` keeps them on the same keys with non-Latin
/// layouts (e.g. Cyrillic).
fn shortcut(key: &Key, physical: Physical, m: Modifiers) -> Option<Command> {
    if !primary(m) {
        return None;
    }
    match key.to_latin(physical)?.to_ascii_lowercase() {
        'z' if m.shift() => Some(Command::Redo),
        'z' => Some(Command::Undo),
        'y' => Some(Command::Redo),
        _ => None,
    }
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
    use iced::keyboard::key::{Code, NativeCode};

    use super::*;

    const NONE: Modifiers = Modifiers::empty();
    const NO_CODE: Physical = Physical::Unidentified(NativeCode::Unidentified);

    fn ch(c: &str) -> Key {
        Key::Character(c.into())
    }

    fn named(n: Named) -> Key {
        Key::Named(n)
    }

    #[test]
    fn typing_and_shortcuts() {
        let text = |s: &str| Some(Command::InsertText(s.into()));
        assert_eq!(map(&ch("a"), NO_CODE, NONE, Some("a")), text("a"));
        assert_eq!(map(&ch("a"), NO_CODE, Modifiers::CTRL, Some("\u{1}")), None);
        // AltGr on Windows = Ctrl+Alt: still text.
        let altgr = Modifiers::CTRL | Modifiers::ALT;
        assert_eq!(map(&ch("["), NO_CODE, altgr, Some("[")), text("["));
        assert_eq!(
            map(&named(Named::Space), NO_CODE, NONE, Some(" ")),
            text(" ")
        );
    }

    #[test]
    fn named_keys() {
        let enter = map(&named(Named::Enter), NO_CODE, NONE, Some("\r"));
        assert_eq!(enter, Some(Command::InsertNewline));
        let tab = map(&named(Named::Tab), NO_CODE, NONE, Some("\t"));
        assert_eq!(tab, Some(Command::InsertTab));
        assert_eq!(
            map(&named(Named::Tab), NO_CODE, Modifiers::SHIFT, Some("\t")),
            None
        );
        assert_eq!(
            map(&named(Named::ArrowLeft), NO_CODE, Modifiers::SHIFT, None),
            Some(Command::Move {
                movement: Movement::Left,
                extend: true
            })
        );
    }

    #[test]
    fn undo_redo() {
        let primary = Modifiers::COMMAND;
        let z = Physical::Code(Code::KeyZ);
        assert_eq!(map(&ch("z"), z, primary, None), Some(Command::Undo));
        assert_eq!(
            map(&ch("Z"), z, primary | Modifiers::SHIFT, None),
            Some(Command::Redo)
        );
        assert_eq!(map(&ch("y"), NO_CODE, primary, None), Some(Command::Redo));
        // Non-Latin layout: the physical key decides.
        assert_eq!(map(&ch("я"), z, primary, None), Some(Command::Undo));
    }
}
