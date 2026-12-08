use crate::components::{IconButton, icon_button};
use crate::icon::IconName;
use crate::nav_stack::NavBack;
use crate::split_view::PaneNav;
use crate::tokens::{CONTROL_HEIGHT_LARGE, Pace, Space};
use crate::typography::UiStyles;
use crate::util::TestId;
use rouge_core::{
    AnyView, Apply, BuildCx, DelegateStyle, Fill, IntoProp, LayoutTransition, Prop, RectFence,
    Role, ScrollHandle, SpanFence, StyleDelta, Styled, View, auto, component, div, text, view,
};
use rouge_reactive::use_context;
use std::cell::Cell;

pub struct NavBar {
    title: Prop<String>,
    large: bool,
    scroll: Option<ScrollHandle>,
    leading: Option<AnyView>,
    trailing: Vec<AnyView>,
    style: StyleDelta,
}

#[component]
pub fn nav_bar<T>(title: impl IntoProp<String, T>) -> NavBar {
    NavBar {
        title: title.into_prop(),
        large: false,
        scroll: None,
        leading: None,
        trailing: Vec::new(),
        style: StyleDelta::default(),
    }
}

impl NavBar {
    pub fn large(mut self) -> Self {
        self.large = true;
        self
    }

    pub fn scroll(mut self, scroll: ScrollHandle) -> Self {
        self.scroll = Some(scroll);
        self
    }

    pub fn leading(mut self, leading: impl View) -> Self {
        self.leading = Some(leading.into_any());
        self
    }

    pub fn trailing(mut self, trailing: impl View) -> Self {
        self.trailing.push(trailing.into_any());
        self
    }
}

impl DelegateStyle for NavBar {
    fn style_target(&mut self) -> &mut (impl Styled + Default) {
        &mut self.style
    }
}

impl View for NavBar {
    fn build(self, cx: &mut BuildCx<'_>) {
        let (title, id, large) = (self.title, self.style.test_id.clone(), self.large);
        let scrolled = self.scroll.map(|scroll| {
            let was = Cell::new(false);
            scroll.fenced_memo(move |offset| {
                let scrolled = offset.y > if was.get() { 0.0 } else { FOLD_AFTER };
                was.set(scrolled);
                let span = if scrolled {
                    SpanFence::above(0.0_f32.next_up())
                } else {
                    SpanFence::below(FOLD_AFTER)
                };
                (scrolled, RectFence::vertical(span))
            })
        });
        let scrolled = move || scrolled.is_some_and(|scrolled| scrolled.get());
        let folded = move || !large || scrolled();
        let back = use_context::<NavBack>().map(|back| {
            icon_button(IconName::ChevronLeft, "Back".to_owned())
                .color(Role::Accent)
                .on_click(back.0)
                .when_some(id.part("back"), IconButton::test_id)
                .into_any()
        });
        let back = back.or_else(|| PaneNav::button(id.part("back")));
        let inline = view! {
            <div test_id?=id.part("title") absolute left=TITLE_INSET right=TITLE_INSET top=0.0 bottom=0.0 flex
                 items_center justify_center pass_through
                 opacity={move || if folded() { 1.0 } else { 0.0 }} transition=Pace::Move>
                <text title primary truncate min_w=0.0>{title.clone()}</text>
            </div>
        };
        let headline = large.then(|| {
            view! {
                <div test_id?=id.part("large") flex flex_none items_center px=Space::X4 overflow_hidden
                     h={move || if scrolled() { 0.0 } else { LARGE_HEIGHT }}
                     opacity={move || if scrolled() { 0.0 } else { 1.0 }} transition=Pace::Move
                     layout_transition=LayoutTransition::new(Pace::Layout).size()>
                    <text display primary no_wrap>{title}</text>
                </div>
            }
        });
        let edge = move || {
            Fill::Role(if scrolled() {
                Role::BorderSubtle
            } else {
                Role::Canvas
            })
        };
        let root = view! {
            <div flex col flex_none bg=Role::Canvas border_b=1.0 border_color=edge
                 layout_transition=LayoutTransition::new(Pace::Layout).size()>
                <div relative flex flex_none items_center gap=Space::X1 h=CONTROL_HEIGHT_LARGE px=Space::X1>
                    {self.leading.or(back)}
                    {inline}
                    <div flex flex_none items_center gap=Space::X1 ml=auto()>{self.trailing}</div>
                </div>
                {headline}
            </div>
        };
        self.style.apply(root).build(cx);
    }
}

const TITLE_INSET: f32 = 88.0;
const LARGE_HEIGHT: f32 = 40.0;
const FOLD_AFTER: f32 = 24.0;
