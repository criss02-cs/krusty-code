//! Traduzione dei tasti in comandi. Unico punto in cui si decide il
//! modificatore primario (Ctrl, o Cmd su macOS).
//!
//! Le scorciatoie dei comandi del registro (`commands.rs`) sono in un
//! [`Keymap`]: i default più quelle della configurazione (`[keys]`), che
//! sostituiscono i default del comando. I comandi di ambito editor li risolve
//! il widget (solo con il focus); gli altri, e tutti gli accordi su due tasti,
//! l'app dalla subscription. I tasti di editing (frecce, Invio, Tab,
//! Backspace, testo) e Esc restano fissi.

use std::collections::BTreeMap;

use editor_config::keys::{self, Binding, Bindings, Chord, Named as KeyName};
use editor_core::{Command, Movement};
use iced::keyboard::{Key, Modifiers, key::Named, key::Physical};

use crate::commands::{COMMANDS, Cmd, Scope, by_id, info};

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

/// Cosa fare per un tasto nell'editor: un comando per il documento o un
/// comando del registro.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Edit(Command),
    Run(Cmd),
}

impl From<Command> for Action {
    fn from(command: Command) -> Self {
        Action::Edit(command)
    }
}

/// Tasti che arrivano all'app ovunque sia il focus (l'editor non li cattura).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Global {
    /// A command of the registry (its shortcut).
    Run(Cmd),
    Escape,
    Enter {
        shift: bool,
    },
    /// Ctrl+Enter (Cmd on macOS): the omnibar opens to the side.
    EnterAside,
    Tab {
        back: bool,
    },
    /// Shift+↑/↓ (the file tree).
    Extend {
        down: bool,
    },
    /// ↑/↓ without modifiers (lists of the picker and of the completion).
    Arrow {
        down: bool,
    },
    /// ←/→ without modifiers (the file tree).
    Side {
        right: bool,
    },
    /// Canc (Cmd+Backspace on macOS, as in the Finder): the file tree.
    Delete,
    /// Any other key press (it cancels a pending chord, closes the menu).
    Other,
}

/// A key press as the subscription sees it, resolved by the app.
#[derive(Debug, Clone)]
pub struct KeyPress {
    pub key: Key,
    pub physical: Physical,
    pub modifiers: Modifiers,
}

/// What a key means for the app's shortcuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolved {
    Run(Cmd),
    /// The first key of a two-key shortcut: the next one decides.
    Pending(Chord),
    /// Both: the command runs now, and the next key may complete the other.
    RunPending(Cmd, Chord),
    None,
}

/// Shortcuts → commands.
#[derive(Debug, Clone)]
pub struct Keymap {
    bindings: Vec<(Binding, Cmd)>,
}

impl Default for Keymap {
    fn default() -> Self {
        Self::new(&BTreeMap::new()).0
    }
}

impl Keymap {
    /// The defaults, with the configured shortcuts replacing a command's
    /// own; also the errors (unknown command ids).
    pub fn new(overrides: &BTreeMap<String, Bindings>) -> (Self, Vec<String>) {
        let mut errors = Vec::new();
        for id in overrides.keys() {
            if by_id(id).is_none() {
                errors.push(format!("[keys]: comando sconosciuto \"{id}\""));
            }
        }
        let mut bindings = Vec::new();
        for info in COMMANDS {
            match overrides.get(info.id) {
                Some(Bindings(list)) => bindings.extend(list.iter().map(|b| (b.clone(), info.cmd))),
                None => bindings.extend(
                    info.keys
                        .iter()
                        .filter_map(|k| Binding::parse(k).ok())
                        .map(|b| (b, info.cmd)),
                ),
            }
        }
        // A configured shortcut wins over a default one with the same keys.
        // Those of the terminal live on their own.
        let in_terminal = |cmd: Cmd| info(cmd).scope == Scope::Terminal;
        let configured: Vec<(bool, &Binding)> = overrides
            .iter()
            .filter_map(|(id, list)| Some((in_terminal(by_id(id)?.cmd), list)))
            .flat_map(|(terminal, list)| list.0.iter().map(move |b| (terminal, b)))
            .collect();
        bindings.retain(|(b, cmd)| {
            !configured.contains(&(in_terminal(*cmd), b))
                || overrides
                    .get(info(*cmd).id)
                    .is_some_and(|o| o.0.contains(b))
        });
        (Self { bindings }, errors)
    }

    /// The command bound to `chord` alone in the editor's scope.
    pub fn editor_command(&self, chord: &Chord) -> Option<Cmd> {
        self.bindings.iter().find_map(|(b, cmd)| {
            (b.0.len() == 1 && b.0[0] == *chord && info(*cmd).scope == Scope::Editor)
                .then_some(*cmd)
        })
    }

    /// The app's shortcuts: single keys of app commands and every two-key
    /// shortcut. `pending` is the first key, if one was pressed.
    pub fn resolve(&self, pending: Option<Chord>, chord: Chord) -> Resolved {
        if let Some(first) = pending {
            return self
                .bindings
                .iter()
                .find(|(b, _)| b.0.len() == 2 && b.0[0] == first && b.0[1] == chord)
                .map_or(Resolved::None, |(_, cmd)| Resolved::Run(*cmd));
        }
        let starting = || self.bindings.iter().filter(|(b, _)| b.0[0] == chord);
        let alone = starting().find(|(b, cmd)| b.0.len() == 1 && info(*cmd).scope == Scope::App);
        let longer = starting().any(|(b, _)| b.0.len() == 2);
        match (alone, longer) {
            (Some((_, cmd)), true) => Resolved::RunPending(*cmd, chord),
            (Some((_, cmd)), false) => Resolved::Run(*cmd),
            (None, true) => Resolved::Pending(chord),
            (None, false) => Resolved::None,
        }
    }

    /// `chord` starts some shortcut: it is never text or an editing key.
    pub fn is_bound(&self, chord: &Chord) -> bool {
        self.bindings
            .iter()
            .any(|(b, cmd)| b.0[0] == *chord && info(*cmd).scope != Scope::Terminal)
    }

    /// The command of `chord` while the terminal has the focus: its own
    /// ones and those the configuration lets through (`app_keys`).
    /// Everything else is for the shell.
    pub fn terminal_command(&self, chord: &Chord, app_keys: &[Cmd]) -> Option<Cmd> {
        self.bindings.iter().find_map(|(b, cmd)| {
            let ours = info(*cmd).scope == Scope::Terminal
                || app_keys.contains(cmd)
                // Cmd+Q quits from anywhere; Ctrl+Q would be the shell's.
                || (*cmd == Cmd::Quit && chord.mods.logo);
            (ours && b.0.len() == 1 && b.0[0] == *chord).then_some(*cmd)
        })
    }

    /// The first shortcut of `cmd`, for menus and the palette.
    pub fn shortcut(&self, cmd: Cmd) -> Option<&Binding> {
        self.bindings
            .iter()
            .find(|(_, c)| *c == cmd)
            .map(|(b, _)| b)
    }

    pub fn shortcut_text(&self, cmd: Cmd) -> String {
        self.shortcut(cmd)
            .map(ToString::to_string)
            .unwrap_or_default()
    }
}

/// The chord of a key press (None for modifiers alone and keys no
/// shortcut can use). Letters come from the physical key with non-Latin
/// layouts (`to_latin`). Ctrl+Alt with a character is AltGr on Windows:
/// text, never a shortcut.
pub fn chord(key: &Key, physical: Physical, m: Modifiers) -> Option<Chord> {
    let key = match key {
        Key::Named(named) => keys::Key::Named(match named {
            Named::Enter => KeyName::Enter,
            Named::Escape => KeyName::Escape,
            Named::Tab => KeyName::Tab,
            Named::Space => KeyName::Space,
            Named::Backspace => KeyName::Backspace,
            Named::Delete => KeyName::Delete,
            Named::Insert => KeyName::Insert,
            Named::Home => KeyName::Home,
            Named::End => KeyName::End,
            Named::PageUp => KeyName::PageUp,
            Named::PageDown => KeyName::PageDown,
            Named::ArrowUp => KeyName::Up,
            Named::ArrowDown => KeyName::Down,
            Named::ArrowLeft => KeyName::Left,
            Named::ArrowRight => KeyName::Right,
            other => KeyName::F(function_key(*other)?),
        }),
        Key::Character(_) => {
            if m.control() && m.alt() {
                return None;
            }
            keys::Key::Char(key.to_latin(physical)?.to_ascii_lowercase())
        }
        Key::Unidentified => return None,
    };
    Some(Chord {
        mods: keys::Modifiers {
            ctrl: m.control(),
            shift: m.shift(),
            alt: m.alt(),
            logo: m.logo(),
        },
        key,
    })
}

fn function_key(named: Named) -> Option<u8> {
    const KEYS: [Named; 24] = [
        Named::F1,
        Named::F2,
        Named::F3,
        Named::F4,
        Named::F5,
        Named::F6,
        Named::F7,
        Named::F8,
        Named::F9,
        Named::F10,
        Named::F11,
        Named::F12,
        Named::F13,
        Named::F14,
        Named::F15,
        Named::F16,
        Named::F17,
        Named::F18,
        Named::F19,
        Named::F20,
        Named::F21,
        Named::F22,
        Named::F23,
        Named::F24,
    ];
    let i = KEYS.iter().position(|k| *k == named)?;
    u8::try_from(i + 1).ok()
}

/// The fixed keys the app handles itself (no shortcut matched). None for
/// modifiers alone.
pub fn fixed(key: &Key, m: Modifiers) -> Option<Global> {
    match key {
        Key::Named(Named::Escape) => Some(Global::Escape),
        Key::Named(Named::Enter) if !primary(m) => Some(Global::Enter { shift: m.shift() }),
        Key::Named(Named::Enter) => Some(Global::EnterAside),
        Key::Named(Named::Tab) if m.is_empty() || m == Modifiers::SHIFT => {
            Some(Global::Tab { back: m.shift() })
        }
        Key::Named(arrow @ (Named::ArrowUp | Named::ArrowDown)) if m.is_empty() => {
            Some(Global::Arrow {
                down: *arrow == Named::ArrowDown,
            })
        }
        Key::Named(arrow @ (Named::ArrowUp | Named::ArrowDown)) if m == Modifiers::SHIFT => {
            Some(Global::Extend {
                down: *arrow == Named::ArrowDown,
            })
        }
        Key::Named(arrow @ (Named::ArrowLeft | Named::ArrowRight)) if m.is_empty() => {
            Some(Global::Side {
                right: *arrow == Named::ArrowRight,
            })
        }
        Key::Named(Named::Delete) if m.is_empty() => Some(Global::Delete),
        Key::Named(Named::Backspace) if cfg!(target_os = "macos") && m == Modifiers::LOGO => {
            Some(Global::Delete)
        }
        Key::Named(Named::Control | Named::Shift | Named::Alt | Named::Super) => None,
        _ => Some(Global::Other),
    }
}

/// Maps a key press in the editor to an action. `text` is the text the key
/// would produce, as reported by the platform.
pub fn map(
    keymap: &Keymap,
    key: &Key,
    physical: Physical,
    modifiers: Modifiers,
    text: Option<&str>,
) -> Option<Action> {
    if let Some(chord) = chord(key, physical, modifiers) {
        if let Some(cmd) = keymap.editor_command(&chord) {
            return Some(Action::Run(cmd));
        }
        // The app's shortcut (Alt+←, Shift+Alt+F, Ctrl+Tab...): not an
        // editing key, not text.
        if keymap.is_bound(&chord) {
            return None;
        }
    }
    edit_command(key, modifiers, text).map(Action::Edit)
}

fn edit_command(key: &Key, modifiers: Modifiers, text: Option<&str>) -> Option<Command> {
    if let Key::Named(named) = key {
        let command = match named {
            Named::Enter => Some(Command::InsertNewline),
            Named::Backspace if macos_line_jump(modifiers) => Some(Command::DeleteToLineStart),
            Named::Backspace if word_jump(modifiers) => {
                Some(Command::DeleteWord { forward: false })
            }
            Named::Delete if word_jump(modifiers) => Some(Command::DeleteWord { forward: true }),
            Named::Backspace => Some(Command::DeleteBackward),
            Named::Delete => Some(Command::DeleteForward),
            // Tab with Ctrl never inserts a tab (Ctrl+Tab switches tabs).
            Named::Tab if !modifiers.shift() && !primary(modifiers) && !modifiers.control() => {
                Some(Command::InsertTab)
            }
            // Shift+Tab: previous snippet placeholder, or less indentation.
            Named::Tab if modifiers == Modifiers::SHIFT => Some(Command::BackTab),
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

    fn keymap() -> Keymap {
        Keymap::default()
    }

    /// What the app does with a key and no pending chord.
    fn app(key: &Key, m: Modifiers) -> Resolved {
        let chord = chord(key, NO_CODE, m).expect("a chord");
        keymap().resolve(None, chord)
    }

    fn edit(key: &Key, m: Modifiers, text: Option<&str>) -> Option<Action> {
        map(&keymap(), key, NO_CODE, m, text)
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn alt_arrows_navigate_and_do_not_move() {
        let left = named(Named::ArrowLeft);
        assert_eq!(app(&left, Modifiers::ALT), Resolved::Run(Cmd::NavBack));
        assert_eq!(edit(&left, Modifiers::ALT, None), None);
        // Shift+Alt is not navigation.
        assert_eq!(
            app(&left, Modifiers::ALT | Modifiers::SHIFT),
            Resolved::None
        );
        assert!(edit(&left, NONE, None).is_some());
    }

    #[test]
    fn typing_and_shortcuts() {
        let text = |s: &str| Some(Action::Edit(Command::InsertText(s.into())));
        assert_eq!(edit(&ch("a"), NONE, Some("a")), text("a"));
        // No shortcut has it: its control character is not text.
        assert_eq!(edit(&ch("u"), Modifiers::CTRL, Some("\u{15}")), None);
        // AltGr on Windows = Ctrl+Alt: still text.
        let altgr = Modifiers::CTRL | Modifiers::ALT;
        assert_eq!(edit(&ch("["), altgr, Some("[")), text("["));
        assert_eq!(edit(&named(Named::Space), NONE, Some(" ")), text(" "));
        // AltGr+E = € on Italian layouts: text, not a shortcut.
        let e = Physical::Code(Code::KeyE);
        assert_eq!(
            map(&keymap(), &ch("€"), e, altgr, Some("€")),
            Some(Action::Edit(Command::InsertText("€".into())))
        );
    }

    #[test]
    fn named_keys() {
        let enter = edit(&named(Named::Enter), NONE, Some("\r"));
        assert_eq!(enter, Some(Action::Edit(Command::InsertNewline)));
        let tab = edit(&named(Named::Tab), NONE, Some("\t"));
        assert_eq!(tab, Some(Action::Edit(Command::InsertTab)));
        assert_eq!(
            edit(&named(Named::Tab), Modifiers::SHIFT, Some("\t")),
            Some(Action::Edit(Command::BackTab))
        );
        assert_eq!(
            edit(&named(Named::ArrowLeft), Modifiers::SHIFT, None),
            Some(Action::Edit(Command::Move {
                movement: Movement::Left,
                extend: true
            }))
        );
        assert_eq!(edit(&named(Named::Tab), Modifiers::CTRL, None), None);
        assert_eq!(edit(&named(Named::Escape), NONE, None), None);
    }

    #[test]
    fn deleting_words_and_lines() {
        let word = |forward| Some(Action::Edit(Command::DeleteWord { forward }));
        let jump = if cfg!(target_os = "macos") {
            Modifiers::ALT
        } else {
            Modifiers::CTRL
        };
        assert_eq!(edit(&named(Named::Backspace), jump, None), word(false));
        assert_eq!(edit(&named(Named::Delete), jump, None), word(true));
        let run = |c| Some(Action::Run(c));
        let primary = Modifiers::COMMAND;
        assert_eq!(edit(&ch("a"), primary, None), run(Cmd::SelectAll));
        // `/` on the American and on the Italian layout.
        assert_eq!(edit(&ch("/"), primary, None), run(Cmd::ToggleComment));
        assert_eq!(
            edit(&ch("7"), primary | Modifiers::SHIFT, None),
            run(Cmd::ToggleComment)
        );
        assert_eq!(
            edit(&named(Named::ArrowUp), Modifiers::ALT, None),
            run(Cmd::MoveLinesUp)
        );
    }

    #[test]
    fn editor_commands() {
        let primary = Modifiers::COMMAND;
        let z = Physical::Code(Code::KeyZ);
        let run = |c| Some(Action::Run(c));
        assert_eq!(map(&keymap(), &ch("z"), z, primary, None), run(Cmd::Undo));
        assert_eq!(
            map(&keymap(), &ch("Z"), z, primary | Modifiers::SHIFT, None),
            run(Cmd::Redo)
        );
        assert_eq!(edit(&ch("y"), primary, None), run(Cmd::Redo));
        // Non-Latin layout: the physical key decides.
        assert_eq!(map(&keymap(), &ch("я"), z, primary, None), run(Cmd::Undo));
        assert_eq!(edit(&ch("v"), primary, None), run(Cmd::Paste));
        assert_eq!(
            edit(&ch("d"), primary, None),
            run(Cmd::SelectNextOccurrence)
        );
        assert_eq!(
            edit(&ch("L"), primary | Modifiers::SHIFT, None),
            run(Cmd::SelectAllOccurrences)
        );
        assert_eq!(edit(&ch("l"), primary, None), None);
        assert_eq!(
            edit(&named(Named::ArrowDown), primary | Modifiers::ALT, None),
            run(Cmd::CursorBelow)
        );
        // Editor commands are not the app's.
        assert_eq!(app(&ch("z"), primary), Resolved::None);
    }

    #[test]
    fn app_commands() {
        let primary = Modifiers::COMMAND;
        assert_eq!(app(&ch("s"), primary), Resolved::Run(Cmd::FileSave));
        assert_eq!(edit(&ch("s"), primary, None), None);
        assert_eq!(app(&ch("h"), primary), Resolved::Run(Cmd::FindReplace));
        assert_eq!(app(&ch("p"), primary), Resolved::Run(Cmd::QuickOpen));
        assert_eq!(
            app(&ch("P"), primary | Modifiers::SHIFT),
            Resolved::Run(Cmd::Palette)
        );
        assert_eq!(app(&named(Named::F1), NONE), Resolved::Run(Cmd::Palette));
        assert_eq!(
            app(&named(Named::Tab), Modifiers::CTRL | Modifiers::SHIFT),
            Resolved::Run(Cmd::TabPrev)
        );
        assert_eq!(
            app(&named(Named::Space), Modifiers::CTRL),
            Resolved::Run(Cmd::Complete)
        );
        assert_eq!(edit(&named(Named::Space), Modifiers::CTRL, Some(" ")), None);
        assert_eq!(
            app(&named(Named::F12), Modifiers::SHIFT),
            Resolved::Run(Cmd::References)
        );
        assert_eq!(
            app(&named(Named::F8), NONE),
            Resolved::Run(Cmd::NextDiagnostic)
        );
        // Shift+Alt+F is never text (also on macOS).
        let shift_alt = Modifiers::SHIFT | Modifiers::ALT;
        assert_eq!(app(&ch("F"), shift_alt), Resolved::Run(Cmd::Format));
        assert_eq!(edit(&ch("F"), shift_alt, Some("F")), None);
    }

    #[test]
    fn chords() {
        let primary = Modifiers::COMMAND;
        let k = chord(&ch("k"), NO_CODE, primary).unwrap();
        let o = chord(&ch("o"), NO_CODE, primary).unwrap();
        let km = keymap();
        // Ctrl+K alone only waits for the second key.
        assert_eq!(km.resolve(None, k), Resolved::Pending(k));
        assert_eq!(km.resolve(Some(k), o), Resolved::Run(Cmd::FolderOpen));
        // Any other second key cancels.
        let x = chord(&ch("x"), NO_CODE, NONE).unwrap();
        assert_eq!(km.resolve(Some(k), x), Resolved::None);
        // Ctrl+O alone is still "open file".
        assert_eq!(km.resolve(None, o), Resolved::Run(Cmd::FileOpen));
    }

    /// Ctrl+, (Cmd+, on macOS) opens the settings, from the terminal too.
    #[test]
    fn settings_have_a_shortcut() {
        let km = keymap();
        let comma = chord(&ch(","), NO_CODE, Modifiers::COMMAND).unwrap();
        assert_eq!(km.resolve(None, comma), Resolved::Run(Cmd::Settings));
        let config = editor_config::Terminal::default();
        let app_keys: Vec<Cmd> = config
            .app_keys
            .iter()
            .filter_map(|id| crate::commands::by_id(id).map(|i| i.cmd))
            .collect();
        assert_eq!(km.terminal_command(&comma, &app_keys), Some(Cmd::Settings));
    }

    #[test]
    fn fixed_keys() {
        assert_eq!(fixed(&named(Named::Escape), NONE), Some(Global::Escape));
        assert_eq!(
            fixed(&named(Named::Enter), Modifiers::SHIFT),
            Some(Global::Enter { shift: true })
        );
        assert_eq!(
            fixed(&named(Named::ArrowDown), NONE),
            Some(Global::Arrow { down: true })
        );
        assert_eq!(
            fixed(&named(Named::ArrowDown), Modifiers::SHIFT),
            Some(Global::Extend { down: true })
        );
        assert_eq!(fixed(&named(Named::Shift), NONE), None);
        assert_eq!(fixed(&ch("a"), NONE), Some(Global::Other));
    }

    #[test]
    fn configured_shortcuts_replace_the_defaults() {
        let parse = |s: &[&str]| Bindings(s.iter().map(|k| Binding::parse(k).unwrap()).collect());
        let mut keys = BTreeMap::new();
        // Ctrl+P opens the palette; "Vai al file" loses Ctrl+P (taken).
        keys.insert("palette.open".to_owned(), parse(&["mod+p"]));
        // No shortcut for "save".
        keys.insert("file.save".to_owned(), parse(&[]));
        keys.insert("boh.mah".to_owned(), parse(&["f9"]));
        let (km, errors) = Keymap::new(&keys);
        assert_eq!(errors, ["[keys]: comando sconosciuto \"boh.mah\""]);
        let primary = Modifiers::COMMAND;
        let resolve = |key: &Key, m| km.resolve(None, chord(key, NO_CODE, m).unwrap());
        assert_eq!(resolve(&ch("p"), primary), Resolved::Run(Cmd::Palette));
        // The default Ctrl+Shift+P and F1 are gone.
        assert_eq!(resolve(&named(Named::F1), NONE), Resolved::None);
        assert_eq!(resolve(&ch("s"), primary), Resolved::None);
        assert_eq!(km.shortcut(Cmd::QuickOpen), None);
        assert_eq!(
            km.shortcut_text(Cmd::Palette),
            Binding::parse("mod+p").unwrap().to_string()
        );
        // An editor command moved to another key.
        keys.clear();
        keys.insert("edit.undo".to_owned(), parse(&["alt+z"]));
        let (km, _) = Keymap::new(&keys);
        assert_eq!(
            map(&km, &ch("z"), NO_CODE, Modifiers::ALT, Some("z")),
            Some(Action::Run(Cmd::Undo))
        );
        assert_eq!(map(&km, &ch("z"), NO_CODE, primary, None), None);
    }
}
