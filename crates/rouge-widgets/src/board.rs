use crate::components::icon_button;
use crate::icon::IconName;
use crate::tokens::{HAIRLINE, Space};
use crate::typography::UiStyles;
use crate::util::TestId;
use rouge_core::{
    Anchor, BuildCx, Cursor, DelegateStyle, DragPhase, FocusHandle, IntoProp, Key, Point, Prop,
    Rect, Role, Size, StyleDelta, Styled, View, anchor, component, div, each, focus_handle,
    modifiers, switch, text, view,
};
use rouge_reactive::{ReadSignal, Signal, effect, memo, signal};
use rouge_webview::{WebPage, web_view};

#[derive(Clone, Debug, PartialEq)]
pub struct Artboard {
    pub key: String,
    pub name: String,
    pub page: WebPage,
    focus: Option<FocusHandle>,
    awake: Option<ReadSignal<bool>>,
    selected: bool,
    anchor: Option<Anchor>,
}

impl Artboard {
    pub fn new(key: impl Into<String>, name: impl Into<String>, page: WebPage) -> Self {
        Self {
            key: key.into(),
            name: name.into(),
            page,
            focus: None,
            awake: None,
            selected: false,
            anchor: None,
        }
    }

    pub fn track_focus(mut self, focus: FocusHandle) -> Self {
        self.focus = Some(focus);
        self
    }

    pub fn awake(mut self, awake: ReadSignal<bool>) -> Self {
        self.awake = Some(awake);
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn anchor(mut self, anchor: Anchor) -> Self {
        self.anchor = Some(anchor);
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub offset: Point,
    pub zoom: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            offset: Point::ZERO,
            zoom: 1.0,
        }
    }
}

impl Camera {
    pub const MIN_ZOOM: f32 = 0.02;
    pub const MAX_ZOOM: f32 = 4.0;

    pub fn to_screen(self, world: Rect) -> Rect {
        world.scale(self.zoom).translate(self.offset)
    }

    pub fn to_world(self, screen: Point) -> Point {
        let p = screen - self.offset;
        Point::new(p.x / self.zoom, p.y / self.zoom)
    }

    pub fn panned(self, by: Point) -> Self {
        Self {
            offset: self.offset + by,
            ..self
        }
    }

    pub fn zoomed(self, factor: f32, about: Point) -> Self {
        let zoom = (self.zoom * factor).clamp(Self::MIN_ZOOM, Self::MAX_ZOOM);
        let world = self.to_world(about);
        Self {
            zoom,
            offset: about - Point::new(world.x * zoom, world.y * zoom),
        }
    }

    pub fn fitting(world: Rect, viewport: Size, margin: f32) -> Self {
        if world.is_empty() || viewport.width <= 0.0 || viewport.height <= 0.0 {
            return Self::default();
        }
        let fit = |room: f32, length| (room - 2.0 * margin).max(1.0) / length;
        let zoom = fit(viewport.width, world.size.width)
            .min(fit(viewport.height, world.size.height))
            .clamp(Self::MIN_ZOOM, Self::MAX_ZOOM);
        Self {
            zoom,
            offset: Point::new(viewport.width / 2.0, viewport.height / 2.0)
                - world.scale(zoom).center(),
        }
    }
}

pub struct Board {
    artboards: Prop<Vec<Artboard>>,
    camera: Option<Signal<Option<Camera>>>,
    reveal: Option<Signal<Option<String>>>,
    style: StyleDelta,
}

#[component]
pub fn board<T>(artboards: impl IntoProp<Vec<Artboard>, T>) -> Board {
    Board {
        artboards: artboards.into_prop(),
        camera: None,
        reveal: None,
        style: StyleDelta::default(),
    }
}

impl DelegateStyle for Board {
    fn style_target(&mut self) -> &mut (impl Styled + Default) {
        &mut self.style
    }
}

impl Board {
    pub fn camera(mut self, camera: Signal<Option<Camera>>) -> Self {
        self.camera = Some(camera);
        self
    }

    pub fn reveal(mut self, reveal: Signal<Option<String>>) -> Self {
        self.reveal = Some(reveal);
        self
    }
}

impl View for Board {
    fn build(self, cx: &mut BuildCx<'_>) {
        let placed = memo(move || arrange(self.artboards.get()));
        let bounds = memo(move || {
            placed.with(|items| {
                items
                    .iter()
                    .map(|(_, frame)| *frame)
                    .reduce(|a, b| a.union(&b))
                    .unwrap_or_default()
            })
        });
        let camera = self.camera.unwrap_or_else(|| signal(None));
        let viewport = anchor();
        let fit = move |world| {
            let size = viewport.size();
            camera.set(Some(Camera::fitting(world, size, MARGIN)));
        };
        let fit_all = move || fit(bounds.get_untracked());
        effect(move || {
            let size = viewport.size();
            if camera.with(Option::is_none)
                && size.width > 0.0
                && size.height > 0.0
                && !bounds.get().is_empty()
            {
                fit_all();
            }
        });
        if let Some(reveal) = self.reveal {
            effect(move || {
                let Some(key) = reveal.get() else { return };
                let size = viewport.size();
                if size.width <= 0.0 || size.height <= 0.0 {
                    return;
                }
                let frame = placed.with(|items| {
                    items
                        .iter()
                        .find(|(a, _)| a.key == key)
                        .map(|(_, frame)| *frame)
                });
                if let Some(frame) = frame {
                    let current = camera.get_untracked().unwrap_or_default().to_screen(frame);
                    let visible = Rect {
                        origin: Point::ZERO,
                        size,
                    };
                    if !visible.contains(current.origin)
                        || current.max().x > size.width
                        || current.max().y > size.height
                    {
                        fit(frame);
                    }
                    reveal.set(None);
                }
            });
        }
        let pan = move |delta| camera.update(|c| *c = Some(c.unwrap_or_default().panned(delta)));
        let zoom = move |factor, point| {
            let about = point - viewport.bounds().origin;
            camera.update(|c| *c = Some(c.unwrap_or_default().zoomed(factor, about)));
        };
        let step = move |factor| zoom(factor, viewport.bounds().center());
        let held = modifiers();
        let id = self.style.test_id.clone();
        let card_id = id.clone();
        let cards = each(
            move || placed.get(),
            |(a, _)| a.key.clone(),
            move |item| {
                let id = item.with_untracked(|(a, _)| card_id.part(format!("card-{}", a.key)));
                card(item, camera, fit, id)
            },
        );
        let root = view! {
            <div flex col bg=Role::Canvas on_key_down={move |e| {
                match &e.key {
                    Key::Character(k) if k == "+" || k == "=" => step(STEP),
                    Key::Character(k) if k == "-" => step(1.0 / STEP),
                    Key::Character(k) if k == "0" => fit_all(),
                    _ => return,
                }
                e.stop_propagation();
            }}>
                <div relative flex_1 min_h=0.0 overflow_hidden focusable cursor=Cursor::Grab anchor=viewport
                     on_drag={move |e| if e.phase == DragPhase::Move { pan(e.delta); }}
                     on_pinch={move |e| { e.stop_propagation(); zoom(e.scale, e.position); }}
                     on_scroll={move |e| {
                         e.stop_propagation();
                         let held = held.get_untracked();
                         if held.meta || held.ctrl { zoom((e.delta.y * 0.01).exp(), e.position); } else { pan(e.delta); }
                     }}>{cards}</div>
                <div flex flex_none justify_end items_center gap=Space::X1 p=Space::X1 bg=Role::Chrome>
                    <icon_button icon=IconName::Minus label="Zoom out" on_click={move || step(1.0 / STEP)} test_id?=id.part("zoom-out")/>
                    <text small secondary test_id?=id.part("zoom")>{move || format!("{:.0}%", camera.get().unwrap_or_default().zoom * 100.0)}</text>
                    <icon_button icon=IconName::Plus label="Zoom in" on_click={move || step(STEP)} test_id?=id.part("zoom-in")/>
                    <icon_button icon=IconName::Maximize label="Fit everything" on_click=fit_all test_id?=id.part("fit")/>
                </div>
            </div>
        };
        self.style.apply(root).build(cx);
    }
}

fn card(
    item: ReadSignal<(Artboard, Rect)>,
    camera: Signal<Option<Camera>>,
    fit: impl Fn(Rect) + 'static,
    id: Option<Prop<String>>,
) -> impl View {
    let focus = item
        .with_untracked(|(a, _)| a.focus)
        .unwrap_or_else(focus_handle);
    let name = move || item.with(|(a, _)| a.name.clone());
    let anchor = item.with_untracked(|(a, _)| a.anchor);
    let selected = move || item.with(|(a, _)| a.selected);
    let screen = memo(move || {
        camera
            .get()
            .unwrap_or_default()
            .to_screen(item.with(|(_, frame)| *frame))
    });
    let interactive =
        move || focus.is_focused() || item.with(|(a, _)| a.awake.is_some_and(|on| on.get()));
    let body = switch(
        move || item.with(|(a, _)| a.page),
        move |page| {
            view! {
                <web_view page absolute inset=0.0 interactive=interactive page_size=SIZE
                          fallback={|error| text(error.to_string())}/>
            }
        },
    );
    view! {
        <div absolute left={move || screen.get().origin.x} top={move || screen.get().origin.y}
             w={move || screen.get().size.width} h={move || screen.get().size.height} test_id?=id.clone() anchor?=anchor>
            <div absolute left=0.0 right=0.0 top=-22.0 h=22.0
                 on_activate={move || { fit(item.with_untracked(|(_, frame)| *frame)); focus.focus(); }}>
                <text small muted truncate test_id?=id.part("label")>{name}</text>
            </div>
            <div absolute inset=0.0 overflow_hidden flex items_center justify_center bg=Role::Surface
                 border=HAIRLINE border_color={move || if selected() || focus.is_focused() { Role::Accent } else { Role::BorderSubtle }}
                 access_label=name is_selected=selected track_focus=focus on_activate={move || focus.focus()}
                 on_key_down={move |e| if e.key == Key::Escape { e.stop_propagation(); focus.blur(); }}>
                {body}
            </div>
        </div>
    }
}

fn arrange(artboards: Vec<Artboard>) -> Vec<(Artboard, Rect)> {
    let limit = SIZE
        .width
        .max((artboards.len() as f32 * SIZE.width * SIZE.height).sqrt() * 2.4);
    let (mut cursor, mut height) = (Point::ZERO, 0.0_f32);
    artboards
        .into_iter()
        .map(|a| {
            if cursor.x > 0.0 && cursor.x + SIZE.width > limit {
                cursor = Point::new(0.0, cursor.y + height + ROW_GAP);
                height = 0.0;
            }
            let origin = cursor;
            cursor.x += SIZE.width + 160.0;
            height = height.max(SIZE.height);
            (a, Rect { origin, size: SIZE })
        })
        .collect()
}

const SIZE: Size = Size::new(1440.0, 900.0);
const MARGIN: f32 = 56.0;
const STEP: f32 = 1.25;
const ROW_GAP: f32 = 240.0;
