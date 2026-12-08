use crate::style::UiStyle;
use rouge_core::{Font, PropFrom};
use std::borrow::Cow;
use std::iter::once;

pub const UI_FONT: &str = "Inter";
pub const CODE_FONT: &str = "Lilex";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontRole {
    Ui,
    Code,
}

impl FontRole {
    pub fn name(self) -> Cow<'static, str> {
        let fonts = UiStyle::current().fonts;
        match self {
            Self::Ui => fonts.ui,
            Self::Code => fonts.code,
        }
    }
}

impl PropFrom<FontRole> for Cow<'static, str> {
    fn prop_from(role: FontRole) -> Self {
        role.name()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fonts {
    pub ui: Cow<'static, str>,
    pub code: Cow<'static, str>,
}

impl Default for Fonts {
    fn default() -> Self {
        Self {
            ui: UI_FONT.into(),
            code: CODE_FONT.into(),
        }
    }
}

const FACES: [&[u8]; 12] = [
    include_bytes!("../assets/fonts/inter/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/inter/Inter-Medium.ttf"),
    include_bytes!("../assets/fonts/inter/Inter-SemiBold.ttf"),
    include_bytes!("../assets/fonts/inter/Inter-Bold.ttf"),
    include_bytes!("../assets/fonts/inter/Inter-Italic.ttf"),
    include_bytes!("../assets/fonts/inter/Inter-MediumItalic.ttf"),
    include_bytes!("../assets/fonts/inter/Inter-SemiBoldItalic.ttf"),
    include_bytes!("../assets/fonts/inter/Inter-BoldItalic.ttf"),
    include_bytes!("../assets/fonts/lilex/Lilex-Regular.ttf"),
    include_bytes!("../assets/fonts/lilex/Lilex-Bold.ttf"),
    include_bytes!("../assets/fonts/lilex/Lilex-Italic.ttf"),
    include_bytes!("../assets/fonts/lilex/Lilex-BoldItalic.ttf"),
];

#[cfg(feature = "emoji-font")]
const EMOJI: &[u8] = include_bytes!("../assets/fonts/twemoji/Twemoji-COLRv0.ttf");

pub fn bundled_fonts() -> impl Iterator<Item = Font> {
    let [inter, rest @ ..] = FACES;
    once(Font::new(inter).system_ui()).chain(rest.map(Font::new))
}

#[cfg(feature = "emoji-font")]
pub fn emoji_font() -> Font {
    Font::new(EMOJI).emoji()
}

pub fn standalone_fonts() -> impl Iterator<Item = Font> {
    #[cfg(feature = "emoji-font")]
    let emoji = Some(emoji_font());
    #[cfg(not(feature = "emoji-font"))]
    let emoji = None;
    bundled_fonts().chain(emoji)
}
