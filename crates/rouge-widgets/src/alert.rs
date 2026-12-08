use crate::components::{Backdrop, Button, RowAction, backdrop, button, muted_text};
use crate::material::{Material, MaterialExt};
use crate::tokens::Space;
use crate::typography::UiStyles;
use crate::util::TestId;
use rouge_core::access::Role as AccessRole;
use rouge_core::{
    Apply, BuildCx, DelegateStyle, StyleDelta, Styled, View, component, div, pct, text, view,
};
use rouge_reactive::Signal;
use rouge_theme::ButtonVariant;
use std::rc::Rc;

pub struct Alert {
    open: Signal<bool>,
    title: String,
    message: Option<String>,
    actions: Vec<RowAction>,
    cancel: Option<String>,
    style: StyleDelta,
}

#[component]
pub fn alert(open: Signal<bool>, #[prop(into)] title: String) -> Alert {
    Alert {
        open,
        title,
        message: None,
        actions: Vec::new(),
        cancel: None,
        style: StyleDelta::default(),
    }
}

impl Alert {
    pub fn message(mut self, message: impl Into<String>) -> Self {
        self.message = Some(message.into());
        self
    }

    pub fn action(mut self, action: RowAction) -> Self {
        self.actions.push(action);
        self
    }

    pub fn cancel(mut self, cancel: impl Into<String>) -> Self {
        self.cancel = Some(cancel.into());
        self
    }
}

impl DelegateStyle for Alert {
    fn style_target(&mut self) -> &mut (impl Styled + Default) {
        &mut self.style
    }
}

impl View for Alert {
    fn build(self, cx: &mut BuildCx<'_>) {
        let (open, style) = (self.open, self.style);
        let id = style.test_id.clone();
        let (title, message, cancel) = (self.title, self.message, self.cancel);
        let actions: Rc<[RowAction]> = self.actions.into();
        let escapes = cancel.is_some();
        let scrim_id = id.part("scrim");
        let panel = move || {
            let leave = cancel.clone().map(|label| {
                button(label)
                    .variant(ButtonVariant::Secondary)
                    .on_click(move || open.set(false))
                    .when_some(id.part("cancel"), Button::test_id)
            });
            let picks = actions.iter().cloned().enumerate().map(|(index, action)| {
                let on_select = action.on_select;
                let variant = if action.destructive {
                    ButtonVariant::Destructive
                } else {
                    ButtonVariant::Primary
                };
                button(action.label)
                    .variant(variant)
                    .on_click(move || {
                        open.set(false);
                        on_select.call();
                    })
                    .when_some(id.part(format_args!("action-{index}")), Button::test_id)
            });
            let stacked = actions.len() + usize::from(escapes) > 2;
            let mut buttons: Vec<Button> = leave.into_iter().chain(picks).collect();
            if stacked {
                buttons.rotate_left(usize::from(escapes));
            }
            let buttons = buttons
                .into_iter()
                .map(|button| view! { <div flex col flex_none min_w=0.0 when:flex_1={!stacked}>{button}</div> });
            let panel = view! {
                <div role=AccessRole::AlertDialog access_label={title.clone()}
                     flex col gap=Space::X1 p=Space::X4 w=WIDTH max_w=pct(100.0)
                     material=Material::Glass>
                    <text heading primary>{title.clone()}</text>
                    {message.clone().map(|message| view! { <muted_text>{message}</muted_text> })}
                    <div flex gap=Space::X2 pt=Space::X3 when:col=stacked>{..buttons}</div>
                </div>
            };
            style.clone().apply(panel)
        };
        let shell = backdrop(move || open.get(), panel)
            .dismiss_outside(false)
            .when_some(scrim_id, Backdrop::test_id);
        let shell = if escapes {
            shell.on_dismiss(move || open.set(false))
        } else {
            shell
        };
        shell.build(cx);
    }
}

const WIDTH: f32 = 272.0;
