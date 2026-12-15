//! Le icone: SVG di Lucide (licenza ISC in `assets/icons`), colorate dal
//! tema. Mai un carattere o un'emoji al posto di un'icona.

use std::sync::LazyLock;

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
    ChevronUp => "chevron-up",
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
    ArrowLeft => "arrow-left",
    ArrowRight => "arrow-right",
    Error => "circle-x",
    Warning => "warning",
    Case => "case-sensitive",
    Word => "whole-word",
    Regex => "regex",
    Undo => "undo-2",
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
