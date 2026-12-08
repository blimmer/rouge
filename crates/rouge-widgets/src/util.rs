use crate::icon::IconName;
use crate::tokens::{CONTROL_HEIGHT_LARGE, HAIRLINE, Hold, Pace, Radius};
use crate::typography::UiStyles;
use rouge_core::access::{Decrement, Increment};
use rouge_core::view;
use rouge_core::virtual_row_index;
use rouge_core::{
    Anchor, AnyView, Color, Cursor, Div, Editable, Fill, FocusHandle, LayoutTransition, Leader,
    Link, Prop, Rect, Role, Size, Styled, Theme, Tween, View, anchor, div, editable, input, motion,
};
use rouge_reactive::{Memo, Signal, effect, memo, on_cleanup, signal, spawn, use_context};
use rouge_theme::NoticeTone;
use std::fmt::Display;
use std::rc::Rc;

pub(crate) const SCRIM_BLUR: f32 = 8.0;

pub(crate) fn is_touch() -> bool {
    input().get_untracked().is_touch()
}

pub(crate) fn by_touch<T>(touch: T, pointer: T) -> T {
    if is_touch() { touch } else { pointer }
}

pub(crate) fn hit_box(glyph: Div) -> Div {
    if is_touch() {
        view! {
            <div flex flex_none items_center justify_center min_w=CONTROL_HEIGHT_LARGE min_h=CONTROL_HEIGHT_LARGE>
                {glyph}
            </div>
        }
    } else {
        glyph
    }
}

pub(crate) fn long_press(root: Div, action: impl Fn() + 'static) -> Div {
    let (clock, action) = (motion(0.0), Rc::new(action));
    root.on_press(move |down| {
        clock.set(0.0);
        if down {
            let (held, action) = (clock.animate_to(1.0, LONG_PRESS), action.clone());
            spawn(async move {
                if held.await {
                    action();
                }
            });
        }
    })
}

const LONG_PRESS: Hold = Hold::seconds(0.5);

pub(crate) fn tone_icon(tone: NoticeTone) -> IconName {
    match tone {
        NoticeTone::Error | NoticeTone::Warning => IconName::TriangleAlert,
        NoticeTone::Positive => IconName::CircleCheck,
        _ => IconName::Info,
    }
}

pub trait TestId {
    fn part(&self, name: impl Display) -> Option<Prop<String>>;

    fn row(&self, name: &'static str) -> Option<Prop<String>>;
}

impl TestId for Option<Prop<String>> {
    fn part(&self, name: impl Display) -> Option<Prop<String>> {
        let name = name.to_string();
        Some(self.clone()?.map(move |id| format!("{id}-{name}")))
    }

    fn row(&self, name: &'static str) -> Option<Prop<String>> {
        let (id, position) = (self.clone()?, virtual_row_index());
        let row = move || format!("{}-{name}-{}", id.get(), position.get());
        Some(Prop::Dynamic(Rc::new(row)))
    }
}

pub trait Slotted: Sized {
    fn slots(&mut self) -> &mut Vec<AnyView>;

    fn child(mut self, child: impl View) -> Self {
        self.slots().push(child.into_any());
        self
    }

    fn children<T: View>(mut self, children: impl IntoIterator<Item = T>) -> Self {
        self.slots()
            .extend(children.into_iter().map(View::into_any));
        self
    }
}

pub(crate) fn entry(
    value: Signal<String>,
    focus: FocusHandle,
    name: Name,
    fallback: Option<&str>,
) -> Editable {
    view! {
        <editable value=value w_full body color=Role::Text access_label?={field_name(name, fallback)}
             caret_color=Theme::current().get_untracked().accent track_focus=focus/>
    }
}

pub(crate) fn entry_frame(root: Div, focus: FocusHandle) -> Div {
    root.border(HAIRLINE)
        .rounded(Radius::Control)
        .bg(Role::Elevated)
        .cursor(Cursor::Text)
        .border_color(control_edge(move || focus.is_focused()))
        .on_pointer_down(move |_| focus.focus())
}

pub fn focus_ring(root: Div) -> Div {
    root.focus_visible(|style| style.border_color(Role::Accent))
}

pub(crate) fn focus_frame(root: Div) -> Div {
    let shown = signal(false);
    let edge = move || {
        if shown.get() {
            Fill::Role(Role::Accent)
        } else {
            Fill::Color(Color::TRANSPARENT)
        }
    };
    let ring = view! {
        <div absolute inset=0.0 pass_through rounded=Radius::Control border=HAIRLINE border_color=edge/>
    };
    root.on_focus(move |event| shown.set(event.visible))
        .on_blur(move |_| shown.set(false))
        .child(ring)
}

pub(crate) fn follower(
    target: impl Fn() -> Option<Anchor> + 'static,
    shape: fn(Size) -> Size,
    align: Link,
    snap: impl Fn() -> bool + 'static,
) -> Div {
    let glide = LayoutTransition::new(Pace::Move).size();
    let still = LayoutTransition::new(Tween::new(0.0)).size();
    let leader = memo(target);
    let size = memo(move || {
        let size = shape(leader.get()?.size());
        (size.width > 0.0).then_some(size)
    });
    let extent = move |read: fn(Size) -> f32| move || size.get().map_or(0.0, read);
    let layer = view! {
        <div absolute left=0.0 top=0.0 w=extent(|size| size.width) h=extent(|size| size.height)
             layout_transition={move || if snap() { still } else { glide }}
             when=(move || size.with(Option::is_none), Styled::hidden)/>
    };
    let leader = move || {
        leader
            .get()
            .map_or(Leader::Rect(Rect::ZERO), Leader::Anchor)
    };
    layer.linked(leader, align)
}

#[derive(Clone, Copy)]
pub(crate) struct Spot {
    held: Signal<Option<Anchor>>,
}

impl Spot {
    pub(crate) fn new() -> Self {
        Spot { held: signal(None) }
    }

    pub(crate) fn track(self, item: Div, on: impl Fn() -> bool + 'static) -> Div {
        let (bounds, held) = (anchor(), self.held);
        effect(move || {
            if on() {
                held.set_if_changed(Some(bounds));
            } else if held.with_untracked(|held| *held == Some(bounds)) {
                held.set(None);
            }
        });
        on_cleanup(move || {
            if held.is_alive() && held.with_untracked(|held| *held == Some(bounds)) {
                held.set(None);
            }
        });
        item.anchor(bounds)
    }

    pub(crate) fn follower(self, snap: impl Fn() -> bool + 'static) -> Div {
        let held = self.held;
        follower(move || held.get(), |size| size, COVER, snap)
    }
}

pub(crate) const COVER: Link = Link::Align { x: 0.0, y: 0.0 };

#[derive(Clone, Copy)]
pub(crate) struct Invalid(pub(crate) Memo<bool>);

pub(crate) fn control_edge(focused: impl Fn() -> bool + 'static) -> impl Fn() -> Color {
    let (theme, invalid) = (Theme::current(), use_context::<Invalid>());
    move || {
        let palette = theme.get();
        if invalid.is_some_and(|invalid| invalid.0.get()) {
            palette.destructive
        } else if focused() {
            palette.accent
        } else {
            palette.border
        }
    }
}

pub(crate) type Name = Option<Prop<String>>;

#[derive(Clone)]
pub(crate) struct FieldLabel(pub(crate) String);

pub(crate) fn field_name(name: Name, fallback: Option<&str>) -> Name {
    name.or_else(|| use_context::<FieldLabel>().map(|label| Prop::Static(label.0)))
        .or_else(|| fallback.map(|fallback| Prop::Static(fallback.to_owned())))
}

pub(crate) fn step_actions(root: Div, step: impl Fn(i8) + Copy + 'static) -> Div {
    root.on_action(move |_: &Increment| step(1))
        .on_action(move |_: &Decrement| step(-1))
}
