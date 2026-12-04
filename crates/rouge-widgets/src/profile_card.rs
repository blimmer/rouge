use crate::avatar::{Avatar, AvatarSize, Presence, avatar};
use crate::tokens::{CARD_WIDTH, Space};
use crate::typography::UiStyles;
use rouge_core::{
    AnyView, Apply, Div, ImageSource, Prop, Styled, component, div, dynamic, text, view,
};
use rouge_reactive::memo;

#[component]
pub fn profile_card(
    #[prop(into)] name: String,
    #[prop(into)] identity: Option<String>,
    #[prop(reactive)] image: Option<Prop<ImageSource>>,
    #[prop(reactive)] presence: Option<Prop<Presence>>,
    #[prop(into)] role: Option<String>,
    #[prop(into)] detail: Option<String>,
    #[prop(default)] actions: Vec<AnyView>,
) -> Div {
    let state = presence.map(|presence| memo(move || presence.get()));
    let face = avatar(name.clone())
        .avatar_size(AvatarSize::XLarge)
        .when_some(identity, Avatar::identity)
        .when_some(image, Avatar::image)
        .when_some(state, |face, state| face.presence(move || state.get()));
    let status = dynamic(move || {
        let parts: Vec<String> = state
            .map(|state| state.get().label().to_owned())
            .into_iter()
            .chain(detail.clone())
            .collect();
        (!parts.is_empty()).then(|| view! { <text caption muted>{parts.join(" · ")}</text> })
    });
    let actions = (!actions.is_empty()).then(|| {
        let cells = actions
            .into_iter()
            .map(|action| view! { <div flex col flex_1 min_w=0.0>{action}</div> });
        view! { <div flex gap=Space::X2>{..cells}</div> }
    });
    view! {
        <div flex col gap=Space::X4 w=CARD_WIDTH p=Space::X4>
            <div flex items_center gap=Space::X3>
                {face}
                <div flex col flex_1 min_w=0.0>
                    <text heading primary>{name}</text>
                    {role.map(|role| view! { <text small secondary>{role}</text> })}
                    {status}
                </div>
            </div>
            {actions}
        </div>
    }
}
