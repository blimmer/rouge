use super::clipboard::WebClipboard;
use super::dom_key;
use super::trace::PerformanceLayer;
use crate::app::{App, AppError, RootFn, WindowOptions};
use crate::changes::{TextInput, Tracked};
use crate::driver::{Compositing, Driver, Setup, connect};
use crate::platform::{LINE_SCROLL, css_cursor, default_menus, warn, web_engine, window_root};
use crate::profile::{ProfileSettings, subscribe};
use js_sys::{Array, Error as JsError, Function, Reflect};
use rouge_core::{
    Appearance, EditAction, Font, ImeEvent, InputKind, KeyConvention, KeyEvent, Menu, Modifiers,
    Pacing, Point, PointerButton, TouchPhase, Ui, WindowCommand, WindowId,
};
use rouge_reactive::Runtime;
use rouge_render::{Edges, Gpu, Warmup};
use std::cell::{Cell, OnceCell, RefCell};
use std::mem::{forget, replace, take};
use std::ops::Range;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    AddEventListenerOptions, ClipboardEvent, CompositionEvent, Document, DomRect, Element, Event,
    EventTarget, HtmlCanvasElement, HtmlElement, HtmlTextAreaElement, InputEvent, KeyboardEvent,
    MediaQueryList, PointerEvent, ResizeObserver, ResizeObserverBoxOptions, ResizeObserverEntry,
    ResizeObserverOptions, ResizeObserverSize, UrlSearchParams, WebGl2RenderingContext, WheelEvent,
    Window, console, window,
};
use web_time::Instant;
use wgpu::util::new_instance_with_webgpu_detection;
use wgpu::{
    Backends, Device, DeviceLostReason, Error as UncapturedError, Instance, InstanceDescriptor,
    Surface, SurfaceTarget,
};

const CANVAS_STYLE: &str = "display:block;touch-action:none;outline:none;\
    -webkit-tap-highlight-color:transparent;user-select:none;-webkit-user-select:none;";
const PAGE_STYLE: &str = "position:fixed;inset:0;width:100%;height:100%;";
const INPUT_STYLE: &str = "position:fixed;left:0;top:0;opacity:0;pointer-events:none;\
    width:1px;height:1px;padding:0;border:0;resize:none;font-size:16px;";

type Slot = Rc<OnceCell<Weak<Host>>>;

thread_local! {
    static HOSTS: RefCell<Vec<(u64, Weak<Host>)>> = const { RefCell::new(Vec::new()) };
    static NEXT_HOST: Cell<u64> = const { Cell::new(0) };
    static SHARED: RefCell<SharedGpu> = const {
        RefCell::new(SharedGpu {
            gpu: None,
            link: Link::Idle,
        })
    };
}

struct SharedGpu {
    gpu: Option<(u64, Instance, Gpu)>,
    link: Link,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Link {
    Idle,
    Running,
    Abandoned,
    Failed,
}

fn next_id() -> u64 {
    NEXT_HOST.replace(NEXT_HOST.get() + 1)
}

#[derive(Clone, Copy)]
enum Source {
    Page,
    Document,
    Canvas,
    Context,
    Input,
    Scheme,
    Resolution,
    Coarse,
    Viewport,
}

const PINCH_PER_PIXEL: f64 = 0.01;
const FRAME_MS: Range<f64> = 4.0..50.0;
const FRAME_SMOOTHING: f64 = 0.1;
const SPARE_WORK: f64 = 0.75;
const KEYBOARD_SLACK: f32 = 1.0;
const PAGE_EVENTS: &[&str] = &["resize", "scroll", "focus", "blur", "hashchange"];
const DOCUMENT_EVENTS: &[&str] = &["visibilitychange"];
const CANVAS_EVENTS: &[&str] = &[
    "pointerdown",
    "pointermove",
    "pointerup",
    "pointercancel",
    "lostpointercapture",
    "pointerleave",
    "contextmenu",
    "wheel",
    "keydown",
    "keyup",
    "copy",
    "cut",
    "paste",
];
const CONTEXT_EVENTS: &[&str] = &["webglcontextlost", "webglcontextrestored"];
const INPUT_EVENTS: &[&str] = &[
    "keydown",
    "keyup",
    "copy",
    "cut",
    "paste",
    "beforeinput",
    "input",
    "compositionstart",
    "compositionupdate",
    "compositionend",
];
const MEDIA_EVENTS: &[&str] = &["change"];
const VIEWPORT_EVENTS: &[&str] = &["resize", "scroll"];
const PROBE_STYLE: &str = "position:fixed;left:0;top:0;width:0;height:0;visibility:hidden;\
    pointer-events:none;padding:env(safe-area-inset-top) env(safe-area-inset-right) \
    env(safe-area-inset-bottom) env(safe-area-inset-left);";

fn host(id: u64) -> Option<Rc<Host>> {
    HOSTS.with_borrow(|hosts| {
        hosts
            .iter()
            .find(|(host, _)| *host == id)
            .and_then(|(_, host)| host.upgrade())
    })
}

fn wake(id: u64) {
    let Some(waking) = host(id).map(|host| host.waking.replace(true)) else {
        return;
    };
    if waking {
        return;
    }
    spawn_local(async move {
        if let Some(host) = host(id) {
            host.waking.set(false);
            host.update(|_, _| {});
        }
    });
}

impl From<JsValue> for AppError {
    fn from(value: JsValue) -> Self {
        AppError::Browser(
            value
                .as_string()
                .or_else(|| {
                    value
                        .dyn_ref::<JsError>()
                        .map(|error| String::from(error.message()))
                })
                .unwrap_or_else(|| format!("{value:?}")),
        )
    }
}

pub struct Mounted {
    _hosts: Vec<Rc<Host>>,
}

pub(crate) fn run(app: App) -> Result<(), AppError> {
    spawn_local(async move {
        match mount_windows(app).await {
            Ok(hosts) => forget(hosts),
            Err((canvas, error)) => report(canvas.as_deref(), &error),
        }
    });
    Ok(())
}

pub(crate) async fn mount(app: App) -> Result<Mounted, AppError> {
    mount_windows(app)
        .await
        .map(|hosts| Mounted { _hosts: hosts })
        .map_err(|(_, error)| error)
}

async fn mount_windows(app: App) -> Result<Vec<Rc<Host>>, (Option<String>, AppError)> {
    let bar = !app.menus.is_empty();
    let menus = default_menus(app.menus);
    let params = window()
        .and_then(|window| window.location().search().ok())
        .and_then(|search| UrlSearchParams::new_with_str(&search).ok());
    let settings = ProfileSettings::read(|name| params.as_ref()?.get(name));
    if settings.trace.is_some() {
        subscribe(PerformanceLayer);
    }
    let backends = params
        .as_ref()
        .and_then(|params| params.get("rouge_backend"))
        .map(|names| Backends::from_comma_list(&names))
        .filter(|backends| !backends.is_empty())
        .unwrap_or_default();
    let mut hosts = Vec::with_capacity(app.windows.len());
    for (options, root) in app.windows {
        let canvas = options.canvas.clone();
        let (fonts, warmup) = (&app.fonts, &app.warmup);
        let host = Host::mount(
            options, root, &menus, bar, backends, fonts, warmup, &settings,
        )
        .await;
        hosts.push(host.map_err(|error| (canvas, error))?);
    }
    Ok(hosts)
}

async fn link(
    canvas: &HtmlCanvasElement,
    backends: Backends,
    warmup: &Warmup,
) -> Result<(u64, Gpu, Surface<'static>), AppError> {
    let target = SurfaceTarget::Canvas(canvas.clone());
    let cached = SHARED.with_borrow(|shared| shared.gpu.clone());
    let existing = cached
        .as_ref()
        .map(|(id, _, gpu)| (*id, gpu.device.clone()));
    let mut shared = cached.map(|(_, instance, gpu)| (instance, gpu));
    let instance = async {
        let mut descriptor = InstanceDescriptor::new_without_display_handle();
        descriptor.backends = backends;
        new_instance_with_webgpu_detection(descriptor).await
    };
    let (gpu, surface) = connect(&mut shared, instance, target, warmup).await?;
    let device = match existing {
        Some((id, device)) if device == gpu.device => id,
        _ => {
            let id = next_id();
            watch_device(id, &gpu.device);
            id
        }
    };
    if let Some((instance, cached)) = shared {
        SHARED.with_borrow_mut(|slot| {
            if slot.gpu.is_none() && slot.link != Link::Abandoned {
                slot.gpu = Some((device, instance, cached));
            }
        });
    }
    Ok((device, gpu, surface))
}

fn hosts_for(device: u64) -> Vec<Rc<Host>> {
    HOSTS.with_borrow(|hosts| {
        hosts
            .iter()
            .filter_map(|(_, host)| host.upgrade())
            .filter(|host| host.device.get() == Some(device))
            .collect()
    })
}

fn watch_device(id: u64, device: &Device) {
    device.set_device_lost_callback(move |reason, message| {
        if matches!(reason, DeviceLostReason::Destroyed) {
            return;
        }
        warn(&format!("the GPU device was lost: {message}"));
        evict(Some(id));
        for host in hosts_for(id) {
            host.lose();
        }
        recover();
    });
    device.on_uncaptured_error(Arc::new(move |error| {
        let hosts = hosts_for(id);
        if hosts.is_empty() || hosts.iter().any(|host| host.context_lost()) {
            return;
        }
        let message = format!("wgpu error: {error}");
        let bug = matches!(error, UncapturedError::Validation { .. });
        assert!(!(bug && cfg!(debug_assertions)), "{message}");
        warn(&message);
    }));
}

fn evict(device: Option<u64>) {
    let forgotten = SHARED.with_borrow_mut(|shared| {
        if shared.link == Link::Running {
            shared.link = Link::Abandoned;
        }
        shared.gpu.take_if(|(id, ..)| Some(*id) == device)
    });
    drop(forgotten);
}

fn recover() {
    SHARED.with_borrow_mut(|shared| {
        if shared.link == Link::Failed {
            shared.link = Link::Idle;
        }
    });
    relink();
}

fn relink() {
    if SHARED.with_borrow(|shared| shared.link != Link::Idle) {
        return;
    }
    let waiting = HOSTS.with_borrow(|hosts| {
        hosts
            .iter()
            .filter_map(|(_, host)| host.upgrade())
            .find(|host| host.linkable() && !host.document.hidden())
    });
    let Some(waiting) = waiting else { return };
    SHARED.with_borrow_mut(|shared| shared.link = Link::Running);
    let (id, canvas, backends, warmup) = (
        waiting.id,
        waiting.canvas.clone(),
        waiting.backends,
        waiting.warmup.clone(),
    );
    spawn_local(async move {
        let linked = link(&canvas, backends, &warmup).await;
        let finished = SHARED.with_borrow_mut(|shared| replace(&mut shared.link, Link::Idle));
        let mut failed = false;
        if let Some(host) = host(id).filter(|host| finished == Link::Running && host.linkable()) {
            host.update(|host, state| {
                match linked.and_then(|(device, gpu, surface)| {
                    state.driver.reconnect(&gpu, surface)?;
                    Ok(device)
                }) {
                    Ok(device) => {
                        host.warmed.set(false);
                        host.resized.set(true);
                        host.device.set(Some(device));
                    }
                    Err(error) => {
                        warn(&format!("could not reconnect to the GPU: {error}"));
                        failed = true;
                    }
                }
            });
        }
        if failed {
            SHARED.with_borrow_mut(|shared| shared.link = Link::Failed);
        } else {
            relink();
        }
    });
}

fn report(canvas: Option<&str>, error: &AppError) {
    console::error_1(&format!("rouge: {error}").into());
    let Some(document) = window().and_then(|window| window.document()) else {
        return;
    };
    let Ok(message) = document.create_element("p") else {
        return;
    };
    message.set_text_content(Some(&format!("This app could not start: {error}")));
    let _ = message.set_attribute("role", "alert");
    let parent = canvas
        .and_then(|id| document.get_element_by_id(id))
        .and_then(|element| element.parent_element())
        .or_else(|| document.body().map(Element::from));
    if let Some(parent) = parent {
        let _ = parent.append_child(&message);
    }
}

struct Listener {
    target: EventTarget,
    names: &'static [&'static str],
    closure: Closure<dyn FnMut(Event)>,
}

impl Listener {
    fn new(
        slot: &Slot,
        target: EventTarget,
        source: Source,
        names: &'static [&'static str],
    ) -> Result<Listener, AppError> {
        let closure: Closure<dyn FnMut(Event)> =
            Closure::new(bind(slot, move |host, event: Event| match source {
                Source::Context => host.context(&event),
                _ => host.update(|host, state| host.event(state, source, &event)),
            }));
        let options = AddEventListenerOptions::new();
        options.set_passive(false);
        for name in names {
            target.add_event_listener_with_callback_and_add_event_listener_options(
                name,
                closure.as_ref().unchecked_ref(),
                &options,
            )?;
        }
        Ok(Listener {
            target,
            names,
            closure,
        })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        for name in self.names {
            let _ = self
                .target
                .remove_event_listener_with_callback(name, self.closure.as_ref().unchecked_ref());
        }
    }
}

struct State {
    driver: Driver,
    tracked: Tracked,
    compositor: Compositing,
    pressed: bool,
    composing: bool,
    touch: Option<i32>,
    last_frame: Option<f64>,
    frame_ms: f64,
    work_ms: f64,
    target: Option<Instant>,
    commands: Vec<WindowCommand>,
}

impl State {
    fn tick(&mut self, time: f64, chained: bool) -> Duration {
        let last = self.last_frame.replace(time);
        let spare = self.work_ms < self.frame_ms * SPARE_WORK;
        if let Some(last) = last.filter(|_| chained && spare) {
            let delta = time - last;
            if FRAME_MS.contains(&delta) {
                self.frame_ms += (delta - self.frame_ms) * FRAME_SMOOTHING;
            }
        }
        self.interval()
    }

    fn interval(&self) -> Duration {
        Duration::from_secs_f64(self.frame_ms / 1000.0)
    }

    fn target(&mut self, time: f64, now: f64) -> Instant {
        let wall = Instant::now();
        let age = Duration::from_secs_f64(((now - time) / 1000.0).max(0.0));
        let target = wall.checked_sub(age).unwrap_or(wall) + self.interval();
        *self
            .target
            .insert(self.target.map_or(target, |last| last.max(target)))
    }
}

struct Host {
    window: Window,
    document: Document,
    canvas: HtmlCanvasElement,
    input: HtmlTextAreaElement,
    probe: Element,
    state: RefCell<State>,
    id: u64,
    waking: Cell<bool>,
    runtime: Runtime,
    clipboard: WebClipboard,
    frame: Cell<Option<i32>>,
    chained: Cell<bool>,
    warmed: Cell<bool>,
    timer: Cell<Option<i32>>,
    wake: Closure<dyn FnMut()>,
    rect: RefCell<Option<DomRect>>,
    pixels: Cell<(u32, u32)>,
    resized: Cell<bool>,
    editable: Cell<bool>,
    animate: Closure<dyn FnMut(f64)>,
    observer: ResizeObserver,
    backends: Backends,
    warmup: Warmup,
    device: Cell<Option<u64>>,
    _measured: Closure<dyn FnMut(Array)>,
    _listeners: Vec<Listener>,
}

impl Drop for Host {
    fn drop(&mut self) {
        self.observer.disconnect();
        if let Some(frame) = self.frame.take() {
            let _ = self.window.cancel_animation_frame(frame);
        }
        if let Some(timer) = self.timer.take() {
            self.window.clear_timeout_with_handle(timer);
        }
        self.input.remove();
        self.probe.remove();
        HOSTS.with_borrow_mut(|hosts| hosts.retain(|(host, _)| *host != self.id));
    }
}

impl Host {
    #[allow(clippy::too_many_arguments)]
    async fn mount(
        options: WindowOptions,
        root: RootFn,
        menus: &[Menu],
        bar: bool,
        backends: Backends,
        fonts: &[Font],
        warmup: &Warmup,
        settings: &ProfileSettings,
    ) -> Result<Rc<Host>, AppError> {
        let window = window().ok_or_else(|| missing("window"))?;
        let document = window.document().ok_or_else(|| missing("document"))?;
        let canvas = canvas(&document, options.canvas.as_deref())?;
        let (device, gpu, surface) = link(&canvas, backends, warmup).await?;
        let input = textarea(&document)?;
        let probe = probe(&document)?;
        canvas.set_tab_index(0);
        let rect = canvas.get_bounding_client_rect();
        let scale = window.device_pixel_ratio();
        let pixels = physical(rect.width(), rect.height(), scale);
        let clipboard = WebClipboard::default();
        let slot = Slot::default();
        let id = next_id();
        let runtime = Runtime::with_waker(move || wake(id));
        let compositor = Compositing::inline(&gpu, move || wake(id));
        let driver = {
            let _entered = runtime.enter();
            let title = options.title;
            let engine = web_engine(canvas.clone());
            let bar = if bar { menus.to_vec() } else { Vec::new() };
            let setup = Setup {
                pixels,
                scale: scale as f32,
                interval: Duration::from_secs_f64(1.0 / 60.0),
                pacing: Pacing::Host,
                epoch: compositor.epoch,
                appearance: appearance(&window),
                input: input_kind(&window),
                convention: convention(&window),
                menus,
                fonts,
                system_fonts: false,
                profile: settings,
            };
            let (mut driver, target) = Driver::open(
                WindowId(0),
                &gpu,
                surface,
                setup,
                compositor.messages.clone(),
                clipboard.clone(),
                move || window_root(title, bar, false, root, engine),
            )?;
            driver.attach(target);
            driver.ui().set_route(route(&window));
            driver
        };
        let animate = Closure::new(bind(&slot, Host::draw));
        let timed = bind(&slot, |host, ()| {
            host.timer.set(None);
            host.update(|_, _| {});
        });
        let wake = Closure::new(move || timed(()));
        let measured: Closure<dyn FnMut(Array)> =
            Closure::new(bind(&slot, |host, entries: Array| host.observe(&entries)));
        let observer = ResizeObserver::new(measured.as_ref().unchecked_ref())?;
        let listeners = listeners(&slot, &window, &document, &canvas, &input)?;
        let host = Rc::new(Host {
            id,
            waking: Cell::new(false),
            window,
            document,
            canvas,
            input,
            probe,
            state: RefCell::new(State {
                driver,
                tracked: Tracked::default(),
                compositor,
                pressed: false,
                composing: false,
                touch: None,
                last_frame: None,
                frame_ms: 1000.0 / 60.0,
                work_ms: 0.0,
                target: None,
                commands: Vec::new(),
            }),
            runtime,
            clipboard,
            frame: Cell::new(None),
            chained: Cell::new(false),
            warmed: Cell::new(false),
            timer: Cell::new(None),
            wake,
            rect: RefCell::new(Some(rect)),
            pixels: Cell::new(pixels),
            resized: Cell::new(true),
            editable: Cell::new(false),
            animate,
            observer,
            backends,
            warmup: warmup.clone(),
            device: Cell::new(Some(device)),
            _measured: measured,
            _listeners: listeners,
        });
        let _ = slot.set(Rc::downgrade(&host));
        HOSTS.with_borrow_mut(|hosts| hosts.push((id, Rc::downgrade(&host))));
        let options = ResizeObserverOptions::new();
        options.set_box(ResizeObserverBoxOptions::DevicePixelContentBox);
        let observe: Function = field(&host.observer, "observe").dyn_into()?;
        if observe
            .call2(&host.observer, &host.canvas, &options)
            .is_err()
        {
            host.observer.observe(&host.canvas);
        }
        host.update(Host::inset);
        Ok(host)
    }

    fn update(&self, change: impl FnOnce(&Host, &mut State)) {
        let _entered = self.runtime.enter();
        let Ok(mut state) = self.state.try_borrow_mut() else {
            return;
        };
        change(self, &mut state);
        let live = self.live();
        if live && !self.document.hidden() {
            drop(state);
            self.schedule();
            return;
        }
        if !live {
            state.driver.refresh();
        }
        self.commands(&mut state);
        let due = self.due(&mut state);
        let interval = state.interval();
        drop(state);
        self.schedule_at(due, interval);
    }

    fn schedule_at(&self, due: Option<Instant>, interval: Duration) {
        if let Some(timer) = self.timer.take() {
            self.window.clear_timeout_with_handle(timer);
        }
        let Some(due) = due else { return };
        let delay = due.saturating_duration_since(Instant::now());
        if delay <= interval {
            self.schedule();
            return;
        }
        let callback = self.wake.as_ref().unchecked_ref();
        let millis = (delay.saturating_sub(interval))
            .as_millis()
            .try_into()
            .unwrap_or(i32::MAX);
        self.timer.set(
            self.window
                .set_timeout_with_callback_and_timeout_and_arguments_0(callback, millis)
                .ok(),
        );
    }

    fn schedule(&self) {
        if self.frame.get().is_none() && !self.document.hidden() && self.live() {
            let callback = self.animate.as_ref().unchecked_ref();
            self.frame
                .set(self.window.request_animation_frame(callback).ok());
        }
    }

    fn commands(&self, state: &mut State) {
        let mut commands = take(&mut state.commands);
        state.driver.commands(&mut commands);
        for command in commands.drain(..) {
            match command {
                WindowCommand::SetTitle(title) => self.document.set_title(&title),
                WindowCommand::Navigate(path) => {
                    let _ = self.window.location().set_hash(&path);
                }
                WindowCommand::Focus => {
                    let _ = self.canvas.focus();
                }
                _ => {}
            }
        }
        state.commands = commands;
    }

    fn due(&self, state: &mut State) -> Option<Instant> {
        if self.document.hidden() {
            return None;
        }
        let now = Instant::now();
        if self.resized.get() {
            return Some(now);
        }
        state.driver.next_wake(&mut state.compositor, now)
    }

    fn invalidate_rect(&self) {
        self.rect.replace(None);
    }

    fn rect(&self) -> DomRect {
        self.rect
            .borrow_mut()
            .get_or_insert_with(|| self.canvas.get_bounding_client_rect())
            .clone()
    }

    fn zoom(&self, ui: &Ui) -> f64 {
        f64::from(ui.scale()) / self.window.device_pixel_ratio()
    }

    fn local(&self, event: &JsValue, ui: &Ui) -> Point {
        let rect = self.rect();
        let zoom = self.zoom(ui);
        let axis = |name: &str, origin: f64| {
            ((field(event, name).as_f64().unwrap_or_default() - origin) / zoom) as f32
        };
        Point::new(axis("clientX", rect.left()), axis("clientY", rect.top()))
    }

    fn observe(&self, entries: &Array) {
        self.invalidate_rect();
        let Some(entry) = entries
            .iter()
            .last()
            .and_then(|entry| entry.dyn_into::<ResizeObserverEntry>().ok())
        else {
            return;
        };
        let exact = field(&entry, "devicePixelContentBoxSize")
            .dyn_into::<Array>()
            .ok()
            .and_then(|sizes| sizes.get(0).dyn_into::<ResizeObserverSize>().ok());
        let rect = entry.content_rect();
        self.pixels.set(match exact {
            Some(size) => physical(size.inline_size(), size.block_size(), 1.0),
            None => physical(
                rect.width(),
                rect.height(),
                self.window.device_pixel_ratio(),
            ),
        });
        self.resized.set(true);
        self.schedule();
    }

    fn draw(&self, time: f64) {
        self.frame.set(None);
        if !self.live() || self.document.hidden() {
            return;
        }
        let chained = self.chained.replace(false);
        let _entered = self.runtime.enter();
        let Ok(mut state) = self.state.try_borrow_mut() else {
            self.schedule();
            return;
        };
        let started = Instant::now();
        let interval = state.tick(time, chained);
        let now = self.window.performance().map_or(time, |clock| clock.now());
        let target = state.target(time, now);
        state.driver.configure(|config| config.interval = interval);
        if self.resized.take() {
            let scale = self.window.device_pixel_ratio() as f32;
            if let Some((width, height)) = state.driver.resize(self.pixels.get(), scale) {
                if self.canvas.width() != width {
                    self.canvas.set_width(width);
                }
                if self.canvas.height() != height {
                    self.canvas.set_height(height);
                }
            }
        }
        self.commands(&mut state);
        let (_, next_wake) = {
            let State {
                driver, compositor, ..
            } = &mut *state;
            driver.turn(compositor, Instant::now(), target, true)
        };
        if !self.warmed.get() && state.driver.has_presented() {
            self.warmed.set(true);
            self.warm_soon();
        }
        let due = if self.resized.get() {
            Some(Instant::now())
        } else {
            next_wake
        };
        let input = self.sync(&mut state);
        state.work_ms = started.elapsed().as_secs_f64() * 1000.0;
        drop(state);
        self.place_input(input, false);
        self.schedule_at(due, interval);
        self.chained.set(self.frame.get().is_some());
    }

    fn warm_soon(&self) {
        let id = self.id;
        let warm = Closure::once_into_js(move || {
            if let Some(host) = host(id).filter(|host| host.live()) {
                host.update(|_, state| state.compositor.finish_warmup());
            }
        });
        let _ = (self.window)
            .set_timeout_with_callback_and_timeout_and_arguments_0(warm.unchecked_ref(), 0);
    }

    fn sync(&self, state: &mut State) -> Option<TextInput> {
        let changes = state.tracked.changes(state.driver.ui());
        if let Some(cursor) = changes.cursor {
            let _ = self
                .canvas
                .style()
                .set_property("cursor", css_cursor(cursor));
        }
        changes.text_input
    }

    fn place_input(&self, input: Option<TextInput>, focus: bool) {
        if let Some(input) = input {
            self.editable.set(matches!(input, TextInput::On { .. }));
            if let TextInput::On { area: Some(area) } = input {
                let rect = self.rect();
                let ratio = self.window.device_pixel_ratio();
                let _ = self.input.style().set_property(
                    "transform",
                    &format!(
                        "translate({}px,{}px)",
                        rect.left() + f64::from(area.origin.x) / ratio,
                        rect.top() + f64::from(area.origin.y + area.size.height) / ratio
                    ),
                );
            }
        }
        let (from, to): (&HtmlElement, &HtmlElement) = if self.editable.get() {
            (&self.canvas, &self.input)
        } else {
            (&self.input, &self.canvas)
        };
        let active = self.document.active_element();
        if focus || active.is_some_and(|active| &active == from.as_ref()) {
            let _ = to.focus();
        }
    }

    fn event(&self, state: &mut State, source: Source, event: &Event) {
        let name = event.type_();
        let name = name.as_str();
        match (source, name) {
            (Source::Page, "resize" | "scroll") => {
                self.invalidate_rect();
                self.inset(state);
            }
            (Source::Viewport, _) => self.inset(state),
            (Source::Coarse, _) => state.driver.ui().set_input(input_kind(&self.window)),
            (Source::Page, "focus") => state.driver.ui().set_focused(true),
            (Source::Page, "blur") if !self.document.has_focus().unwrap_or(false) => {
                self.blur(state);
            }
            (Source::Page, "hashchange") => state.driver.ui().set_route(route(&self.window)),
            (Source::Document, _) => self.visibility(state),
            (Source::Scheme, _) => state.driver.ui().set_appearance(appearance(&self.window)),
            (Source::Resolution, _) => {
                self.invalidate_rect();
                self.resized.set(true);
                self.inset(state);
            }
            (Source::Canvas, "pointerleave") => Self::leave(state, event),
            (Source::Canvas, "contextmenu") => event.prevent_default(),
            (Source::Canvas, "wheel") if let Some(event) = event.dyn_ref() => {
                self.wheel(state, event);
            }
            (Source::Canvas, _)
                if (name.starts_with("pointer") || name == "lostpointercapture")
                    && let Some(event) = event.dyn_ref() =>
            {
                self.pointer(state, name, event);
            }
            (_, "keydown" | "keyup") if let Some(event) = event.dyn_ref() => {
                self.key(state, name, event);
            }
            (_, "copy" | "cut" | "paste") if let Some(event) = event.dyn_ref() => {
                self.clipboard_event(state, name, event);
            }
            (Source::Input, "beforeinput") if let Some(event) = event.dyn_ref() => {
                Self::before_input(state, event);
            }
            (Source::Input, "input") => self.inserted(state, event),
            (Source::Input, _) if let Some(event) = event.dyn_ref() => {
                self.compose(state, name, event);
            }
            _ => {}
        }
    }

    fn blur(&self, state: &mut State) {
        state.composing = false;
        state.touch = None;
        self.input.set_value("");
        let ui = state.driver.ui();
        ui.set_focused(false);
        ui.clear_focus();
    }

    fn inset(&self, state: &mut State) {
        let (rect, viewport) = (self.rect(), visual_viewport(&self.window));
        let page = (
            pixels(&self.window.inner_width()),
            pixels(&self.window.inner_height()),
        );
        let style = self.window.get_computed_style(&self.probe).ok().flatten();
        let padding = |side: &str| {
            let value = style
                .as_ref()
                .and_then(|style| style.get_property_value(side).ok());
            value.map_or(0.0, |value| length(&value))
        };
        let reach = |inset: f64, gap: f64| (inset - gap).max(0.0) as f32;
        let insets = Edges {
            top: reach(padding("padding-top"), rect.top()),
            right: reach(padding("padding-right"), page.0 - rect.right()),
            bottom: reach(padding("padding-bottom"), page.1 - rect.bottom()),
            left: reach(padding("padding-left"), rect.left()),
        };
        let shown = viewport.map_or(page.1, |(top, height)| top + height);
        let keyboard = reach(rect.bottom().min(page.1), shown);
        let ui = state.driver.ui();
        ui.set_safe_area(insets);
        ui.set_keyboard_inset(if keyboard > KEYBOARD_SLACK {
            keyboard
        } else {
            0.0
        });
    }

    fn visibility(&self, state: &mut State) {
        let visible = !self.document.hidden();
        state.driver.ui().set_visible(visible);
        if visible {
            self.resized.set(true);
            recover();
        }
    }

    fn live(&self) -> bool {
        self.device.get().is_some()
    }

    fn linkable(&self) -> bool {
        !self.live() && !self.context_lost()
    }

    fn context_lost(&self) -> bool {
        self.canvas
            .get_context("webgl2")
            .ok()
            .flatten()
            .and_then(|context| context.dyn_into::<WebGl2RenderingContext>().ok())
            .is_some_and(|gl| gl.is_context_lost())
    }

    fn context(&self, event: &Event) {
        match event.type_().as_str() {
            "webglcontextlost" => {
                event.prevent_default();
                self.lose();
            }
            "webglcontextrestored" => recover(),
            _ => {}
        }
    }

    fn lose(&self) {
        evict(self.device.take());
        if let Some(frame) = self.frame.take() {
            let _ = self.window.cancel_animation_frame(frame);
        }
        wake(self.id);
    }

    fn leave(state: &mut State, event: &Event) {
        let touch = event
            .dyn_ref::<PointerEvent>()
            .is_some_and(|event| event.pointer_type() == "touch");
        if !touch && state.touch.is_none() {
            state.driver.ui().pointer_left();
        }
    }

    fn pointer(&self, state: &mut State, name: &str, event: &PointerEvent) {
        let ui = state.driver.ui();
        let position = self.local(event, ui);
        ui.set_modifiers(modifiers(event));
        match event.pointer_type().as_str() {
            "touch" => ui.set_input(InputKind::Touch),
            "mouse" => ui.set_input(InputKind::Pointer),
            _ => {}
        }
        if event.pointer_type() == "touch" {
            self.touch(state, name, event, position);
            return;
        }
        if matches!(name, "pointercancel" | "lostpointercapture") {
            if replace(&mut state.pressed, false) || name == "pointercancel" {
                ui.pointer_cancel();
            }
            return;
        }
        ui.pointer_moved(position);
        let button = match event.button() {
            0 => PointerButton::Primary,
            1 => PointerButton::Middle,
            2 => PointerButton::Secondary,
            -1 => return,
            other => PointerButton::Other(other as u16),
        };
        match name {
            "pointerdown" => {
                state.pressed = true;
                ui.pointer_down(button);
                let _ = self.canvas.set_pointer_capture(event.pointer_id());
                self.place_input(self.sync(state), true);
                event.prevent_default();
            }
            "pointerup" => {
                state.pressed = false;
                ui.pointer_up(button);
            }
            _ => {}
        }
    }

    fn touch(&self, state: &mut State, name: &str, event: &PointerEvent, position: Point) {
        if !event.is_primary() {
            return;
        }
        let phase = match name {
            "pointerdown" => TouchPhase::Start,
            "pointermove" if state.touch.is_some() => TouchPhase::Move,
            "pointerup" => TouchPhase::End,
            "pointercancel" | "lostpointercapture" => TouchPhase::Cancel,
            _ => return,
        };
        if phase == TouchPhase::Start {
            state.touch = Some(event.pointer_id());
            let _ = self.canvas.set_pointer_capture(event.pointer_id());
        } else if matches!(phase, TouchPhase::End | TouchPhase::Cancel)
            && state.touch.take().is_none()
        {
            return;
        }
        state.driver.ui().touch(phase, position);
        event.prevent_default();
        if phase == TouchPhase::End {
            self.place_input(self.sync(state), true);
        }
    }

    fn wheel(&self, state: &mut State, event: &WheelEvent) {
        let unit = match event.delta_mode() {
            WheelEvent::DOM_DELTA_LINE => f64::from(LINE_SCROLL),
            WheelEvent::DOM_DELTA_PAGE => self.rect().height(),
            _ => 1.0,
        };
        let ui = state.driver.ui();
        let position = self.local(event, ui);
        ui.pointer_moved(position);
        if event.ctrl_key() {
            let scale = (-event.delta_y() * unit * PINCH_PER_PIXEL).exp() as f32;
            if ui.pinch(scale) {
                event.prevent_default();
            }
            return;
        }
        let unit = unit / self.zoom(ui);
        if ui.scroll(Point::new(
            (-event.delta_x() * unit) as f32,
            (-event.delta_y() * unit) as f32,
        )) {
            event.prevent_default();
        }
    }

    fn key(&self, state: &mut State, name: &str, event: &KeyboardEvent) {
        if event.is_composing() || state.composing {
            return;
        }
        let ui = state.driver.ui();
        let modifiers = modifiers(event);
        if ui.convention().command(modifiers)
            && ui.accepts_text()
            && matches!(event.key().to_ascii_lowercase().as_str(), "x" | "c" | "v")
        {
            return;
        }
        let mut key = KeyEvent::new(dom_key(&event.key(), &event.code(), event.shift_key()))
            .with_modifiers(modifiers);
        key.repeat = event.repeat();
        let handled = if name == "keydown" {
            ui.key_down(key)
        } else {
            ui.key_up(key)
        };
        if handled {
            event.prevent_default();
        }
        self.place_input(self.sync(state), false);
    }

    fn before_input(state: &mut State, event: &InputEvent) {
        if state.composing || event.is_composing() || !inserts(event) || !event.cancelable() {
            return;
        }
        if let Some(data) = event.data() {
            state.driver.ui().ime(ImeEvent::Commit(data));
            event.prevent_default();
        }
    }

    fn inserted(&self, state: &mut State, event: &Event) {
        if state.composing {
            return;
        }
        if event.dyn_ref::<InputEvent>().is_some_and(inserts) {
            let text = self.input.value();
            if !text.is_empty() {
                state.driver.ui().ime(ImeEvent::Commit(text));
            }
        }
        self.input.set_value("");
    }

    fn compose(&self, state: &mut State, name: &str, event: &CompositionEvent) {
        let text = event.data().unwrap_or_default();
        state.composing |= name == "compositionstart";
        if !state.composing {
            return;
        }
        let ui = state.driver.ui();
        if name == "compositionend" {
            state.composing = false;
            ui.ime(if text.is_empty() {
                ImeEvent::Preedit { text, cursor: None }
            } else {
                ImeEvent::Commit(text)
            });
            self.input.set_value("");
        } else {
            let end = text.len();
            ui.ime(ImeEvent::Preedit {
                text,
                cursor: Some((end, end)),
            });
        }
    }

    fn clipboard_event(&self, state: &mut State, name: &str, event: &ClipboardEvent) {
        let Some(data) = event.clipboard_data() else {
            return;
        };
        let ui = state.driver.ui();
        let handled = if name == "paste" {
            let Ok(text) = data.get_data("text/plain") else {
                return;
            };
            self.clipboard
                .paste_from(text, || ui.dispatch_action(EditAction::Paste))
        } else {
            let action = if name == "cut" {
                EditAction::Cut
            } else {
                EditAction::Copy
            };
            self.clipboard
                .copy_into(|| ui.dispatch_action(action))
                .is_some_and(|text| data.set_data("text/plain", &text).is_ok())
        };
        if handled {
            event.prevent_default();
        }
    }
}

fn bind<T: 'static>(slot: &Slot, action: impl Fn(&Host, T) + 'static) -> impl Fn(T) + 'static {
    let slot = slot.clone();
    move |value| {
        if let Some(host) = slot.get().and_then(Weak::upgrade) {
            action(&host, value);
        }
    }
}

fn listeners(
    slot: &Slot,
    window: &Window,
    document: &Document,
    canvas: &HtmlCanvasElement,
    input: &HtmlTextAreaElement,
) -> Result<Vec<Listener>, AppError> {
    let resolution = format!("(resolution: {}dppx)", window.device_pixel_ratio());
    let mut table: Vec<(EventTarget, Source, &'static [&'static str])> = vec![
        (window.clone().into(), Source::Page, PAGE_EVENTS),
        (document.clone().into(), Source::Document, DOCUMENT_EVENTS),
        (canvas.clone().into(), Source::Canvas, CANVAS_EVENTS),
        (canvas.clone().into(), Source::Context, CONTEXT_EVENTS),
        (input.clone().into(), Source::Input, INPUT_EVENTS),
    ];
    table.extend(color_scheme(window).map(|query| (query.into(), Source::Scheme, MEDIA_EVENTS)));
    table.extend(coarse_pointer(window).map(|query| (query.into(), Source::Coarse, MEDIA_EVENTS)));
    let viewport = field(window, "visualViewport")
        .dyn_into::<EventTarget>()
        .ok();
    table.extend(viewport.map(|viewport| (viewport, Source::Viewport, VIEWPORT_EVENTS)));
    table.extend(
        window
            .match_media(&resolution)?
            .map(|query| (query.into(), Source::Resolution, MEDIA_EVENTS)),
    );
    table
        .into_iter()
        .map(|(target, source, names)| Listener::new(slot, target, source, names))
        .collect()
}

fn route(window: &Window) -> String {
    window
        .location()
        .hash()
        .map_or_default(|hash| hash.trim_start_matches('#').to_owned())
}

fn canvas(document: &Document, id: Option<&str>) -> Result<HtmlCanvasElement, AppError> {
    let parent = id
        .map(|id| {
            document
                .get_element_by_id(id)
                .ok_or_else(|| AppError::Browser(format!("no element with id `{id}`")))
        })
        .transpose()?;
    if let Some(canvas) = parent
        .as_ref()
        .and_then(|element| element.dyn_ref::<HtmlCanvasElement>())
    {
        let style = canvas.style();
        style.set_css_text(&format!("{CANVAS_STYLE}{}", style.css_text()));
        return Ok(canvas.clone());
    }
    let canvas = document
        .create_element("canvas")?
        .dyn_into::<HtmlCanvasElement>()
        .map_err(JsValue::from)?;
    let (parent, size) = match parent {
        Some(parent) => (parent, "width:100%;height:100%;"),
        None => (body(document)?.into(), PAGE_STYLE),
    };
    canvas.set_attribute("style", &format!("{CANVAS_STYLE}{size}"))?;
    parent.append_child(&canvas)?;
    Ok(canvas)
}

fn textarea(document: &Document) -> Result<HtmlTextAreaElement, AppError> {
    let input = document
        .create_element("textarea")?
        .dyn_into::<HtmlTextAreaElement>()
        .map_err(JsValue::from)?;
    for (name, value) in [
        ("aria-label", "Text input"),
        ("autocapitalize", "off"),
        ("autocomplete", "off"),
        ("autocorrect", "off"),
        ("spellcheck", "false"),
        ("style", INPUT_STYLE),
    ] {
        input.set_attribute(name, value)?;
    }
    input.set_tab_index(-1);
    body(document)?.append_child(&input)?;
    Ok(input)
}

fn body(document: &Document) -> Result<HtmlElement, AppError> {
    document.body().ok_or_else(|| missing("body"))
}

fn missing(what: &str) -> AppError {
    AppError::Browser(format!("no browser {what}"))
}

fn physical(width: f64, height: f64, scale: f64) -> (u32, u32) {
    (
        (width * scale).round() as u32,
        (height * scale).round() as u32,
    )
}

fn field(target: &JsValue, name: &str) -> JsValue {
    Reflect::get(target, &name.into()).unwrap_or_default()
}

fn inserts(event: &InputEvent) -> bool {
    matches!(
        event.input_type().as_str(),
        "insertText" | "insertReplacementText"
    )
}

fn color_scheme(window: &Window) -> Option<MediaQueryList> {
    window
        .match_media("(prefers-color-scheme: dark)")
        .ok()
        .flatten()
}

fn appearance(window: &Window) -> Appearance {
    if color_scheme(window).is_some_and(|query| query.matches()) {
        Appearance::Dark
    } else {
        Appearance::Light
    }
}

fn coarse_pointer(window: &Window) -> Option<MediaQueryList> {
    window.match_media("(pointer: coarse)").ok().flatten()
}

fn visual_viewport(window: &Window) -> Option<(f64, f64)> {
    let viewport = field(window, "visualViewport");
    let read = |name: &str| field(&viewport, name).as_f64();
    read("offsetTop").zip(read("height"))
}

fn pixels(value: &Result<JsValue, JsValue>) -> f64 {
    value.as_ref().ok().and_then(JsValue::as_f64).unwrap_or(0.0)
}

fn length(value: &str) -> f64 {
    value.trim().trim_end_matches("px").parse().unwrap_or(0.0)
}

fn probe(document: &Document) -> Result<Element, AppError> {
    let probe = document.create_element("div")?;
    probe.set_attribute("aria-hidden", "true")?;
    probe.set_attribute("style", PROBE_STYLE)?;
    body(document)?.append_child(&probe)?;
    Ok(probe)
}

fn input_kind(window: &Window) -> InputKind {
    if coarse_pointer(window).is_some_and(|query| query.matches()) {
        InputKind::Touch
    } else {
        InputKind::Pointer
    }
}

fn convention(window: &Window) -> KeyConvention {
    if is_mac(window) {
        KeyConvention::Apple
    } else {
        KeyConvention::Standard
    }
}

fn is_mac(window: &Window) -> bool {
    let navigator = window.navigator();
    let platform = field(&field(&navigator, "userAgentData"), "platform")
        .as_string()
        .or_else(|| navigator.platform().ok())
        .unwrap_or_default();
    platform.starts_with("Mac") || platform == "macOS" || platform.starts_with("iP")
}

fn modifiers(event: &JsValue) -> Modifiers {
    let flag = |name: &str| field(event, name).as_bool().unwrap_or_default();
    Modifiers {
        ctrl: flag("ctrlKey"),
        alt: flag("altKey"),
        shift: flag("shiftKey"),
        meta: flag("metaKey"),
        command: false,
    }
}
