//! La codifica di un file. In memoria il testo è sempre Unicode; quella del
//! file si riconosce in apertura e si riscrive uguale al salvataggio.
//!
//! Un file che non è UTF-8 né UTF-16 (con il BOM) si legge come Windows-1252,
//! che contiene Latin-1 e dà un carattere a ogni byte: anche se la codifica
//! vera è un'altra, salvare riscrive gli stessi byte. Un contenuto che non
//! sembra testo è un errore: aprirlo non serve e modificarlo lo rovina.

use std::io::{self, Write};
use std::path::Path;

use encoding_rs::WINDOWS_1252;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Encoding {
    /// A BOM, if there is one, is part of the text.
    #[default]
    Utf8,
    /// With its BOM, like the next.
    Utf16Le,
    Utf16Be,
    Windows1252,
}

const LE_BOM: [u8; 2] = [0xff, 0xfe];
const BE_BOM: [u8; 2] = [0xfe, 0xff];

impl Encoding {
    const ALL: [Self; 4] = [Self::Utf8, Self::Utf16Le, Self::Utf16Be, Self::Windows1252];

    pub fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
            Self::Windows1252 => "Windows-1252",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.label() == label)
    }

    /// The text of a file with these bytes, and its encoding.
    pub fn decode(bytes: Vec<u8>) -> io::Result<(String, Self)> {
        let bytes = match String::from_utf8(bytes) {
            Ok(text) => return Ok((text, Self::Utf8)),
            Err(e) => e.into_bytes(),
        };
        // No BOM of UTF-16 is valid UTF-8.
        for (bom, encoding, unit) in [
            (
                LE_BOM,
                Self::Utf16Le,
                u16::from_le_bytes as fn([u8; 2]) -> u16,
            ),
            (BE_BOM, Self::Utf16Be, u16::from_be_bytes),
        ] {
            if let Some(rest) = bytes.strip_prefix(&bom) {
                let (units, odd) = rest.as_chunks::<2>();
                let units = units.iter().map(|&pair| unit(pair));
                let text: Result<String, _> = char::decode_utf16(units).collect();
                return match text {
                    Ok(text) if odd.is_empty() && !text.contains('\0') => Ok((text, encoding)),
                    _ => Err(not_text()),
                };
            }
        }
        if bytes.iter().any(|&b| is_binary(b)) {
            return Err(not_text());
        }
        let (text, _) = WINDOWS_1252.decode_without_bom_handling(&bytes);
        Ok((text.into_owned(), Self::Windows1252))
    }

    /// What the file starts with, before the text.
    pub(crate) fn bom(self) -> &'static [u8] {
        match self {
            Self::Utf16Le => &LE_BOM,
            Self::Utf16Be => &BE_BOM,
            Self::Utf8 | Self::Windows1252 => &[],
        }
    }

    /// The first character of `text` that this encoding does not have.
    pub(crate) fn missing(self, text: &str) -> Option<char> {
        if self != Self::Windows1252 || text.is_ascii() || !WINDOWS_1252.encode(text).2 {
            return None;
        }
        let mut buf = [0; 4];
        text.chars()
            .find(|c| WINDOWS_1252.encode(c.encode_utf8(&mut buf)).2)
    }

    /// Writes a piece of text: all of its characters must be there (see
    /// [`Self::missing`]).
    pub(crate) fn write(self, text: &str, writer: &mut dyn Write) -> io::Result<()> {
        let bytes: Vec<u8> = match self {
            Self::Utf8 => return writer.write_all(text.as_bytes()),
            Self::Windows1252 => return writer.write_all(&WINDOWS_1252.encode(text).0),
            Self::Utf16Le => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
            Self::Utf16Be => text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
        };
        writer.write_all(&bytes)
    }
}

/// The text of the file at `path`, whatever its encoding.
pub fn read(path: &Path) -> io::Result<(String, Encoding)> {
    Encoding::decode(std::fs::read(path)?)
}

/// Control characters that no text has (tabs, line ends, form feeds and
/// the escapes of terminals are fine).
fn is_binary(b: u8) -> bool {
    b == 0x7f || (b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r' | 0x08 | 0x0c | 0x1b))
}

fn not_text() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "non è un file di testo, o la sua codifica non è riconosciuta",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(text: &str, encoding: Encoding) -> Vec<u8> {
        let mut out = encoding.bom().to_vec();
        encoding.write(text, &mut out).unwrap();
        out
    }

    #[test]
    fn every_encoding_comes_back_the_same() {
        for encoding in Encoding::ALL {
            let text = "perché, 5 €\r\nfine";
            let bytes = encode(text, encoding);
            let found = Encoding::decode(bytes).unwrap();
            assert_eq!(found, (text.to_owned(), encoding));
            assert_eq!(Encoding::from_label(encoding.label()), Some(encoding));
        }
        let (text, encoding) = Encoding::decode(b"\xff\xfe\x3d\xd8\x00\xde".to_vec()).unwrap();
        assert_eq!((text.as_str(), encoding), ("😀", Encoding::Utf16Le));
        assert_eq!(encode("a", Encoding::Utf16Be), b"\xfe\xff\x00a");
    }

    #[test]
    fn every_byte_of_windows_1252_survives() {
        let bytes: Vec<u8> = (0x20..=0xff).filter(|&b| !is_binary(b)).collect();
        let (text, encoding) = Encoding::decode(bytes.clone()).unwrap();
        assert_eq!(encoding, Encoding::Windows1252);
        assert_eq!(text.chars().count(), bytes.len());
        assert_eq!(encoding.missing(&text), None);
        assert_eq!(encode(&text, encoding), bytes);
        assert_eq!(encoding.missing("è già 😀 ☃"), Some('😀'));
        assert_eq!(Encoding::Utf16Le.missing("😀"), None);
    }

    #[test]
    fn what_is_not_text_is_refused() {
        for bytes in [
            &b"\x89PNG\r\n\x1a\n\0\0"[..],
            b"\xe8\x01",
            // Half a unit, half a pair.
            b"\xff\xfea",
            b"\xff\xfe\x3d\xd8",
            // UTF-32.
            b"\xff\xfe\0\0a\0\0\0",
        ] {
            let e = Encoding::decode(bytes.to_vec()).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidData, "{bytes:?}");
        }
    }
}
