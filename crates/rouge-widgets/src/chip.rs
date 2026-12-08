use crate::components::ControlSize;
use crate::icon::{Icon, IconName};
use crate::tokens::{DISABLED_OPACITY, ICON_SIZE, Pace, Radius, Space, TINT_ALPHA};
use crate::typography::TITLE;
use crate::typography::UiStyles;
use crate::util::{focus_ring, hit_box};
use rouge_core::{
    BuildCx, Color, DelegateStyle, Div, IntoProp, Prop, Role, StyleDelta, Styled, Theme, View,
    component, div, scroll, show, text, view,
};
use rouge_reactive::Callback;

pub struct Chip {
    label: String,
    icon: Option<IconName>,
    glyph: Option<String>,
    count: Prop<usize>,
    size: ControlSize,
    selected: Prop<bool>,
    disabled: Prop<bool>,
    on_click: Callback,
    style: StyleDelta,
}

#[component]
pub fn chip(#[prop(into)] label: String) -> Chip {
    Chip {
        label,
        icon: None,
        glyph: None,
        count: Prop::Static(0),
        size: ControlSize::Medium,
        selected: Prop::Static(false),
        disabled: Prop::Static(false),
        on_click: Callback::default(),
        style: StyleDelta::default(),
    }
}

impl Chip {
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn glyph(mut self, glyph: impl Into<String>) -> Self {
        self.glyph = Some(glyph.into());
        self
    }

    pub fn count<T>(mut self, count: impl IntoProp<usize, T>) -> Self {
        self.count = count.into_prop();
        self
    }

    pub fn selected<T>(mut self, selected: impl IntoProp<bool, T>) -> Self {
        self.selected = selected.into_prop();
        self
    }

    pub fn disabled<T>(mut self, disabled: impl IntoProp<bool, T>) -> Self {
        self.disabled = disabled.into_prop();
        self
    }

    pub fn control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    pub fn on_click(mut self, on_click: impl Into<Callback>) -> Self {
        self.on_click = on_click.into();
        self
    }
}

impl DelegateStyle for Chip {
    fn style_target(&mut self) -> &mut (impl Styled + Default) {
        &mut self.style
    }
}

impl View for Chip {
    fn build(self, cx: &mut BuildCx<'_>) {
        let (theme, on_click, count) = (Theme::current(), self.on_click, self.count);
        let count = (!matches!(count, Prop::Static(0))).then(|| {
            let shown = count.clone();
            show(
                move || shown.get() > 0,
                move || view! { <text caption no_wrap>{count.clone().map(|n| n.to_string())}</text> },
            )
        });
        let (height, inset) = match self.size {
            ControlSize::Small => ControlSize::Small.metrics(),
            ControlSize::Medium | ControlSize::Large => ControlSize::Medium.metrics(),
        };
        let glyph = self.glyph.map(|glyph| {
            text(glyph)
                .no_wrap()
                .text_size(ICON_SIZE)
                .line_height(TITLE.line_height * TITLE.size / ICON_SIZE)
        });
        let label = (!self.label.is_empty())
            .then(|| view! { <text label no_wrap>{self.label.clone()}</text> });
        let face = view! {
            <div flex flex_none items_center gap=Space::X1 h=height px=inset rounded=Radius::Control border=1.0
                 border_color=Role::Border text_color=Role::TextSecondary>
                {self.icon.map(Icon::inherit)}
                {glyph}
                {label}
                {count}
            </div>
        }
        .touch(|style| style.h(HEIGHT_TOUCH))
        .hover(|style| style.bg(Role::SurfaceHover));
        let face = if matches!(self.selected, Prop::Static(false)) {
            face
        } else {
            face.selected(move |style| {
                style
                    .bg(move || theme.get().accent.with_alpha(TINT_ALPHA))
                    .border_color(Color::TRANSPARENT)
                    .text_color(Role::Accent)
            })
            .is_selected(self.selected)
        }
        .transition(Pace::Press);
        let root = focus_ring(hit_box(face))
            .disabled(|style| style.opacity(DISABLED_OPACITY))
            .enabled(self.disabled.map(|off| !off))
            .on_activate(move || on_click.call());
        self.style.apply(root).build(cx);
    }
}

#[component]
pub fn chip_row() -> Div {
    scroll().flex().flex_none().items_center().gap(Space::X2)
}

const HEIGHT_TOUCH: f32 = 32.0;
