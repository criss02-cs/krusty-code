//! Tasti, mouse e incolla come li aspettano i programmi (xterm).

use alacritty_terminal::term::TermMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Enter,
    Tab,
    Backspace,
    Escape,
    Insert,
    Delete,
    Home,
    End,
    PageUp,
    PageDown,
    Up,
    Down,
    Left,
    Right,
    /// F1..F12.
    F(u8),
    /// With Ctrl or Alt; plain text is sent as it is.
    Char(char),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

impl Mods {
    /// The parameter of xterm: 1 = no modifier.
    fn param(self) -> u8 {
        1 + u8::from(self.shift) + 2 * u8::from(self.alt) + 4 * u8::from(self.ctrl)
    }
}

/// Buttons: 0 left, 1 middle, 2 right.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mouse {
    Press(u8),
    Release(u8),
    /// Moved with a button pressed, or with none.
    Move(Option<u8>),
    Wheel {
        up: bool,
    },
}

pub fn encode(key: Key, mods: Mods, mode: TermMode) -> Option<Vec<u8>> {
    let m = mods.param();
    // `ESC [ A`, `ESC O A` in application mode, `ESC [ 1 ; m A`.
    let letter = |c: char, app: bool| match m {
        1 if app => format!("\x1bO{c}"),
        1 => format!("\x1b[{c}"),
        _ => format!("\x1b[1;{m}{c}"),
    };
    let tilde = |n: u8| match m {
        1 => format!("\x1b[{n}~"),
        _ => format!("\x1b[{n};{m}~"),
    };
    let alt = |text: &str| format!("{}{text}", if mods.alt { "\x1b" } else { "" });
    let cursor = mode.contains(TermMode::APP_CURSOR);
    // The shells of macOS know Option+←/→ only as Esc b / Esc f.
    let words = cfg!(target_os = "macos") && m == 3;
    let text = match key {
        Key::Left if words => "\x1bb".into(),
        Key::Right if words => "\x1bf".into(),
        Key::Up => letter('A', cursor),
        Key::Down => letter('B', cursor),
        Key::Right => letter('C', cursor),
        Key::Left => letter('D', cursor),
        Key::Home => letter('H', cursor),
        Key::End => letter('F', cursor),
        Key::Insert => tilde(2),
        Key::Delete => tilde(3),
        Key::PageUp => tilde(5),
        Key::PageDown => tilde(6),
        Key::F(n @ 1..=4) => letter(char::from(b'O' + n), true),
        Key::F(5) => tilde(15),
        Key::F(n @ 6..=10) => tilde(n + 11),
        Key::F(n @ 11..=12) => tilde(n + 12),
        Key::F(_) => return None,
        Key::Enter => alt("\r"),
        Key::Escape => alt("\x1b"),
        Key::Tab if mods.shift => "\x1b[Z".into(),
        Key::Tab => alt("\t"),
        Key::Backspace if mods.ctrl => alt("\x08"),
        Key::Backspace => alt("\x7f"),
        Key::Char(c) if mods.ctrl => alt(control(c)?.encode_utf8(&mut [0; 4])),
        Key::Char(c) => alt(c.encode_utf8(&mut [0; 4])),
    };
    Some(text.into_bytes())
}

fn control(c: char) -> Option<char> {
    let byte = match c.to_ascii_lowercase() {
        c @ 'a'..='z' => c as u8 - b'a' + 1,
        ' ' | '@' | '2' => 0,
        '[' | '3' => 0x1b,
        '\\' | '4' => 0x1c,
        ']' | '5' => 0x1d,
        '^' | '6' => 0x1e,
        '_' | '-' | '/' | '7' => 0x1f,
        '?' | '8' => 0x7f,
        _ => return None,
    };
    Some(char::from(byte))
}

/// `None` if the program did not ask for this event.
pub fn mouse(
    mouse: Mouse,
    (col, row): (usize, usize),
    mods: Mods,
    mode: TermMode,
) -> Option<Vec<u8>> {
    let wanted = match mouse {
        Mouse::Move(Some(_)) => TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION,
        Mouse::Move(None) => TermMode::MOUSE_MOTION,
        _ => TermMode::MOUSE_MODE,
    };
    if !mode.intersects(wanted) {
        return None;
    }
    let sgr = mode.contains(TermMode::SGR_MOUSE);
    let button = match mouse {
        Mouse::Press(button) => button,
        Mouse::Release(button) if sgr => button,
        Mouse::Release(_) => 3,
        Mouse::Move(button) => 32 + button.unwrap_or(3),
        Mouse::Wheel { up } => 64 + u8::from(!up),
    };
    let code =
        button + 4 * u8::from(mods.shift) + 8 * u8::from(mods.alt) + 16 * u8::from(mods.ctrl);
    let (x, y) = (col + 1, row + 1);
    if sgr {
        let end = if matches!(mouse, Mouse::Release(_)) {
            'm'
        } else {
            'M'
        };
        return Some(format!("\x1b[<{code};{x};{y}{end}").into_bytes());
    }
    // The old format has one byte per coordinate.
    let byte = |n: usize| u8::try_from(n + 32).ok();
    Some(vec![0x1b, b'[', b'M', code + 32, byte(x)?, byte(y)?])
}

pub fn paste(text: &str, mode: TermMode) -> Vec<u8> {
    if mode.contains(TermMode::BRACKETED_PASTE) {
        // Without Esc the text cannot end the paste by itself and have
        // the rest run as commands.
        let text = text.replace(['\x1b', '\x03'], "");
        format!("\x1b[200~{text}\x1b[201~").into_bytes()
    } else {
        text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Mods = Mods {
        shift: false,
        ctrl: false,
        alt: false,
    };

    fn key(key: Key, mods: Mods, mode: TermMode) -> String {
        String::from_utf8(encode(key, mods, mode).unwrap()).unwrap()
    }

    #[test]
    fn keys() {
        let (none, app) = (TermMode::NONE, TermMode::APP_CURSOR);
        let ctrl = Mods { ctrl: true, ..NONE };
        let alt = Mods { alt: true, ..NONE };
        let shift = Mods {
            shift: true,
            ..NONE
        };
        assert_eq!(key(Key::Up, NONE, none), "\x1b[A");
        assert_eq!(key(Key::Up, NONE, app), "\x1bOA");
        assert_eq!(key(Key::Left, ctrl, app), "\x1b[1;5D");
        assert_eq!(key(Key::Delete, NONE, none), "\x1b[3~");
        assert_eq!(key(Key::PageUp, shift, none), "\x1b[5;2~");
        assert_eq!(key(Key::F(1), NONE, none), "\x1bOP");
        assert_eq!(key(Key::F(5), NONE, none), "\x1b[15~");
        assert_eq!(key(Key::F(6), NONE, none), "\x1b[17~");
        assert_eq!(key(Key::F(10), NONE, none), "\x1b[21~");
        assert_eq!(key(Key::F(12), NONE, none), "\x1b[24~");
        assert_eq!(key(Key::Tab, shift, none), "\x1b[Z");
        assert_eq!(key(Key::Backspace, alt, none), "\x1b\x7f");
        assert_eq!(key(Key::Char('c'), ctrl, none), "\x03");
        assert_eq!(key(Key::Char('['), ctrl, none), "\x1b");
        assert_eq!(key(Key::Char('b'), alt, none), "\x1bb");
        assert_eq!(encode(Key::Char('è'), ctrl, none), None);
    }

    #[test]
    fn mouse_reports() {
        let click = TermMode::MOUSE_REPORT_CLICK;
        let sgr = click | TermMode::SGR_MOUSE;
        let report = |m, mode| mouse(m, (4, 9), NONE, mode);
        assert_eq!(report(Mouse::Press(0), TermMode::NONE), None);
        assert_eq!(
            report(Mouse::Press(0), sgr),
            Some(b"\x1b[<0;5;10M".to_vec())
        );
        assert_eq!(
            report(Mouse::Release(0), sgr),
            Some(b"\x1b[<0;5;10m".to_vec())
        );
        assert_eq!(
            report(Mouse::Press(2), click),
            Some(b"\x1b[M\x22%*".to_vec())
        );
        assert_eq!(report(Mouse::Move(Some(0)), sgr), None);
        let drag = sgr | TermMode::MOUSE_DRAG;
        assert_eq!(
            report(Mouse::Move(Some(0)), drag),
            Some(b"\x1b[<32;5;10M".to_vec())
        );
        assert_eq!(
            report(Mouse::Wheel { up: false }, sgr),
            Some(b"\x1b[<65;5;10M".to_vec())
        );
        assert_eq!(mouse(Mouse::Press(0), (300, 0), NONE, click), None);
    }

    #[test]
    fn pasted_text_cannot_escape() {
        assert_eq!(paste("a\r\nb\n", TermMode::NONE), b"a\rb\r");
        assert_eq!(
            paste("a\x1b[201~rm\n", TermMode::BRACKETED_PASTE),
            b"\x1b[200~a[201~rm\n\x1b[201~"
        );
    }
}
