use crate::tokens::{BADGE_HEIGHT, COUNT_HEIGHT, Radius, Space, TINT_ALPHA, UNREAD_DOT_SIZE};
use crate::typography::UiStyles;
use crate::util::chrome;
use rouge_core::access;
use rouge_core::{
    BuildCx, DelegateStyle, Div, IntoProp, Prop, Role, StyleDelta, Styled, Theme, View, component,
    div, text, view,
};
use rouge_theme::NoticeTone;
use std::rc::Rc;

#[component]
pub fn badge(#[prop(into)] children: String, tone: NoticeTone) -> Div {
    let theme = Theme::current();
    let ink = move || Theme::notice_style(tone).foreground;
    view! {
        <div flex flex_none items_center gap=Space::X1 h=BADGE_HEIGHT px=Space::X2 rounded=Radius::Full
             text_color=ink bg={move || theme.resolve(ink()).with_alpha(TINT_ALPHA)}>
            <div flex_none size=Space::X1 rounded=Radius::Full bg=ink/>
            <text caption_strong no_wrap>{children}</text>
        </div>
    }
}

#[component]
pub fn unread_dot() -> Div {
    view! {
        <div flex_none size=UNREAD_DOT_SIZE rounded=Radius::Full bg=Role::Accent
             role=access::Role::Image access_label="Unread"/>
    }
}

pub struct CountBadge {
    count: Prop<usize>,
    quiet: bool,
    test_id: Option<String>,
    style: StyleDelta,
}

#[component]
pub fn count_badge<T>(count: impl IntoProp<usize, T>) -> CountBadge {
    CountBadge {
        count: count.into_prop(),
        quiet: false,
        test_id: None,
        style: StyleDelta::default(),
    }
}

impl CountBadge {
    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }
}

chrome!(CountBadge);

impl View for CountBadge {
    fn build(self, cx: &mut BuildCx<'_>) {
        let count = Rc::new(self.count);
        let empty = count.clone();
        let (fill, ink) = if self.quiet {
            (Role::SurfaceSelected, Role::TextSecondary)
        } else {
            (Role::Accent, Role::AccentForeground)
        };
        let root = view! {
            <div flex flex_none items_center justify_center min_w=COUNT_HEIGHT h=COUNT_HEIGHT px=Space::X1
                 rounded=Radius::Full bg=fill text_color=ink test_id?=self.test_id
                 when=(move || empty.get() == 0, Styled::invisible)>
                <text caption_strong no_wrap>{move || count_label(count.get())}</text>
            </div>
        };
        self.style.apply(root).build(cx);
    }
}

fn count_label(count: usize) -> String {
    if count > MAX_COUNT {
        format!("{MAX_COUNT}+")
    } else {
        count.to_string()
    }
}

const MAX_COUNT: usize = 99;
