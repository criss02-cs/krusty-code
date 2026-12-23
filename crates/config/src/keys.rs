//! Combinazioni di tasti scritte nella configurazione: `"ctrl+shift+p"`,
//! accordi separati da spazio (`"ctrl+k ctrl+o"`). Nessuna dipendenza di UI:
//! l'app confronta queste strutture con i tasti di iced.

use std::fmt;

use serde::{Deserialize, Deserializer};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// Cmd on macOS, the Windows key elsewhere.
    pub logo: bool,
}

impl Modifiers {
    pub const NONE: Self = Self {
        ctrl: false,
        shift: false,
        alt: false,
        logo: false,
    };

    /// Ctrl, or Cmd on macOS (`mod` in the configuration).
    pub fn primary() -> Self {
        if cfg!(target_os = "macos") {
            Self {
                logo: true,
                ..Self::NONE
            }
        } else {
            Self {
                ctrl: true,
                ..Self::NONE
            }
        }
    }

    pub fn is_empty(self) -> bool {
        self == Self::NONE
    }
}

/// Keys with a name; letters, digits and symbols are [`Key::Char`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Named {
    Enter,
    Escape,
    Tab,
    Space,
    Backspace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Up,
    Down,
    Left,
    Right,
    F(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    /// Lowercase (`shift` is a modifier: `ctrl+shift+p`, not `ctrl+P`).
    Char(char),
    Named(Named),
}

/// One key press with its modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Chord {
    pub mods: Modifiers,
    pub key: Key,
}

/// One or two chords (`ctrl+k ctrl+o`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Binding(pub Vec<Chord>);

/// Why a combination does not parse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError(pub String);

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ParseError {}

impl Binding {
    pub fn parse(text: &str) -> Result<Self, ParseError> {
        let chords = text
            .split_whitespace()
            .map(|chord| Chord::parse(chord).map_err(|e| ParseError(format!("\"{text}\": {e}"))))
            .collect::<Result<Vec<_>, _>>()?;
        match chords.len() {
            0 => Err(ParseError(t!("empty shortcut").to_owned())),
            1 | 2 => Ok(Self(chords)),
            _ => Err(ParseError(tf!(
                "\"{text}\": at most two keys in a row",
                text
            ))),
        }
    }
}

impl Chord {
    pub fn parse(text: &str) -> Result<Self, ParseError> {
        let lower = text.to_lowercase();
        // `ctrl++`: the key is the plus sign.
        let (mods_part, key_part) = match lower.strip_suffix("++") {
            Some(rest) => (rest, "+"),
            None if lower == "+" => ("", "+"),
            None => match lower.rsplit_once('+') {
                Some((mods, key)) => (mods, key),
                None => ("", lower.as_str()),
            },
        };
        let mut mods = Modifiers::NONE;
        for m in mods_part.split('+').filter(|m| !m.is_empty()) {
            match m {
                "ctrl" | "control" => mods.ctrl = true,
                "shift" => mods.shift = true,
                "alt" | "option" => mods.alt = true,
                "cmd" | "command" | "super" | "win" | "meta" => mods.logo = true,
                "mod" | "primary" => {
                    let p = Modifiers::primary();
                    mods.ctrl |= p.ctrl;
                    mods.logo |= p.logo;
                }
                _ => return Err(ParseError(tf!("unknown modifier \"{m}\"", m))),
            }
        }
        if key_part.is_empty() {
            return Err(ParseError(t!("the key is missing").to_owned()));
        }
        let key = parse_key(key_part)
            .ok_or_else(|| ParseError(tf!("unknown key \"{key_part}\"", key_part)))?;
        Ok(Self { mods, key })
    }
}

fn parse_key(text: &str) -> Option<Key> {
    let named = match text {
        "enter" | "return" => Named::Enter,
        "esc" | "escape" => Named::Escape,
        "tab" => Named::Tab,
        "space" => Named::Space,
        "backspace" => Named::Backspace,
        "delete" | "del" => Named::Delete,
        "insert" | "ins" => Named::Insert,
        "home" => Named::Home,
        "end" => Named::End,
        "pageup" => Named::PageUp,
        "pagedown" => Named::PageDown,
        "up" => Named::Up,
        "down" => Named::Down,
        "left" => Named::Left,
        "right" => Named::Right,
        "plus" => return Some(Key::Char('+')),
        "minus" => return Some(Key::Char('-')),
        _ => {
            if let Some(n) = text.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
                return (1..=24).contains(&n).then_some(Key::Named(Named::F(n)));
            }
            let mut chars = text.chars();
            let c = chars.next()?;
            return (chars.next().is_none() && !c.is_whitespace()).then_some(Key::Char(c));
        }
    };
    Some(Key::Named(named))
}

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let m = self.mods;
        let mac = cfg!(target_os = "macos");
        for (on, name) in [
            (m.ctrl, "Ctrl"),
            (m.logo, if mac { "Cmd" } else { "Win" }),
            (m.alt, if mac { "Option" } else { "Alt" }),
            (m.shift, "Shift"),
        ] {
            if on {
                write!(f, "{name}+")?;
            }
        }
        match self.key {
            Key::Char(c) => write!(f, "{}", c.to_uppercase()),
            Key::Named(n) => match n {
                Named::F(n) => write!(f, "F{n}"),
                Named::PageUp => f.write_str(t!("PgUp")),
                Named::PageDown => f.write_str(t!("PgDn")),
                Named::Up => f.write_str("↑"),
                Named::Down => f.write_str("↓"),
                Named::Left => f.write_str("←"),
                Named::Right => f.write_str("→"),
                Named::Escape => f.write_str("Esc"),
                Named::Delete => f.write_str(t!("Del")),
                Named::Enter => f.write_str(t!("Enter")),
                other => write!(f, "{other:?}"),
            },
        }
    }
}

impl fmt::Display for Binding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, chord) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str(" ")?;
            }
            write!(f, "{chord}")?;
        }
        Ok(())
    }
}

/// The value of a command in `[keys]`: one combination, a list, or `""`
/// (no shortcut).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Bindings(pub Vec<Binding>);

impl<'de> Deserialize<'de> for Bindings {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            One(String),
            Many(Vec<String>),
        }
        let texts = match Raw::deserialize(d).map_err(|_| {
            serde::de::Error::custom(t!("expected a text (\"ctrl+s\") or a list of texts"))
        })? {
            Raw::One(s) if s.trim().is_empty() => Vec::new(),
            Raw::One(s) => vec![s],
            Raw::Many(v) => v,
        };
        texts
            .iter()
            .map(|t| Binding::parse(t).map_err(serde::de::Error::custom))
            .collect::<Result<_, _>>()
            .map(Self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(mods: Modifiers, key: Key) -> Chord {
        Chord { mods, key }
    }

    #[test]
    fn simple_combinations() {
        let ctrl_shift = Modifiers {
            ctrl: true,
            shift: true,
            ..Modifiers::NONE
        };
        assert_eq!(
            Binding::parse("ctrl+shift+p").unwrap(),
            Binding(vec![chord(ctrl_shift, Key::Char('p'))])
        );
        // Case and order of the modifiers do not matter.
        assert_eq!(
            Binding::parse("Shift+CTRL+P").unwrap(),
            Binding::parse("ctrl+shift+p").unwrap()
        );
        assert_eq!(
            Binding::parse("f12").unwrap(),
            Binding(vec![chord(Modifiers::NONE, Key::Named(Named::F(12)))])
        );
        assert_eq!(
            Binding::parse("alt+left").unwrap().0[0].key,
            Key::Named(Named::Left)
        );
    }

    #[test]
    fn chords_and_symbols() {
        let b = Binding::parse("ctrl+k ctrl+o").unwrap();
        assert_eq!(b.0.len(), 2);
        assert_eq!(b.0[1].key, Key::Char('o'));
        assert_eq!(Binding::parse("ctrl++").unwrap().0[0].key, Key::Char('+'));
        assert_eq!(Binding::parse("ctrl+-").unwrap().0[0].key, Key::Char('-'));
        assert_eq!(
            Binding::parse("ctrl+minus").unwrap().0[0].key,
            Key::Char('-')
        );
        assert_eq!(Binding::parse("mod+s").unwrap().0[0].mods, {
            let mut m = Modifiers::primary();
            m.shift = false;
            m
        });
    }

    #[test]
    fn errors_name_the_problem() {
        let err = |t: &str| Binding::parse(t).unwrap_err().0;
        assert!(err("ctrl+shitf+p").contains("modificatore sconosciuto \"shitf\""));
        assert!(err("ctrl+pippo").contains("tasto sconosciuto \"pippo\""));
        assert!(err("ctrl+").contains("manca il tasto"));
        assert!(err("f25").contains("tasto sconosciuto"));
        assert!(err("a b c").contains("al più due"));
        assert!(err("  ").contains("vuota"));
    }

    #[test]
    fn display_is_readable() {
        let b = Binding::parse("ctrl+shift+p").unwrap();
        assert_eq!(b.to_string(), "Ctrl+Shift+P");
        let b = Binding::parse("ctrl+k ctrl+o").unwrap();
        assert_eq!(b.to_string(), "Ctrl+K Ctrl+O");
    }
}
