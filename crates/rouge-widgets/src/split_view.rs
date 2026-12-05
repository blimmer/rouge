use crate::components::{IconButton, icon_button};
use crate::icon::IconName;
use crate::popover::{FADED, dismiss_layer};
use crate::resizable_panel::{Side, Sizing};
use crate::snap::PROJECTION;
use crate::tokens::Pace;
use crate::util::{TestId, chrome};
use rouge_core::{
    AnyView, Apply, BoxShadow, BuildCx, COMPACT_WIDTH, DelegateStyle, Div, DragAxis, DragPhase,
    Key, LayoutTransition, Motion, Rect, Role, Size, StyleDelta, Styled, Timing, Tween, View,
    component, container_size, div, motion, on_back, show, switch, view,
};
use rouge_reactive::{
    Callback, Memo, ReadSignal, Signal, effect, memo, signal, spawn, use_context,
};
use std::cell::Cell;

const MIN_PRIMARY: f32 = 360.0;
const PEEK: f32 = 56.0;
const EDGE: f32 = 32.0;

type PaneContent = Box<dyn FnOnce(ReadSignal<bool>) -> AnyView>;

pub struct Pane {
    content: PaneContent,
    width: Signal<f32>,
    min: f32,
    max: f32,
    open: Option<Signal<bool>>,
    presented: Option<Signal<bool>>,
    home: bool,
    test_id: Option<String>,
}

#[component]
pub fn pane<T: View>(width: Signal<f32>, children: impl FnOnce() -> T + 'static) -> Pane {
    Pane::new(width, Box::new(move |_| children().into_any()))
}

#[component]
pub fn pane_for<T, U>(
    width: Signal<f32>,
    shown: Signal<Option<T>>,
    children: impl Fn(T) -> U + 'static,
) -> Pane
where
    T: Clone + PartialEq + 'static,
    U: View,
{
    let open = signal(shown.with_untracked(Option::is_some));
    effect(move || {
        open.set_if_changed(shown.with(Option::is_some));
    });
    effect(move || {
        if !open.get() {
            shown.set_if_changed(None);
        }
    });
    let content = move |away: ReadSignal<bool>| {
        let kept = signal(shown.get_untracked());
        effect(move || {
            match shown.get() {
                Some(value) => kept.set_if_changed(Some(value)),
                None if away.get() => kept.set_if_changed(None),
                None => false,
            };
        });
        switch(move || kept.get(), move |kept| kept.map(&children))
            .enter(FADED, Pace::Enter)
            .exit(FADED, Pace::Exit)
            .into_any()
    };
    Pane::new(width, Box::new(content)).open(open)
}

impl Pane {
    fn new(width: Signal<f32>, content: PaneContent) -> Self {
        Pane {
            content,
            width,
            min: 0.0,
            max: f32::MAX,
            open: None,
            presented: None,
            home: false,
            test_id: None,
        }
    }

    pub fn min_size(mut self, size: f32) -> Self {
        self.min = size;
        self
    }

    pub fn max_size(mut self, size: f32) -> Self {
        self.max = size;
        self
    }

    pub fn open(mut self, open: Signal<bool>) -> Self {
        self.open = Some(open);
        self
    }

    pub fn presented(mut self, presented: Signal<bool>) -> Self {
        self.presented = Some(presented);
        self
    }

    pub fn home(mut self) -> Self {
        self.home = true;
        self
    }

    pub fn test_id(mut self, id: impl Into<String>) -> Self {
        self.test_id = Some(id.into());
        self
    }
}

#[derive(Clone, Copy)]
struct Placement(Memo<PanePlace>);

pub fn pane_place() -> Option<Memo<PanePlace>> {
    use_context::<Placement>().map(|placement| placement.0)
}

pub fn pane_nav(test_id: Option<String>) -> Option<AnyView> {
    PaneNav::button(test_id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanePlace {
    Beside,
    Drawer,
    Page,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NavTo {
    Back,
    ShowSidebar,
    HideSidebar,
}

#[derive(Clone, Copy)]
pub(crate) struct PaneNav {
    to: Memo<Option<NavTo>>,
    action: Callback,
}

impl PaneNav {
    pub(crate) fn button(test_id: Option<String>) -> Option<AnyView> {
        let nav = use_context::<PaneNav>()?;
        let button = move |to: NavTo| {
            let (icon, name) = match to {
                NavTo::Back => (IconName::ChevronLeft, "Back"),
                NavTo::ShowSidebar => (IconName::PanelLeft, "Show sidebar"),
                NavTo::HideSidebar => (IconName::PanelLeft, "Hide sidebar"),
            };
            icon_button(icon, name.to_owned())
                .color(Role::Accent)
                .on_click(nav.action)
                .when_some(test_id.clone(), IconButton::test_id)
        };
        Some(switch(move || nav.to.get(), move |to| to.map(&button)).into_any())
    }
}

pub struct SplitView {
    primary: Box<dyn FnOnce() -> AnyView>,
    min_primary: f32,
    stack_below: f32,
    leading: Option<Pane>,
    trailing: Option<Pane>,
    test_id: Option<String>,
    style: StyleDelta,
}

#[component]
pub fn split_view<T: View>(children: impl FnOnce() -> T + 'static) -> SplitView {
    SplitView {
        primary: Box::new(move || children().into_any()),
        min_primary: MIN_PRIMARY,
        stack_below: COMPACT_WIDTH,
        leading: None,
        trailing: None,
        test_id: None,
        style: StyleDelta::default(),
    }
}

impl SplitView {
    pub fn leading(mut self, pane: Pane) -> Self {
        self.leading = Some(pane);
        self
    }

    pub fn trailing(mut self, pane: Pane) -> Self {
        self.trailing = Some(pane);
        self
    }

    pub fn min_primary(mut self, width: f32) -> Self {
        self.min_primary = width;
        self
    }

    pub fn stack_below(mut self, width: f32) -> Self {
        self.stack_below = width;
        self
    }
}

chrome!(SplitView);

#[derive(Clone, Copy)]
struct Placed {
    place: Memo<PanePlace>,
    visible: Memo<bool>,
    open: Option<Signal<bool>>,
    presented: Signal<bool>,
}

impl Placed {
    fn show(self) {
        match (self.place.get_untracked(), self.open) {
            (PanePlace::Beside, Some(open)) => open.set(true),
            _ => self.presented.set(true),
        }
    }
}

struct Lazy(Box<dyn FnOnce() -> AnyView>);

impl View for Lazy {
    fn build(self, cx: &mut BuildCx<'_>) {
        (self.0)().build(cx);
    }
}

#[derive(Clone, Copy, PartialEq)]
struct PaneLayout {
    place: PanePlace,
    inset: f32,
}

fn split_layout(
    span: f32,
    stack_below: f32,
    min_primary: f32,
    panes: [(f32, bool); 2],
) -> [PaneLayout; 2] {
    let mut reserved = min_primary;
    panes.map(|(width, open)| {
        let place = if span < stack_below {
            PanePlace::Page
        } else if span >= reserved + width {
            PanePlace::Beside
        } else {
            PanePlace::Drawer
        };
        let inset = if open && place == PanePlace::Beside {
            width
        } else {
            0.0
        };
        reserved += inset;
        PaneLayout { place, inset }
    })
}

impl View for SplitView {
    fn build(self, cx: &mut BuildCx<'_>) {
        let (space, id) = (signal(Size::ZERO), self.test_id);
        let (stack_below, min_primary) = (self.stack_below, self.min_primary);
        let outer = container_size();
        let span = memo(move || match space.get().width {
            0.0 => outer.get().width,
            measured => measured,
        });
        let panes = [&self.leading, &self.trailing]
            .map(|pane| pane.as_ref().map(|pane| (pane.width, pane.open)));
        let layout = memo(move || {
            split_layout(
                span.get(),
                stack_below,
                min_primary,
                panes.map(|pane| {
                    pane.map_or((0.0, false), |(width, open)| {
                        (width.get(), open.is_none_or(|open| open.get()))
                    })
                }),
            )
        });
        let placed = |pane: Pane, index: usize| {
            let place = layout.select(move |panes| panes[index].place);
            let open = pane.open;
            let presented = pane
                .presented
                .or(open.filter(|_| index == 1))
                .unwrap_or_else(|| signal(false));
            let visible = memo(move || match place.get() {
                PanePlace::Beside => open.is_none_or(|open| open.get()),
                PanePlace::Drawer | PanePlace::Page => presented.get(),
            });
            (
                Placed {
                    place,
                    visible,
                    open,
                    presented,
                },
                pane,
            )
        };
        let leading = self.leading.map(|pane| placed(pane, 0));
        let trailing = self.trailing.map(|pane| placed(pane, 1));
        if let Some((lead, pane)) = &leading {
            let (lead, home, first) = (*lead, pane.home, Cell::new(true));
            effect(move || {
                let (place, first) = (lead.place.get(), first.replace(false));
                if home && place == PanePlace::Page {
                    lead.presented.set_if_changed(true);
                } else if !first {
                    lead.presented.set_if_changed(false);
                }
            });
        }
        let drawers = [&leading, &trailing].map(|pane| pane.as_ref().map(|(placed, _)| *placed));
        let dimmed = move || {
            drawers
                .into_iter()
                .flatten()
                .any(|pane| pane.place.get() == PanePlace::Drawer && pane.visible.get())
        };
        let scrim = show(dimmed, {
            let id = id.part("scrim");
            move || {
                dismiss_layer(div(), move || {
                    for pane in drawers.into_iter().flatten() {
                        if pane.place.get_untracked() == PanePlace::Drawer {
                            pane.presented.set_if_changed(false);
                        }
                    }
                })
                .bg(Role::Scrim)
                .when_some(id.clone(), Div::test_id)
            }
        })
        .enter(FADED, Pace::Slide)
        .exit(FADED, Pace::Exit);
        let lead = leading.as_ref().map(|(lead, _)| *lead);
        let nav = lead.map(|lead| PaneNav {
            to: memo(move || match lead.place.get() {
                PanePlace::Page => Some(NavTo::Back),
                PanePlace::Drawer => Some(NavTo::ShowSidebar),
                PanePlace::Beside => (!lead.visible.get()).then_some(NavTo::ShowSidebar),
            }),
            action: Callback::from(move || lead.show()),
        });
        let follows = leading.as_ref().map(|(lead, pane)| {
            let (lead, width) = (*lead, pane.width);
            let last = Cell::new(None);
            memo(move || {
                let now = (lead.place.get(), width.get(), lead.visible.get());
                match last.replace(Some(now)) {
                    Some((place, width, shown))
                        if (place, width) == (now.0, now.1) && shown != now.2 =>
                    {
                        Some(if now.2 { Pace::Slide } else { Pace::Exit })
                    }
                    _ => None,
                }
            })
        });
        let page_transition = move || match follows.and_then(|follows| follows.get()) {
            Some(pace) => LayoutTransition::new(pace),
            None => LayoutTransition::new(Tween::new(0.0)),
        };
        let primary = view! {
            <div test_id?=id.part("primary") flex col flex_1 min_w=0.0 h_full ml={layout.select(|panes| panes[0].inset)}
                 mr={layout.select(|panes| panes[1].inset)} layout_transition={page_transition} contain>
                {Lazy(self.primary)}
            </div>
        }
        .when_some(nav, Div::provide);
        let leading = leading.map(|(placed, pane)| side(pane, placed, Side::Left, span));
        let trailing = trailing.map(|(placed, pane)| side(pane, placed, Side::Right, span));
        let root = view! {
            <div test_id?=id relative flex size_full overflow_hidden track_size=space>
                {primary}
                {scrim}
                {leading}
                {trailing}
            </div>
        };
        self.style.apply(root).build(cx);
    }
}

fn side(pane: Pane, placed: Placed, side: Side, span: Memo<f32>) -> Div {
    let Pane {
        content,
        width,
        min,
        max,
        home,
        test_id,
        ..
    } = pane;
    let Placed {
        place,
        visible,
        open,
        presented,
    } = placed;
    let away = if side == Side::Left { -1.0 } else { 1.0 };
    let extent = memo(move || match place.get() {
        PanePlace::Beside => width.get(),
        PanePlace::Drawer => width.get().min(span.get() - PEEK).max(0.0),
        PanePlace::Page => span.get(),
    });
    let closed = move || away * extent.get_untracked();
    let x = motion(if visible.get_untracked() {
        0.0
    } else {
        closed()
    });
    let settled = signal(!visible.get_untracked());
    let last = Cell::new(place.get_untracked());
    effect(move || {
        let (visible, place) = (visible.get(), place.get());
        let glides = last.replace(place) == place;
        slide(x, settled, visible, glides, closed());
    });
    on_back(move || {
        let (place, visible) = (place.get_untracked(), visible.get_untracked());
        let based = home && place == PanePlace::Page;
        let handled = place != PanePlace::Beside && visible != based;
        if handled {
            presented.set(based);
        }
        handled
    });
    let nav = match (side, open) {
        (Side::Right, _) => Some(PaneNav {
            to: memo(move || (place.get() == PanePlace::Page).then_some(NavTo::Back)),
            action: Callback::from(move || presented.set(false)),
        }),
        (Side::Left, Some(open)) => Some(PaneNav {
            to: memo(move || (place.get() == PanePlace::Beside).then_some(NavTo::HideSidebar)),
            action: Callback::from(move || open.set(false)),
        }),
        _ => None,
    };
    let handle = Sizing::new(side, width, min, max)
        .handle()
        .when(move || place.get() != PanePlace::Beside, Styled::hidden);
    let (bounds, armed, origin) = (signal(Rect::ZERO), signal(false), signal(0.0));
    let panel = view! {
        <div test_id?=test_id absolute top=0.0 bottom=0.0 w={move || extent.get()} flex col bg=Role::Canvas
             translate_x=x contain
             when=(move || place.get() == PanePlace::Drawer, |style| style.shadow(BoxShadow::lg()))
             when=(move || settled.get(), Styled::hidden)
             on_key_down={move |event| {
                 if event.key == Key::Escape && place.get_untracked() != PanePlace::Beside && !home {
                     presented.set(false);
                     event.stop_propagation();
                 }
             }}>
            <div flex col flex_1 min_h=0.0>{Lazy(Box::new(move || content(settled.read_only())))}</div>
            {handle}
        </div>
    }
    .when_some(nav, Div::provide)
    .provide(Placement(place))
    .track_bounds(bounds)
    .drag_axis(DragAxis::Horizontal)
    .on_drag(move |event| match event.phase {
        DragPhase::Start => {
            let bounds = bounds.get_untracked();
            let from_edge = if side == Side::Left {
                bounds.max().x - event.start.x
            } else {
                event.start.x - bounds.origin.x
            };
            armed.set(place.get_untracked() != PanePlace::Beside && from_edge <= EDGE);
            origin.set(x.get());
        }
        DragPhase::Move if armed.get_untracked() => {
            let (to, closed) = (origin.get_untracked() + event.translation.x, closed());
            x.set(to.clamp(closed.min(0.0), closed.max(0.0)));
        }
        DragPhase::End if armed.get_untracked() => {
            let projected = x.get() + event.velocity.x * PROJECTION;
            if projected * away > extent.get_untracked() / 2.0 {
                presented.set(false);
            } else {
                x.fling_to(0.0, event.velocity.x, Timing::from(Pace::Gesture));
            }
        }
        DragPhase::Cancel if armed.get_untracked() => x.set(0.0),
        DragPhase::Move | DragPhase::End | DragPhase::Cancel => {}
    });
    if side == Side::Left {
        panel.left(0.0)
    } else {
        panel.right(0.0)
    }
}

fn slide(x: Motion, settled: Signal<bool>, visible: bool, glides: bool, closed: f32) {
    if visible {
        settled.set_if_changed(false);
        if glides {
            x.animate_to(0.0, Pace::Slide);
        } else {
            x.set(0.0);
        }
    } else if glides && !settled.get_untracked() {
        let left = x.animate_to(closed, Pace::Exit);
        spawn(async move {
            if left.await {
                settled.set_if_changed(true);
            }
        });
    } else {
        x.set(closed);
        settled.set_if_changed(true);
    }
}
