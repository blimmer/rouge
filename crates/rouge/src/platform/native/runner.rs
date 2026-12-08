use super::{
    Handed, Input, UserEvent, Wheel, WheelGesture, WinitPlatform, appearance, cursor_icon,
    logical_point, modifiers, named_key, pointer_button, touch_phase, window_command,
};
use crate::app::{App, AppError, RootFn, WindowOptions};
use crate::changes::Tracked;
#[cfg(devtools)]
use crate::devtools::Devtools;
use crate::driver::{Compositing, Driver, Setup, connect};
use crate::platform::{Current, Platform, PrimaryTouch, default_menus, web_engine, window_root};
use crate::profile::{ProfileSettings, trace};
use accesskit_winit::{Adapter, WindowEvent as AccessEvent};
use pollster::block_on;
use rouge_core::access::TreeUpdate;
use rouge_core::{
    CompositorEvent, Decorations, FileDropPhase, Font, ImeEvent, InputKind, Key, KeyConvention,
    KeyEvent, Menu, Modifiers, Pacing, WindowCommand, WindowId as LinkWindow,
};
use rouge_reactive::Runtime;
#[cfg(feature = "tokio-rt")]
use rouge_reactive::set_tokio;
use rouge_render::{Color, Gpu, Handoff, Point, Presenter, Presenting, TargetFrame, Warmup};
use std::borrow::Cow;
use std::cell::RefCell;
use std::env::var;
use std::mem::take;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::thread::sleep;
use std::time::{Duration, Instant};
use tracing::{trace, trace_span};
use tracing_chrome::FlushGuard;
use wgpu::{Instance, InstanceDescriptor, Surface};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{
    ElementState, Ime, KeyEvent as WinitKeyEvent, MouseScrollDelta, TouchPhase, WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WinitKey, SmolStr};
use winit::window::{Icon, Window, WindowId};

const SETTLE_TIMEOUT: Duration = Duration::from_millis(500);
const PROOF_GUTTER: Color = Color::new(1.0, 0.0, 1.0, 1.0);

pub(crate) fn run(app: App) -> Result<(), AppError> {
    let bar = !app.menus.is_empty();
    let event_loop = EventLoop::with_user_event().build()?;
    let menus = default_menus(app.menus);
    let waker = event_loop.create_proxy();
    let platform = Current::new(&menus, &waker)?;
    let proxy = waker.clone();
    let runtime = Runtime::with_waker(move || {
        let _ = proxy.send_event(None);
    });
    #[cfg(devtools)]
    let devtools = {
        let proxy = waker.clone();
        Devtools::start(move || {
            let _ = proxy.send_event(None);
        })
    };
    let _entered = runtime.enter();
    #[cfg(feature = "tokio-rt")]
    if let Some(handle) = app.tokio {
        set_tokio(handle);
    }
    event_loop.set_control_flow(ControlFlow::Wait);
    let profile = ProfileSettings::read(|name| var(name.to_ascii_uppercase()).ok());
    let mut runner = Runner {
        platform,
        _trace: trace(&profile),
        waker,
        gpu: None,
        compositor: None,
        next_window: 0,
        closing: Vec::new(),
        pending: app.windows,
        pending_icon: app.icon,
        window_icon: None,
        menus,
        bar,
        fonts: app.fonts,
        system_fonts: app.system_fonts,
        warmup: app.warmup,
        profile,
        windows: Vec::new(),
        commands: Vec::new(),
        error: None,
        #[cfg(devtools)]
        devtools,
    };
    event_loop.run_app(&mut runner)?;
    let closed = runner.compositor.take().map_or(Ok(()), Compositing::close);
    runner.windows.clear();
    runner.closing.clear();
    runner.error.map_or(closed, Err)
}

struct Runner {
    platform: Current,
    _trace: Option<FlushGuard>,
    waker: EventLoopProxy<UserEvent>,
    gpu: Option<(Instance, Gpu)>,
    compositor: Option<Compositing>,
    next_window: u64,
    closing: Vec<(LinkWindow, Arc<Window>)>,
    pending: Vec<(WindowOptions, RootFn)>,
    pending_icon: Option<Cow<'static, [u8]>>,
    window_icon: Option<Icon>,
    menus: Vec<Menu>,
    bar: bool,
    fonts: Vec<Font>,
    system_fonts: bool,
    warmup: Warmup,
    profile: ProfileSettings,
    windows: Vec<WindowState>,
    commands: Vec<WindowCommand>,
    error: Option<AppError>,
    #[cfg(devtools)]
    devtools: Option<Devtools>,
}

impl Runner {
    fn open(
        &mut self,
        event_loop: &ActiveEventLoop,
        options: WindowOptions,
        root: RootFn,
    ) -> Result<(), AppError> {
        let mut attributes = Window::default_attributes()
            .with_visible(false)
            .with_title(options.title.clone())
            .with_maximized(options.maximized)
            .with_decorations(options.decorations == Decorations::Server)
            .with_resizable(options.resizable)
            .with_window_icon(self.window_icon.clone());
        if !Current::MOBILE {
            attributes = attributes
                .with_inner_size(LogicalSize::new(options.size.width, options.size.height));
            if let Some(size) = options.min_size {
                attributes =
                    attributes.with_min_inner_size(LogicalSize::new(size.width, size.height));
            }
        }
        let window = Arc::new(event_loop.create_window(attributes)?);
        let access = Adapter::with_event_loop_proxy(event_loop, &window, self.waker.clone());
        window.set_visible(true);
        let instance = async {
            let display = Box::new(event_loop.owned_display_handle());
            Instance::new(InstanceDescriptor::new_with_display_handle_from_env(
                display,
            ))
        };
        let connecting = connect(&mut self.gpu, instance, window.clone(), &self.warmup);
        let (gpu, surface) = block_on(connecting)?;
        let (handed, frames) = channel();
        let gutter = self.profile.proof.then_some(PROOF_GUTTER);
        let inner = Current::presenter(&surface, handed, self.profile.resize_sync, gutter);
        let waker = self.waker.clone();
        let wake = move || {
            let _ = waker.send_event(None);
        };
        let compositor = match &self.compositor {
            Some(compositor) => compositor,
            None => (self.compositor).insert(Compositing::open(&gpu, wake)?),
        };
        let physical = Current::surface_size(&window);
        let chrome = !Current::MOBILE
            && (options.decorations == Decorations::Client || !window.is_decorated());
        let bar = if self.bar {
            self.menus.clone()
        } else {
            Vec::new()
        };
        let title = options.title;
        let engine = web_engine(window.clone());
        let monitor = monitor_interval(&window);
        let interval = monitor.unwrap_or(Duration::from_secs_f64(1.0 / 60.0));
        let text_scale = self.platform.text_scale(&window);
        let setup = Setup {
            pixels: (physical.width, physical.height),
            scale: (window.scale_factor() * text_scale) as f32,
            interval,
            pacing: Pacing::Compositor,
            epoch: compositor.epoch,
            appearance: self
                .platform
                .system_appearance()
                .unwrap_or_else(|| Current::appearance(&window)),
            input: if Current::MOBILE {
                InputKind::Touch
            } else {
                InputKind::Pointer
            },
            convention: KeyConvention::default(),
            menus: &self.menus,
            fonts: &self.fonts,
            system_fonts: self.system_fonts,
            profile: &self.profile,
            #[cfg(devtools)]
            inspected: self.devtools.is_some(),
        };
        let id = LinkWindow(self.next_window);
        self.next_window += 1;
        let (driver, target) = Driver::open(
            id,
            &gpu,
            surface,
            setup,
            compositor.messages.clone(),
            Current::clipboard(),
            move || window_root(title, bar, chrome, root, engine),
        )?;
        let presenter = HostPresenter {
            delay: self.profile.present_delay,
            notify: (!compositor.threaded()).then(|| window.clone()),
            inner,
        };
        driver.attach(target.with_presenter(presenter));
        let driver = Rc::new(RefCell::new(driver));
        #[cfg(devtools)]
        if let Some(devtools) = &mut self.devtools {
            devtools.opened(&window, &driver);
        }
        let input = <Current as WinitPlatform>::Input::attach(&window, &driver, &self.waker);
        self.windows.push(WindowState {
            window,
            text_scale,
            driver,
            tracked: Tracked::default(),
            input,
            access,
            occluded: false,
            known_interval: monitor.is_some(),
            wheel: Wheel::default(),
            touch: PrimaryTouch::default(),
            modifiers: Modifiers::NONE,
            delay: self.profile.layout_delay,
            frames,
        });
        if let Some(state) = self.windows.last_mut() {
            state.sync_environment();
        }
        Ok(())
    }

    fn pump(&mut self, in_transaction: bool) -> bool {
        let (windows, closing, mut applied) = (&mut self.windows, &mut self.closing, false);
        if let Some(compositor) = &self.compositor {
            compositor.drain(|id, event| {
                applied |= deliver(windows, closing, (id, event), in_transaction);
            });
        }
        applied
    }

    fn resized(&mut self, id: WindowId) {
        self.pump(true);
        let Some(state) = self
            .windows
            .iter_mut()
            .find(|state| state.window.id() == id)
        else {
            return;
        };
        if state.occluded {
            return state.window.request_redraw();
        }
        state.step();
        let window = state.driver.borrow().window();
        self.settle(window);
    }

    fn settle(&mut self, window: LinkWindow) {
        let Some(compositor) = &mut self.compositor else {
            return;
        };
        let Some(index) = self
            .windows
            .iter()
            .position(|state| state.driver.borrow().window() == window)
        else {
            return;
        };
        let began = Instant::now();
        let deadline = began + SETTLE_TIMEOUT;
        let waiting = {
            let driver = self.windows[index].driver.borrow();
            driver.has_presented() && !driver.settled()
        };
        let mut settled = !waiting;
        while !settled && let Some(left) = deadline.checked_duration_since(Instant::now()) {
            let due = compositor.turn();
            let event = if compositor.threaded() {
                compositor.events.recv_timeout(left).ok()
            } else {
                compositor.events.try_recv().ok()
            };
            let Some(event) = event else {
                match due.filter(|due| *due < deadline) {
                    Some(due) => sleep(due.saturating_duration_since(Instant::now())),
                    None => break,
                }
                continue;
            };
            let presented = matches!(event, (id, CompositorEvent::Presented(_)) if id == window);
            deliver(&mut self.windows, &mut self.closing, event, true);
            if !presented {
                continue;
            }
            let state = &mut self.windows[index];
            if state.driver.borrow().settled() {
                settled = true;
            } else {
                state.step();
            }
        }
        if waiting {
            let waited = began.elapsed();
            trace!(target: "rouge::resize", ?window, ?waited, settled, "settle");
            let state = &self.windows[index];
            state.driver.borrow_mut().record_settle(waited, settled);
        }
        self.pump(true);
    }

    fn process_window_commands(&mut self, event_loop: &ActiveEventLoop, only: Option<WindowId>) {
        let mut quit = false;
        let commands = &mut self.commands;
        let closing = &mut self.closing;
        self.windows.retain_mut(|state| {
            if only.is_some_and(|id| id != state.window.id()) {
                return true;
            }
            let mut open = true;
            state.driver.borrow_mut().commands(commands);
            for command in commands.drain(..) {
                match command {
                    WindowCommand::Close => open = false,
                    WindowCommand::Quit => quit = true,
                    WindowCommand::ClaimKeyboard => Current::claim_keyboard(&state.window),
                    command => window_command(&state.window, command),
                }
            }
            if !open {
                state.close(closing);
            }
            open
        });
        if quit || (self.windows.is_empty() && self.pending.is_empty()) {
            self.windows.clear();
            event_loop.exit();
        }
    }
}

impl ApplicationHandler<UserEvent> for Runner {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if Current::MOBILE {
            for state in &mut self.windows {
                state.driver.borrow_mut().ui().set_focused(true);
            }
        }
        if let Some(png) = self.pending_icon.take() {
            self.window_icon = Current::app_icon(&png);
        }
        for (options, root) in take(&mut self.pending) {
            if let Err(error) = self.open(event_loop, options, root) {
                self.error = Some(error);
                event_loop.exit();
                return;
            }
        }
    }

    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        if Current::MOBILE {
            for state in &mut self.windows {
                state.driver.borrow_mut().ui().set_focused(false);
            }
        }
    }

    fn memory_warning(&mut self, _event_loop: &ActiveEventLoop) {
        for state in &self.windows {
            state.driver.borrow().trim();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.windows
            .retain(|state| !state.driver.borrow().finished());
        if self.platform.poll_settings() {
            for state in &mut self.windows {
                state.text_scale = self.platform.text_scale(&state.window);
                state.resize(
                    Current::surface_size(&state.window),
                    state.window.scale_factor(),
                );
                if let Some(appearance) = self.platform.system_appearance() {
                    state.driver.borrow_mut().ui().set_appearance(appearance);
                }
            }
        }
        for state in &mut self.windows {
            state.sync_environment();
        }
        let mut deadline = self.compositor.as_mut().and_then(Compositing::turn);
        if self.pump(false) {
            deadline = self.compositor.as_mut().and_then(Compositing::turn);
        }
        #[cfg(devtools)]
        if let Some(due) = self.devtools.as_mut().and_then(Devtools::turn) {
            deadline = Some(deadline.map_or(due, |at| at.min(due)));
        }
        let now = Instant::now();
        for state in self.windows.iter_mut().filter(|state| !state.occluded) {
            let due = state.driver.borrow_mut().frame_due(now);
            match due {
                Some(due) if due <= now => state.window.request_redraw(),
                Some(due) => deadline = Some(deadline.map_or(due, |at| at.min(due))),
                None => {}
            }
        }
        event_loop.set_control_flow(deadline.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
        self.process_window_commands(event_loop, None);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        if let Some(event) = event
            && let Some(state) = self
                .windows
                .iter_mut()
                .find(|s| s.window.id() == event.window_id)
        {
            state.assist(event.window_event);
        }
        let mut driver = self
            .windows
            .iter()
            .find(|state| state.window.has_focus())
            .map(|state| state.driver.borrow_mut());
        let quit = self
            .platform
            .menu_events(driver.as_mut().map(|driver| driver.ui()));
        drop(driver);
        if quit {
            self.windows.clear();
        }
        self.process_window_commands(event_loop, None);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let resized = matches!(
            event,
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. }
        );
        let Some(state) = self
            .windows
            .iter_mut()
            .find(|state| state.window.id() == id)
        else {
            return;
        };
        let _event = trace_span!("event", ?event).entered();
        state.access.process_event(&state.window, &event);
        match event {
            WindowEvent::CloseRequested => {
                #[cfg(devtools)]
                if let Some(devtools) = &mut self.devtools {
                    devtools.closed(state.driver.borrow().window());
                }
                state.close(&mut self.closing);
                self.windows.retain(|state| state.window.id() != id);
            }
            WindowEvent::RedrawRequested => {
                if !state.known_interval {
                    state.refresh_interval();
                }
                if !state.occluded {
                    state.step();
                }
                if state.driver.borrow().finished() {
                    self.windows.clear();
                }
            }
            event => {
                #[cfg(devtools)]
                let taken = self.devtools.as_mut().is_some_and(|devtools| {
                    let window = state.driver.borrow().window();
                    devtools.input(window, &event, state.modifiers)
                });
                #[cfg(not(devtools))]
                let taken = false;
                if !taken {
                    state.event(event);
                }
                if resized {
                    self.resized(id);
                }
            }
        }
        if let Some(state) = self
            .windows
            .iter_mut()
            .find(|state| state.window.id() == id)
        {
            state.sync_platform();
        }
        self.process_window_commands(event_loop, Some(id));
    }
}

struct WindowState {
    window: Arc<Window>,
    text_scale: f64,
    driver: Rc<RefCell<Driver>>,
    tracked: Tracked,
    input: <Current as WinitPlatform>::Input,
    access: Adapter,
    occluded: bool,
    known_interval: bool,
    wheel: Wheel,
    touch: PrimaryTouch,
    modifiers: Modifiers,
    delay: Option<Duration>,
    frames: Receiver<Handed>,
}

impl WindowState {
    fn close(&self, closing: &mut Vec<(LinkWindow, Arc<Window>)>) {
        let driver = self.driver.borrow();
        driver.close();
        closing.push((driver.window(), self.window.clone()));
    }

    fn event(&mut self, event: WindowEvent) {
        match event {
            WindowEvent::Resized(size) => self.resize(size, self.window.scale_factor()),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.refresh_interval();
                self.resize(Current::surface_size(&self.window), scale_factor);
            }
            WindowEvent::Moved(_) => self.refresh_interval(),
            WindowEvent::MouseWheel { delta, phase, .. } => self.wheel(delta, phase),
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => self.key(event),
            event => self.input(event),
        }
    }

    fn input(&mut self, event: WindowEvent) {
        let mut driver = self.driver.borrow_mut();
        let ui = driver.ui();
        match event {
            WindowEvent::ThemeChanged(theme) => ui.set_appearance(appearance(Some(theme))),
            WindowEvent::Focused(focused) => ui.set_focused(focused),
            WindowEvent::HoveredFile(path) => {
                ui.file_drop(FileDropPhase::Hover, vec![path]);
            }
            WindowEvent::HoveredFileCancelled => {
                ui.file_drop(FileDropPhase::Leave, Vec::new());
            }
            WindowEvent::DroppedFile(path) => {
                ui.file_drop(FileDropPhase::Drop, vec![path]);
            }
            WindowEvent::CursorMoved { position, .. } => {
                let position = logical_point(position, ui.scale());
                ui.pointer_moved(position);
            }
            WindowEvent::CursorLeft { .. } => ui.pointer_left(),
            WindowEvent::PinchGesture { delta, .. } => {
                ui.pinch(1.0 + delta as f32);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button,
                ..
            } => ui.pointer_down(pointer_button(button)),
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button,
                ..
            } => ui.pointer_up(pointer_button(button)),
            WindowEvent::Touch(touch) if Current::MOBILE => {
                if let Some(phase) = self.touch.input(touch.id, touch_phase(touch.phase)) {
                    let position = logical_point(touch.location, ui.scale());
                    ui.touch(phase, position);
                }
            }
            WindowEvent::ModifiersChanged(changed) => {
                self.modifiers = modifiers(changed.state());
                ui.set_modifiers(self.modifiers);
            }
            WindowEvent::Ime(Ime::Preedit(text, cursor)) => {
                ui.ime(ImeEvent::Preedit { text, cursor });
            }
            WindowEvent::Ime(Ime::Commit(text)) => ui.ime(ImeEvent::Commit(text)),
            WindowEvent::Occluded(occluded) => {
                self.occluded = occluded;
                ui.set_visible(!occluded);
                driver.configure(|config| config.visible = !occluded);
                if occluded && Current::MOBILE {
                    driver.trim();
                }
                if !occluded {
                    self.window.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn key(&mut self, event: WinitKeyEvent) {
        let key = match Current::key(&event) {
            WinitKey::Named(named) => named_key(named),
            WinitKey::Character(text) => Key::character(&text),
            _ => Key::Other,
        };
        let mut key_event = KeyEvent::new(key).with_modifiers(self.modifiers);
        key_event.text = event.text.as_ref().map(SmolStr::to_string);
        key_event.repeat = event.repeat;
        let mut driver = self.driver.borrow_mut();
        let ui = driver.ui();
        match event.state {
            ElementState::Pressed => ui.key_down(key_event),
            ElementState::Released => ui.key_up(key_event),
        };
    }

    fn sync_platform(&mut self) {
        let changes = self.tracked.changes(self.driver.borrow_mut().ui());
        if let Some(cursor) = changes.cursor {
            self.window.set_cursor(cursor_icon(cursor));
        }
        self.input.sync(&self.window, changes.text_input);
    }

    fn refresh_interval(&mut self) {
        if let Some(interval) = monitor_interval(&self.window) {
            self.known_interval = true;
            self.driver
                .borrow_mut()
                .configure(|config| config.interval = interval);
        }
    }

    fn resize(&mut self, physical: PhysicalSize<u32>, scale: f64) {
        let scale = scale * self.text_scale;
        let (width, height) = (physical.width, physical.height);
        trace!(target: "rouge::resize", width, height, scale, "resized");
        self.driver
            .borrow_mut()
            .resize((physical.width, physical.height), scale as f32);
    }

    fn step(&mut self) {
        if let Some(delay) = self.delay {
            sleep(delay);
        }
        let update = self.driver.borrow_mut().step();
        self.publish(update);
    }

    fn apply(&mut self, in_transaction: bool) -> bool {
        let timing = if in_transaction {
            "transaction"
        } else {
            "outside"
        };
        let driver = self.driver.borrow();
        let mut applied = false;
        for (size, apply) in self.frames.try_iter() {
            let outcome = if driver.superseded(size) {
                drop(apply);
                "dropped"
            } else {
                apply(in_transaction);
                timing
            };
            trace!(target: "rouge::resize", window = ?driver.window(), ?size, outcome, "geometry frame");
            driver.applied();
            applied = true;
        }
        applied
    }

    fn publish(&mut self, update: Option<TreeUpdate>) {
        if let Some(update) = update {
            self.access.update_if_active(|| update);
        }
    }

    fn assist(&mut self, request: AccessEvent) {
        let mut driver = self.driver.borrow_mut();
        let ui = driver.ui();
        match request {
            AccessEvent::InitialTreeRequested => {
                self.access.update_if_active(|| ui.accessibility_tree());
            }
            AccessEvent::ActionRequested(request) => {
                ui.accessibility_action(request);
            }
            AccessEvent::AccessibilityDeactivated => ui.stop_accessibility(),
        }
        let update = self.occluded.then(|| driver.refresh()).flatten();
        drop(driver);
        self.publish(update);
    }

    fn sync_environment(&mut self) {
        let keyboard = self.input.keyboard_inset(&self.window);
        let mut driver = self.driver.borrow_mut();
        let ui = driver.ui();
        Current::sync(&self.window, ui);
        if Current::MOBILE {
            ui.set_safe_area(Current::safe_area(&self.window));
            ui.set_keyboard_inset(keyboard);
        }
    }

    fn wheel(&mut self, delta: MouseScrollDelta, phase: TouchPhase) {
        let mut driver = self.driver.borrow_mut();
        let ui = driver.ui();
        match self.wheel.input(delta, phase, ui.scale(), Instant::now()) {
            WheelGesture::Scroll(by) => {
                ui.scroll(by);
            }
            WheelGesture::Drag(by) => ui.scroll_drag(by),
            WheelGesture::Release(by) => {
                if by != Point::ZERO {
                    ui.scroll_drag(by);
                }
                ui.scroll_release();
            }
            WheelGesture::Coast => {}
        }
    }
}

struct HostPresenter {
    delay: Option<Duration>,
    notify: Option<Arc<Window>>,
    inner: Option<Box<dyn Presenter>>,
}

impl Presenter for HostPresenter {
    fn acquiring(&mut self, surface: &Surface<'static>, frame: Presenting) {
        if let Some(inner) = &mut self.inner {
            inner.acquiring(surface, frame);
        }
    }

    fn present(&mut self, gpu: &Gpu, frame: TargetFrame, presenting: Presenting) -> Handoff {
        if let Some(delay) = self.delay {
            sleep(delay);
        }
        if let Some(window) = &self.notify {
            window.pre_present_notify();
        }
        if let Some(inner) = &mut self.inner {
            return inner.present(gpu, frame, presenting);
        }
        frame.present(gpu);
        Handoff::Shown
    }
}

fn deliver(
    windows: &mut [WindowState],
    closing: &mut Vec<(LinkWindow, Arc<Window>)>,
    (id, event): (LinkWindow, CompositorEvent),
    in_transaction: bool,
) -> bool {
    if event == CompositorEvent::Closed {
        closing.retain(|(window, _)| *window != id);
        return false;
    }
    let Some(state) = windows
        .iter_mut()
        .find(|state| state.driver.borrow().window() == id)
    else {
        return false;
    };
    let handed = matches!(
        event,
        CompositorEvent::Presented(_) | CompositorEvent::Handed
    );
    state.driver.borrow_mut().handle(event);
    let applied = handed && state.apply(in_transaction);
    if (state.driver.borrow_mut().frame_due(Instant::now())).is_some() {
        state.window.request_redraw();
    }
    applied
}

fn monitor_interval(window: &Window) -> Option<Duration> {
    let millihertz = Current::refresh_millihertz(window).filter(|rate| *rate > 0)?;
    Some(Duration::from_secs_f64(1000.0 / f64::from(millihertz)))
}
