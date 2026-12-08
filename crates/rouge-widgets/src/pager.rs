use crate::snap::Snap;
use crate::tokens::{Pace, Radius, Space};
use crate::util::{Slotted, TestId};
use rouge_core::access::Role as AccessRole;
use rouge_core::{
    AnyView, BuildCx, DelegateStyle, Div, DragAxis, Fill, LayoutTransition, Role, StyleDelta,
    Styled, View, anchor, component, div, view,
};
use rouge_reactive::{Signal, selector};

pub struct Pager {
    page: Signal<usize>,
    children: Vec<AnyView>,
    peek: Space,
    style: StyleDelta,
}

#[component]
pub fn pager(page: Signal<usize>) -> Pager {
    Pager {
        page,
        children: Vec::new(),
        peek: Space::X4,
        style: StyleDelta::default(),
    }
}

impl Pager {
    pub fn peek(mut self, peek: Space) -> Self {
        self.peek = peek;
        self
    }
}

impl DelegateStyle for Pager {
    fn style_target(&mut self) -> &mut (impl Styled + Default) {
        &mut self.style
    }
}

impl Slotted for Pager {
    fn slots(&mut self) -> &mut Vec<AnyView> {
        &mut self.children
    }
}

impl View for Pager {
    fn build(self, cx: &mut BuildCx<'_>) {
        let (id, peek, size) = (self.style.test_id.clone(), self.peek.px(), anchor());
        let (page, count) = (self.page, self.children.len());
        let snap = Snap {
            axis: DragAxis::Horizontal,
            selected: self.page,
            last: self.children.len().saturating_sub(1),
            lead: 0.0,
            reach: 1.0,
        };
        let width = move || (size.size().width - 2.0 * peek).max(0.0);
        let pages: Vec<_> = self
            .children
            .into_iter()
            .enumerate()
            .map(|(index, content)| {
                view! {
                    <div test_id?=id.part(format_args!("page-{index}")) flex col flex_none w=width>{content}</div>
                }
            })
            .collect();
        let root = view! {
            <div relative overflow_hidden rounded=Radius::Control anchor=size/>
        };
        let (root, x) = snap.track(
            root,
            move || width() + GAP.px(),
            move || size.size().width > 0.0,
        );
        let root = root
            .access_label("Pages")
            .role(AccessRole::Slider)
            .numeric_value(move || (page.get().min(count.saturating_sub(1)) + 1) as f64)
            .value_range(1.0, count.max(1) as f64)
            .value_step(1.0)
            .access_value(move || format!("Page {} of {count}", page.get() + 1));
        let track = view! { <div flex gap=GAP px=self.peek translate_x=x>{pages}</div> };
        self.style.apply(root.child(track)).build(cx);
    }
}

#[component]
pub fn page_dots(page: Signal<usize>, count: usize) -> Div {
    let active = selector(move || page.get());
    let dots = (0..count).map(|index| {
        let on = active.is(index);
        let dot = view! {
            <div flex_none h=DOT rounded=Radius::Full w={move || if on.get() { DOT_ON } else { DOT }}
                 bg={move || Fill::Role(if on.get() { Role::Accent } else { Role::SurfaceSelected })}
                 layout_transition=LayoutTransition::new(Pace::Move).size()/>
        };
        view! {
            <div test_id="page-dot" role=AccessRole::Button access_label={format!("Page {}", index + 1)}
                 flex items_center justify_center h=DOT_TARGET on_click={move |_| { page.set_if_changed(index); }}>
                {dot}
            </div>
        }
    });
    view! { <div flex flex_none items_center justify_center gap=Space::X2>{..dots}</div> }
}

const GAP: Space = Space::X3;
const DOT: f32 = 8.0;
const DOT_ON: f32 = 20.0;
const DOT_TARGET: f32 = 24.0;
