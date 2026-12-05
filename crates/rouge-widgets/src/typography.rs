use crate::fonts::{CODE_FONT, FontRole, UI_FONT};
use rouge_core::{Role, Styled, Typography};
use rouge_reactive::{provide_context, use_context};

pub const CAPTION: Typography = preset(UI_FONT, 11.0, 16.0, 400.0);
pub const CAPTION_STRONG: Typography = preset(UI_FONT, 11.0, 16.0, 600.0);
pub const SMALL: Typography = preset(UI_FONT, 12.0, 16.0, 400.0);
pub const LABEL: Typography = preset(UI_FONT, 12.0, 16.0, 500.0);
pub const BODY: Typography = preset(UI_FONT, 13.0, 20.0, 400.0);
pub const BODY_STRONG: Typography = preset(UI_FONT, 13.0, 20.0, 500.0);
pub const TITLE: Typography = preset(UI_FONT, 14.0, 20.0, 500.0);
pub const HEADING: Typography = preset(UI_FONT, 16.0, 24.0, 600.0);
pub const DISPLAY: Typography = preset(UI_FONT, 20.0, 28.0, 600.0);
pub const CODE: Typography = preset(CODE_FONT, 13.0, 20.0, 400.0);
pub const READING: Typography = preset(UI_FONT, 15.0, 24.0, 400.0);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TypeScale {
    pub caption: Typography,
    pub caption_strong: Typography,
    pub small: Typography,
    pub label: Typography,
    pub body: Typography,
    pub body_strong: Typography,
    pub title: Typography,
    pub heading: Typography,
    pub display: Typography,
    pub code: Typography,
    pub reading: Typography,
}

impl TypeScale {
    pub const DEFAULT: Self = Self {
        caption: CAPTION,
        caption_strong: CAPTION_STRONG,
        small: SMALL,
        label: LABEL,
        body: BODY,
        body_strong: BODY_STRONG,
        title: TITLE,
        heading: HEADING,
        display: DISPLAY,
        code: CODE,
        reading: READING,
    };

    pub fn provide(self) {
        provide_context(self);
    }

    pub fn current() -> Self {
        use_context().unwrap_or_default()
    }
}

impl Default for TypeScale {
    fn default() -> Self {
        Self::DEFAULT
    }
}

pub(crate) const fn preset(
    font: &'static str,
    size: f32,
    line_height: f32,
    weight: f32,
) -> Typography {
    Typography {
        font: Some(font),
        size,
        line_height: line_height / size,
        weight,
    }
}

pub(crate) fn apply_preset<T: Styled>(target: T, preset: Typography, role: FontRole) -> T {
    target
        .typography(Typography {
            font: None,
            ..preset
        })
        .font(role)
}

pub trait UiStyles: Styled {
    fn caption(self) -> Self {
        apply_preset(self, TypeScale::current().caption, FontRole::Ui)
    }

    fn caption_strong(self) -> Self {
        apply_preset(self, TypeScale::current().caption_strong, FontRole::Ui)
    }

    fn small(self) -> Self {
        apply_preset(self, TypeScale::current().small, FontRole::Ui)
    }

    fn label(self) -> Self {
        apply_preset(self, TypeScale::current().label, FontRole::Ui)
    }

    fn body(self) -> Self {
        apply_preset(self, TypeScale::current().body, FontRole::Ui)
    }

    fn body_strong(self) -> Self {
        apply_preset(self, TypeScale::current().body_strong, FontRole::Ui)
    }

    fn title(self) -> Self {
        apply_preset(self, TypeScale::current().title, FontRole::Ui)
    }

    fn heading(self) -> Self {
        apply_preset(self, TypeScale::current().heading, FontRole::Ui)
    }

    fn display(self) -> Self {
        apply_preset(self, TypeScale::current().display, FontRole::Ui)
    }

    fn code(self) -> Self {
        apply_preset(self, TypeScale::current().code, FontRole::Code)
    }

    fn reading(self) -> Self {
        apply_preset(self, TypeScale::current().reading, FontRole::Ui)
    }

    #[track_caller]
    fn primary(self) -> Self {
        self.text_color(Role::Text)
    }

    #[track_caller]
    fn secondary(self) -> Self {
        self.text_color(Role::TextSecondary)
    }

    #[track_caller]
    fn muted(self) -> Self {
        self.text_color(Role::TextMuted)
    }

    #[track_caller]
    fn accent(self) -> Self {
        self.text_color(Role::Accent)
    }
}

impl<T: Styled> UiStyles for T {}
