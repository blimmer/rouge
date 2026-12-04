use crate::controls::{Control, Store, segments};
use crate::frame::Frame;
use crate::stories::{Stories, Story, Wrap, slug};
use rouge::core::{
    AnyView, Appearance, BuildCx, Div, InputKind, Presentation, Role, Size, Styled, Theme, View,
    WidthClass, appearance, div, dynamic, pct, presentation, px, route, scroll, text, view,
    window_handle,
};
use rouge::persist::{persisted, provide_storage};
use rouge::reactive::{ReadSignal, Signal, batch, effect, memo, run_once, signal, untrack};
use rouge::widgets::tokens::{BAR_HEIGHT, Space};
use rouge::widgets::{
    ButtonVariant, CODE_FONT, SelectionState, UiStyles, button, fuzzy_filter, muted_text,
    scroll_view, search_field, tabs, tree_row,
};
use std::rc::Rc;

const SIDEBAR: f32 = 264.0;
const PANEL: f32 = 240.0;
const LABEL: f32 = 160.0;

pub struct Workbench {
    stories: Stories,
    chrome: bool,
}

impl Workbench {
    pub(crate) fn new(stories: Stories, chrome: bool) -> Workbench {
        Workbench { stories, chrome }
    }
}

#[derive(Clone, Copy)]
struct Environment {
    frame: Signal<Frame>,
    touch: Signal<bool>,
    dark: Signal<bool>,
}

impl View for Workbench {
    fn build(self, cx: &mut BuildCx<'_>) {
        let (stories, chrome) = (self.stories, self.chrome);
        let system = appearance().get_untracked() == Appearance::Dark;
        let environment = Environment {
            frame: signal(if chrome { stories.frame } else { Frame::Fit }),
            touch: signal(stories.touch || presentation().get_untracked().is_touch()),
            dark: signal(stories.dark.unwrap_or(system)),
        };
        if let Some(storage) = stories.storage.clone().filter(|_| chrome) {
            provide_storage(storage);
        }
        if chrome && stories.frame == Frame::Fit {
            persisted("frame", environment.frame);
        }
        if chrome && !stories.touch {
            persisted("touch", environment.touch);
        }
        if chrome && stories.dark.is_none() {
            persisted("dark", environment.dark);
        }
        let (theme, (light, dark)) = (Theme::current(), stories.palettes);
        effect(move || theme.set(if environment.dark.get() { dark } else { light }));
        let list: Rc<[Story]> = stories.list.into();
        let selected = if chrome {
            selection(&list)
        } else {
            signal(String::new())
        };
        let current = {
            let list = list.clone();
            move || {
                let found = selected.with(|slug| list.iter().find(|story| story.slug == *slug));
                found.or(list.first()).cloned()
            }
        };
        let title = {
            let current = current.clone();
            move || current().map_or_default(|story| story.name)
        };
        let (store, wrap) = (Store::new(), stories.wrap);
        let stage = stage(environment, move |presented| {
            mount(current.clone(), store, wrap.clone(), presented)
        });
        if !chrome {
            return stage.size_full().build(cx);
        }
        view! {
            <div size_full flex bg=Role::Canvas>
                {sidebar(stories.title, list, selected)}
                <div flex_1 min_w=0.0 flex col>
                    {toolbar(title, environment)}
                    {stage}
                    {panel(store)}
                </div>
            </div>
        }
        .build(cx);
    }
}

fn selection(list: &[Story]) -> Signal<String> {
    let (route, window) = (route(), window_handle());
    let linked = |path: String| path.trim_start_matches('/').to_owned();
    let first = list.first().map_or_default(|story| story.slug.clone());
    let start = linked(route.get_untracked());
    let selected = if start.is_empty() {
        persisted("story", signal(first))
    } else {
        signal(start)
    };
    effect(move || {
        let path = linked(route.get());
        if !path.is_empty() {
            selected.set_if_changed(path);
        }
    });
    effect(move || window.navigate(format!("/{}", selected.get())));
    selected
}

fn presented(environment: Environment, measured: Signal<Size>) -> ReadSignal<Presentation> {
    let window = presentation();
    let presented = signal(window.get_untracked());
    effect(move || {
        let framed = environment.frame.get().size();
        let size = framed.unwrap_or_else(|| measured.get());
        let width = if size.width > 0.0 {
            WidthClass::of(size)
        } else {
            window.get().width
        };
        let input = if environment.touch.get() {
            InputKind::Touch
        } else {
            InputKind::Pointer
        };
        presented.set_if_changed(Presentation { input, width });
    });
    presented.read_only()
}

fn mount(
    story: impl Fn() -> Option<Story> + 'static,
    values: Store,
    wrap: Option<Wrap>,
    presented: ReadSignal<Presentation>,
) -> impl View {
    let input = memo(move || presented.get().input);
    dynamic(move || -> AnyView {
        let Some(story) = story() else {
            values.shown.set(Vec::new());
            return muted_text("Add a story with Stories::story.".into()).into_any();
        };
        input.get();
        Presentation::provide(presented);
        let view = batch(|| {
            let controls = values.controls(&story.slug);
            untrack(|| run_once(|| (story.build)(controls)))
        });
        match &wrap {
            Some(wrap) => wrap(view),
            None => view,
        }
    })
}

fn stage<T: View>(
    environment: Environment,
    mounted: impl Fn(ReadSignal<Presentation>) -> T + 'static,
) -> Div {
    let (frame, measured) = (environment.frame, signal(Size::ZERO));
    let presented = presented(environment, measured);
    let fit = memo(move || frame.get().size().is_none());
    let side = move |side: fn(Size) -> f32| move || px(frame.get().size().map_or(0.0, side));
    let area = dynamic(move || -> AnyView {
        let stage = view! {
            <div flex items_center justify_center bg=Role::Canvas test_id="stage" track_size=measured
                 overflow_hidden>
                {mounted(presented)}
            </div>
        };
        if fit.get() {
            return stage.size_full().into_any();
        }
        let framed = view! {
            <scroll_view size_full>
                <scroll>
                    <div flex justify_center min_w=pct(100.0) p=Space::X6>
                        {stage.flex_none().w(side(|size| size.width)).h(side(|size| size.height))
                            .border(1.0).border_color(Role::Border)}
                    </div>
                </scroll>
            </scroll_view>
        };
        framed.into_any()
    });
    view! { <div flex_1 min_h=0.0 min_w=0.0 bg=Role::Chrome>{area}</div> }
}

fn sidebar(title: String, list: Rc<[Story]>, selected: Signal<String>) -> Div {
    let (query, closed) = (signal(String::new()), signal(Vec::<String>::new()));
    let rows = dynamic(move || {
        let (wanted, shut) = (query.get(), closed.get());
        let mut found = Vec::new();
        fuzzy_filter(&wanted, list.iter().map(|story| &story.name), &mut found);
        let mut groups: Vec<&str> = Vec::new();
        for index in &found {
            let group = list[*index].path().0;
            if !groups.contains(&group) {
                groups.push(group);
            }
        }
        let mut rows: Vec<AnyView> = Vec::new();
        for group in groups {
            let open = !wanted.is_empty() || !shut.iter().any(|name| name == group);
            if !group.is_empty() {
                rows.push(heading(group.to_owned(), open, closed));
            }
            let members = found.iter().map(|index| &list[*index]);
            let members = members.filter(|story| open && story.path().0 == group);
            rows.extend(members.map(|story| row(story, usize::from(!group.is_empty()), selected)));
        }
        if rows.is_empty() {
            let none = muted_text("No story matches.".into()).p(Space::X3);
            rows.push(none.into_any());
        }
        view! { <div flex col>{..rows}</div> }
    });
    view! {
        <div w=SIDEBAR flex_none flex col bg=Role::Chrome border_r=1.0 border_color=Role::BorderSubtle
             test_id="sidebar">
            <div flex col gap=Space::X3 p=Space::X3>
                <text title primary no_wrap>{title}</text>
                <search_field value=query placeholder="Find a story" test_id="search"/>
            </div>
            <scroll_view flex_1 min_h=0.0><scroll>{rows}</scroll></scroll_view>
        </div>
    }
}

fn heading(group: String, open: bool, closed: Signal<Vec<String>>) -> AnyView {
    let (id, label) = (format!("group-{}", slug(&group)), group.clone());
    let toggle = move || {
        closed.update(
            |closed| match closed.iter().position(|name| *name == group) {
                Some(at) => drop(closed.remove(at)),
                None => closed.push(group.clone()),
            },
        );
    };
    let row = view! {
        <tree_row label=label expanded=open test_id=id on_click={toggle.clone()} on_toggle=toggle/>
    };
    row.into_any()
}

fn row(story: &Story, depth: usize, selected: Signal<String>) -> AnyView {
    let (slug, picked, id) = (
        story.slug.clone(),
        story.slug.clone(),
        format!("story-{}", story.slug),
    );
    let selection = move || {
        if selected.with(|now| *now == slug) {
            SelectionState::Selected
        } else {
            SelectionState::None
        }
    };
    let row = view! {
        <tree_row label={story.path().1} depth=depth test_id=id selection=selection
                  on_click={move || selected.set(picked.clone())}/>
    };
    row.into_any()
}

fn toolbar(title: impl Fn() -> String + 'static, environment: Environment) -> Div {
    let frames = Frame::PRESETS.map(|frame| (frame, format!("{frame:?}")));
    let inputs = [(false, "Pointer".to_owned()), (true, "Touch".to_owned())];
    let appearances = [(false, "Light".to_owned()), (true, "Dark".to_owned())];
    view! {
        <div flex flex_none items_center justify_between gap=Space::X3 px=Space::X4 h=BAR_HEIGHT
             bg=Role::Chrome border_b=1.0 border_color=Role::BorderSubtle>
            <text body_strong primary no_wrap test_id="title">{title}</text>
            <div flex items_center gap=Space::X3>
                {segments("frame", environment.frame, frames)}
                {segments("input", environment.touch, inputs)}
                {segments("appearance", environment.dark, appearances)}
            </div>
        </div>
    }
}

fn panel(store: Store) -> impl View {
    view! {
        <tabs selected={signal(0)} tab=("Controls", move || controls(store.shown))
              tab=("Events", move || log(store.events)) test_id="panel" h=PANEL flex_none border_t=1.0
              border_color=Role::BorderSubtle bg=Role::Chrome/>
    }
}

fn controls(shown: Signal<Vec<Control>>) -> impl View {
    let rows = dynamic(move || {
        let controls = shown.get();
        if controls.is_empty() {
            return muted_text("This story has no controls.".into()).into_any();
        }
        let rows = controls.into_iter().map(|control| {
            view! {
                <div flex items_center gap=Space::X3>
                    <text small secondary font=CODE_FONT w=LABEL flex_none>{control.name}</text>
                    {(control.editor)()}
                </div>
            }
        });
        view! { <div flex col gap=Space::X3>{..rows}</div> }.into_any()
    });
    view! { <scroll_view size_full><scroll><div p=Space::X4>{rows}</div></scroll></scroll_view> }
}

fn log(events: Signal<Vec<String>>) -> impl View {
    let rows = dynamic(move || {
        let events = events.get();
        if events.is_empty() {
            return muted_text("Actions a story reports with Controls::action appear here.".into())
                .into_any();
        }
        let rows = events.into_iter().enumerate().map(|(index, event)| {
            view! { <text small primary font=CODE_FONT>{format!("{} {event}", index + 1)}</text> }
        });
        view! { <div flex col gap=Space::X1 test_id="events">{..rows}</div> }.into_any()
    });
    view! {
        <scroll_view size_full>
            <scroll>
                <div flex items_start justify_between gap=Space::X4 p=Space::X4>
                    {rows}
                    <button label="Clear" variant=ButtonVariant::Ghost test_id="clear-events"
                            on_click={move || events.set(Vec::new())}/>
                </div>
            </scroll>
        </scroll_view>
    }
}
