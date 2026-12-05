#![allow(dead_code)]

use rouge_render::headless::{Headless, Image, headless_gpu};
use rouge_render::{
    Atlas, Color, Command, DrawList, DrawLists, EffectDraw, Glass, GpuError, LayerDraw, ListKey,
    Quad, Rect, RenderMemory, RenderStats, Scene, Trim, Viewport, Warmup,
};
use std::error::Error;

pub(crate) type TestResult = Result<(), Box<dyn Error>>;

pub(crate) const WHITE: [u8; 4] = [255, 255, 255, 255];
pub(crate) const RED: [u8; 4] = [255, 0, 0, 255];
pub(crate) const BLUE: [u8; 4] = [0, 0, 255, 255];
pub(crate) const CLEAR: [u8; 4] = [0, 0, 0, 0];

pub(crate) struct Canvas {
    headless: Headless,
    atlas: Atlas,
    clear: Color,
    lists: DrawLists,
    commands: Vec<Command>,
}

impl Canvas {
    pub(crate) fn new(size: u32, scale: f32, clear: Color) -> Result<Self, GpuError> {
        Self::warmed(size, scale, clear, Warmup::default())
    }

    pub(crate) fn warmed(
        size: u32,
        scale: f32,
        clear: Color,
        warmup: Warmup,
    ) -> Result<Self, GpuError> {
        let gpu = headless_gpu()?.with_warmup(warmup);
        Ok(Canvas {
            headless: Headless::with_gpu(gpu, Viewport::new(size, size, scale)),
            atlas: Atlas::new(),
            clear,
            lists: DrawLists::new(),
            commands: Vec::new(),
        })
    }

    #[track_caller]
    pub(crate) fn check_frames<T: Copy, U: AsRef<[LayerDraw]>, V: Fn(T) -> U, const N: usize>(
        size: u32,
        scale: f32,
        clear: Color,
        frames: [T; N],
        scene: impl Fn(&mut Canvas) -> V,
    ) -> Result<[RenderStats; N], GpuError> {
        const { assert!(N > 0) };
        let canvas = || Canvas::new(size, scale, clear);
        let mut retained = canvas()?;
        let frame = scene(&mut retained);
        let stats = frames.map(|state| retained.frame(frame(state).as_ref()));
        let mut fresh = canvas()?;
        let final_frame = scene(&mut fresh)(frames[N - 1]);
        fresh.frame(final_frame.as_ref());
        assert_eq!(retained.image()?, fresh.image()?);
        Ok(stats)
    }

    pub(crate) fn atlas(&mut self) -> &mut Atlas {
        &mut self.atlas
    }

    pub(crate) fn add(&mut self, list: DrawList) -> ListKey {
        self.lists.insert(list)
    }

    pub(crate) fn remove(&mut self, key: ListKey) {
        self.lists.remove(key);
    }

    pub(crate) fn list(&mut self, key: ListKey) -> Result<&mut DrawList, &'static str> {
        self.lists.get_mut(key).ok_or("the list was never added")
    }

    pub(crate) fn frame(&mut self, layers: &[LayerDraw]) -> RenderStats {
        let commands: Vec<_> = layers.iter().copied().map(Command::Draw).collect();
        self.commands_frame(&commands)
    }

    pub(crate) fn frame_of(&mut self, lists: &DrawLists, layers: &[LayerDraw]) -> RenderStats {
        let commands: Vec<_> = layers.iter().copied().map(Command::Draw).collect();
        let scene = Scene::new(&commands, lists);
        self.headless.render(self.clear, scene, &mut self.atlas)
    }

    pub(crate) fn commands_frame(&mut self, commands: &[Command]) -> RenderStats {
        self.commands.clear();
        self.commands.extend_from_slice(commands);
        let scene = Scene::new(&self.commands, &self.lists);
        self.headless.render(self.clear, scene, &mut self.atlas)
    }

    pub(crate) fn image(&self) -> Result<Image, GpuError> {
        self.headless.image()
    }

    pub(crate) fn memory(&self) -> RenderMemory {
        self.headless.memory()
    }

    pub(crate) fn advance(&mut self, seconds: f64) {
        self.headless.advance(seconds);
    }

    pub(crate) fn live_textures(&self) -> isize {
        self.headless
            .gpu()
            .device
            .get_internal_counters()
            .hal
            .textures
            .read()
    }

    pub(crate) fn allocated_bytes(&self) -> Option<u64> {
        self.headless
            .gpu()
            .device
            .generate_allocator_report()
            .map(|report| report.total_allocated_bytes)
    }

    pub(crate) fn next_expiry(&self) -> Option<f64> {
        self.headless.next_expiry()
    }

    pub(crate) fn trim(&mut self, trim: Trim) {
        self.headless.trim(trim);
    }
}

pub(crate) fn render_layers(
    size: u32,
    layers: impl FnOnce(&mut Canvas) -> Vec<LayerDraw>,
) -> Result<Image, GpuError> {
    render_layers_on(size, Color::TRANSPARENT, layers)
}

pub(crate) fn render_layers_on(
    size: u32,
    clear: Color,
    layers: impl FnOnce(&mut Canvas) -> Vec<LayerDraw>,
) -> Result<Image, GpuError> {
    let mut canvas = Canvas::new(size, 1.0, clear)?;
    let layers = layers(&mut canvas);
    canvas.frame(&layers);
    canvas.image()
}

pub(crate) fn over(scene: DrawList, glass: EffectDraw) -> Result<Image, GpuError> {
    render_layers(100, |canvas| {
        let glass = LayerDraw {
            backdrop: Some(glass),
            ..LayerDraw::default()
        };
        vec![LayerDraw::new(canvas.add(scene)), glass]
    })
}

pub(crate) fn quads(quads: impl IntoIterator<Item = Quad>) -> DrawList {
    let mut list = DrawList::new();
    quads.into_iter().for_each(|quad| list.push_quad(quad));
    list
}

pub(crate) fn full(color: Color) -> Quad {
    Quad::new(Rect::new(0.0, 0.0, 100.0, 100.0), color)
}

pub(crate) fn split_scene() -> DrawList {
    quads([
        Quad::new(Rect::new(0.0, 0.0, 50.0, 100.0), Color::BLACK),
        Quad::new(Rect::new(50.0, 0.0, 50.0, 100.0), Color::WHITE),
    ])
}

pub(crate) fn backdrop(bounds: Rect, blur: f32) -> EffectDraw {
    EffectDraw::new(&Glass::frosted(blur).edge_width(12.0), bounds)
}
