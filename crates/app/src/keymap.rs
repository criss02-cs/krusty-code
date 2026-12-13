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

/// Ctrl+Alt (Cmd+Alt su macOS) + ↑/↓: aggiunge un cursore.
fn add_cursor_modifiers(m: Modifiers) -> bool {
    primary(m) && m.alt() && !m.shift()
}

/// Cosa fare per un tasto: un comando per il documento o un'azione che
/// riguarda l'app (file, appunti).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Edit(Command),
    Save,
    Copy,
    Cut,
    Paste,
}

impl From<Command> for Action {
    fn from(command: Command) -> Self {
        Action::Edit(command)
    }
}

/// Tasti gestiti dall'app, ovunque sia il focus (editor o barra di ricerca).
/// L'editor non li cattura, così arrivano alla subscription dell'app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Global {
    Find,
    FindReplace,
    Escape,
    Enter {
        shift: bool,
    },
    /// Ctrl+Tab / Ctrl+Shift+Tab.
    CycleTab {
        forward: bool,
    },
    CloseTab,
    NewFile,
    OpenFile,
    /// Ctrl+K: first key of a chord (Ctrl+K Ctrl+O opens a folder, as in
    /// VS Code; Ctrl+Shift+O stays free for "go to symbol").
    ChordK,
    /// Any other key press (it cancels a pending chord).
    Other,
    /// Ctrl+P: fuzzy file picker.
    Picker,
    /// ↑/↓ without modifiers (the picker's list, when its field has the focus).
    Arrow {
        down: bool,
    },
    /// F8 / Shift+F8: next or previous diagnostic.
    Diagnostic {
        forward: bool,
    },
    /// F12: go to the definition of the symbol at the cursor.
    Definition,
    /// Shift+F12: references to the symbol at the cursor.
    References,
    /// F2: rename the symbol at the cursor.
    Rename,
    /// Ctrl+I: second key of Ctrl+K Ctrl+I (hover at the cursor).
    Info,
    /// Back or forward in the history of positions.
    Navigate {
        back: bool,
    },
    /// Ctrl+Space: completion at the cursor.
    Complete,
    /// Ctrl+Shift+Space: signature help.
    SignatureHelp,
    /// Shift+Alt+F: format the document.
    Format,
}

/// Shift+Alt+F (also on macOS, as in VS Code): an app key, never text.
fn is_format(key: &Key, physical: Physical, m: Modifiers) -> bool {
    m == Modifiers::SHIFT | Modifiers::ALT
        && key.to_latin(physical).map(|c| c.to_ascii_lowercase()) == Some('f')
}

/// Back/forward in the history of positions: Alt+←/→, or on macOS (where
/// Alt+arrows jump words) Ctrl+- / Ctrl+Shift+-. `Some(true)` = back.
pub fn navigate(key: &Key, physical: Physical, m: Modifiers) -> Option<bool> {
    if cfg!(target_os = "macos") {
        let minus = key.to_latin(physical) == Some('-');
        return (m.control() && !m.alt() && !m.logo() && minus).then_some(!m.shift());
    }
    match key {
        Key::Named(Named::ArrowLeft) if m == Modifiers::ALT => Some(true),
        Key::Named(Named::ArrowRight) if m == Modifiers::ALT => Some(false),
        _ => None,
    }
}

pub fn global(key: &Key, physical: Physical, m: Modifiers) -> Option<Global> {
    if let Some(back) = navigate(key, physical, m) {
        return Some(Global::Navigate { back });
    }
    if is_format(key, physical, m) {
        return Some(Global::Format);
    }
    match key {
        Key::Named(Named::Escape) => Some(Global::Escape),
        Key::Named(Named::Enter) if !primary(m) => Some(Global::Enter { shift: m.shift() }),
        Key::Named(arrow @ (Named::ArrowUp | Named::ArrowDown)) if m.is_empty() => {
            Some(Global::Arrow {
                down: *arrow == Named::ArrowDown,
            })
        }
        Key::Named(Named::F8) if !primary(m) && !m.alt() => Some(Global::Diagnostic {
            forward: !m.shift(),
        }),
        Key::Named(Named::F12) if m.is_empty() => Some(Global::Definition),
        Key::Named(Named::F12) if m == Modifiers::SHIFT => Some(Global::References),
        Key::Named(Named::F2) if m.is_empty() => Some(Global::Rename),
        // Ctrl also on macOS, as in VS Code.
        Key::Named(Named::Space) if m == Modifiers::CTRL => Some(Global::Complete),
        Key::Named(Named::Space) if m == Modifiers::CTRL | Modifiers::SHIFT => {
            Some(Global::SignatureHelp)
        }
        // Ctrl+Tab on every platform (Cmd+Tab belongs to macOS).
        Key::Named(Named::Tab) if m.control() && !m.alt() => Some(Global::CycleTab {
            forward: !m.shift(),
        }),
        _ if primary(m) && !(m.control() && m.alt()) => {
            match key.to_latin(physical)?.to_ascii_lowercase() {
                'f' => Some(Global::Find),
                'h' => Some(Global::FindReplace),
                'w' => Some(Global::CloseTab),
                'n' => Some(Global::NewFile),
                'k' => Some(Global::ChordK),
                'o' => Some(Global::OpenFile),
                'p' => Some(Global::Picker),
                'i' => Some(Global::Info),
                _ => Some(Global::Other),
            }
        }
        Key::Named(Named::Control | Named::Shift | Named::Alt | Named::Super) => None,
        _ => Some(Global::Other),
    }
}

/// Maps a key press to an action. `text` is the text the key would
/// produce, as reported by the platform.
pub fn map(
    key: &Key,
    physical: Physical,
    modifiers: Modifiers,
    text: Option<&str>,
) -> Option<Action> {
    if let Some(action) = shortcut(key, physical, modifiers) {
        return Some(action);
    }
    if is_format(key, physical, modifiers) {
        return None;
    }
    edit_command(key, modifiers, text).map(Action::Edit)
}

fn edit_command(key: &Key, modifiers: Modifiers, text: Option<&str>) -> Option<Command> {
    // Alt+←/→ belong to the history of positions (an app key).
    if !cfg!(target_os = "macos")
        && modifiers == Modifiers::ALT
        && matches!(key, Key::Named(Named::ArrowLeft | Named::ArrowRight))
    {
        return None;
    }
    if let Key::Named(named) = key {
        let command = match named {
            Named::ArrowUp | Named::ArrowDown if add_cursor_modifiers(modifiers) => {
                Some(Command::AddCursorVertical {
                    down: *named == Named::ArrowDown,
                })
            }
            Named::Enter => Some(Command::InsertNewline),
            Named::Backspace => Some(Command::DeleteBackward),
            Named::Delete => Some(Command::DeleteForward),
            // Ctrl+Tab switches tabs (also on macOS, where Ctrl is not primary).
            Named::Tab if !modifiers.shift() && !primary(modifiers) && !modifiers.control() => {
                Some(Command::InsertTab)
            }
            // Shift+Tab: previous snippet placeholder (nothing outside a snippet).
            Named::Tab if modifiers == Modifiers::SHIFT => Some(Command::PrevTabStop),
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
fn shortcut(key: &Key, physical: Physical, m: Modifiers) -> Option<Action> {
    // Ctrl+Alt is AltGr on Windows: it types text, it is never a shortcut.
    if !primary(m) || (m.control() && m.alt()) {
        return None;
    }
    Some(match key.to_latin(physical)?.to_ascii_lowercase() {
        'd' => Action::Edit(Command::SelectNextOccurrence),
        'l' if m.shift() => Action::Edit(Command::SelectAllOccurrences),
        'z' if m.shift() => Action::Edit(Command::Redo),
        'z' => Action::Edit(Command::Undo),
        'y' => Action::Edit(Command::Redo),
        's' => Action::Save,
        'c' => Action::Copy,
        'x' => Action::Cut,
        'v' => Action::Paste,
        _ => return None,
    })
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

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn alt_arrows_navigate_and_do_not_move() {
        let left = named(Named::ArrowLeft);
        assert_eq!(
            global(&left, NO_CODE, Modifiers::ALT),
            Some(Global::Navigate { back: true })
        );
        assert_eq!(map(&left, NO_CODE, Modifiers::ALT, None), None);
        // Shift+Alt and Ctrl+Alt are not navigation.
        assert_ne!(
            global(&left, NO_CODE, Modifiers::ALT | Modifiers::SHIFT),
            Some(Global::Navigate { back: true })
        );
        assert!(map(&left, NO_CODE, NONE, None).is_some());
    }

    #[test]
    fn typing_and_shortcuts() {
        let text = |s: &str| Some(Action::Edit(Command::InsertText(s.into())));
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
        assert_eq!(enter, Some(Action::Edit(Command::InsertNewline)));
        let tab = map(&named(Named::Tab), NO_CODE, NONE, Some("\t"));
        assert_eq!(tab, Some(Action::Edit(Command::InsertTab)));
        assert_eq!(
            map(&named(Named::Tab), NO_CODE, Modifiers::SHIFT, Some("\t")),
            Some(Action::Edit(Command::PrevTabStop))
        );
        assert_eq!(
            map(&named(Named::ArrowLeft), NO_CODE, Modifiers::SHIFT, None),
            Some(Action::Edit(Command::Move {
                movement: Movement::Left,
                extend: true
            }))
        );
    }

    #[test]
    fn undo_redo() {
        let primary = Modifiers::COMMAND;
        let z = Physical::Code(Code::KeyZ);
        assert_eq!(
            map(&ch("z"), z, primary, None),
            Some(Action::Edit(Command::Undo))
        );
        assert_eq!(
            map(&ch("Z"), z, primary | Modifiers::SHIFT, None),
            Some(Action::Edit(Command::Redo))
        );
        assert_eq!(
            map(&ch("y"), NO_CODE, primary, None),
            Some(Action::Edit(Command::Redo))
        );
        // Non-Latin layout: the physical key decides.
        assert_eq!(
            map(&ch("я"), z, primary, None),
            Some(Action::Edit(Command::Undo))
        );
        assert_eq!(map(&ch("s"), NO_CODE, primary, None), Some(Action::Save));
        assert_eq!(map(&ch("v"), NO_CODE, primary, None), Some(Action::Paste));
    }

    #[test]
    fn multi_cursor_keys() {
        let primary = Modifiers::COMMAND;
        assert_eq!(
            map(&ch("d"), Physical::Code(Code::KeyD), primary, None),
            Some(Action::Edit(Command::SelectNextOccurrence))
        );
        assert_eq!(
            map(&ch("L"), NO_CODE, primary | Modifiers::SHIFT, None),
            Some(Action::Edit(Command::SelectAllOccurrences))
        );
        assert_eq!(map(&ch("l"), NO_CODE, primary, None), None);
        assert_eq!(
            map(
                &named(Named::ArrowDown),
                NO_CODE,
                primary | Modifiers::ALT,
                None
            ),
            Some(Action::Edit(Command::AddCursorVertical { down: true }))
        );
        // Esc and Ctrl+F are left to the app.
        assert_eq!(map(&named(Named::Escape), NO_CODE, NONE, None), None);
        assert_eq!(map(&ch("f"), NO_CODE, primary, Some("\u{6}")), None);
        assert_eq!(
            global(&named(Named::Escape), NO_CODE, NONE),
            Some(Global::Escape)
        );
        assert_eq!(
            global(&ch("h"), NO_CODE, primary),
            Some(Global::FindReplace)
        );
        assert_eq!(
            global(&named(Named::Enter), NO_CODE, Modifiers::SHIFT),
            Some(Global::Enter { shift: true })
        );
        let ctrl = Modifiers::CTRL;
        assert_eq!(map(&named(Named::Tab), NO_CODE, ctrl, None), None);
        assert_eq!(
            global(&named(Named::Tab), NO_CODE, ctrl | Modifiers::SHIFT),
            Some(Global::CycleTab { forward: false })
        );
        assert_eq!(global(&ch("w"), NO_CODE, primary), Some(Global::CloseTab));
        assert_eq!(global(&ch("n"), NO_CODE, primary), Some(Global::NewFile));
        assert_eq!(global(&ch("o"), NO_CODE, primary), Some(Global::OpenFile));
        assert_eq!(global(&ch("k"), NO_CODE, primary), Some(Global::ChordK));
        assert_eq!(global(&ch("a"), NO_CODE, NONE), Some(Global::Other));
        assert_eq!(global(&named(Named::Shift), NO_CODE, NONE), None);
        assert_eq!(global(&ch("p"), NO_CODE, primary), Some(Global::Picker));
        let space = named(Named::Space);
        assert_eq!(
            global(&space, NO_CODE, Modifiers::CTRL),
            Some(Global::Complete)
        );
        assert_eq!(map(&space, NO_CODE, Modifiers::CTRL, Some(" ")), None);
        let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;
        assert_eq!(
            global(&space, NO_CODE, ctrl_shift),
            Some(Global::SignatureHelp)
        );
        assert_eq!(map(&space, NO_CODE, ctrl_shift, Some(" ")), None);
        assert_eq!(
            global(&named(Named::F12), NO_CODE, Modifiers::SHIFT),
            Some(Global::References)
        );
        assert_eq!(
            global(&named(Named::F2), NO_CODE, NONE),
            Some(Global::Rename)
        );
        let shift_alt = Modifiers::SHIFT | Modifiers::ALT;
        assert_eq!(global(&ch("F"), NO_CODE, shift_alt), Some(Global::Format));
        assert_eq!(map(&ch("F"), NO_CODE, shift_alt, Some("F")), None);
        assert_eq!(
            global(&named(Named::ArrowDown), NO_CODE, NONE),
            Some(Global::Arrow { down: true })
        );
        assert_eq!(
            global(&named(Named::ArrowDown), NO_CODE, Modifiers::SHIFT),
            Some(Global::Other)
        );
        // AltGr+E = € on Italian layouts: text, not a shortcut.
        let altgr = Modifiers::CTRL | Modifiers::ALT;
        let e = Physical::Code(Code::KeyE);
        assert_eq!(
            map(&ch("€"), e, altgr, Some("€")),
            Some(Action::Edit(Command::InsertText("€".into())))
        );
    }
}
