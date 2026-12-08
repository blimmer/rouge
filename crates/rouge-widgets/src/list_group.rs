use crate::components::Grouped;
use crate::icon::{Icon, IconName};
use crate::tokens::{Radius, Space, TINT_ALPHA};
use crate::typography::UiStyles;
use crate::util::Slotted;
use rouge_core::{
    AnyView, BuildCx, DelegateStyle, Div, Role, StyleDelta, Styled, Theme, View, component, div,
    text, view,
};

pub struct ListGroup {
    title: Option<String>,
    children: Vec<AnyView>,
    style: StyleDelta,
}

#[component]
pub fn list_group() -> ListGroup {
    ListGroup {
        title: None,
        children: Vec::new(),
        style: StyleDelta::default(),
    }
}

impl ListGroup {
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }
}

impl DelegateStyle for ListGroup {
    fn style_target(&mut self) -> &mut (impl Styled + Default) {
        &mut self.style
    }
}

impl Slotted for ListGroup {
    fn slots(&mut self) -> &mut Vec<AnyView> {
        &mut self.children
    }
}

impl View for ListGroup {
    fn build(self, cx: &mut BuildCx<'_>) {
        let rows = self.children.into_iter().enumerate().map(|(index, row)| {
            let rule = (index > 0).then(|| {
                view! {
                    <div absolute top=0.0 left=Space::X3 right=0.0 pass_through border_t=1.0
                         border_color=Role::BorderSubtle/>
                }
            });
            view! { <div relative>{row}{rule}</div> }
        });
        let title = self.title.map(|title| {
            view! { <div px=Space::X3 pb=Space::X2><text label muted no_wrap>{title}</text></div> }
        });
        let card = view! {
            <div relative flex col rounded=Radius::Control bg=Role::Elevated overflow_hidden>
                {..rows}
                <div absolute inset=0.0 pass_through rounded=Radius::Control border=1.0
                     border_color=Role::BorderSubtle/>
            </div>
        }
        .provide(Grouped);
        let root = view! {
            <div flex col>
                {title}
                {card}
            </div>
        };
        self.style.apply(root).build(cx);
    }
}

#[component]
pub fn icon_tile(icon: IconName) -> Div {
    let theme = Theme::current();
    view! {
        <div flex flex_none items_center justify_center size=28.0 rounded=Radius::Inner
             bg={move || theme.get().accent.with_alpha(TINT_ALPHA)}>
            {Icon::new(icon, Role::Accent)}
        </div>
    }
}
