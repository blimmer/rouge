use crate::engine::{PageScale, Placement};
use crate::error::WebViewError;
use crate::page::WebPage;
use rouge_core::access::Role;
use rouge_core::{
    AnyView, BuildCx, DelegateStyle, Div, FocusHandle, IntoProp, Prop, Rect, Size, Styled, View,
    anchor, component, device_scale, div, zoom,
};

type Fallback = Box<dyn FnOnce(WebViewError) -> AnyView>;

pub struct WebView {
    div: Div,
    page: WebPage,
    interactive: Prop<bool>,
    page_zoom: Prop<f32>,
    page_size: Option<Prop<Size>>,
    page_opacity: Prop<f32>,
    exclusive: bool,
    fallback: Option<Fallback>,
}

#[component]
pub fn web_view(page: WebPage) -> WebView {
    WebView {
        div: div(),
        page,
        interactive: Prop::Static(true),
        page_zoom: Prop::Static(1.0),
        page_size: None,
        page_opacity: Prop::Static(1.0),
        exclusive: false,
        fallback: None,
    }
}

impl WebView {
    pub fn interactive<T>(mut self, interactive: impl IntoProp<bool, T>) -> Self {
        self.interactive = interactive.into_prop();
        self
    }

    pub fn page_zoom<T>(mut self, zoom: impl IntoProp<f32, T>) -> Self {
        self.page_zoom = zoom.into_prop();
        self
    }

    pub fn page_size<T>(mut self, size: impl IntoProp<Size, T>) -> Self {
        self.page_size = Some(size.into_prop());
        self
    }

    pub fn page_opacity<T>(mut self, opacity: impl IntoProp<f32, T>) -> Self {
        self.page_opacity = opacity.into_prop();
        self
    }

    pub fn exclusive(mut self) -> Self {
        self.exclusive = true;
        self
    }

    pub fn fallback<T: View>(mut self, view: impl FnOnce(WebViewError) -> T + 'static) -> Self {
        self.fallback = Some(Box::new(move |error| view(error).into_any()));
        self
    }

    pub fn track_focus(mut self, focus: FocusHandle) -> Self {
        self.div = self.div.focusable().track_focus(focus);
        self
    }

    pub fn access_label(mut self, label: impl Into<String>) -> Self {
        self.div = self.div.role(Role::Group).access_label(label.into());
        self
    }
}

impl DelegateStyle for WebView {
    fn style_target(&mut self) -> &mut (impl Styled + Default) {
        &mut self.div
    }
}

impl View for WebView {
    fn build(self, cx: &mut BuildCx<'_>) {
        let page = self.page;
        if let Some(error) = page.error() {
            self.div
                .child(self.fallback.map(|fallback| fallback(error)))
                .build(cx);
            return;
        }
        let region = anchor();
        let (window_zoom, device_scale) = (zoom(), device_scale());
        page.attach(self.exclusive, move || {
            let opacity = self.page_opacity.get().clamp(0.0, 1.0);
            let region = region.paint_region();
            let mut placement = Placement::from_region(
                &region,
                window_zoom.get(),
                device_scale.get(),
                match &self.page_size {
                    Some(size) => PageScale::Fit(size.get()),
                    None => PageScale::Zoom(self.page_zoom.get()),
                },
                self.interactive.get() && opacity == 1.0,
            );
            placement.opacity = opacity;
            let bounds = if placement.visible() {
                region.bounds
            } else {
                Rect::ZERO
            };
            (placement, bounds)
        });
        self.div.anchor(region).build(cx);
    }
}
