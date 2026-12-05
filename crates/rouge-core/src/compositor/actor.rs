use super::commit::Frame;
use super::pacing::{FramePacing, Pacing};
use super::{Commit, Compositor, CompositorEvent, SurfaceOp};
use crate::timing::CompositeTiming;
#[cfg(not(target_arch = "wasm32"))]
use rouge_render::GpuError;
#[cfg(not(target_arch = "wasm32"))]
use rouge_render::headless::{Image, read_texture};
use rouge_render::{
    Acquire, Color, Command, Gpu, Handoff, Presenting, RenderMemory, RenderStats, Renderer,
    SurfaceId, SurfaceStatus, Surfaces, Target, Trim, Viewport,
};
use std::mem::take;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
use tracing::{trace, trace_span};
#[cfg(target_arch = "wasm32")]
use web_time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WindowId(pub u64);

const RESIZE_SESSION: f64 = 0.1;
const RESIZE_GAP: f64 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowConfig {
    pub interval: Duration,
    pub visible: bool,
    pub pacing: Pacing,
}

pub enum Message {
    Open(WindowId, Target, WindowConfig),
    Configure(WindowId, WindowConfig),
    Commit(WindowId, Commit),
    Close(WindowId),
    Detach(WindowId, Sender<()>),
    Attach(WindowId, Target),
    Trim(WindowId),
    Applied(WindowId),
    Resizing(WindowId),
    #[cfg(not(target_arch = "wasm32"))]
    Capture(WindowId, f64, Captured),
    Wake,
    Shutdown,
}

#[cfg(not(target_arch = "wasm32"))]
pub type Captured = Box<dyn FnOnce(Option<Result<Image, GpuError>>) + Send>;

#[derive(Clone, Copy, PartialEq)]
enum Resize {
    Idle,
    Held,
    Owed,
    Drawn(f64),
}

struct Window {
    id: WindowId,
    compositor: Compositor,
    renderer: Renderer,
    target: Option<Target>,
    config: WindowConfig,
    pacing: FramePacing,
    clear: Color,
    scale: f32,
    size: (u32, u32),
    handoff: Handoff,
    resize: Resize,
    change: Option<f64>,
    owed: bool,
    surfaced: bool,
    unshown: bool,
    quiet: Quiet,
}

#[derive(Clone, Copy, PartialEq)]
enum Quiet {
    Drawing,
    Since(f64),
    Dormant,
}

impl Window {
    fn stir(&mut self) {
        self.quiet = Quiet::Drawing;
    }

    fn settle(&mut self, now: f64, drew: bool) {
        if drew {
            self.stir();
            return;
        }
        let since = match self.quiet {
            Quiet::Dormant => return,
            Quiet::Since(since) => since,
            Quiet::Drawing => now,
        };
        let period = self.compositor.model().ambient_period(now);
        self.quiet = if period.is_some_and(|period| now - since >= period) {
            Quiet::Dormant
        } else {
            Quiet::Since(since)
        };
    }

    fn follow(&mut self) {
        let model = self.compositor.model();
        self.change = model.next_change(self.pacing.presented().unwrap_or(model.time()));
    }

    fn shown(&self) -> bool {
        self.config.visible && self.target.is_some()
    }

    fn wake_at(&self, now: f64) -> Option<f64> {
        if !self.shown() || self.handoff == Handoff::Pending {
            return None;
        }
        let want = if self.owed || self.surfaced || self.unshown {
            now
        } else if self.quiet == Quiet::Dormant {
            return None;
        } else {
            self.change?
        };
        let paced = want.max(self.pacing.due_at());
        match self.resize {
            Resize::Held => None,
            Resize::Owed => Some(want),
            Resize::Drawn(at) => Some(paced.max(at + self.pacing.interval() * RESIZE_GAP)),
            Resize::Idle => Some(paced),
        }
    }

    fn acknowledge(
        &mut self,
        composite: Option<CompositeTiming>,
    ) -> Option<(WindowId, CompositorEvent)> {
        let frame = Frame {
            size: self.target.as_ref().map_or(self.size, Target::size),
            composite,
        };
        take(&mut self.owed).then_some((self.id, CompositorEvent::Presented(frame)))
    }

    fn fit(&mut self, gpu: &Gpu) {
        let (id, (width, height)) = (self.id, self.size);
        let Some(target) = self.target.as_mut() else {
            return;
        };
        if target.size() == (width, height) {
            return;
        }
        target.resize(gpu, width, height);
        trace!(target: "rouge::resize", window = ?id, width, height, "target resized");
    }
}

type Status = (WindowId, SurfaceId, SurfaceStatus);

pub struct CompositorActor {
    gpu: Gpu,
    surfaces: Surfaces,
    windows: Vec<Window>,
    events: Vec<(WindowId, CompositorEvent)>,
    status: Sender<Status>,
    statuses: Receiver<Status>,
    stats: RenderStats,
}

impl CompositorActor {
    pub fn new(gpu: Gpu, surfaces: Surfaces) -> Self {
        let (status, statuses) = channel();
        CompositorActor {
            gpu,
            surfaces,
            windows: Vec::new(),
            events: Vec::new(),
            status,
            statuses,
            stats: RenderStats::default(),
        }
    }

    pub fn into_targets(self) -> Vec<Target> {
        self.windows
            .into_iter()
            .filter_map(|window| window.target)
            .collect()
    }

    pub fn gpu(&self) -> &Gpu {
        &self.gpu
    }

    pub fn surfaces(&mut self) -> &mut Surfaces {
        &mut self.surfaces
    }

    pub fn stats(&self) -> RenderStats {
        self.stats
    }

    pub fn memory(&self, window: WindowId) -> Option<RenderMemory> {
        let open = self.windows.iter().find(|open| open.id == window)?;
        Some(open.renderer.memory())
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn image(&self, window: WindowId) -> Option<Result<Image, GpuError>> {
        let open = self.windows.iter().find(|open| open.id == window)?;
        Some(read_texture(&self.gpu, open.target.as_ref()?.texture()?))
    }

    pub fn commands(&mut self, window: WindowId, now: f64) -> Option<Vec<Command>> {
        let open = find(&mut self.windows, window)?;
        let scene = (open.compositor).scene(open.scale, &self.surfaces, now);
        Some(scene.commands.to_vec())
    }

    pub fn handle(&mut self, message: Message) {
        match message {
            Message::Open(id, target, config) => {
                let renderer = Renderer::new(&self.gpu, target.format());
                let size = target.size();
                self.windows.retain(|open| open.id != id);
                self.windows.push(Window {
                    id,
                    compositor: Compositor::default(),
                    renderer,
                    target: Some(target),
                    config,
                    pacing: FramePacing::new(config.interval, config.pacing),
                    clear: Color::TRANSPARENT,
                    scale: 1.0,
                    size,
                    handoff: Handoff::Shown,
                    resize: Resize::Idle,
                    change: None,
                    owed: false,
                    surfaced: false,
                    unshown: false,
                    quiet: Quiet::Drawing,
                });
            }
            Message::Configure(id, config) => {
                let Some(window) = find(&mut self.windows, id) else {
                    return;
                };
                let hidden = window.config.visible && !config.visible;
                window.config = config;
                window.pacing.set(config.interval, config.pacing);
                if hidden {
                    self.events.extend(window.acknowledge(None));
                }
            }
            Message::Commit(id, commit) => self.commit(id, commit),
            Message::Close(id) => {
                self.windows.retain(|open| open.id != id);
                self.events.push((id, CompositorEvent::Closed));
            }
            Message::Detach(id, reply) => {
                let Some(window) = find(&mut self.windows, id) else {
                    return;
                };
                drop(window.target.take());
                window.handoff = Handoff::Shown;
                window.renderer.trim(Trim::LowMemory);
                self.events.extend(window.acknowledge(None));
                let _ = reply.send(());
            }
            Message::Attach(id, target) => {
                let Some(window) = find(&mut self.windows, id) else {
                    return;
                };
                window.target = Some(target);
                window.fit(&self.gpu);
                window.handoff = Handoff::Shown;
                window.pacing.reset();
                window.unshown = true;
                window.stir();
                window.follow();
            }
            Message::Trim(id) => {
                if let Some(window) = find(&mut self.windows, id) {
                    window.renderer.trim(Trim::LowMemory);
                }
            }
            Message::Applied(id) => {
                if let Some(window) = find(&mut self.windows, id) {
                    window.handoff = Handoff::Shown;
                    window.fit(&self.gpu);
                    window.follow();
                }
            }
            Message::Resizing(id) => {
                if let Some(window) = find(&mut self.windows, id) {
                    window.resize = Resize::Held;
                    self.events.extend(window.acknowledge(None));
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            Message::Capture(id, now, reply) => reply(self.capture(id, now)),
            Message::Wake | Message::Shutdown => {}
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn capture(&mut self, id: WindowId, now: f64) -> Option<Result<Image, GpuError>> {
        self.latch();
        let window = find(&mut self.windows, id)?;
        let shot = window.target.as_ref()?.offscreen_like(&self.gpu);
        let (texture, view) = (shot.texture()?, shot.view());
        let (width, height) = shot.size();
        let viewport = Viewport::new(width, height, window.scale);
        let scene = window.compositor.scene(window.scale, &self.surfaces, now);
        let (renderer, clear) = (&mut window.renderer, window.clear);
        renderer.draw(now, viewport, clear, scene, &self.surfaces, |_| view);
        window.unshown = true;
        Some(read_texture(&self.gpu, texture))
    }

    fn commit(&mut self, id: WindowId, commit: Commit) {
        let Some(window) = find(&mut self.windows, id) else {
            return;
        };
        let held = commit.is_empty();
        window.renderer.upload_atlas(&commit.atlas);
        for op in commit.surfaces {
            match op {
                SurfaceOp::Attach(source) => {
                    let (surface, status) = (source.id(), self.status.clone());
                    self.surfaces.attach(source, move |update| {
                        let _ = status.send((id, surface, update));
                    });
                }
                SurfaceOp::Place(surface, placement) => self.surfaces.place(surface, placement),
                SurfaceOp::Detach(surface) => self.surfaces.detach(surface),
            }
        }
        (window.compositor).apply(commit.layers, commit.content, &mut self.surfaces);
        window.clear = commit.clear.unwrap_or(window.clear);
        let (size, scale) = (
            commit.size.unwrap_or(window.size),
            commit.scale.unwrap_or(window.scale),
        );
        let resized = size != window.size || scale != window.scale;
        if resized {
            (window.size, window.scale) = (size, scale);
            if window.handoff == Handoff::Shown {
                window.fit(&self.gpu);
            }
            window.pacing.reset();
            window.unshown = true;
        }
        if resized || window.resize == Resize::Held {
            window.resize = Resize::Owed;
        }
        window.owed = true;
        window.stir();
        window.follow();
        if !window.shown() && !held {
            self.events.extend(window.acknowledge(None));
        }
    }

    pub fn next_wake(&mut self, now: f64) -> Option<f64> {
        self.latch();
        let maintain = self.surfaces.next_deadline().map(|deadline| {
            now + deadline
                .saturating_duration_since(Instant::now())
                .as_secs_f64()
        });
        let wanting = self.windows.iter().filter_map(|window| window.wake_at(now));
        let expiring = self
            .windows
            .iter()
            .filter_map(|open| open.renderer.next_expiry());
        let warming = self.windows.iter().any(|open| open.renderer.is_warming());
        let wakes = wanting.chain(expiring).chain(maintain);
        wakes.chain(warming.then_some(now)).reduce(f64::min)
    }

    pub fn frame(&mut self, now: f64) -> bool {
        self.latch();
        let mut idle = true;
        for index in 0..self.windows.len() {
            if self.windows[index].wake_at(now).is_some_and(|at| at <= now) {
                self.present(index, now);
                idle = false;
            }
        }
        for window in &mut self.windows {
            if window.renderer.next_expiry().is_some_and(|at| at <= now) {
                window.renderer.trim(Trim::Expired(now));
            }
        }
        if idle {
            let _warm = trace_span!("warm").entered();
            let mut renderers = self.windows.iter_mut().map(|open| &mut open.renderer);
            renderers.any(Renderer::warm_next);
        }
        self.finish();
        !idle
    }

    pub fn finish_warmup(&mut self) {
        for window in &mut self.windows {
            while window.renderer.warm_next() {}
        }
    }

    pub fn draw(&mut self, window: WindowId, now: f64) {
        self.latch();
        if let Some(index) = self.windows.iter().position(|open| open.id == window) {
            self.present(index, now);
        }
        self.finish();
    }

    fn latch(&mut self) {
        let changed = self.surfaces.latch();
        let surfaced = changed || self.surfaces.needs_frame();
        for window in &mut self.windows {
            window.surfaced |= surfaced && window.compositor.model().has_surfaces();
        }
    }

    fn finish(&mut self) {
        self.surfaces.maintain();
        let statuses = self.statuses.try_iter();
        self.events.extend(
            statuses.map(|(window, id, status)| (window, CompositorEvent::Surface(id, status))),
        );
    }

    fn present(&mut self, index: usize, now: f64) {
        let _frame = trace_span!("composite").entered();
        let window = &mut self.windows[index];
        if !window.config.visible
            || window.handoff == Handoff::Pending
            || window.resize == Resize::Held
        {
            return;
        }
        let Some(target) = window.target.as_mut() else {
            return;
        };
        let started = Instant::now();
        let forced = window.owed || window.surfaced || window.unshown;
        let model = window.compositor.model();
        window.change = model.next_change(now);
        let (width, height) = target.size();
        let viewport = Viewport::new(width, height, window.scale);
        let scene = window.compositor.scene(window.scale, &self.surfaces, now);
        let (gpu, unshown) = (&self.gpu, &mut window.unshown);
        let geometry = match window.resize {
            Resize::Owed => true,
            Resize::Drawn(at) => now < at + RESIZE_SESSION,
            Resize::Idle | Resize::Held => false,
        };
        let presenting = Presenting {
            geometry,
            clear: window.clear,
        };
        let (mut frame, mut retry, mut acquiring) = (None, false, Duration::ZERO);
        let mut drew = false;
        {
            let _encode = trace_span!("encode").entered();
            let acquire = |changed: bool| {
                drew = changed;
                *unshown |= changed;
                if !*unshown {
                    return None;
                }
                let _acquire = trace_span!("acquire").entered();
                let began = Instant::now();
                let acquired = match target.acquire(gpu, presenting) {
                    Acquire::Frame(acquired) => Some(frame.insert(acquired).view.clone()),
                    Acquire::Retry => {
                        retry = true;
                        None
                    }
                    Acquire::Skip => None,
                };
                acquiring += began.elapsed();
                acquired
            };
            let (renderer, clear) = (&mut window.renderer, window.clear);
            renderer.draw(now, viewport, clear, scene, &self.surfaces, acquire);
        }
        let encode = started.elapsed().saturating_sub(acquiring);
        let mut present = Duration::ZERO;
        let shown = frame.is_some();
        if let Some(frame) = frame {
            let _present = trace_span!("present").entered();
            let began = Instant::now();
            window.handoff = target.present(&self.gpu, frame, presenting);
            present = began.elapsed();
            window.unshown = false;
        }
        let presented = now + (acquiring + present).as_secs_f64();
        if shown && window.resize == Resize::Owed {
            window.resize = Resize::Drawn(presented);
        }
        window.pacing.record(presented, encode);
        window.settle(now, drew || forced);
        window.surfaced = false;
        self.stats = window.renderer.stats();
        trace!(target: "rouge::render", stats = ?self.stats, memory = ?window.renderer.memory());
        if retry {
            return;
        }
        (self.surfaces).presented(Instant::now(), window.config.interval);
        let composited = CompositeTiming {
            encode,
            acquire: acquiring,
            present,
        };
        let acknowledged = window.acknowledge(Some(composited));
        if acknowledged.is_none() && window.handoff == Handoff::Pending {
            self.events.push((window.id, CompositorEvent::Handed));
        }
        self.events.extend(acknowledged);
    }

    pub fn events(&mut self) -> impl Iterator<Item = (WindowId, CompositorEvent)> + '_ {
        self.events.drain(..)
    }
}

fn find(windows: &mut [Window], id: WindowId) -> Option<&mut Window> {
    windows.iter_mut().find(|window| window.id == id)
}
