use super::commit::Debt;
use super::pacing::{FramePacing, Pacing};
use super::{Commit, Compositor, CompositorEvent, SurfaceOp};
use crate::timing::CompositeTiming;
#[cfg(not(target_arch = "wasm32"))]
use rouge_render::headless::{Image, read_texture};
use rouge_render::{
    Acquire, AtlasUploads, Color, Gpu, Pipelines, Presenting, Rect, RenderMemory, RenderStats,
    Renderer, SurfaceId, SurfaceStatus, Surfaces, Target, TextureFormat, Trim, Viewport,
};
#[cfg(not(target_arch = "wasm32"))]
use rouge_render::{Command, GpuError};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
use tracing::{trace, trace_span};
#[cfg(target_arch = "wasm32")]
use web_time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WindowId(pub u64);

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
    Reconnect(Gpu),
    Trim(WindowId),
    Applied(WindowId),
    Resizing(WindowId),
    Redraw(WindowId, Commit, f64, Sender<()>),
    #[cfg(not(target_arch = "wasm32"))]
    Capture(WindowId, f64, Captured),
    Wake,
    Shutdown,
}

#[cfg(not(target_arch = "wasm32"))]
pub type Captured = Box<dyn FnOnce(Option<Result<Image, GpuError>>) + Send>;

struct Window {
    id: WindowId,
    compositor: Compositor,
    renderer: Option<Renderer>,
    pending_atlas: Vec<AtlasUploads>,
    target: Option<Target>,
    config: WindowConfig,
    pacing: FramePacing,
    clear: Color,
    scale: f32,
    size: (u32, u32),
    debt: Debt,
    surfaced: bool,
}

impl Window {
    fn ready(&self) -> bool {
        let target = self.target.as_ref();
        self.config.visible && !self.debt.held() && target.is_some_and(|target| !target.pending())
    }

    fn wake_at(&self, now: f64) -> Option<f64> {
        if !self.ready() {
            return None;
        }
        let want = if self.debt.due() || self.surfaced {
            now
        } else {
            self.compositor.next_change()?
        };
        let settled = self.debt.settled();
        Some(if settled {
            want.max(self.pacing.due_at())
        } else {
            want
        })
    }

    fn answer(
        &mut self,
        composite: Option<CompositeTiming>,
    ) -> Option<(WindowId, CompositorEvent)> {
        let size = self.target.as_ref().map_or(self.size, Target::size);
        let frame = self.debt.answer(size, composite)?;
        Some((self.id, CompositorEvent::Presented(frame)))
    }

    fn unseen(&mut self) -> Option<(WindowId, CompositorEvent)> {
        let blind = !self.config.visible || self.target.is_none();
        blind.then(|| self.answer(None)).flatten()
    }

    fn fit(&mut self, gpu: &Gpu) {
        let (id, (width, height)) = (self.id, self.size);
        let Some(target) = self.target.as_mut().filter(|target| !target.pending()) else {
            return;
        };
        if target.size() != (width, height) {
            target.resize(gpu, width, height);
            trace!(target: "rouge::resize", window = ?id, width, height, "target resized");
        }
    }
}

type Status = (WindowId, SurfaceId, SurfaceStatus);

pub struct CompositorActor {
    gpu: Gpu,
    surfaces: Surfaces,
    windows: Vec<Window>,
    pipelines: Vec<(TextureFormat, Rc<Pipelines>)>,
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
            pipelines: Vec::new(),
            events: Vec::new(),
            status,
            statuses,
            stats: RenderStats::default(),
        }
    }

    fn renderer(&mut self, format: TextureFormat) -> Renderer {
        let shared = (self.pipelines.iter())
            .find(|(known, _)| *known == format)
            .map(|(_, pipelines)| pipelines.clone());
        let pipelines = shared.unwrap_or_else(|| {
            let pipelines = Rc::new(Pipelines::new(&self.gpu, format));
            self.pipelines.push((format, pipelines.clone()));
            pipelines
        });
        Renderer::new(&self.gpu, pipelines)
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
        Some(
            open.renderer
                .as_ref()
                .map_or_else(RenderMemory::default, Renderer::memory),
        )
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn image(&self, window: WindowId) -> Option<Result<Image, GpuError>> {
        let open = self.windows.iter().find(|open| open.id == window)?;
        Some(read_texture(&self.gpu, open.target.as_ref()?.texture()?))
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn commands(&mut self, window: WindowId, now: f64) -> Option<Vec<Command>> {
        let open = find(&mut self.windows, window)?;
        let scene = (open.compositor).scene(None, open.scale, now);
        Some(scene.commands.to_vec())
    }

    pub fn handle(&mut self, message: Message) {
        match message {
            Message::Open(id, target, config) => {
                let renderer = self.renderer(target.format());
                let size = target.size();
                self.windows.retain(|open| open.id != id);
                self.windows.push(Window {
                    id,
                    compositor: Compositor::default(),
                    renderer: Some(renderer),
                    pending_atlas: Vec::new(),
                    target: Some(target),
                    config,
                    pacing: FramePacing::new(config.interval, config.pacing),
                    clear: Color::TRANSPARENT,
                    scale: 1.0,
                    size,
                    debt: Debt::default(),
                    surfaced: false,
                });
            }
            Message::Configure(id, config) => {
                let Some(window) = find(&mut self.windows, id) else {
                    return;
                };
                window.config = config;
                window.pacing.set(config.interval, config.pacing);
                self.events.extend(window.unseen());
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
                if let Some(renderer) = &mut window.renderer {
                    renderer.trim(Trim::LowMemory);
                }
                self.events.extend(window.unseen());
                let _ = reply.send(());
            }
            Message::Attach(id, target) => {
                let format = target.format();
                let Some(index) = self.windows.iter().position(|open| open.id == id) else {
                    return;
                };
                if self.windows[index]
                    .renderer
                    .as_ref()
                    .is_none_or(|renderer| renderer.format() != format)
                {
                    let mut renderer = self.renderer(format);
                    let window = &mut self.windows[index];
                    for uploads in window.pending_atlas.drain(..) {
                        renderer.upload_atlas(&uploads);
                    }
                    window.renderer = Some(renderer);
                }
                let window = &mut self.windows[index];
                window.target = Some(target);
                window.fit(&self.gpu);
                window.pacing.reset();
                window.debt.lose();
            }
            Message::Reconnect(gpu) => self.reconnect(gpu),
            Message::Trim(id) => {
                if let Some(renderer) =
                    find(&mut self.windows, id).and_then(|window| window.renderer.as_mut())
                {
                    renderer.trim(Trim::LowMemory);
                }
            }
            Message::Applied(id) => {
                if let Some(window) = find(&mut self.windows, id)
                    && let Some(target) = &mut window.target
                {
                    target.applied();
                    window.fit(&self.gpu);
                }
            }
            Message::Redraw(id, commit, now, reply) => {
                self.commit(id, commit);
                if let Some(window) = find(&mut self.windows, id) {
                    window.debt.lose();
                    self.draw(id, now);
                }
                let _ = reply.send(());
            }
            Message::Resizing(id) => {
                if let Some(window) = find(&mut self.windows, id) {
                    window.debt.require();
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
        let bounds = Rect::new(0.0, 0.0, width as f32, height as f32);
        let scene = (window.compositor).scene(Some(bounds), window.scale, now);
        let renderer = window.renderer.as_mut()?;
        renderer.draw(now, viewport, window.clear, scene, &self.surfaces, |_| view);
        window.debt.lose();
        Some(read_texture(&self.gpu, texture))
    }

    fn reconnect(&mut self, gpu: Gpu) {
        self.surfaces.reconnect(&gpu);
        self.gpu = gpu;
        self.pipelines.clear();
        for window in &mut self.windows {
            window.target = None;
            window.renderer = None;
            self.events.extend(window.unseen());
        }
    }

    fn commit(&mut self, id: WindowId, commit: Commit) {
        let Some(window) = find(&mut self.windows, id) else {
            return;
        };
        if let Some(renderer) = &mut window.renderer {
            renderer.upload_atlas(&commit.atlas);
        } else if !commit.atlas.is_empty() {
            if commit.atlas.cleared {
                window.pending_atlas.clear();
            }
            window.pending_atlas.push(commit.atlas);
        }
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
        if size != window.size || scale != window.scale {
            (window.size, window.scale) = (size, scale);
            window.fit(&self.gpu);
            window.debt.require();
        }
        window.debt.receive(commit.seq);
        self.events.extend(window.unseen());
    }

    pub fn next_wake(&mut self, now: f64) -> Option<f64> {
        self.latch();
        let maintain = self.surfaces.next_deadline().map(|deadline| {
            now + deadline
                .saturating_duration_since(Instant::now())
                .as_secs_f64()
        });
        let wanting = self.windows.iter().filter_map(|window| window.wake_at(now));
        let mut renderers = self
            .windows
            .iter()
            .filter_map(|window| window.renderer.as_ref());
        let expiring = renderers.clone().filter_map(Renderer::next_expiry);
        let warming = renderers.any(Renderer::is_warming);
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
        for renderer in self
            .windows
            .iter_mut()
            .filter_map(|window| window.renderer.as_mut())
        {
            if renderer.next_expiry().is_some_and(|at| at <= now) {
                renderer.trim(Trim::Expired(now));
            }
        }
        if idle {
            let _warm = trace_span!("warm").entered();
            self.windows
                .iter_mut()
                .filter_map(|window| window.renderer.as_mut())
                .any(Renderer::warm_next);
        }
        self.finish();
        !idle
    }

    pub fn finish_warmup(&mut self) {
        for renderer in self
            .windows
            .iter_mut()
            .filter_map(|window| window.renderer.as_mut())
        {
            while renderer.warm_next() {}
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
        if !window.ready() {
            return;
        }
        let (Some(target), Some(renderer)) = (&mut window.target, &mut window.renderer) else {
            return;
        };
        let started = Instant::now();
        let (width, height) = target.size();
        let viewport = Viewport::new(width, height, window.scale);
        let bounds = Rect::new(0.0, 0.0, width as f32, height as f32);
        let scene = (window.compositor).scene(Some(bounds), window.scale, now);
        let (gpu, lost, resizing) = (&self.gpu, window.debt.lost(), !window.debt.settled());
        let presenting = Presenting {
            geometry: resizing || window.pacing.geometric(now),
            clear: window.clear,
        };
        let (mut frame, mut retry, mut missed) = (None, false, false);
        let mut acquiring = Duration::ZERO;
        {
            let _encode = trace_span!("encode").entered();
            let acquire = |changed: bool| {
                if !changed && !lost {
                    return None;
                }
                let _acquire = trace_span!("acquire").entered();
                let began = Instant::now();
                let mut acquired = target.acquire(gpu, presenting);
                if lost && matches!(acquired, Acquire::Retry) {
                    acquired = target.acquire(gpu, presenting);
                }
                let acquired = match acquired {
                    Acquire::Frame(acquired) => Some(frame.insert(acquired).view.clone()),
                    Acquire::Retry => {
                        retry = true;
                        None
                    }
                    Acquire::Skip => None,
                };
                missed = acquired.is_none();
                acquiring += began.elapsed();
                acquired
            };
            renderer.draw(now, viewport, window.clear, scene, &self.surfaces, acquire);
        }
        let encode = started.elapsed().saturating_sub(acquiring);
        let mut present = Duration::ZERO;
        let shown = frame.is_some();
        if let Some(frame) = frame {
            let _present = trace_span!("present").entered();
            let began = Instant::now();
            target.present(&self.gpu, frame, presenting);
            present = began.elapsed();
        }
        let pending = target.pending();
        let presented = now + (acquiring + present).as_secs_f64();
        self.stats = RenderStats {
            emitted: window.compositor.emitted() as u32,
            ..renderer.stats()
        };
        trace!(target: "rouge::render", stats = ?self.stats, memory = ?renderer.memory());
        if missed {
            window.debt.lose();
        } else {
            window.debt.show();
        }
        if retry {
            return;
        }
        window.pacing.record(presented, encode, resizing && shown);
        window.surfaced = false;
        (self.surfaces).presented(Instant::now(), window.config.interval);
        let composited = CompositeTiming {
            encode,
            acquire: acquiring,
            present,
        };
        let answered = window.answer(Some(composited));
        if answered.is_none() && pending {
            self.events.push((window.id, CompositorEvent::Handed));
        }
        self.events.extend(answered);
    }

    pub fn events(&mut self) -> impl Iterator<Item = (WindowId, CompositorEvent)> + '_ {
        self.events.drain(..)
    }
}

fn find(windows: &mut [Window], id: WindowId) -> Option<&mut Window> {
    windows.iter_mut().find(|window| window.id == id)
}
