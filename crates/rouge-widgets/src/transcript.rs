use crate::components::{Button, ControlSize, button};
use crate::icon::{Icon, IconName};
use crate::markdown::markdown;
use crate::material::{Material, MaterialExt};
use crate::popover::POPPED;
use crate::tokens::{ICON_BUTTON_SIZE, Pace, ROW_HEIGHT, Radius, Space};
use crate::typography::UiStyles;
use crate::util::{TestId, focus_ring};
use rouge_core::access::Role as AccessRole;
use rouge_core::{
    Align, AnyView, Apply, BuildCx, Color, DelegateStyle, Div, FocusPolicy, IntoProp, Prop, Role,
    StyleDelta, Styled, View, VirtualItems, component, div, dynamic, pct, show, text, view,
    virtual_list, virtual_list_handle, window_focused,
};
use rouge_markdown::MarkdownStream;
use rouge_reactive::{Callback, KeyedList, ReadSignal, Signal, effect, memo, signal, untrack};
use rouge_theme::ButtonVariant;
use std::hash::Hash;
use std::rc::Rc;

#[derive(Clone)]
pub enum Message {
    User(String),
    Assistant(ReadSignal<MarkdownStream>),
}

impl Message {
    pub fn user(text: impl Into<String>) -> Self {
        Message::User(text.into())
    }

    pub fn assistant(stream: Signal<MarkdownStream>) -> Self {
        Message::Assistant(stream.read_only())
    }
}

impl View for Message {
    fn build(self, cx: &mut BuildCx<'_>) {
        let bubble = match self {
            Message::User(said) => view! {
                <div flex justify_end>
                    <div max_w=pct(80.0) px=Space::X3 py=Space::X2 rounded=Radius::Floating material=Material::Pigment>
                        <text body>{said}</text>
                    </div>
                </div>
            },
            Message::Assistant(stream) => view! {
                <div>
                    <markdown source=stream compact/>
                </div>
            },
        };
        view! { <div py=Space::X1>{bubble}</div> }.build(cx);
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Earlier {
    #[default]
    None,
    More,
    Loading,
}

type Row<U> = Rc<dyn Fn(&U) -> AnyView>;

pub struct Transcript<T: 'static, U: 'static> {
    messages: KeyedList<T, U>,
    message: Row<U>,
    following: Option<Signal<bool>>,
    unread: Prop<usize>,
    earlier: Prop<Earlier>,
    on_load_earlier: Callback,
    reveal: Option<Signal<Option<T>>>,
    on_read: Callback,
    empty: Option<Rc<dyn Fn() -> AnyView>>,
    content_insets: (f32, f32),
    style: StyleDelta,
}

#[component]
pub fn transcript<T: Eq + Hash + Clone + 'static, U: 'static, V: View>(
    messages: KeyedList<T, U>,
    message: impl Fn(&U) -> V + 'static,
) -> Transcript<T, U> {
    Transcript {
        messages,
        message: Rc::new(move |row| message(row).into_any()),
        following: None,
        unread: Prop::Static(0),
        earlier: Prop::Static(Earlier::None),
        on_load_earlier: Callback::default(),
        reveal: None,
        on_read: Callback::default(),
        empty: None,
        content_insets: (0.0, 0.0),
        style: StyleDelta::default(),
    }
}

impl<T, U> Transcript<T, U> {
    pub fn following(mut self, following: Signal<bool>) -> Self {
        self.following = Some(following);
        self
    }

    pub fn unread<V>(mut self, unread: impl IntoProp<usize, V>) -> Self {
        self.unread = unread.into_prop();
        self
    }

    pub fn earlier<V>(mut self, earlier: impl IntoProp<Earlier, V>) -> Self {
        self.earlier = earlier.into_prop();
        self
    }

    pub fn on_load_earlier(mut self, on_load_earlier: impl Into<Callback>) -> Self {
        self.on_load_earlier = on_load_earlier.into();
        self
    }

    pub fn reveal(mut self, key: Signal<Option<T>>) -> Self {
        self.reveal = Some(key);
        self
    }

    pub fn on_read(mut self, on_read: impl Into<Callback>) -> Self {
        self.on_read = on_read.into();
        self
    }

    pub fn empty<V: View>(mut self, empty: impl Fn() -> V + 'static) -> Self {
        self.empty = Some(Rc::new(move || empty().into_any()));
        self
    }

    pub fn content_insets(mut self, top: f32, bottom: f32) -> Self {
        self.content_insets = (top, bottom);
        self
    }
}

impl<T, U> DelegateStyle for Transcript<T, U> {
    fn style_target(&mut self) -> &mut (impl Styled + Default) {
        &mut self.style
    }
}

impl<T: Eq + Hash + Clone + 'static, U: 'static> View for Transcript<T, U> {
    fn build(self, cx: &mut BuildCx<'_>) {
        let (messages, read, id) = (self.messages, self.message, self.style.test_id.clone());
        let following = self.following.unwrap_or_else(|| signal(true));
        let handle = virtual_list_handle();
        let scroll = handle.scroll_handle();
        let keys = messages.order();
        let count = memo(move || keys.with(|keys| keys.len()));
        let row_id = id.clone();
        let (inset_top, inset_bottom) = self.content_insets;
        let list = view! {
            <virtual_list rows=messages row_height=ROW_HEIGHT let:index handle=handle
                 measure_rows follow_end=following content_insets=(inset_top, inset_bottom)
                 flex_1 min_h=0.0>
                {
                    let row = untrack(|| messages.with_item(index, |message| read(message)));
                    div().children(row).when_some(row_id.row("message"), Div::test_id)
                }
            </virtual_list>
        };
        if let Some(reveal) = self.reveal {
            effect(move || {
                let Some(key) = reveal.get() else { return };
                let Some(index) = keys.with(|keys| keys.index_of(&key)) else {
                    return;
                };
                untrack(|| {
                    following.set(false);
                    handle.scroll_to_row(index, Align::Center);
                });
            });
        }
        let on_read = self.on_read;
        if on_read.is_set() {
            let focused = window_focused();
            effect(move || {
                count.get();
                if following.get() && focused.get() {
                    untrack(|| on_read.call());
                }
            });
        }
        let unread = self.unread;
        let jump_id = id.part("jump");
        let jump = move || {
            let label = unread.clone().map(|count| match count {
                0 => "Jump to latest".to_owned(),
                count => format!("{count} new"),
            });
            let unread = unread.clone();
            let count = dynamic(move || {
                let count = unread.get();
                (count > 0).then(|| view! { <text label primary no_wrap pr=Space::X2>{format!("{count} new")}</text> })
            });
            let face = view! {
                <div flex items_center h=ICON_BUTTON_SIZE material=Material::GlassControl border=1.0
                     border_color=Color::TRANSPARENT role=AccessRole::Button access_label=label
                     test_id?={jump_id.clone()}>
                    <div flex items_center justify_center size=ICON_BUTTON_SIZE>
                        {Icon::new(IconName::ArrowDown, Role::TextSecondary)}
                    </div>
                    {count}
                </div>
            };
            focus_ring(face)
                .on_activate(move || following.set(true))
                .focus_policy(FocusPolicy::Tab)
        };
        let jump = view! {
            <div absolute right=Space::X4 bottom=Space::X4 flex>
                <show when={move || !following.get() && count.get() > 0} children=jump
                     enter=(POPPED, Pace::Enter) exit=(POPPED, Pace::Exit)/>
            </div>
        };
        let earlier = memo(move || self.earlier.get());
        let on_load_earlier = self.on_load_earlier;
        let past_top = scroll.y_above(move || scroll.extent().viewport.height);
        let earlier_id = id.part("earlier");
        let load = move || {
            button("Load earlier messages")
                .variant(ButtonVariant::Secondary)
                .control_size(ControlSize::Small)
                .loading(move || earlier.get() == Earlier::Loading)
                .on_click(on_load_earlier)
                .when_some(earlier_id.clone(), Button::test_id)
        };
        let load = view! {
            <div absolute top=Space::X2 left=0.0 right=0.0 flex justify_center pass_through>
                <show when={move || earlier.get() != Earlier::None && !past_top.get()} children=load
                     enter=(POPPED, Pace::Enter) exit=(POPPED, Pace::Exit)/>
            </div>
        };
        let empty = self.empty.map(|empty| {
            view! {
                <div absolute inset=0.0 flex col items_center justify_center pass_through>
                    <show when={move || count.get() == 0} children={move || empty()}/>
                </div>
            }
        });
        let root = view! {
            <div relative flex col min_h=0.0>
                {list}
                {empty}
                {load}
                {jump}
            </div>
        };
        self.style.apply(root).build(cx);
    }
}
