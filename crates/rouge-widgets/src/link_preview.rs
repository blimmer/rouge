use crate::components::activate;
use crate::progress::rail;
use crate::tokens::{HAIRLINE, PREVIEW_WIDTH, Radius, Space, THUMBNAIL_SIZE_SMALL};
use crate::typography::UiStyles;
use crate::util::{TestId, focus_ring};
use rouge_core::access::Role as AccessRole;
use rouge_core::{
    Color, Cursor, Div, Fit, FocusPolicy, ImageSource, Prop, Role, Styled, component, div, image,
    text, view,
};
use rouge_reactive::Callback;

#[component]
pub fn link_preview(
    #[prop(into)] site: String,
    #[prop(into)] title: String,
    #[prop(into)] summary: Option<String>,
    #[prop(reactive)] picture: Option<Prop<ImageSource>>,
    #[prop(into, default)] on_click: Callback,
    #[prop(into)] test_id: Option<String>,
) -> Div {
    let test_id = test_id.map(Prop::Static);
    let picture = picture.map(|source| {
        view! {
            <div flex_none size=THUMBNAIL_SIZE_SMALL rounded=Radius::Control overflow_hidden border=HAIRLINE
                 border_color=Role::Border test_id?={test_id.part("image")}>
                <image source=source fit=Fit::Cover size_full/>
            </div>
        }
    });
    let root = view! {
        <div flex gap=Space::X3 max_w=PREVIEW_WIDTH rounded=Radius::Inner border=HAIRLINE
             border_color=Color::TRANSPARENT when:cursor=(on_click.is_set(), Cursor::Pointer)
             role=AccessRole::Link access_label={title.clone()} test_id?=test_id>
            {rail(Role::Border)}
            <div flex col flex_1 min_w=0.0>
                <text caption muted no_wrap>{site}</text>
                <div overflow_hidden><text body_strong accent no_wrap>{title}</text></div>
                {summary.map(|summary| view! { <text small secondary>{summary}</text> })}
            </div>
            {picture}
        </div>
    };
    activate(focus_ring(root), on_click, FocusPolicy::Tab)
}
