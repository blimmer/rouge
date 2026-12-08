use crate::util::{Slotted, TestId};
use crate::{
    components::{activate, chevron, list_row},
    icon::{Icon, IconName},
    tokens::{ICON_SIZE, ROW_HEIGHT, TREE_INDENT},
    typography::UiStyles,
};
use rouge_core::access::Role as AccessRole;
use rouge_core::{
    AnyView, Apply, BuildCx, DelegateStyle, Div, Fill, FocusPolicy, IntoProp, Prop, Role,
    StyleDelta, Styled, View, component, div, text, view,
};
use rouge_reactive::Callback;
use rouge_theme::SelectionState;

#[allow(clippy::cast_precision_loss)]
pub fn indent(depth: usize) -> f32 {
    depth as f32 * TREE_INDENT
}

pub struct TreeRow {
    label: String,
    depth: usize,
    expanded: Option<Prop<bool>>,
    icon: Option<IconName>,
    icon_color: Prop<Fill>,
    label_color: Prop<Fill>,
    leading: Option<AnyView>,
    children: Vec<AnyView>,
    selection: Prop<SelectionState>,
    on_click: Callback,
    on_toggle: Callback,
    style: StyleDelta,
}

#[component]
pub fn tree_row(#[prop(into)] label: String) -> TreeRow {
    TreeRow {
        label,
        depth: 0,
        expanded: None,
        icon: None,
        icon_color: Prop::Static(Fill::Role(Role::TextMuted)),
        label_color: Prop::Static(Fill::Role(Role::Text)),
        leading: None,
        children: Vec::new(),
        selection: Prop::Static(SelectionState::None),
        on_click: Callback::default(),
        on_toggle: Callback::default(),
        style: StyleDelta::default(),
    }
}

impl TreeRow {
    pub fn depth(mut self, depth: usize) -> Self {
        self.depth = depth;
        self
    }

    pub fn expanded<T>(mut self, expanded: impl IntoProp<bool, T>) -> Self {
        self.expanded = Some(expanded.into_prop());
        self
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn icon_color<T>(mut self, color: impl IntoProp<Fill, T>) -> Self {
        self.icon_color = color.into_prop();
        self
    }

    pub fn label_color<T>(mut self, color: impl IntoProp<Fill, T>) -> Self {
        self.label_color = color.into_prop();
        self
    }

    pub fn leading(mut self, leading: impl View) -> Self {
        self.leading = Some(leading.into_any());
        self
    }

    pub fn selection<T>(mut self, selection: impl IntoProp<SelectionState, T>) -> Self {
        self.selection = selection.into_prop();
        self
    }

    pub fn on_click(mut self, on_click: impl Into<Callback>) -> Self {
        self.on_click = on_click.into();
        self
    }

    pub fn on_toggle(mut self, on_toggle: impl Into<Callback>) -> Self {
        self.on_toggle = on_toggle.into();
        self
    }
}

impl DelegateStyle for TreeRow {
    fn style_target(&mut self) -> &mut (impl Styled + Default) {
        &mut self.style
    }
}

impl Slotted for TreeRow {
    fn slots(&mut self) -> &mut Vec<AnyView> {
        &mut self.children
    }
}

impl View for TreeRow {
    fn build(self, cx: &mut BuildCx<'_>) {
        let TreeRow {
            label,
            depth,
            expanded,
            icon,
            icon_color,
            label_color,
            leading,
            children,
            selection,
            on_click,
            on_toggle,
            style,
        } = self;
        let selection = selection.memo();
        let slot = || {
            div()
                .size(ICON_SIZE)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
        };
        let caret = match expanded {
            Some(expanded) => {
                let toggle = style.test_id.part("toggle");
                let enabled = selection
                    .clone()
                    .map(|state| state != SelectionState::Disabled);
                let caret = slot()
                    .when_some(toggle, Div::test_id)
                    .child(chevron(expanded))
                    .enabled(enabled);
                activate(caret, on_toggle, FocusPolicy::Tab)
                    .role(AccessRole::Button)
                    .access_label("Toggle")
            }
            None => slot(),
        };
        let icon = icon.map(|icon| Icon::new(icon, icon_color));
        let label_id = style.test_id.part("label");
        let row = list_row()
            .role(AccessRole::TreeItem)
            .depth(depth)
            .selection(selection)
            .on_click(on_click)
            .h(ROW_HEIGHT)
            .child(caret)
            .child(leading)
            .child(icon)
            .child(view! {
                <div test_id?=label_id flex_1 min_w=0.0 overflow_hidden>
                    <text body no_wrap color=label_color>
                        {label}
                    </text>
                </div>
            })
            .children(children);
        style.apply(row).build(cx);
    }
}
