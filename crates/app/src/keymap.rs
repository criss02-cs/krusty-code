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

/// Maps a key press to an editor command.
pub fn map(key: &Key, modifiers: Modifiers) -> Option<Command> {
    let Key::Named(named) = key else {
        return None;
    };
    let movement = movement(*named, modifiers)?;
    Some(Command::Move {
        movement,
        extend: modifiers.shift(),
    })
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
