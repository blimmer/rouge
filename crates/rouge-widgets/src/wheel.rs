use crate::snap::Snap;
use crate::tokens::Radius;
use crate::typography::UiStyles;
use crate::util::{TestId, field_name};
use rouge_core::access::Role as AccessRole;
use rouge_core::{
    Apply, BuildCx, DelegateStyle, Div, DragAxis, Fill, Role, StyleDelta, Styled, View, component,
    div, text, view,
};
use rouge_reactive::Signal;

pub struct Wheel {
    selected: Signal<usize>,
    labels: Vec<String>,
    style: StyleDelta,
}

#[component]
pub fn wheel<T: Into<String>>(
    selected: Signal<usize>,
    labels: impl IntoIterator<Item = T>,
) -> Wheel {
    Wheel {
        selected,
        labels: labels.into_iter().map(Into::into).collect(),
        style: StyleDelta::default(),
    }
}

impl DelegateStyle for Wheel {
    fn style_target(&mut self) -> &mut (impl Styled + Default) {
        &mut self.style
    }
}

impl View for Wheel {
    fn build(mut self, cx: &mut BuildCx<'_>) {
        let (selected, id) = (self.selected, self.style.test_id.clone());
        let snap = Snap {
            axis: DragAxis::Vertical,
            selected,
            last: self.labels.len().saturating_sub(1),
            lead: MIDDLE * ROW,
            reach: f32::INFINITY,
        };
        let spoken = self.labels.clone();
        let rows: Vec<_> = self
            .labels
            .into_iter()
            .enumerate()
            .map(|(index, label)| {
                let ink = move || {
                    Fill::Role(if selected.get() == index {
                        Role::Text
                    } else {
                        Role::TextMuted
                    })
                };
                view! {
                    <div test_id?=id.part(format_args!("row-{index}")) role=AccessRole::ListBoxOption
                         is_selected={move || selected.get() == index}
                         flex flex_none items_center justify_center h=ROW
                         on_click={move |_| { selected.set_if_changed(index); }}>
                        <text reading no_wrap color=ink>{label}</text>
                    </div>
                }
            })
            .collect();
        let band = view! {
            <div test_id?=id.part("band") absolute left=0.0 right=0.0 top={MIDDLE * ROW} h=ROW pass_through
                 rounded=Radius::Control bg=Role::SurfaceSelected/>
        };
        let root = view! {
            <div relative flex_none h={ROWS * ROW} min_w=ROW overflow_hidden rounded=Radius::Control/>
        };
        let (root, y) = snap.track(root, || ROW, || true);
        let root = root
            .when_some(
                field_name(self.style.access_label.take(), Some("Picker")),
                Div::access_label,
            )
            .role(AccessRole::ListBox)
            .access_value(move || spoken.get(selected.get()).cloned().unwrap_or_default());
        let track = view! { <div flex col translate_y=y>{rows}</div> };
        self.style.apply(root.child(band).child(track)).build(cx);
    }
}

const ROW: f32 = 36.0;
const ROWS: f32 = 5.0;
const MIDDLE: f32 = 2.0;
