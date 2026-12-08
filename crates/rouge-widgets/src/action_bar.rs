use crate::components::{Button, RowAction, button};
use crate::dock::{BAR_INSET, Dock, Tier};
use crate::icon::Icon;
use crate::material::{Material, MaterialExt};
use crate::tokens::{BAR_HEIGHT, CONTROL_HEIGHT_LARGE, PRESS_SCALE, Pace, Radius, Space};
use crate::typography::UiStyles;
use crate::util::{Slotted, focus_ring};
use rouge_core::{
    AnyView, Apply, BuildCx, Color, Container, DelegateStyle, Role, StyleDelta, Styled, View,
    anchor, component, div, dynamic, keyboard_inset, safe_area, show, text, view,
};
use rouge_theme::ButtonVariant;

pub struct ActionBar {
    actions: Vec<RowAction>,
    children: Vec<AnyView>,
    style: StyleDelta,
}

#[component]
pub fn action_bar() -> ActionBar {
    ActionBar {
        actions: Vec::new(),
        children: Vec::new(),
        style: StyleDelta::default(),
    }
}

impl ActionBar {
    pub fn action(mut self, action: RowAction) -> Self {
        self.actions.push(action);
        self
    }
}

impl DelegateStyle for ActionBar {
    fn style_target(&mut self) -> &mut (impl Styled + Default) {
        &mut self.style
    }
}

impl Slotted for ActionBar {
    fn slots(&mut self) -> &mut Vec<AnyView> {
        &mut self.children
    }
}

fn labelled(action: RowAction) -> AnyView {
    let variant = if action.destructive {
        ButtonVariant::Destructive
    } else {
        ButtonVariant::Ghost
    };
    button(action.label)
        .variant(variant)
        .on_click(action.on_select)
        .when_some(action.icon, Button::icon)
        .when_some(action.test_id, Button::test_id)
        .into_any()
}

fn cell(action: RowAction) -> AnyView {
    let ink = if action.destructive {
        Role::Destructive
    } else {
        Role::TextSecondary
    };
    let on_select = action.on_select;
    let cell = view! {
        <div test_id?=action.test_id flex col flex_1 min_w=0.0 items_center justify_center h=CONTROL_HEIGHT_LARGE
             rounded=Radius::Control border=1.0 border_color=Color::TRANSPARENT>
            {action.icon.map(|icon| Icon::new(icon, ink))}
            <text caption no_wrap color=ink>{action.label}</text>
        </div>
    };
    focus_ring(cell)
        .active(|style| style.scale(PRESS_SCALE))
        .transition(Pace::Press)
        .on_activate(move || on_select.call())
        .into_any()
}

impl View for ActionBar {
    fn build(self, cx: &mut BuildCx<'_>) {
        let compact = Container::overlay_host().is_compact();
        let (dock, keyboard, safe) = (Dock::current(), keyboard_inset(), safe_area());
        let docked = move || compact.get();
        let covers = !self.actions.is_empty();
        let size = anchor();
        let bottom = move || {
            let keyboard = keyboard.get();
            let floor = if keyboard > 0.0 {
                keyboard
            } else {
                safe.get().bottom
            };
            dock.below(Tier::Actions).max(floor) + BAR_INSET
        };
        let spacing = if covers { Space::X1 } else { Space::X2 };
        let columns = u16::try_from(self.actions.len() + self.children.len()).unwrap_or(u16::MAX);
        let actions = self.actions;
        let actions = dynamic(move || {
            let build = if compact.get() { cell } else { labelled };
            actions.iter().cloned().map(build).collect::<Vec<_>>()
        });
        let root = view! {
            <div flex items_center justify_end gap=Space::X2 min_h=BAR_HEIGHT px=Space::X3
                 bg=Role::Chrome anchor=size>
                <show when=docked>
                    {
                        if covers {
                            dock.cover();
                        }
                        dock.hold(Tier::Actions, move || {
                            let height = size.size().height;
                            if height > 0.0 { bottom() + height } else { 0.0 }
                        });
                        view! { <div absolute inset=0.0 material=Material::Glass/> }
                    }
                </show>
                {actions}
                {self.children}
            </div>
        };
        self.style
            .apply(root)
            .when(docked, |style| {
                style
                    .absolute()
                    .left(BAR_INSET)
                    .right(BAR_INSET)
                    .bottom(bottom)
                    .grid()
                    .grid_cols(columns)
                    .gap(spacing)
                    .p(spacing)
                    .bg(Color::TRANSPARENT)
            })
            .build(cx);
    }
}
