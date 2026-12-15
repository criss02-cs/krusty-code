//! Font inclusi, corpi del testo, spazi e raggi.

use iced::Font;
use iced::font::{Family, Weight};

/// Inter (interface) and JetBrains Mono (code), under the OFL: the licenses
/// are next to the files.
pub const FONTS: [&[u8]; 9] = [
    include_bytes!("../../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../../assets/fonts/Inter-Italic.ttf"),
    include_bytes!("../../assets/fonts/Inter-Medium.ttf"),
    include_bytes!("../../assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("../../assets/fonts/Inter-Bold.ttf"),
    include_bytes!("../../assets/fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../../assets/fonts/JetBrainsMono-Italic.ttf"),
    include_bytes!("../../assets/fonts/JetBrainsMono-Bold.ttf"),
    include_bytes!("../../assets/fonts/JetBrainsMono-BoldItalic.ttf"),
];

pub const SANS_FAMILY: &str = "Inter";
pub const MONO_FAMILY: &str = "JetBrains Mono";

const fn family(name: &'static str, weight: Weight) -> Font {
    Font {
        family: Family::Name(name),
        weight,
        ..Font::DEFAULT
    }
}

pub const SANS: Font = family(SANS_FAMILY, Weight::Normal);
pub const MEDIUM: Font = family(SANS_FAMILY, Weight::Medium);
pub const SEMIBOLD: Font = family(SANS_FAMILY, Weight::Semibold);
pub const MONO: Font = family(MONO_FAMILY, Weight::Normal);

/// Sizes of the text: section labels, status and details, interface, titles.
pub const CAPTION: f32 = 11.0;
pub const SMALL: f32 = 12.0;
pub const TEXT: f32 = 13.0;
pub const TITLE: f32 = 14.0;

/// Every space is a multiple of this (or its half).
pub const GRID: f32 = 4.0;
/// Between the panes and around them.
pub const GAP: f32 = 2.0 * GRID;
/// Height of the rows of a list.
pub const ROW: f32 = 28.0;
pub const ICON: f32 = 16.0;

/// Corners: controls, tabs, panes and popups, omnibar, pills.
pub const RADIUS: f32 = 8.0;
pub const RADIUS_TAB: f32 = 9.0;
pub const RADIUS_PANEL: f32 = 12.0;
pub const RADIUS_OMNIBAR: f32 = 16.0;
pub const PILL: f32 = 999.0;

/// What `iced::Settings::fonts` does when the app starts.
#[cfg(test)]
pub fn load_fonts() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let mut fonts = iced::advanced::graphics::text::font_system()
            .write()
            .unwrap();
        for font in FONTS {
            fonts.load_font(font.into());
        }
    });
}
