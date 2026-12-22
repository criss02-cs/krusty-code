//! Le icone: SVG di Lucide (licenza ISC in `assets/icons`), colorate dal
//! tema. Mai un carattere o un'emoji al posto di un'icona.

use std::sync::LazyLock;

use iced::widget::image::{self, Image};
use iced::widget::svg::{self, Handle, Svg};
use iced::{Color, Length};

macro_rules! icons {
    ($($name:ident => $file:literal),* $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Icon { $($name),* }

        static HANDLES: LazyLock<Vec<Handle>> = LazyLock::new(|| vec![
            $(Handle::from_memory(
                include_bytes!(concat!("../../assets/icons/", $file, ".svg")).as_slice(),
            )),*
        ]);
    };
}

icons! {
    Logo => "logo",
    Search => "search",
    ChevronDown => "chevron-down",
    ChevronRight => "chevron-right",
    Close => "x",
    Plus => "plus",
    Minimize => "minus",
    Maximize => "square",
    Restore => "copy",
    Branch => "git-branch",
    PanelLeft => "panel-left",
    Split => "columns-2",
    PanelBottom => "panel-bottom",
    More => "ellipsis",
    Enter => "corner-down-left",
    ArrowUp => "arrow-up",
    ArrowDown => "arrow-down",
    Error => "circle-x",
    Warning => "warning",
    Info => "info",
    Checked => "square-check",
    Case => "case-sensitive",
    Word => "whole-word",
    Regex => "regex",
    Reset => "rotate-ccw",
    Code => "code",
    Eye => "eye",
    Archive => "archive",
    Refresh => "refresh-cw",
    Lightbulb => "lightbulb",
    Play => "play",
    Pause => "pause",
    StepOver => "redo-dot",
    StepInto => "arrow-down-to-dot",
    StepOut => "arrow-up-from-dot",
}

impl Icon {
    pub fn handle(self) -> Handle {
        HANDLES[self as usize].clone()
    }
}

pub fn icon<'a>(icon: Icon, size: f32, color: Color) -> Svg<'a> {
    Svg::new(icon.handle())
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .style(move |_, _| svg::Style { color: Some(color) })
}

/// The application's mark (the crab of its icon), in full colour: an image,
/// not an icon of the theme. 64 px, drawn smaller (24 in the title bar).
static MARK: LazyLock<image::Handle> =
    LazyLock::new(|| image::Handle::from_bytes(include_bytes!("../../assets/logo.png").as_slice()));

pub fn mark(size: f32) -> Image<image::Handle> {
    Image::new(MARK.clone())
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .filter_method(image::FilterMethod::Linear)
}
