#![allow(dead_code)]

use rouge_core::access::Role;
use rouge_core::testing::{LINEAR, TestUi, Work, WorkError};
use rouge_core::{
    Animation, Color, Commit, CompositorActor, CompositorEvent, Content, EffectSlot, Frame,
    LayerId, LayerProp, Layers, Message, MotionId, Nested, Pacing, Point, Pose, Quad, Rect,
    ShaderEffect, Size, SurfaceOp, SurfaceSource, SurfaceStatus, Timing, Warmup, WindowConfig,
    WindowId,
};
use rouge_core::{FrameStats, ImeEvent, Styled, div, editable, show, text};
use rouge_reactive::{Signal, signal};
use rouge_render::headless::{Image, headless_gpu};
use rouge_render::testing::RecordingPresenter;
use rouge_render::{
    DrawList, EffectInstance, GpuError, Handoff, Presenting, RenderMemory, RenderStats,
    SurfaceConfig, Surfaces, Target,
};
use std::error::Error;
use std::future::Future;
use std::mem::take;
use std::pin::Pin;
use std::sync::mpsc::{Receiver, channel};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

pub(crate) const WINDOW: WindowId = WindowId(0);

const SIZE: (u32, u32) = (100, 100);

const CONFIG: WindowConfig = WindowConfig {
    interval: Duration::from_millis(10),
    visible: true,
    pacing: Pacing::Compositor,
};

pub(crate) fn quads(quads: impl IntoIterator<Item = Quad>) -> DrawList {
    let mut list = DrawList::new();
    quads.into_iter().for_each(|quad| list.push_quad(quad));
    list
}

pub(crate) fn background() -> DrawList {
    quads([Quad::new(Rect::new(0.0, 0.0, 100.0, 100.0), Color::WHITE)])
}

pub(crate) fn square() -> DrawList {
    quads([Quad::new(Rect::new(0.0, 0.0, 20.0, 20.0), Color::RED)])
}

pub(crate) struct StageBuilder {
    background: Option<DrawList>,
    child: Option<DrawList>,
    origin: Point,
    size: Size,
    clip: Option<Rect>,
    surface: Option<SurfaceSource>,
    warmup: Warmup,
    handoff: Handoff,
    pacing: Pacing,
}

impl Default for StageBuilder {
    fn default() -> Self {
        StageBuilder {
            background: None,
            child: None,
            origin: Point::ZERO,
            size: Size::new(20.0, 20.0),
            clip: None,
            surface: None,
            warmup: Warmup::default(),
            handoff: Handoff::Shown,
            pacing: Pacing::Compositor,
        }
    }
}

impl StageBuilder {
    pub(crate) fn background(mut self, list: DrawList) -> Self {
        self.background = Some(list);
        self
    }

    pub(crate) fn at(mut self, x: f32, y: f32) -> Self {
        self.origin = Point::new(x, y);
        self
    }

    pub(crate) fn child(mut self, list: DrawList) -> Self {
        self.child = Some(list);
        self
    }

    pub(crate) fn clip(mut self, clip: Rect) -> Self {
        self.clip = Some(clip);
        self
    }

    pub(crate) fn sized(mut self, width: f32, height: f32) -> Self {
        self.size = Size::new(width, height);
        self
    }

    pub(crate) fn surface(mut self, source: SurfaceSource) -> Self {
        self.surface = Some(source);
        self
    }

    pub(crate) fn warm(mut self, warmup: Warmup) -> Self {
        self.warmup = warmup;
        self
    }

    pub(crate) fn paced(mut self, pacing: Pacing) -> Self {
        self.pacing = pacing;
        self
    }

    pub(crate) fn handing_off(mut self) -> Self {
        self.handoff = Handoff::Pending;
        self
    }

    pub(crate) fn build(self) -> Result<Stage, GpuError> {
        let gpu = headless_gpu()?.with_warmup(self.warmup);
        let mut actor = CompositorActor::new(gpu.clone(), Surfaces::new(&gpu));
        let (presenter, handed) = RecordingPresenter::new(self.handoff);
        let target = Target::offscreen(&gpu, SIZE.0, SIZE.1).with_presenter(presenter);
        let config = WindowConfig {
            pacing: self.pacing,
            ..CONFIG
        };
        actor.handle(Message::Open(WINDOW, target, config));
        let mut layers = Layers::new();
        let (root, child) = (layers.create_layer(), layers.create_layer());
        let mut stage = Stage {
            root,
            child,
            layers,
            actor,
            surfaces: Vec::new(),
            status: SurfaceStatus::Waiting,
            frames: Vec::new(),
            announced: 0,
            handed,
            size: Some(SIZE),
            time: 0.0,
            config,
        };
        stage.layers.set_root(stage.root);
        stage
            .layers
            .set_frame(stage.root, Rect::new(0.0, 0.0, 100.0, 100.0));
        let mut nested = Vec::new();
        let surface = self.surface.map(|source| {
            let id = source.id();
            let placement = SurfaceConfig {
                width: self.size.width as u32,
                height: self.size.height as u32,
                scale: 1.0,
                visible: true,
            };
            stage.surfaces.push(SurfaceOp::Attach(source));
            stage.surfaces.push(SurfaceOp::Place(id, placement));
            id
        });
        let child = self.child.or_else(|| surface.map(|_| DrawList::new()));
        if let Some(list) = child {
            let frame = Rect {
                origin: self.origin,
                size: self.size,
            };
            stage.layers.set_frame(stage.child, frame);
            stage.layers.set_surface(stage.child, surface);
            stage.content(stage.child, vec![list], vec![]);
            nested.push(Nested {
                layer: stage.child,
                clip: self.clip,
                segment: 0,
            });
        }
        let behind = self.background.unwrap_or_else(background);
        stage.content(stage.root, vec![behind, DrawList::new()], nested);
        stage.sync();
        Ok(stage)
    }
}

pub(crate) struct Stage {
    pub(crate) root: LayerId,
    pub(crate) child: LayerId,
    pub(crate) layers: Layers,
    pub(crate) actor: CompositorActor,
    surfaces: Vec<SurfaceOp>,
    status: SurfaceStatus,
    frames: Vec<Frame>,
    announced: usize,
    handed: Receiver<Presenting>,
    size: Option<(u32, u32)>,
    time: f64,
    config: WindowConfig,
}

impl Stage {
    pub(crate) fn set(&mut self, id: LayerId, prop: LayerProp, value: f32) {
        self.layers.set_prop(id, prop, value, false);
    }

    pub(crate) fn pose(&mut self, id: LayerId, pose: Pose, animate: bool) {
        for (prop, value) in pose.iter() {
            self.layers.set_prop(id, prop, value, animate);
        }
    }

    pub(crate) fn effect<T: ShaderEffect>(
        &mut self,
        id: LayerId,
        slot: EffectSlot,
        effect: &T,
        animate: bool,
    ) {
        let effect = Some(EffectInstance::new(effect));
        self.layers.set_effect(id, slot, effect, animate);
    }

    pub(crate) fn effect_off(&mut self, id: LayerId, slot: EffectSlot) {
        self.layers.set_effect(id, slot, None, false);
    }

    pub(crate) fn exit(&mut self, to: Pose) {
        self.layers.exit(self.child, to, LINEAR.into());
    }

    pub(crate) fn scroll_extent(&mut self, height: f32) {
        let (viewport, content) = (Size::new(100.0, 100.0), Size::new(100.0, height));
        self.layers.set_scroll_extent(self.child, viewport, content);
    }

    pub(crate) fn offset(&self) -> Point {
        let scroll = self.layers.scroll(self.child);
        scroll.map_or(Point::new(f32::NAN, f32::NAN), |scroll| scroll.offset)
    }

    pub(crate) fn bind(&mut self, motion: MotionId, initial: f32) {
        self.layers.create_motion(motion, initial);
        self.layers
            .bind_prop(self.child, LayerProp::TranslateX, motion);
    }

    pub(crate) fn animate(&mut self, motion: MotionId, target: f32, timing: Timing) -> Animation {
        let (done, animation) = Animation::pending();
        self.layers
            .animate_motion(motion, target, None, timing, done);
        animation
    }

    pub(crate) fn content(&mut self, id: LayerId, lists: Vec<DrawList>, nested: Vec<Nested>) {
        self.layers.set_content(id, Content { lists, nested });
    }

    pub(crate) fn run(&mut self, seconds: f32) {
        let frames = (seconds * 100.0).round() as usize;
        for _ in 0..frames {
            self.time += 0.01;
            self.layers.advance(self.time);
        }
    }

    pub(crate) fn x(&self, id: LayerId) -> f32 {
        let x = self
            .layers
            .pose(id)
            .map_or(f32::NAN, |pose| pose.translate.x);
        (x * 100.0).round() / 100.0
    }

    pub(crate) fn sync(&mut self) {
        let commit = Commit {
            size: self.size.take(),
            surfaces: take(&mut self.surfaces),
            ..self.layers.commit()
        };
        self.actor.handle(Message::Commit(WINDOW, commit));
        self.collect();
    }

    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        self.size = Some((width, height));
        self.sync();
    }

    pub(crate) fn resizing(&mut self) {
        self.actor.handle(Message::Resizing(WINDOW));
        self.collect();
    }

    pub(crate) fn applied(&mut self) {
        self.actor.handle(Message::Applied(WINDOW));
        self.collect();
    }

    pub(crate) fn show(&mut self, visible: bool) {
        let config = WindowConfig {
            visible,
            ..self.config
        };
        self.actor.handle(Message::Configure(WINDOW, config));
        self.collect();
    }

    pub(crate) fn detach(&mut self) -> bool {
        let (reply, detached) = channel();
        self.actor.handle(Message::Detach(WINDOW, reply));
        self.collect();
        detached.try_recv().is_ok()
    }

    pub(crate) fn attach(&mut self) {
        let target = Target::offscreen(self.actor.gpu(), SIZE.0, SIZE.1);
        self.actor.handle(Message::Attach(WINDOW, target));
        self.collect();
    }

    pub(crate) fn frame(&mut self, now: f64) {
        self.actor.frame(now);
        self.collect();
    }

    pub(crate) fn draw(&mut self) -> RenderStats {
        self.sync();
        self.actor.draw(WINDOW, self.time);
        self.collect();
        self.actor.stats()
    }

    fn collect(&mut self) {
        for (_, event) in self.actor.events() {
            match event {
                CompositorEvent::Presented(frame) => self.frames.push(frame),
                CompositorEvent::Surface(_, status) => self.status = status,
                CompositorEvent::Handed => self.announced += 1,
                CompositorEvent::Closed => {}
            }
        }
    }

    pub(crate) fn memory(&self) -> Result<RenderMemory, &'static str> {
        self.actor
            .memory(WINDOW)
            .ok_or("the stage window is closed")
    }

    pub(crate) fn presented(&mut self) -> usize {
        self.frames().len()
    }

    pub(crate) fn frames(&mut self) -> Vec<Frame> {
        take(&mut self.frames)
    }

    pub(crate) fn announced(&mut self) -> usize {
        take(&mut self.announced)
    }

    pub(crate) fn handed(&mut self) -> Vec<bool> {
        let handed = self.handed.try_iter();
        handed.map(|presenting| presenting.geometry).collect()
    }

    pub(crate) fn surfaces(&mut self) -> &mut Surfaces {
        self.actor.surfaces()
    }

    pub(crate) fn status(&self) -> SurfaceStatus {
        self.status.clone()
    }

    pub(crate) fn wait(&self) -> Result<(), GpuError> {
        self.actor.gpu().wait()
    }

    pub(crate) fn image(&self) -> Result<Image, Box<dyn Error>> {
        Ok(self
            .actor
            .image(WINDOW)
            .ok_or("the stage window is closed")??)
    }

    pub(crate) fn pixel(&self, x: u32, y: u32) -> Result<[u8; 4], Box<dyn Error>> {
        Ok(self.image()?.pixel(x, y))
    }
}

pub(crate) fn settled(animation: &mut Animation) -> Option<bool> {
    match Pin::new(animation).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(completed) => Some(completed),
        Poll::Pending => None,
    }
}

pub(crate) fn empty_field() -> TestUi {
    let value = signal(String::new());
    TestUi::new(move || {
        let field = editable(value).w_full().h(20.0).test_id("field");
        div().size_full().child(field)
    })
}

pub(crate) fn lifting(mut ui: TestUi) -> TestUi {
    ui.record();
    ui.lift_input(true);
    ui
}

pub(crate) fn settle(ui: &mut TestUi, flush: bool) -> bool {
    ui.journaled(|journal, ui| journal.settle(ui, flush)) == Some(true)
}

pub(crate) fn counter() -> TestUi {
    TestUi::new(|| {
        let count = signal(0);
        let add = div()
            .role(Role::Button)
            .h(30.0)
            .test_id("add")
            .on_click(move |_| count.update(|count| *count += 1))
            .child(text("+ 1").h(20.0));
        let lots = || text("That is a lot.").h(20.0).test_id("lots");
        div()
            .size_full()
            .flex()
            .col()
            .test_id("page")
            .child(
                text(move || format!("Count: {}", count.get()))
                    .h(20.0)
                    .test_id("count"),
            )
            .child(add)
            .child(show(move || count.get() >= 2, lots))
    })
}

pub(crate) fn row_widths(ui: &mut TestUi) -> Vec<f32> {
    let mut widths = Vec::new();
    let mut x = 0.5;
    while let Some(b) = ui
        .bounds_at(Point::new(x, 5.0))
        .filter(|b| b.size.height == 10.0)
    {
        widths.push(b.size.width);
        x = b.origin.x + b.size.width + 0.5;
    }
    widths
}

pub(crate) fn only_composited(frame: FrameStats) -> Result<(), WorkError> {
    let work = Work {
        frame,
        ..Work::default()
    };
    work.at_most(&[("layouts", 0), ("paints", 0), ("layer_paints", 0)])
}

pub(crate) fn preedit(text: &str, cursor: Option<(usize, usize)>) -> ImeEvent {
    ImeEvent::Preedit {
        text: text.to_owned(),
        cursor,
    }
}

pub(crate) fn focused(text: &str) -> (Signal<String>, TestUi) {
    let value = signal(text.to_owned());
    let mut ui = field(value);
    ui.click(Point::new(20.0, 15.0));
    (value, ui)
}

pub(crate) fn field(value: Signal<String>) -> TestUi {
    TestUi::new(move || div().size_full().p(10.0).child(editable(value).w_full()))
}
