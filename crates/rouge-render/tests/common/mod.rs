#![allow(dead_code)]

use rouge_render::headless::{Headless, Image, headless_gpu};
use rouge_render::{
    Affine, Atlas, Color, Command, Corners, DrawList, DrawLists, EffectDraw, Glass, GpuError,
    Group, ImageData, LayerDraw, ListKey, Node, Quad, Rect, RenderMemory, RenderStats, Scene,
    SurfaceDraw, SurfaceId, Surfaces, Trim, Viewport, Warmup,
};
use std::array::from_fn;
use std::error::Error;

pub(crate) type TestResult = Result<(), Box<dyn Error>>;

pub(crate) const WHITE: [u8; 4] = [255, 255, 255, 255];
pub(crate) const RED: [u8; 4] = [255, 0, 0, 255];
pub(crate) const BLUE: [u8; 4] = [0, 0, 255, 255];
pub(crate) const GREEN: [u8; 4] = [0, 255, 0, 255];
pub(crate) const BLACK: [u8; 4] = [0, 0, 0, 255];
pub(crate) const CLEAR: [u8; 4] = [0, 0, 0, 0];

#[derive(Clone, Debug)]
pub(crate) struct Draw {
    pub(crate) list: Option<ListKey>,
    pub(crate) transform: Affine,
    pub(crate) opacity: f32,
    pub(crate) fill: [f32; 4],
    pub(crate) radii: Corners,
    pub(crate) backdrop: Option<EffectDraw>,
    pub(crate) scissor: Option<Rect>,
    pub(crate) offset: Option<(i32, i32)>,
    pub(crate) group: Option<(u64, Option<EffectDraw>, Vec<Draw>)>,
    pub(crate) surface: Option<(SurfaceId, Rect)>,
}

impl Default for Draw {
    fn default() -> Self {
        Draw {
            list: None,
            transform: Affine::IDENTITY,
            opacity: 1.0,
            fill: [0.0; 4],
            radii: Corners::ZERO,
            backdrop: None,
            scissor: None,
            offset: None,
            group: None,
            surface: None,
        }
    }
}

impl Draw {
    pub(crate) fn new(list: ListKey) -> Self {
        Draw {
            list: Some(list),
            ..Draw::default()
        }
    }

    pub(crate) fn group(key: u64, children: impl Into<Vec<Draw>>) -> Self {
        Draw {
            offset: Some((0, 0)),
            group: Some((key, None, children.into())),
            ..Draw::default()
        }
    }

    pub(crate) fn group_with(key: u64, effect: EffectDraw, children: impl Into<Vec<Draw>>) -> Self {
        Draw {
            offset: Some((0, 0)),
            group: Some((key, Some(effect), children.into())),
            ..Draw::default()
        }
    }

    pub(crate) fn surface(id: SurfaceId, bounds: Rect) -> Self {
        Draw {
            surface: Some((id, bounds)),
            ..Draw::default()
        }
    }

    pub(crate) fn node(&self) -> Node {
        Node {
            transform: self.transform,
            opacity: self.opacity,
            scissor: self.scissor,
            fill: self.fill,
            radii: self.radii,
            offset: self.offset,
        }
    }
}

pub(crate) struct Canvas {
    headless: Headless,
    atlas: Atlas,
    clear: Color,
    lists: DrawLists,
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
        })
    }

    pub(crate) fn check_frames<T: Copy, U: AsRef<[Draw]>, V: Fn(T) -> U, const N: usize>(
        size: u32,
        scale: f32,
        clear: Color,
        frames: [T; N],
        scene: impl Fn(&mut Canvas) -> V,
    ) -> Result<[RenderStats; N], Box<dyn Error>> {
        let checked =
            Self::check_sized_frames(scale, clear, frames.map(|state| (size, state)), scene)?;
        Ok(from_fn(|index| checked[index].0))
    }

    pub(crate) fn check_sized_frames<T: Copy, U: AsRef<[Draw]>, V: Fn(T) -> U>(
        scale: f32,
        clear: Color,
        frames: impl IntoIterator<Item = (u32, T)>,
        scene: impl Fn(&mut Canvas) -> V,
    ) -> Result<Vec<(RenderStats, RenderMemory)>, Box<dyn Error>> {
        let mut frames = frames.into_iter().peekable();
        let (first, _) = frames.peek().ok_or("there are no frames to check")?;
        let mut retained = Canvas::new(*first, scale, clear)?;
        let frame = scene(&mut retained);
        let mut checked = Vec::new();
        for (index, (size, state)) in frames.enumerate() {
            retained.resize(size, scale);
            let stats = retained.frame(frame(state).as_ref());
            checked.push((stats, retained.memory()));
            let mut fresh = retained.sharing(size, scale);
            let redrawn = scene(&mut fresh)(state);
            fresh.frame(redrawn.as_ref());
            let diff = retained.image()?.diff(&fresh.image()?, 0);
            if !diff.is_empty() {
                return Err(format!("frame {index} is not a full redraw: {diff}").into());
            }
        }
        Ok(checked)
    }

    pub(crate) fn resize(&mut self, size: u32, scale: f32) {
        self.headless.resize(Viewport::new(size, size, scale));
    }

    pub(crate) fn sharing(&self, size: u32, scale: f32) -> Self {
        let (gpu, pipelines) = (
            self.headless.gpu().clone(),
            self.headless.pipelines().clone(),
        );
        Canvas {
            headless: Headless::sharing(gpu, pipelines, Viewport::new(size, size, scale)),
            atlas: Atlas::new(),
            clear: self.clear,
            lists: DrawLists::new(),
        }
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

    pub(crate) fn frame(&mut self, draws: &[Draw]) -> RenderStats {
        let (nodes, effects, commands) = flatten(draws);
        self.scene_frame(&nodes, &effects, &commands)
    }

    pub(crate) fn scene_frame(
        &mut self,
        nodes: &[Node],
        effects: &[EffectDraw],
        commands: &[Command],
    ) -> RenderStats {
        let scene = Scene {
            nodes,
            effects,
            commands,
            lists: &self.lists,
        };
        self.headless.render(self.clear, scene, &mut self.atlas)
    }

    pub(crate) fn image(&self) -> Result<Image, GpuError> {
        self.headless.image()
    }

    pub(crate) fn surfaces(&mut self) -> &mut Surfaces {
        self.headless.surfaces()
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
    layers: impl FnOnce(&mut Canvas) -> Vec<Draw>,
) -> Result<Image, GpuError> {
    render_layers_on(size, Color::TRANSPARENT, layers)
}

pub(crate) fn render_layers_on(
    size: u32,
    clear: Color,
    layers: impl FnOnce(&mut Canvas) -> Vec<Draw>,
) -> Result<Image, GpuError> {
    let mut canvas = Canvas::new(size, 1.0, clear)?;
    let layers = layers(&mut canvas);
    canvas.frame(&layers);
    canvas.image()
}

pub(crate) fn over(scene: DrawList, glass: EffectDraw) -> Result<Image, GpuError> {
    render_layers(100, |canvas| {
        let glass = Draw {
            backdrop: Some(glass),
            ..Draw::default()
        };
        vec![Draw::new(canvas.add(scene)), glass]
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

pub(crate) fn checker() -> Result<ImageData, Box<dyn Error>> {
    let (red, blue) = ([255, 0, 0, 255], [0, 0, 255, 255]);
    Ok(ImageData::rgba8(2, 2, [red, blue, blue, red].concat())?)
}

pub(crate) fn moved(list: ListKey, x: f32, y: f32) -> Draw {
    Draw {
        transform: Affine::translate(x, y),
        ..Draw::new(list)
    }
}

pub(crate) fn faded_group(key: u64, children: impl Into<Vec<Draw>>) -> Draw {
    Draw {
        opacity: 0.5,
        ..Draw::group(key, children)
    }
}

pub(crate) fn square(color: Color) -> DrawList {
    quads([Quad::new(Rect::new(10.0, 10.0, 20.0, 20.0), color)])
}

pub(crate) const GLASS_PIXELS: u64 = 224 * 224;

pub(crate) fn wide_glass(bounds: Rect) -> Draw {
    Draw {
        backdrop: Some(backdrop(bounds, 4.0)),
        ..Draw::default()
    }
}

pub(crate) fn under_glass(
    canvas: &mut Canvas,
    glasses: &[&Draw],
) -> impl Fn((f32, f32, f32)) -> Vec<Draw> + use<> {
    let window = quads([Quad::new(Rect::new(0.0, 0.0, 256.0, 256.0), Color::BLUE)]);
    let background = canvas.add(window);
    let (scene, mark) = (canvas.add(split_scene()), canvas.add(square(Color::RED)));
    let glasses: Vec<_> = glasses.iter().map(|draw| (*draw).clone()).collect();
    move |(shade, x, y)| {
        let shaded = Draw {
            opacity: shade,
            ..Draw::new(background)
        };
        let mut layers = vec![shaded, Draw::new(scene), moved(mark, x, y)];
        layers.extend_from_slice(&glasses);
        layers
    }
}

pub(crate) const INSTANCE_BYTES: u64 = 84;

fn flatten(draws: &[Draw]) -> (Vec<Node>, Vec<EffectDraw>, Vec<Command>) {
    let (mut nodes, mut effects, mut commands) = (Vec::new(), Vec::new(), Vec::new());
    flatten_into(draws, &mut nodes, &mut effects, &mut commands);
    (nodes, effects, commands)
}

fn flatten_into(
    draws: &[Draw],
    nodes: &mut Vec<Node>,
    effects: &mut Vec<EffectDraw>,
    commands: &mut Vec<Command>,
) {
    for draw in draws {
        let node = nodes.len() as u32;
        nodes.push(draw.node());
        if let Some((key, effect, children)) = &draw.group {
            let effect = effect.map(|effect| {
                effects.push(effect);
                (effects.len() - 1) as u32
            });
            let slot = commands.len();
            commands.push(Command::Group(Group {
                node,
                key: *key,
                effect,
                len: 0,
            }));
            flatten_into(children, nodes, effects, commands);
            let len = (commands.len() - slot - 1) as u32;
            if let Command::Group(group) = &mut commands[slot] {
                group.len = len;
            }
        } else if let Some((id, bounds)) = draw.surface {
            commands.push(Command::Surface(SurfaceDraw { node, id, bounds }));
        } else {
            let backdrop = draw.backdrop.map(|effect| {
                effects.push(effect);
                (effects.len() - 1) as u32
            });
            commands.push(Command::Draw(LayerDraw {
                node,
                list: draw.list,
                backdrop,
            }));
        }
    }
}
