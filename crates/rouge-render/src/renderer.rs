use crate::atlas::PerFormat;
pub(crate) mod blur;
mod cache;
mod damage;
mod records;

use crate::effect::{EffectDraw, same_source};
use crate::gpu::{PipelineDesc, begin_pass, create_pipeline};
use crate::scene::{
    BatchTexture, Command, DrawList, Group, Instance, LayerDraw, ListKey, Node, Scene, SurfaceDraw,
};
use crate::surface::{AlphaMode, BufferRef, Origin, SurfaceId, Surfaces};
use crate::{Affine, AtlasUploads, AtlasWrite, Color, Corners, Gpu, ImageFormat, Rect};
use blur::{
    BlurGeometry, BlurKind, BlurPass, Kernel, MAX_BLUR_LEVELS, SCRATCH_PADDING, Source, fit,
    scratch_dims,
};
use cache::{
    BackdropTarget, GROUP_TEXTURE_STEP, GroupTarget, Images, Instances, Quads, Stamp, StampTable,
    Target, Textures, write_region,
};
use damage::{DIRECT_DAMAGE, Damage, DamageKey, Drawn, Reads, Redraw, Scissor, Summary};
use records::{
    DrawRecord, EffectRecord, Layer, Mapping, PAGE_BYTES, Record, Records, RecordsBuffer,
    RegionRecord, matrix, texel_bounds, texels,
};
use rustc_hash::{FxHashMap, FxHasher};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::collections::hash_map::Entry;
use std::fmt::{Display, Formatter, Result as FmtResult};
use std::hash::{Hash, Hasher};
use std::mem::{replace, take};
use std::ops::Range;
use std::ptr;
use std::rc::Rc;
use wgpu::{
    BindGroup, BindGroupLayout, BindGroupLayoutDescriptor, BindGroupLayoutEntry, BindingType,
    BlendState, Buffer, BufferBindingType, BufferSize, Color as ClearColor, CommandEncoder,
    CommandEncoderDescriptor, Device, FilterMode, LoadOp, PipelineLayout, PipelineLayoutDescriptor,
    PollType, Queue, RenderPass, RenderPipeline, SamplerBindingType, SamplerDescriptor,
    ShaderModule, ShaderModuleDescriptor, ShaderSource, ShaderStages, TextureFormat,
    TextureSampleType, TextureView, TextureViewDescriptor, TextureViewDimension,
    VertexBufferLayout, VertexStepMode,
};

const COMMON_WGSL: &str = include_str!("shaders/common.wgsl");
const PRIMITIVE_WGSL: &str = include_str!("shaders/primitive.wgsl");
const EFFECT_WGSL: &str = include_str!("shaders/effect.wgsl");
const FULLSCREEN_WGSL: &str = include_str!("shaders/fullscreen.wgsl");
const UNBOUNDED_MARGIN: f32 = 1.0e9;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}

impl Viewport {
    pub const fn new(width: u32, height: u32, scale: f32) -> Self {
        Viewport {
            width,
            height,
            scale,
        }
    }
}

#[derive(Clone, Copy)]
struct Frame<'a> {
    scene: Scene<'a>,
    surfaces: &'a Surfaces,
    scale: f32,
}

struct ResolvedLayer<'a> {
    node: &'a Node,
    list: Option<&'a DrawList>,
    backdrop: Option<(&'a EffectDraw, Rect)>,
    drawn: Option<Rect>,
    extent: Rect,
}

impl ResolvedLayer<'_> {
    fn summary(&self) -> Summary {
        let mut hasher = FxHasher::default();
        (0u8, self.list.map(|list| (list.id(), list.revision()))).hash(&mut hasher);
        self.node.hash_into(&mut hasher);
        hash_effect(self.backdrop.map(|(draw, _)| draw), &mut hasher);
        Summary {
            fingerprint: hasher.finish(),
            extent: self.extent,
        }
    }
}

impl<'a> Frame<'a> {
    fn resolve_layer(&self, draw: &LayerDraw) -> Option<ResolvedLayer<'a>> {
        let node = self
            .scene
            .node(draw.node)
            .filter(|node| node.opacity > 0.0)?;
        let list = draw.list.and_then(|key| self.scene.lists.get(key));
        let backdrop = self.scene.effect(draw.backdrop).map(|backdrop| {
            let reach = backdrop.bounds.inflate(backdrop.effect.margin());
            (backdrop, device_rect(&node.transform, &reach, self.scale))
        });
        let drawn = list
            .and_then(DrawList::extent)
            .map(|extent| device_rect(&node.transform, &extent, self.scale).inflate(1.0));
        let behind = backdrop.map(|(_, rect)| rect);
        let reach = match (drawn, behind) {
            (Some(drawn), Some(behind)) => drawn.union(&behind),
            (drawn, behind) => drawn.or(behind)?,
        };
        let extent = within(reach, node.scissor)?;
        Some(ResolvedLayer {
            node,
            list,
            backdrop,
            drawn,
            extent,
        })
    }

    fn surface_summary(&self, draw: &SurfaceDraw) -> Option<(&'a Node, Summary)> {
        let node = self
            .scene
            .node(draw.node)
            .filter(|node| node.opacity > 0.0)?;
        let reach = device_rect(&node.transform, &draw.bounds, self.scale).inflate(1.0);
        let extent = within(reach, node.scissor)?;
        let mut hasher = FxHasher::default();
        (2u8, draw.id, self.surfaces.frame(draw.id)).hash(&mut hasher);
        draw.bounds.to_array().map(f32::to_bits).hash(&mut hasher);
        node.hash_into(&mut hasher);
        let summary = Summary {
            fingerprint: hasher.finish(),
            extent,
        };
        Some((node, summary))
    }

    fn digest(&self, group: usize, contents: &mut [Option<Summary>]) {
        for index in (group..self.scene.next(group)).rev() {
            if let Command::Group(_) = self.scene.commands[index] {
                contents[index] = self.content(index, contents);
            }
        }
    }

    fn content(&self, index: usize, contents: &[Option<Summary>]) -> Option<Summary> {
        let mut hasher = FxHasher::default();
        self.scale.to_bits().hash(&mut hasher);
        let mut bounds: Option<Rect> = None;
        let (mut child, end) = (index + 1, self.scene.next(index));
        while child < end {
            if let Some(summary) = self.summary(child, contents) {
                summary.fingerprint.hash(&mut hasher);
                bounds = Some(bounds.map_or(summary.extent, |known| known.union(&summary.extent)));
            }
            child = self.scene.next(child);
        }
        Some(Summary {
            fingerprint: hasher.finish(),
            extent: bounds?,
        })
    }

    fn group_summary(
        &self,
        group: &Group,
        content: Summary,
    ) -> Option<(&'a Node, Option<&'a EffectDraw>, Summary)> {
        let node = self
            .scene
            .node(group.node)
            .filter(|node| node.opacity > 0.0)?;
        let effect = self.scene.effect(group.effect);
        let spread = effect.map_or(0.0, |effect| {
            let blur = Kernel::new(effect.effect.content_blur() * self.scale);
            effect.effect.margin() * self.scale + blur.reach()
        });
        let reach = content.extent.translate(node.shift()).inflate(spread);
        let extent = within(reach, node.scissor)?;
        let mut hasher = FxHasher::default();
        (1u8, group.key, content.fingerprint).hash(&mut hasher);
        content
            .extent
            .to_array()
            .map(f32::to_bits)
            .hash(&mut hasher);
        node.hash_into(&mut hasher);
        hash_effect(effect, &mut hasher);
        let summary = Summary {
            fingerprint: hasher.finish(),
            extent,
        };
        Some((node, effect, summary))
    }

    fn summary(&self, index: usize, contents: &[Option<Summary>]) -> Option<Summary> {
        match &self.scene.commands[index] {
            Command::Draw(draw) => self.resolve_layer(draw).map(|layer| layer.summary()),
            Command::Surface(draw) => self.surface_summary(draw).map(|(_, summary)| summary),
            Command::Group(group) => {
                let content = contents[index]?;
                if self.scene.direct(index) {
                    return Some(content);
                }
                self.group_summary(group, content)
                    .map(|(_, _, summary)| summary)
            }
        }
    }
}

fn within(reach: Rect, scissor: Option<Rect>) -> Option<Rect> {
    let reach = scissor.map_or(reach, |scissor| scissor.intersect(&reach));
    (!reach.is_empty()).then_some(reach)
}

fn hash_effect<T: Hasher>(effect: Option<&EffectDraw>, hasher: &mut T) {
    effect.is_some().hash(hasher);
    if let Some(effect) = effect {
        (effect.effect.wgsl(), effect.effect.inputs()).hash(hasher);
        effect.effect.values().map(f32::to_bits).hash(hasher);
        effect
            .corner_radii
            .to_array()
            .map(f32::to_bits)
            .hash(hasher);
        effect.bounds.to_array().map(f32::to_bits).hash(hasher);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderStats {
    pub instance_bytes_uploaded: u64,
    pub damaged: u64,
    pub presented: u32,
    pub draw_calls: u32,
    pub layers: u32,
    pub backdrop_passes: u32,
    pub backdrop_blurs: u32,
    pub backdrops_reused: u32,
    pub groups: u32,
    pub group_passes: u32,
    pub content_blurs: u32,
    pub image_bytes_uploaded: u64,
    pub atlas_bytes_uploaded: u64,
    pub images: u32,
    pub surfaces: u32,
    pub pipelines_created: u32,
    pub direct: u32,
    pub emitted: u32,
}

impl RenderStats {
    pub fn counters(&self) -> [(&'static str, u64); 18] {
        [
            ("instance_bytes_uploaded", self.instance_bytes_uploaded),
            ("damaged", self.damaged),
            ("presented", u64::from(self.presented)),
            ("draw_calls", u64::from(self.draw_calls)),
            ("layers", u64::from(self.layers)),
            ("backdrop_passes", u64::from(self.backdrop_passes)),
            ("backdrop_blurs", u64::from(self.backdrop_blurs)),
            ("backdrops_reused", u64::from(self.backdrops_reused)),
            ("groups", u64::from(self.groups)),
            ("group_passes", u64::from(self.group_passes)),
            ("content_blurs", u64::from(self.content_blurs)),
            ("image_bytes_uploaded", self.image_bytes_uploaded),
            ("atlas_bytes_uploaded", self.atlas_bytes_uploaded),
            ("images", u64::from(self.images)),
            ("surfaces", u64::from(self.surfaces)),
            ("pipelines_created", u64::from(self.pipelines_created)),
            ("direct", u64::from(self.direct)),
            ("emitted", u64::from(self.emitted)),
        ]
    }
}

impl Display for RenderStats {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        write_counters(f, self.counters())
    }
}

pub fn write_counters<T: Display>(
    f: &mut Formatter<'_>,
    counters: impl IntoIterator<Item = (T, u64)>,
) -> FmtResult {
    let mut busy = counters.into_iter().filter(|(_, count)| *count > 0);
    let Some((name, count)) = busy.next() else {
        return write!(f, "none");
    };
    write!(f, "{name} {count}")?;
    busy.try_for_each(|(name, count)| write!(f, ", {name} {count}"))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderMemory {
    pub scene: u64,
    pub groups: u64,
    pub group_blurs: u64,
    pub backdrops: u64,
    pub scratch: u64,
    pub atlas: u64,
    pub images: u64,
    pub instances: u64,
    pub records: u64,
}

impl RenderMemory {
    pub fn total(&self) -> u64 {
        let textures = self.scene + self.groups + self.group_blurs + self.backdrops;
        textures + self.scratch + self.atlas + self.images + self.instances + self.records
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trim {
    Expired(f64),
    LowMemory,
}

type SurfaceKey = (SurfaceId, BufferRef);

#[derive(Clone, Copy, PartialEq)]
struct Area {
    origin: (i32, i32),
    size: (u32, u32),
}

impl Area {
    fn scissor(&self, rect: Option<Rect>) -> Option<Scissor> {
        let Some(rect) = rect else {
            return Some(Scissor::full(self.size));
        };
        let snap = |v: f32| {
            const SUBPIXELS: f32 = 256.0;
            (v + (0.5 + 0.5 / SUBPIXELS)).floor()
        };
        Some(self.local(self.within(&rect, snap, snap)?))
    }

    fn shifted(&self, (x, y): (i32, i32)) -> Area {
        Area {
            origin: (self.origin.0 - x, self.origin.1 - y),
            size: self.size,
        }
    }

    fn cover(&self, rect: &Rect) -> Option<Area> {
        self.within(rect, f32::floor, f32::ceil)
    }

    fn cover_scissor(&self, rect: &Rect) -> Option<Scissor> {
        Some(self.local(self.cover(rect)?))
    }

    fn local(&self, area: Area) -> Scissor {
        Scissor {
            x: (area.origin.0 - self.origin.0) as u32,
            y: (area.origin.1 - self.origin.1) as u32,
            width: area.size.0,
            height: area.size.1,
        }
    }

    fn within(&self, rect: &Rect, low: fn(f32) -> f32, high: fn(f32) -> f32) -> Option<Area> {
        let max = rect.max();
        let span = |min: f32, max: f32, origin: i32, size: u32| {
            let (start, end) = (origin as f32, origin as f32 + size as f32);
            let lo = low(min).clamp(start, end) as i32;
            let hi = high(max).clamp(start, end) as i32;
            (lo, hi.saturating_sub(lo).max(0) as u32)
        };
        let (x, width) = span(rect.origin.x, max.x, self.origin.0, self.size.0);
        let (y, height) = span(rect.origin.y, max.y, self.origin.1, self.size.1);
        (width > 0 && height > 0).then_some(Area {
            origin: (x, y),
            size: (width, height),
        })
    }

    fn rect(&self) -> Rect {
        Rect::new(
            self.origin.0 as f32,
            self.origin.1 as f32,
            self.size.0 as f32,
            self.size.1 as f32,
        )
    }

    fn surface(&self) -> [f32; 4] {
        [
            self.size.0 as f32,
            self.size.1 as f32,
            self.origin.0 as f32,
            self.origin.1 as f32,
        ]
    }
}

#[derive(Clone, Copy)]
enum Attachment {
    Scene,
    Backdrop(usize),
    Clean(usize),
    Group(u64),
    GroupBlur(u64),
    Scratch(u32),
}

#[derive(Clone, Copy)]
enum Sampled {
    Nothing,
    Atlas(ImageFormat),
    Image(u64),
    Target(Attachment),
    Surface(SurfaceKey),
}

impl Sampled {
    fn quad(self) -> bool {
        matches!(self, Sampled::Target(_) | Sampled::Surface(_))
    }
}

struct DrawBatch {
    texture: Sampled,
    instances: Range<u32>,
}

enum Step {
    Draw {
        record: Record,
        scissor: Scissor,
        batches: Range<u32>,
    },
    Effect {
        pipeline: u32,
        record: Record,
        content: Sampled,
        backdrop: Option<usize>,
        scissor: Scissor,
    },
    Snapshot(Range<u32>),
}

enum Pass {
    Raster { key: u64, steps: Range<u32> },
    Blur(Range<u32>),
}

#[derive(Default)]
struct Plan {
    records: Records,
    pending: Vec<Step>,
    steps: Vec<Step>,
    passes: Vec<Pass>,
    reads: Vec<Read>,
    snapshots: Vec<BlurPass>,
    blurs: Vec<BlurPass>,
    batches: Vec<DrawBatch>,
    quads: Vec<Instance>,
    contents: Vec<Option<Summary>>,
    fold: Option<[f32; 4]>,
    viewport: Rect,
    scratch: (u32, u32),
}

impl Plan {
    fn begin(&mut self, area: Area, commands: usize) {
        self.records.bytes.clear();
        self.pending.clear();
        self.steps.clear();
        self.passes.clear();
        self.reads.clear();
        self.snapshots.clear();
        self.blurs.clear();
        self.batches.clear();
        self.quads.clear();
        self.contents.resize(commands, None);
        self.fold = None;
        self.viewport = area.rect();
        let pad = |kept: u32, extent: u32| {
            let needed = (extent + SCRATCH_PADDING).next_multiple_of(GROUP_TEXTURE_STEP);
            fit(kept, needed, SCRATCH_PADDING)
        };
        self.scratch = (
            pad(self.scratch.0, area.size.0),
            pad(self.scratch.1, area.size.1),
        );
    }

    fn blurs(&self) -> bool {
        let blurred = |pass: &BlurPass| !matches!(pass.kind, BlurKind::Copy);
        self.snapshots.iter().any(blurred) || self.blurs.iter().any(blurred)
    }

    fn screen(&self) -> Source {
        Source {
            origin: (0.0, 0.0),
            dims: (
                self.viewport.size.width as u32,
                self.viewport.size.height as u32,
            ),
            valid: self.viewport,
            zero_outside: false,
        }
    }

    fn group_quad(
        &mut self,
        opacity: f32,
        scissor: Scissor,
        content: Sampled,
        quad: Rect,
        mapping: Mapping,
        area: Area,
    ) {
        let [.., width, height] = mapping.bounds;
        let edge = |v: f32| (v - 0.5).ceil();
        let max = quad.max();
        let (left, top) = (edge(quad.origin.x), edge(quad.origin.y));
        let shown = Rect::new(left, top, edge(max.x) - left, edge(max.y) - top);
        let source = [0.0, 0.0, width, height];
        let instance = Instance::texture(mapping.region(), shown, Corners::ZERO, source, false);
        let layer = Layer::new(&Affine::IDENTITY, opacity, area, 1.0, Corners::ZERO);
        self.quad(layer, scissor, content, instance);
    }

    fn quad(&mut self, layer: Layer, scissor: Scissor, texture: Sampled, instance: Instance) {
        let record = self.records.push(&DrawRecord {
            layer,
            fill: [0.0; 4],
        });
        let index = self.quads.len() as u32;
        self.quads.push(instance);
        let batch = self.batches.len() as u32;
        self.batches.push(DrawBatch {
            texture,
            instances: index..index + 1,
        });
        self.pending.push(Step::Draw {
            record,
            scissor,
            batches: batch..batch + 1,
        });
    }
}

struct Read {
    index: usize,
    geometry: BlurGeometry,
    kernel: Kernel,
    region: Rect,
}

struct Behind {
    base: u64,
    drawn: Vec<Drawn>,
    reads: Option<Reads>,
    open: Option<(usize, usize)>,
    backdrops: usize,
}

struct Placed<'a> {
    draw: &'a EffectDraw,
    transform: Affine,
    opacity: f32,
    scissor: Scissor,
    content: Sampled,
    quad: Rect,
    mapping: Mapping,
    margin: f32,
}

struct Destination<'a> {
    view: &'a TextureView,
    clear: Clear<'a>,
}

enum Clear<'a> {
    All(ClearColor),
    Within(&'a [Scissor], Record),
}

enum Canvas {
    Empty,
    Direct,
    Retained { scene: Target, large: bool },
}

impl Canvas {
    fn scene(&self) -> Option<&Target> {
        match self {
            Canvas::Empty | Canvas::Direct => None,
            Canvas::Retained { scene, .. } => Some(scene),
        }
    }
}

#[derive(Default)]
struct Bound<'a> {
    pipeline: Option<&'a RenderPipeline>,
    groups: [Option<&'a BindGroup>; 3],
    page: Option<u32>,
    scissor: Option<Scissor>,
    instances: Option<&'a Buffer>,
}

impl<'a> Bound<'a> {
    fn pipeline(&mut self, pass: &mut RenderPass<'_>, pipeline: &'a RenderPipeline) {
        if rebind(&mut self.pipeline, pipeline) {
            pass.set_pipeline(pipeline);
        }
    }

    fn group(&mut self, pass: &mut RenderPass<'_>, index: u32, group: &'a BindGroup) {
        if rebind(&mut self.groups[index as usize], group) {
            pass.set_bind_group(index, group, &[]);
        }
    }

    fn page(&mut self, pass: &mut RenderPass<'_>, records: &BindGroup, page: u32) {
        if self.page.replace(page) != Some(page) {
            pass.set_bind_group(1, records, &[page]);
        }
    }

    fn scissor(&mut self, pass: &mut RenderPass<'_>, scissor: Scissor) {
        if self.scissor.replace(scissor) != Some(scissor) {
            pass.set_scissor_rect(scissor.x, scissor.y, scissor.width, scissor.height);
        }
    }

    fn instances(&mut self, pass: &mut RenderPass<'_>, buffer: &'a Buffer) {
        if rebind(&mut self.instances, buffer) {
            pass.set_vertex_buffer(0, buffer.slice(..));
        }
    }
}

fn clipped(scissor: Scissor, clips: Option<&[Scissor]>) -> impl Iterator<Item = Scissor> + '_ {
    let all = clips.is_none().then_some(scissor);
    let each = clips
        .into_iter()
        .flatten()
        .filter_map(move |clip| scissor.intersect(*clip));
    all.into_iter().chain(each)
}

fn rebind<'a, T>(slot: &mut Option<&'a T>, value: &'a T) -> bool {
    let changed = !slot.is_some_and(|bound| ptr::eq(bound, value));
    *slot = Some(value);
    changed
}

pub struct Pipelines {
    textures: Textures,
    records_layout: BindGroupLayout,
    effect_layout: PipelineLayout,
    primitive: RenderPipeline,
    fullscreen: [RenderPipeline; 3],
    fill: RenderPipeline,
    blank: Target,
    effects: RefCell<Vec<(&'static str, RenderPipeline)>>,
    warming: RefCell<VecDeque<&'static str>>,
}

impl Pipelines {
    pub fn new(gpu: &Gpu, format: TextureFormat) -> Self {
        let device = &gpu.device;
        let records_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("rouge records layout"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::VERTEX_FRAGMENT,
                ty: BindingType::Buffer {
                    ty: BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: BufferSize::new(PAGE_BYTES as u64),
                },
                count: None,
            }],
        });
        let layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("rouge texture layout"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("rouge sampler"),
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });
        let pipeline_layout = |groups: &[Option<&BindGroupLayout>]| {
            device.create_pipeline_layout(&PipelineLayoutDescriptor {
                label: Some("rouge pipeline layout"),
                bind_group_layouts: groups,
                immediate_size: 0,
            })
        };
        let base_layout = pipeline_layout(&[Some(&layout), Some(&records_layout)]);
        let effect_layout = pipeline_layout(&[Some(&layout), Some(&records_layout), Some(&layout)]);
        let blend = Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        let primitive_module = shader_module(device, "rouge primitive", PRIMITIVE_WGSL);
        let primitive = create_pipeline(
            device,
            &PipelineDesc {
                layout: &base_layout,
                module: &primitive_module,
                fragment: "fs_main",
                format,
                blend,
                buffers: &[Some(VertexBufferLayout {
                    array_stride: Instance::SIZE,
                    step_mode: VertexStepMode::Instance,
                    attributes: &Instance::ATTRIBUTES,
                })],
            },
        );
        let fullscreen_module = shader_module(device, "rouge fullscreen", FULLSCREEN_WGSL);
        let fullscreen = |fragment| {
            create_pipeline(
                device,
                &PipelineDesc {
                    layout: &base_layout,
                    module: &fullscreen_module,
                    fragment,
                    format,
                    blend: None,
                    buffers: &[],
                },
            )
        };
        let textures = Textures {
            layout,
            sampler,
            format,
        };
        let blank = textures.offscreen(device, "rouge blank", (1, 1));
        Pipelines {
            textures,
            records_layout,
            effect_layout,
            primitive,
            fill: fullscreen("fs_fill"),
            fullscreen: ["fs_blit", "fs_down", "fs_up"].map(fullscreen),
            blank,
            effects: RefCell::new(Vec::new()),
            warming: RefCell::new(gpu.warmup.shaders.iter().copied().collect()),
        }
    }

    pub fn format(&self) -> TextureFormat {
        self.textures.format
    }

    fn find_effect(&self, wgsl: &str) -> Option<u32> {
        let effects = self.effects.borrow();
        let index = effects.iter().position(|(key, _)| same_source(key, wgsl))?;
        Some(index as u32)
    }

    fn build_effect(&self, device: &Device, wgsl: &'static str) -> u32 {
        let source = format!("{EFFECT_WGSL}\n{wgsl}");
        let module = shader_module(device, "rouge effect", &source);
        let pipeline = create_pipeline(
            device,
            &PipelineDesc {
                layout: &self.effect_layout,
                module: &module,
                fragment: "fs_main",
                format: self.textures.format,
                blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                buffers: &[],
            },
        );
        let mut effects = self.effects.borrow_mut();
        let index = effects.len() as u32;
        effects.push((wgsl, pipeline));
        index
    }

    fn warm_next(&self, device: &Device) -> bool {
        while let Some(wgsl) = self.warming.borrow_mut().pop_front() {
            if !wgsl.is_empty() && self.find_effect(wgsl).is_none() {
                self.build_effect(device, wgsl);
                return true;
            }
        }
        false
    }

    fn is_warming(&self) -> bool {
        !self.warming.borrow().is_empty()
    }
}

pub struct Renderer {
    device: Device,
    queue: Queue,
    pipelines: Rc<Pipelines>,
    records: RecordsBuffer,
    instances: Instances,
    quads: Quads,
    groups: StampTable<u64, GroupTarget>,
    backdrops: Vec<BackdropTarget>,
    copies: StampTable<usize, Option<Target>>,
    canvas: Canvas,
    scratch: [Option<Target>; MAX_BLUR_LEVELS as usize],
    atlas: PerFormat<Option<Target>>,
    atlas_uploaded: u64,
    images: Images,
    surface_binds: FxHashMap<SurfaceKey, BindGroup>,
    plan: Plan,
    damage: Option<Damage>,
    frame: Stamp,
    expiry: Option<f64>,
    stats: RenderStats,
}

impl Renderer {
    pub fn new(gpu: &Gpu, pipelines: Rc<Pipelines>) -> Self {
        let (device, queue) = (&gpu.device, &gpu.queue);
        let records = RecordsBuffer::new(device, &pipelines.records_layout);
        Renderer {
            device: device.clone(),
            queue: queue.clone(),
            pipelines,
            records,
            instances: Instances::new(device),
            quads: Quads::new(device),
            groups: StampTable::default(),
            backdrops: Vec::new(),
            copies: StampTable::default(),
            canvas: Canvas::Empty,
            scratch: Default::default(),
            atlas: PerFormat::default(),
            atlas_uploaded: 0,
            images: Images::default(),
            surface_binds: FxHashMap::default(),
            plan: Plan::default(),
            damage: None,
            frame: Stamp::default(),
            expiry: None,
            stats: RenderStats::default(),
        }
    }

    pub fn stats(&self) -> RenderStats {
        self.stats
    }

    pub fn pipelines(&self) -> &Rc<Pipelines> {
        &self.pipelines
    }

    pub fn format(&self) -> TextureFormat {
        self.pipelines.textures.format
    }

    pub fn memory(&self) -> RenderMemory {
        let sum = |targets: &mut dyn Iterator<Item = &Option<Target>>| -> u64 {
            targets.flatten().map(Target::bytes).sum()
        };
        RenderMemory {
            scene: self.canvas.scene().map_or(0, Target::bytes),
            groups: sum(&mut self.groups.values().map(|group| &group.target)),
            group_blurs: sum(&mut self.groups.values().map(|group| &group.blurred)),
            backdrops: sum(
                &mut (self.backdrops.iter().map(|backdrop| &backdrop.target))
                    .chain(self.copies.values()),
            ),
            scratch: sum(&mut self.scratch.iter()),
            atlas: sum(&mut self.atlas.iter()),
            images: self.images.bytes(),
            instances: self.instances.bytes() + self.quads.bytes(),
            records: self.records.buffer.size(),
        }
    }

    pub fn next_expiry(&self) -> Option<f64> {
        self.expiry
    }

    pub fn trim(&mut self, trim: Trim) {
        let poll = match trim {
            Trim::Expired(now) => {
                self.expire(now);
                PollType::Poll
            }
            Trim::LowMemory => {
                self.release();
                PollType::wait_indefinitely()
            }
        };
        let _ = self.device.poll(poll);
    }

    fn expire(&mut self, now: f64) {
        let current = self.frame.frame;
        self.groups.expire(now, current, drop);
        self.images.expire(now, current);
        self.instances.expire(now, current);
        self.copies.expire(now, current, drop);
        let waiting = [
            self.groups.next_expiry(current),
            self.images.cached().next_expiry(current),
            self.instances.slots().next_expiry(current),
            self.copies.next_expiry(current),
        ];
        self.expiry = waiting.into_iter().flatten().reduce(f64::min);
    }

    fn idle(&self) -> bool {
        let current = self.frame.frame;
        self.groups.idle(current)
            || self.images.cached().idle(current)
            || self.instances.slots().idle(current)
            || self.copies.idle(current)
    }

    fn release(&mut self) {
        self.groups.clear();
        self.backdrops.clear();
        self.copies.clear();
        self.scratch = Default::default();
        self.canvas = Canvas::Empty;
        self.damage = None;
        self.images.expire(f64::INFINITY, self.frame.frame);
        self.instances.clear(&self.device);
        self.quads = Quads::new(&self.device);
        self.records = RecordsBuffer::new(&self.device, &self.pipelines.records_layout);
        self.surface_binds.clear();
        self.expiry = None;
    }

    pub fn upload_atlas(&mut self, uploads: &AtlasUploads) {
        if uploads.cleared {
            self.atlas = PerFormat::default();
        }
        for AtlasWrite { rect, image } in &uploads.writes {
            let format = rect.format;
            if self.atlas.get(format).is_none() {
                let size = uploads.size(format);
                let sheet =
                    self.pipelines
                        .textures
                        .sampled(&self.device, "rouge atlas", size, format);
                *self.atlas.get_mut(format) = Some(sheet);
            }
            if let Some(sheet) = self.atlas.get(format) {
                write_region(&self.queue, &sheet.texture, (rect.x, rect.y), image);
                self.atlas_uploaded += image.byte_len();
            }
        }
    }

    fn sync_list(&mut self, list: (ListKey, &DrawList)) -> u32 {
        let (start, uploaded) = self
            .instances
            .sync(&self.device, &self.queue, list, self.frame);
        self.stats.instance_bytes_uploaded += uploaded;
        start
    }

    fn sync_scratch(&mut self, scratch: (u32, u32)) {
        for (level, slot) in (0..).zip(&mut self.scratch) {
            let dims = scratch_dims(scratch, level);
            self.pipelines
                .textures
                .ensure(&self.device, slot, "rouge blur scratch", dims);
        }
    }

    pub fn warm_next(&mut self) -> bool {
        self.pipelines.warm_next(&self.device)
    }

    pub fn is_warming(&self) -> bool {
        self.pipelines.is_warming()
    }

    fn effect_pipeline(&mut self, wgsl: &'static str) -> u32 {
        if let Some(index) = self.pipelines.find_effect(wgsl) {
            return index;
        }
        self.stats.pipelines_created += 1;
        self.pipelines.build_effect(&self.device, wgsl)
    }

    fn plan_items(
        &mut self,
        frame: Frame<'_>,
        range: Range<usize>,
        area: Area,
        mut behind: Option<&mut Behind>,
        plan: &mut Plan,
    ) -> Range<u32> {
        let mark = plan.pending.len();
        let mut index = range.start;
        while index < range.end {
            if frame.scene.direct(index) {
                index += 1;
                continue;
            }
            let shown = match &frame.scene.commands[index] {
                Command::Draw(draw) => {
                    self.plan_layer(frame, draw, area, behind.as_deref_mut(), plan)
                }
                Command::Surface(draw) => self.plan_surface(frame, draw, area, plan),
                Command::Group(_) => {
                    self.plan_group(frame, index, area, behind.as_deref_mut(), plan)
                }
            };
            if let Some(behind) = behind.as_deref_mut() {
                let reads = behind.reads.take();
                if let Some(summary) = shown {
                    behind.drawn.push(Drawn { summary, reads });
                }
            }
            index = frame.scene.next(index);
        }
        let start = plan.steps.len() as u32;
        let Plan { pending, steps, .. } = plan;
        steps.extend(pending.drain(mark..));
        start..steps.len() as u32
    }

    fn plan_layer(
        &mut self,
        frame: Frame<'_>,
        draw: &LayerDraw,
        area: Area,
        behind: Option<&mut Behind>,
        plan: &mut Plan,
    ) -> Option<Summary> {
        let track = behind.is_some();
        let layer = frame.resolve_layer(draw)?;
        let ResolvedLayer {
            node,
            list,
            backdrop,
            drawn,
            ..
        } = layer;
        let scissor = area.scissor(node.scissor)?;
        let leading = behind
            .as_deref()
            .is_some_and(|behind| behind.drawn.is_empty());
        let fold = list
            .filter(|_| leading && scissor == Scissor::full(area.size))
            .filter(|_| backdrop.is_none() && opaque_layer(node))
            .and_then(DrawList::opaque_fill)
            .filter(|(rect, _)| {
                device_rect(&node.transform, rect, frame.scale).covers(&area.rect())
            });
        if let Some((backdrop, quad)) = backdrop {
            let margin = backdrop.effect.margin();
            let placed = Placed {
                draw: backdrop,
                transform: node.transform,
                opacity: node.opacity,
                scissor,
                content: Sampled::Nothing,
                quad,
                mapping: Mapping::default(),
                margin,
            };
            self.plan_effect(placed, frame.scale, area, behind, plan);
        }
        let bounded = match (node.scissor, drawn) {
            (Some(scissor), Some(extent)) => Some(scissor.intersect(&extent)),
            (scissor, extent) => scissor.or(extent),
        };
        if let (Some(list), Some(key), Some(scissor)) = (
            list.filter(|list| !list.is_empty()),
            draw.list,
            area.scissor(bounded),
        ) {
            let start = self.sync_list((key, list));
            for batch in list.batches() {
                if let Some(BatchTexture::Image(image)) = &batch.texture {
                    self.stats.image_bytes_uploaded += self.images.sync(
                        &self.pipelines.textures,
                        &self.device,
                        &self.queue,
                        image,
                        self.frame,
                    );
                }
            }
            let record = plan.records.push(&DrawRecord {
                layer: Layer::new(&node.transform, node.opacity, area, frame.scale, node.radii),
                fill: node.fill,
            });
            let first = plan.batches.len() as u32;
            plan.batches
                .extend(list.batches().iter().map(|batch| DrawBatch {
                    texture: match &batch.texture {
                        None => Sampled::Nothing,
                        Some(BatchTexture::Atlas(format)) => Sampled::Atlas(*format),
                        Some(BatchTexture::Image(image)) => Sampled::Image(image.id()),
                    },
                    instances: start + batch.instances.start..start + batch.instances.end,
                }));
            if let Some((_, color)) = fold {
                plan.fold = Some(color);
                plan.batches[first as usize].instances.start += 1;
                if plan.batches[first as usize].instances.is_empty() {
                    plan.batches.remove(first as usize);
                }
            }
            if first < plan.batches.len() as u32 {
                plan.pending.push(Step::Draw {
                    record,
                    scissor,
                    batches: first..plan.batches.len() as u32,
                });
            }
        }
        track.then(|| layer.summary())
    }

    fn plan_surface(
        &mut self,
        frame: Frame<'_>,
        draw: &SurfaceDraw,
        area: Area,
        plan: &mut Plan,
    ) -> Option<Summary> {
        let (node, summary) = frame.surface_summary(draw)?;
        let scissor = area.scissor(node.scissor)?;
        let Some(latched) = frame.surfaces.latched(draw.id) else {
            return Some(summary);
        };
        let key = (draw.id, latched.buffer);
        if let Entry::Vacant(entry) = self.surface_binds.entry(key) {
            let view = latched
                .texture
                .create_view(&TextureViewDescriptor::default());
            entry.insert(
                self.pipelines
                    .textures
                    .bind(&self.device, "rouge surface", &view),
            );
        }
        let dims = (latched.texture.width(), latched.texture.height());
        let region = latched.region;
        let origin = (region.origin.x, region.origin.y);
        let size = (region.size.width, region.size.height);
        let [x, y, width, height] = texels(origin, size, dims);
        let source = match latched.origin {
            Origin::TopLeft => [x, y, width, height],
            Origin::BottomLeft => [x, y + height, width, -height],
        };
        let opaque = latched.alpha == AlphaMode::Opaque;
        let instance = Instance::texture(draw.bounds, Rect::EVERYTHING, node.radii, source, opaque);
        let layer = Layer::new(
            &node.transform,
            node.opacity,
            area,
            frame.scale,
            Corners::ZERO,
        );
        plan.quad(layer, scissor, Sampled::Surface(key), instance);
        Some(summary)
    }

    fn plan_group(
        &mut self,
        frame: Frame<'_>,
        index: usize,
        area: Area,
        behind: Option<&mut Behind>,
        plan: &mut Plan,
    ) -> Option<Summary> {
        let Command::Group(group) = &frame.scene.commands[index] else {
            return None;
        };
        if behind.is_some() {
            frame.digest(index, &mut plan.contents);
        }
        let content = plan.contents[index]?;
        let (node, effect, summary) = frame.group_summary(group, content)?;
        let cover = area.shifted(node.offset?).cover(&content.extent)?;
        let scissor = area.scissor(node.scissor)?;
        let kept = (self.groups.get(group.key))
            .and_then(|entry| entry.target.as_ref())
            .map_or((0, 0), Target::dims);
        let slack = 4 * GROUP_TEXTURE_STEP;
        let needed = (
            fit(
                kept.0,
                cover.size.0.next_multiple_of(GROUP_TEXTURE_STEP),
                slack,
            ),
            fit(
                kept.1,
                cover.size.1.next_multiple_of(GROUP_TEXTURE_STEP),
                slack,
            ),
        );
        let signature = content.fingerprint;
        let (textures, device) = (&self.pipelines.textures, &self.device);
        let entry = self
            .groups
            .get_or_insert(group.key, self.frame, || GroupTarget {
                target: None,
                blurred: None,
                blur: (0, 0),
                area: cover,
                signature,
            });
        let resized = textures.ensure(device, &mut entry.target, "rouge group", needed);
        let fresh = !resized && entry.signature == signature && entry.area == cover;
        entry.area = cover;
        entry.signature = signature;

        let content_blur = effect.map_or(0.0, |effect| effect.effect.content_blur());
        let kernel = Kernel::new(content_blur * frame.scale);
        let source = Source {
            origin: (cover.origin.0 as f32, cover.origin.1 as f32),
            dims: needed,
            valid: cover.rect(),
            zero_outside: true,
        };
        let geometry = (kernel.levels > 0)
            .then(|| BlurGeometry::new(&source, cover.rect().inflate(kernel.reach()), kernel))
            .flatten();
        let mut mapping = Mapping::new(source.origin, cover.size, cover.size, needed);
        let mut reach = 0.0;
        let mut reblur = false;
        if let Some(geometry) = &geometry {
            let created = textures.ensure(
                device,
                &mut entry.blurred,
                "rouge group blur",
                geometry.dims,
            );
            reblur = !fresh || created || entry.blur != kernel.state();
            entry.blur = kernel.state();
            (mapping, reach) = (geometry.mapping, kernel.reach());
        } else {
            entry.blurred = None;
        }
        if !fresh {
            let inner = Area {
                origin: cover.origin,
                size: needed,
            };
            let range = index + 1..frame.scene.next(index);
            let steps = self.plan_items(frame, range, inner, None, plan);
            plan.passes.push(Pass::Raster {
                key: group.key,
                steps,
            });
        }
        if let Some(geometry) = geometry.as_ref().filter(|_| reblur) {
            let Plan {
                records,
                blurs,
                scratch,
                passes,
                ..
            } = plan;
            let slots = (
                Attachment::Group(group.key),
                Attachment::GroupBlur(group.key),
            );
            let range = geometry.passes(&source, kernel, slots, records, *scratch, blurs);
            passes.push(Pass::Blur(range));
        }
        let shift = node.shift();
        mapping.map[0] += shift.x;
        mapping.map[1] += shift.y;
        let sampled = Sampled::Target(if geometry.is_some() {
            Attachment::GroupBlur(group.key)
        } else {
            Attachment::Group(group.key)
        });
        let Some(draw) = effect.filter(|effect| !effect.effect.wgsl().is_empty()) else {
            let quad = cover.rect().translate(shift).inflate(reach);
            plan.group_quad(node.opacity, scissor, sampled, quad, mapping, area);
            return Some(summary);
        };
        let placed = Placed {
            draw,
            transform: node.transform,
            opacity: node.opacity,
            scissor,
            content: sampled,
            quad: cover
                .rect()
                .translate(shift)
                .inflate(draw.effect.margin() * frame.scale + reach),
            mapping,
            margin: UNBOUNDED_MARGIN,
        };
        self.plan_effect(placed, frame.scale, area, behind, plan);
        Some(summary)
    }

    fn plan_effect(
        &mut self,
        placed: Placed<'_>,
        scale: f32,
        area: Area,
        behind: Option<&mut Behind>,
        plan: &mut Plan,
    ) {
        let Placed {
            draw,
            transform,
            opacity,
            scissor,
            content,
            quad,
            mapping,
            margin,
        } = placed;
        let effect = draw.effect;
        let (wgsl, inputs) = (effect.wgsl(), effect.inputs());
        if inputs.backdrop() && behind.is_none() {
            if inputs.content() && content.quad() {
                plan.group_quad(opacity, scissor, content, quad, mapping, area);
            }
            return;
        }
        let Some(inverse) = transform.inverse() else {
            return;
        };
        let mut backdrop = None;
        let mut backdrop_map = Mapping::default();
        if let Some(behind) = behind.filter(|_| inputs.backdrop()) {
            let kernel = Kernel::new(effect.backdrop_blur() * scale);
            let reached = quad.inflate(kernel.reach()).intersect(&plan.viewport);
            let Some(geometry) = BlurGeometry::new(&plan.screen(), reached, kernel) else {
                return;
            };
            let region = geometry.rect().intersect(&plan.viewport);
            let stretch = transform
                .a
                .hypot(transform.b)
                .max(transform.c.hypot(transform.d));
            let slack = if kernel.levels == 0 {
                1.0
            } else {
                (4u32 << kernel.levels) as f32
            };
            let reach = effect
                .backdrop_reach()
                .map_or(f32::INFINITY, |reach| reach * scale * stretch + slack);
            behind.reads = Some(Reads { region, reach });
            let mut hasher = FxHasher::default();
            behind.base.hash(&mut hasher);
            for drawn in &behind.drawn {
                if !drawn.summary.extent.intersect(&region).is_empty() {
                    drawn.summary.fingerprint.hash(&mut hasher);
                }
            }
            (
                geometry.origin.0.to_bits(),
                geometry.origin.1.to_bits(),
                geometry.size,
                kernel.state(),
            )
                .hash(&mut hasher);
            let signature = hasher.finish();
            let index = behind.backdrops;
            behind.backdrops += 1;
            if self.backdrops.len() <= index {
                self.backdrops.push(BackdropTarget {
                    target: None,
                    signature,
                    covered: None,
                });
            }
            let existing = &mut self.backdrops[index];
            let created = self.pipelines.textures.ensure(
                &self.device,
                &mut existing.target,
                "rouge backdrop",
                geometry.dims,
            );
            let cached = !created && existing.signature == signature;
            existing.signature = signature;
            backdrop = Some(index);
            backdrop_map = geometry.mapping;
            if cached {
                self.stats.backdrops_reused += 1;
            } else {
                let Plan { pending, reads, .. } = plan;
                let read = reads.len() as u32;
                reads.push(Read {
                    index,
                    geometry,
                    kernel,
                    region,
                });
                let clear = behind.open.filter(|&(_, since)| {
                    !behind.drawn[since..]
                        .iter()
                        .any(|drawn| !drawn.summary.extent.intersect(&region).is_empty())
                });
                if let Some(Step::Snapshot(reads)) =
                    clear.and_then(|(open, _)| pending.get_mut(open))
                {
                    reads.end = read + 1;
                } else {
                    behind.open = Some((pending.len(), behind.drawn.len()));
                    pending.push(Step::Snapshot(read..read + 1));
                }
            }
        }

        let record = plan.records.push(&EffectRecord {
            layer: Layer::new(&transform, opacity, area, scale, draw.corner_radii),
            rect: quad.to_array(),
            inverse: matrix(&inverse),
            bounds: draw.bounds.to_array(),
            content: mapping,
            backdrop: backdrop_map,
            margin: [margin, 0.0, 0.0, 0.0],
            params: effect.uniforms(),
        });
        let pipeline = self.effect_pipeline(wgsl);
        plan.pending.push(Step::Effect {
            pipeline,
            record,
            content,
            backdrop,
            scissor,
        });
    }

    fn plan_snapshots(
        &mut self,
        plan: &mut Plan,
        main: Range<u32>,
        area: Area,
        redraw: Redraw,
    ) -> Redraw {
        let widen = plan.reads.iter().any(|read| {
            self.copies.get(read.index).is_none() && !redraw.covers(area, &read.region)
        });
        let screen = plan.screen();
        let Plan {
            steps,
            reads,
            records,
            snapshots,
            scratch,
            ..
        } = plan;
        for step in &mut steps[main.start as usize..main.end as usize] {
            let Step::Snapshot(range) = step else {
                continue;
            };
            let start = snapshots.len() as u32;
            for read in &reads[range.start as usize..range.end as usize] {
                let Read {
                    index,
                    ref geometry,
                    kernel,
                    region,
                } = *read;
                let covered = redraw.covers(area, &region);
                let backdrop = &mut self.backdrops[index];
                let last = replace(&mut backdrop.covered, covered.then_some(self.frame.frame));
                let (from, source) = if covered && last == Some(self.frame.frame - 1) {
                    self.copies.remove(index);
                    let within = Source {
                        valid: region,
                        ..screen
                    };
                    (Attachment::Scene, within)
                } else {
                    (self.pipelines.textures).ensure(
                        &self.device,
                        self.copies.get_or_insert(index, self.frame, || None),
                        "rouge clean backdrop",
                        geometry.size,
                    );
                    let size = (geometry.size.0 as f32, geometry.size.1 as f32);
                    let copy = RegionRecord {
                        rect: texels(geometry.origin, size, screen.dims),
                        bounds: texel_bounds(geometry.origin, size, screen.dims, 0.0),
                        options: [0.0; 4],
                    };
                    snapshots.push(BlurPass {
                        kind: BlurKind::Copy,
                        record: records.push(&copy),
                        size: geometry.size,
                        source: Attachment::Scene,
                        destination: Attachment::Clean(index),
                        kept: Some(geometry.origin),
                    });
                    let copied = Source {
                        origin: geometry.origin,
                        dims: geometry.size,
                        ..screen
                    };
                    (Attachment::Clean(index), copied)
                };
                let slots = (from, Attachment::Backdrop(index));
                geometry.passes(&source, kernel, slots, records, *scratch, snapshots);
            }
            *range = start..snapshots.len() as u32;
        }
        if widen { Redraw::Full } else { redraw }
    }

    fn attachment(&self, slot: Attachment) -> Option<&Target> {
        match slot {
            Attachment::Scene => self.canvas.scene(),
            Attachment::Backdrop(index) => self.backdrops.get(index)?.target.as_ref(),
            Attachment::Clean(index) => self.copies.get(index)?.as_ref(),
            Attachment::Group(key) => self.groups.get(key)?.target.as_ref(),
            Attachment::GroupBlur(key) => self.groups.get(key)?.blurred.as_ref(),
            Attachment::Scratch(level) => self.scratch.get(level as usize)?.as_ref(),
        }
    }

    fn encode_blurs(
        &self,
        encoder: &mut CommandEncoder,
        passes: &[BlurPass],
        clips: Option<&[Scissor]>,
        stats: &mut RenderStats,
    ) {
        let records = &self.records.bind_group;
        for pass in passes {
            stats.backdrop_blurs += u32::from(matches!(pass.source, Attachment::Scene));
            stats.content_blurs += u32::from(matches!(pass.source, Attachment::Group(_)));
            let source = self.attachment(pass.source);
            let destination = self.attachment(pass.destination);
            let (Some(source), Some(destination)) = (source, destination) else {
                continue;
            };
            let kept = pass.kept.zip(clips);
            let load = if kept.is_some() {
                LoadOp::Load
            } else {
                LoadOp::Clear(ClearColor::TRANSPARENT)
            };
            let mut render = begin_pass(encoder, &destination.view, load);
            render.set_viewport(0.0, 0.0, pass.size.0 as f32, pass.size.1 as f32, 0.0, 1.0);
            render.set_pipeline(&self.pipelines.fullscreen[pass.kind as usize]);
            render.set_bind_group(0, &source.bind_group, &[]);
            render.set_bind_group(1, records, &[pass.record.page]);
            let Some((origin, clips)) = kept else {
                render.draw(pass.record.vertices(), 0..1);
                continue;
            };
            for clip in clips
                .iter()
                .filter_map(|clip| clip.shifted(origin, pass.size))
            {
                render.set_scissor_rect(clip.x, clip.y, clip.width, clip.height);
                render.draw(pass.record.vertices(), 0..1);
            }
        }
    }

    fn texture(&self, sampled: Sampled) -> Option<&BindGroup> {
        let blank = &self.pipelines.blank;
        let target = match sampled {
            Sampled::Nothing => Some(blank),
            Sampled::Atlas(format) => self.atlas.get(format).as_ref(),
            Sampled::Image(id) => self.images.get(id),
            Sampled::Target(slot) => Some(self.attachment(slot).unwrap_or(blank)),
            Sampled::Surface(key) => return self.surface_binds.get(&key),
        };
        target.map(|target| &target.bind_group)
    }

    fn encode(
        &self,
        encoder: &mut CommandEncoder,
        destination: Destination<'_>,
        steps: Range<u32>,
        plan: &Plan,
        stats: &mut RenderStats,
    ) {
        let Destination { view, clear } = destination;
        let effects = self.pipelines.effects.borrow();
        let blank = &self.pipelines.blank.bind_group;
        let records = &self.records.bind_group;
        let load = match clear {
            Clear::All(color) => LoadOp::Clear(color),
            Clear::Within(..) => LoadOp::Load,
        };
        let mut pass = begin_pass(encoder, view, load);
        let mut bound = Bound::default();
        let clips = match clear {
            Clear::All(_) => None,
            Clear::Within(clips, fill) => {
                for clip in clips {
                    bound.scissor(&mut pass, *clip);
                    bound.pipeline(&mut pass, &self.pipelines.fill);
                    bound.group(&mut pass, 0, blank);
                    bound.page(&mut pass, records, fill.page);
                    pass.draw(fill.vertices(), 0..1);
                }
                Some(clips)
            }
        };
        for step in &plan.steps[steps.start as usize..steps.end as usize] {
            match step {
                Step::Snapshot(passes) => {
                    drop(pass);
                    let passes = &plan.snapshots[passes.start as usize..passes.end as usize];
                    self.encode_blurs(encoder, passes, clips, stats);
                    pass = begin_pass(encoder, view, LoadOp::Load);
                    bound = Bound::default();
                    stats.backdrop_passes += 1;
                }
                Step::Draw {
                    record,
                    scissor,
                    batches,
                } => {
                    bound.pipeline(&mut pass, &self.pipelines.primitive);
                    bound.page(&mut pass, records, record.page);
                    let batches = &plan.batches[batches.start as usize..batches.end as usize];
                    let quads = batches.first().is_some_and(|batch| batch.texture.quad());
                    let buffer = if quads {
                        self.quads.buffer()
                    } else {
                        self.instances.buffer()
                    };
                    bound.instances(&mut pass, buffer);
                    for scissor in clipped(*scissor, clips) {
                        bound.scissor(&mut pass, scissor);
                        for batch in batches {
                            let Some(texture) = self.texture(batch.texture) else {
                                continue;
                            };
                            bound.group(&mut pass, 0, texture);
                            pass.draw(record.vertices(), batch.instances.clone());
                            stats.images += u32::from(matches!(batch.texture, Sampled::Image(_)));
                            stats.draw_calls += 1;
                        }
                    }
                    match batches.first().map(|batch| batch.texture) {
                        Some(Sampled::Target(_)) => stats.groups += 1,
                        Some(texture @ Sampled::Surface(_)) => {
                            stats.surfaces += u32::from(self.texture(texture).is_some());
                        }
                        _ => stats.layers += 1,
                    }
                }
                Step::Effect {
                    pipeline,
                    record,
                    content,
                    backdrop,
                    scissor,
                } => {
                    let Some(texture) = self.texture(*content) else {
                        continue;
                    };
                    let backdrop = backdrop
                        .and_then(|index| self.attachment(Attachment::Backdrop(index)))
                        .map_or(blank, |target| &target.bind_group);
                    bound.pipeline(&mut pass, &effects[*pipeline as usize].1);
                    bound.group(&mut pass, 0, texture);
                    bound.page(&mut pass, records, record.page);
                    bound.group(&mut pass, 2, backdrop);
                    for scissor in clipped(*scissor, clips) {
                        bound.scissor(&mut pass, scissor);
                        pass.draw(record.vertices(), 0..1);
                        stats.draw_calls += 1;
                    }
                    stats.groups += u32::from(matches!(content, Sampled::Target(_)));
                }
            }
        }
    }

    pub fn draw(
        &mut self,
        now: f64,
        viewport: Viewport,
        clear: Color,
        scene: Scene<'_>,
        surfaces: &Surfaces,
        acquire: impl FnOnce(bool) -> Option<TextureView>,
    ) {
        self.stats = RenderStats {
            atlas_bytes_uploaded: take(&mut self.atlas_uploaded),
            ..RenderStats::default()
        };
        let last = self.frame;
        self.frame = Stamp {
            frame: last.frame + 1,
            at: now,
        };

        let area = Area {
            origin: (0, 0),
            size: (viewport.width.max(1), viewport.height.max(1)),
        };
        self.instances.sweep(scene.lists);
        let frame = Frame {
            scene,
            surfaces,
            scale: viewport.scale,
        };
        let mut plan = take(&mut self.plan);
        plan.begin(area, scene.commands.len());
        let key = DamageKey {
            size: area.size,
            scale: viewport.scale.to_bits(),
            clear: clear.to_array().map(f32::to_bits),
        };
        let mut base = FxHasher::default();
        key.hash(&mut base);
        let mut behind = Behind {
            base: base.finish(),
            drawn: Vec::new(),
            reads: None,
            open: None,
            backdrops: 0,
        };
        let main = self.plan_items(
            frame,
            0..scene.commands.len(),
            area,
            Some(&mut behind),
            &mut plan,
        );
        self.surface_binds
            .retain(|(id, buffer), _| surfaces.holds(*id, buffer.set));
        self.backdrops.truncate(behind.backdrops);
        (self.copies).retain(|index, _, _| *index < behind.backdrops, drop);
        let blit = plan.records.push(&RegionRecord::full([0.0; 4]));
        let straight = [clear.r, clear.g, clear.b, 1.0].map(|c| c * clear.a);
        let premultiplied = plan.fold.unwrap_or(straight);
        let fill = plan.records.push(&RegionRecord::full(premultiplied));
        let damage = Damage {
            key,
            drawn: behind.drawn,
        };
        let redraw = damage.since(self.damage.as_ref(), area);
        self.damage = Some(damage);
        let window = Scissor::full(area.size).pixels();
        let large = redraw.pixels(area) as f64 >= window as f64 * DIRECT_DAMAGE;
        let changed = !matches!(redraw, Redraw::Unchanged);
        let (held, keep) = match &self.canvas {
            Canvas::Empty => (false, true),
            Canvas::Direct => (false, false),
            Canvas::Retained { scene, large } => {
                let held = scene.dims() == area.size;
                (held, held && !large)
            }
        };
        let redraw = if held { redraw } else { Redraw::Full };
        let redraw = self.plan_snapshots(&mut plan, main.clone(), area, redraw);
        let direct = large && !keep && plan.reads.is_empty();
        self.records.upload(
            &self.device,
            &self.queue,
            &self.pipelines.records_layout,
            &plan.records,
        );
        self.stats.instance_bytes_uploaded +=
            self.quads.sync(&self.device, &self.queue, &plan.quads);
        if plan.blurs() {
            self.sync_scratch(plan.scratch);
        }

        let descriptor = CommandEncoderDescriptor {
            label: Some("rouge frame"),
        };
        let mut encoder = self.device.create_command_encoder(&descriptor);
        let mut stats = self.stats;
        let mut recorded = !plan.passes.is_empty();
        for pass in &plan.passes {
            match pass {
                Pass::Raster { key, steps } => {
                    let Some(target) = self.attachment(Attachment::Group(*key)) else {
                        continue;
                    };
                    let destination = Destination {
                        view: &target.view,
                        clear: Clear::All(ClearColor::TRANSPARENT),
                    };
                    self.encode(&mut encoder, destination, steps.clone(), &plan, &mut stats);
                    stats.group_passes += 1;
                }
                Pass::Blur(passes) => {
                    let passes = &plan.blurs[passes.start as usize..passes.end as usize];
                    self.encode_blurs(&mut encoder, passes, None, &mut stats);
                }
            }
        }
        let [r, g, b, a] = premultiplied.map(f64::from);
        let color = ClearColor { r, g, b, a };
        let target = acquire(changed);
        match target {
            Some(target) if direct => {
                self.canvas = Canvas::Direct;
                let destination = Destination {
                    view: &target,
                    clear: Clear::All(color),
                };
                self.encode(&mut encoder, destination, main, &plan, &mut stats);
                stats.damaged = window;
                stats.presented += 1;
                stats.direct += 1;
                recorded = true;
            }
            target => {
                let clear = match &redraw {
                    _ if !changed && target.is_none() => None,
                    Redraw::Unchanged => None,
                    Redraw::Full => Some(Clear::All(color)),
                    Redraw::Partial(clips) => Some(Clear::Within(clips, fill)),
                };
                if let Some(clear) = clear {
                    recorded = true;
                    if !held {
                        let scene = (self.pipelines.textures).offscreen(
                            &self.device,
                            "rouge scene",
                            area.size,
                        );
                        self.canvas = Canvas::Retained { scene, large };
                    }
                    if let Some(scene) = self.canvas.scene() {
                        let destination = Destination {
                            view: &scene.view,
                            clear,
                        };
                        self.encode(&mut encoder, destination, main, &plan, &mut stats);
                        stats.damaged = redraw.pixels(area);
                    }
                }
                if let Canvas::Retained { scene, large: last } = &mut self.canvas {
                    *last = large;
                    if let Some(target) = target {
                        let mut pass = begin_pass(
                            &mut encoder,
                            &target,
                            LoadOp::Clear(ClearColor::TRANSPARENT),
                        );
                        pass.set_pipeline(&self.pipelines.fullscreen[BlurKind::Copy as usize]);
                        pass.set_bind_group(0, &scene.bind_group, &[]);
                        pass.set_bind_group(1, &self.records.bind_group, &[blit.page]);
                        pass.draw(blit.vertices(), 0..1);
                        stats.presented += 1;
                        recorded = true;
                    }
                }
            }
        }
        if recorded {
            self.queue.submit([encoder.finish()]);
        }
        self.stats = stats;
        self.images.fit(self.frame.frame);
        if self.idle() {
            let expiry = last.expires();
            self.expiry = Some(self.expiry.map_or(expiry, |at| at.min(expiry)));
        }
        if self.expiry.is_some_and(|at| at <= now) {
            self.expire(now);
        }
        self.plan = plan;
    }
}

pub fn device_rect(transform: &Affine, rect: &Rect, scale: f32) -> Rect {
    transform.apply_rect(rect).scale(scale)
}

fn opaque_layer(node: &Node) -> bool {
    let Affine { a, b, c, d, .. } = node.transform;
    node.opacity >= 1.0 && node.radii == Corners::ZERO && b == 0.0 && c == 0.0 && a > 0.0 && d > 0.0
}

fn shader_module(device: &Device, label: &str, source: &str) -> ShaderModule {
    device.create_shader_module(ShaderModuleDescriptor {
        label: Some(label),
        source: ShaderSource::Wgsl(format!("{COMMON_WGSL}\n{source}").into()),
    })
}
