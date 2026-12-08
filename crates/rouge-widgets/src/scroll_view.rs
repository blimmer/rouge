use crate::icon::{Icon, IconName};
use crate::material::{Material, MaterialExt};
use crate::popover::POPPED;
use crate::progress::spinner;
use crate::tokens::{
    GROUP_HEIGHT, ICON_SIZE, Pace, Radius, SCROLLBAR_MIN_THUMB_HEIGHT, SCROLLBAR_WIDTH, UNIT,
};
use rouge_core::component;
use rouge_core::view;
use rouge_core::{
    BuildCx, DelegateStyle, Div, DragPhase, Link, Mask, Point, PointerButton, PointerEvent, Role,
    ScrollExtent, ScrollHandle, Scrollable, Styled, Theme, View, div, dynamic, scroll_handle, show,
};
use rouge_reactive::{Signal, effect, memo, untrack};
use std::cell::Cell;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Fade {
    pub clear: f32,
    pub reach: f32,
}

impl Fade {
    pub const fn new(clear: f32, reach: f32) -> Self {
        Self { clear, reach }
    }
}

#[component]
pub fn edge_fade(
    #[prop(default)] top: Fade,
    #[prop(default)] bottom: Fade,
    ground: Option<Role>,
    children: impl View,
) -> Div {
    let ground = ground.unwrap_or(Role::Canvas);
    let veil = |fade: Fade, from: f32| {
        let reach = fade.clear + fade.reach;
        let ramp = Mask::linear_gradient(Point::new(0.0, from), Point::new(0.0, 1.0 - from))
            .stops(fade.clear / reach.max(f32::EPSILON), 1.0);
        let veil = div()
            .absolute()
            .left(0.0)
            .right(0.0)
            .h(reach)
            .bg(ground)
            .mask(ramp)
            .pass_through();
        (reach > 0.0).then(|| {
            if from == 0.0 {
                veil.top(0.0)
            } else {
                veil.bottom(0.0)
            }
        })
    };
    div()
        .relative()
        .flex()
        .col()
        .min_h(0.0)
        .child(children)
        .child(veil(top, 0.0))
        .child(veil(bottom, 1.0))
}

const THUMB_INSET: f32 = 2.0;
const THUMB_WIDTH: f32 = 8.0;

#[component]
pub fn vertical_scrollbar(handle: ScrollHandle) -> impl View {
    scrollbar_if_needed(handle, Axis::Vertical)
}

fn scrollbar_if_needed(handle: ScrollHandle, axis: Axis) -> impl View {
    show(
        move || {
            let extent = handle.extent();
            axis.content(extent) > axis.viewport(extent) + 0.5
        },
        move || scrollbar(handle, axis),
    )
}

pub struct ScrollView<T> {
    root: Div,
    content: T,
    handle: Option<ScrollHandle>,
    refreshing: Option<Signal<bool>>,
}

#[component]
pub fn scroll_view<T: Scrollable + Styled>(children: T) -> ScrollView<T> {
    ScrollView {
        root: div().relative(),
        content: children,
        handle: None,
        refreshing: None,
    }
}

impl<T> ScrollView<T> {
    pub fn refresh(mut self, refreshing: Signal<bool>) -> Self {
        self.refreshing = Some(refreshing);
        self
    }
}

impl<T: Scrollable + Styled> Scrollable for ScrollView<T> {
    fn scroll_handle(mut self, handle: ScrollHandle) -> Self {
        self.handle = Some(handle);
        self
    }
}

impl<T> DelegateStyle for ScrollView<T> {
    fn style_target(&mut self) -> &mut (impl Styled + Default) {
        &mut self.root
    }
}

impl<T: Scrollable + Styled> View for ScrollView<T> {
    fn build(self, cx: &mut BuildCx<'_>) {
        let handle = self.handle.unwrap_or_else(scroll_handle);
        let bars = [Axis::Vertical, Axis::Horizontal].map(|axis| scrollbar_if_needed(handle, axis));
        let refresher = self
            .refreshing
            .map(|refreshing| refresher(handle, refreshing));
        let content = self.content.size_full().scroll_handle(handle);
        self.root
            .child(content)
            .children(bars)
            .child(refresher)
            .build(cx);
    }
}

fn refresher(handle: ScrollHandle, refreshing: Signal<bool>) -> impl View {
    let pulling = handle.y_below(0.0);
    let pull = memo(move || {
        if pulling.get() {
            (-handle.offset().y).max(0.0)
        } else {
            0.0
        }
    });
    effect(move || {
        if pull.get() >= REFRESH_PULL && !refreshing.get_untracked() {
            refreshing.set(true);
        }
    });
    let badge = move || {
        let mark = view! {
            <dynamic>
                {if refreshing.get() {
                    spinner()
                        .size(ICON_SIZE)
                        .test_id("refresh-spinner")
                        .into_any()
                } else {
                    Icon::new(IconName::ArrowDown, Role::TextMuted).into_any()
                }}
            </dynamic>
        };
        let disc = view! {
            <div flex items_center justify_center size=GROUP_HEIGHT material=Material::Glass
                 rounded=Radius::Full>
                {mark}
            </div>
        };
        view! {
            <div test_id="refresh-indicator" absolute top=8.0 left=0.0 right=0.0 flex justify_center
                 pass_through
                 opacity={move || {
                     if refreshing.get() {
                         1.0
                     } else {
                         (pull.get() / REFRESH_PULL).min(1.0)
                     }
                 }}>
                {disc}
            </div>
        }
    };
    view! {
        <show when={move || refreshing.get() || pull.get() > 0.0} children=badge
             enter=(POPPED, Pace::Enter) exit=(POPPED, Pace::Exit)/>
    }
}

const REFRESH_PULL: f32 = 48.0;

#[derive(Clone, Copy)]
enum Axis {
    Vertical,
    Horizontal,
}

impl Axis {
    fn point(self, point: Point) -> f32 {
        match self {
            Self::Vertical => point.y,
            Self::Horizontal => point.x,
        }
    }

    fn viewport(self, extent: ScrollExtent) -> f32 {
        match self {
            Self::Vertical => extent.viewport.height,
            Self::Horizontal => extent.viewport.width,
        }
    }

    fn content(self, extent: ScrollExtent) -> f32 {
        match self {
            Self::Vertical => extent.content.height,
            Self::Horizontal => extent.content.width,
        }
    }

    fn scroll_to(self, handle: ScrollHandle, offset: f32) {
        let mut point = untrack(|| handle.offset());
        match self {
            Self::Vertical => point.y = offset,
            Self::Horizontal => point.x = offset,
        }
        handle.scroll_to(point);
    }
}

fn scrollbar(handle: ScrollHandle, axis: Axis) -> Div {
    let theme = Theme::current();
    let length = memo(move || {
        let current = handle.extent();
        let viewport = axis.viewport(current);
        let proportional = viewport * viewport / axis.content(current).max(1.0);
        ((proportional / UNIT).round() * UNIT)
            .clamp(viewport.min(SCROLLBAR_MIN_THUMB_HEIGHT), viewport)
    });
    let span = memo(move || {
        let current = handle.extent();
        (axis.viewport(current), axis.content(current))
    });
    let link = move || {
        let (viewport, content) = span.get();
        let travel = (viewport - length.get()).max(0.0);
        Link::Linear {
            factor: travel / (content - viewport).max(1.0),
            max: travel,
            horizontal: matches!(axis, Axis::Horizontal),
        }
    };
    let ratio = move || {
        let current = untrack(|| handle.extent());
        let range = (axis.content(current) - axis.viewport(current)).max(0.0);
        let travel = (axis.viewport(current) - length.get_untracked()).max(1.0);
        range / travel
    };
    let origin = Cell::new(0.0);
    let thumb = div()
        .absolute()
        .rounded(Radius::Full)
        .bg(move || theme.get().text_muted.with_alpha(0.5))
        .on_pointer_down(PointerEvent::stop_propagation)
        .on_drag(move |event| {
            if event.phase == DragPhase::Start {
                origin.set(axis.point(untrack(|| handle.offset())));
            }
            axis.scroll_to(
                handle,
                origin.get() + axis.point(event.translation) * ratio(),
            );
        })
        .linked(handle, link);
    let (track, thumb) = match axis {
        Axis::Vertical => (
            div()
                .test_id("scroll-track-vertical")
                .top(0.0)
                .bottom(0.0)
                .right(0.0)
                .w(SCROLLBAR_WIDTH),
            thumb
                .test_id("scroll-thumb-vertical")
                .top(0.0)
                .right(THUMB_INSET)
                .w(THUMB_WIDTH)
                .h(move || length.get()),
        ),
        Axis::Horizontal => (
            div()
                .test_id("scroll-track-horizontal")
                .left(0.0)
                .right(0.0)
                .bottom(0.0)
                .h(SCROLLBAR_WIDTH),
            thumb
                .test_id("scroll-thumb-horizontal")
                .left(0.0)
                .bottom(THUMB_INSET)
                .h(THUMB_WIDTH)
                .w(move || length.get()),
        ),
    };
    track
        .absolute()
        .preserve_focus()
        .on_pointer_down(move |event| {
            if event.button == PointerButton::Primary {
                axis.scroll_to(
                    handle,
                    (axis.point(event.local()) - length.get_untracked() / 2.0) * ratio(),
                );
                event.stop_propagation();
            }
        })
        .child(thumb)
}
