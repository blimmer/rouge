use crate::atlas::AtlasRect;
use crate::effect::EffectDraw;
use crate::image::{ImageData, ImageFormat};
use crate::surface::SurfaceId;
use crate::{Affine, Color, Corners, Edges, Point, Rect, Size};
use bytemuck::{Pod, Zeroable, cast_slice};
use slotmap::{SlotMap, new_key_type};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use wgpu::{VertexAttribute, vertex_attr_array};

static NEXT_LIST: AtomicU64 = AtomicU64::new(1);

new_key_type! {
    pub struct ListKey;
}

#[derive(Default)]
pub struct DrawLists {
    lists: SlotMap<ListKey, DrawList>,
    removed: u64,
}

impl DrawLists {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, list: DrawList) -> ListKey {
        self.lists.insert(list)
    }

    pub fn get(&self, key: ListKey) -> Option<&DrawList> {
        self.lists.get(key)
    }

    pub fn get_mut(&mut self, key: ListKey) -> Option<&mut DrawList> {
        self.lists.get_mut(key)
    }

    pub fn remove(&mut self, key: ListKey) -> Option<DrawList> {
        self.removed += 1;
        self.lists.remove(key)
    }

    pub fn removed(&self) -> u64 {
        self.removed
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad {
    pub bounds: Rect,
    pub clip: Rect,
    pub background: Color,
    pub border_color: Color,
    pub corner_radii: Corners,
    pub border_widths: Edges,
    pub backing: bool,
}

impl Quad {
    pub const fn new(bounds: Rect, background: Color) -> Self {
        Quad {
            bounds,
            clip: Rect::EVERYTHING,
            background,
            border_color: Color::TRANSPARENT,
            corner_radii: Corners::ZERO,
            border_widths: Edges::ZERO,
            backing: false,
        }
    }

    pub const fn backing(bounds: Rect) -> Self {
        Quad {
            backing: true,
            ..Quad::new(bounds, Color::TRANSPARENT)
        }
    }

    pub fn line(bounds: Rect, color: Color) -> Self {
        let Size { width, height } = bounds.size;
        let border_widths = if height <= width {
            Edges {
                top: height,
                ..Edges::ZERO
            }
        } else {
            Edges {
                left: width,
                ..Edges::ZERO
            }
        };
        Quad {
            border_color: color,
            border_widths,
            ..Quad::new(bounds, Color::TRANSPARENT)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub bounds: Rect,
    pub clip: Rect,
    pub corner_radii: Corners,
    pub color: Color,
    pub blur_radius: f32,
    pub backing: bool,
}

impl Shadow {
    pub const fn new(bounds: Rect, color: Color, blur_radius: f32) -> Self {
        Shadow {
            bounds,
            clip: Rect::EVERYTHING,
            corner_radii: Corners::ZERO,
            color,
            blur_radius,
            backing: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Pixels {
    Atlas(AtlasRect),
    Image(ImageData),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sprite {
    pub origin: Point,
    pub clip: Rect,
    pub color: Color,
    pub pixels: Pixels,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImageQuad {
    pub bounds: Rect,
    pub clip: Rect,
    pub corner_radii: Corners,
    pub source: Rect,
    pub tint: Color,
    pub image: ImageData,
}

impl ImageQuad {
    pub const fn new(bounds: Rect, image: ImageData) -> Self {
        ImageQuad {
            bounds,
            clip: Rect::EVERYTHING,
            corner_radii: Corners::ZERO,
            source: Rect::new(0.0, 0.0, 1.0, 1.0),
            tint: Color::WHITE,
            image,
        }
    }
}

#[derive(Clone, PartialEq)]
pub(crate) enum BatchTexture {
    Atlas(ImageFormat),
    Image(ImageData),
}

#[derive(Clone, PartialEq)]
pub(crate) struct Batch {
    pub texture: Option<BatchTexture>,
    pub instances: Range<u32>,
}

fn batch(batches: &mut Vec<Batch>, texture: Option<&BatchTexture>, instances: Range<u32>) {
    match batches.last_mut() {
        Some(last)
            if texture.is_none() || last.texture.is_none() || last.texture.as_ref() == texture =>
        {
            last.instances.end = instances.end;
            if last.texture.is_none() {
                last.texture = texture.cloned();
            }
        }
        _ => batches.push(Batch {
            texture: texture.cloned(),
            instances,
        }),
    }
}

const SHADOW: u32 = 1;
const SPRITE: u32 = 2;
const IMAGE: u32 = 3;
const LAYER_FILL: u32 = 4;
const LAYER_RADII: u32 = 8;
const ALPHA_MASK: u32 = 16;
const OPAQUE: u32 = 32;

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
pub(crate) struct Instance {
    bounds: [f32; 4],
    clip: [f32; 4],
    radii: [f32; 4],
    params: [f32; 4],
    color: [u16; 4],
    border_color: [u16; 4],
    flags: u32,
}

impl Instance {
    pub(crate) const ATTRIBUTES: [VertexAttribute; 7] = vertex_attr_array![
        0 => Float32x4,
        1 => Float32x4,
        2 => Float32x4,
        3 => Float32x4,
        4 => Unorm16x4,
        5 => Unorm16x4,
        6 => Uint32,
    ];
    pub(crate) const SIZE: u64 = size_of::<Instance>() as u64;

    pub(crate) fn texture(
        bounds: Rect,
        clip: Rect,
        radii: Corners,
        source: [f32; 4],
        opaque: bool,
    ) -> Instance {
        let flags = if opaque { OPAQUE } else { 0 };
        Instance::image(bounds, clip, radii, source, Color::WHITE, flags)
    }

    fn image(
        bounds: Rect,
        clip: Rect,
        radii: Corners,
        source: [f32; 4],
        tint: Color,
        flags: u32,
    ) -> Instance {
        Instance {
            bounds: bounds.to_array(),
            clip: clip.to_array(),
            radii: radii.to_array(),
            params: source,
            color: unorm(tint),
            flags: IMAGE | flags,
            ..Default::default()
        }
    }

    fn opaque_fill(&self) -> Option<(Rect, [f32; 4])> {
        let plain = self.flags == 0 && self.radii == [0.0; 4] && self.params == [0.0; 4];
        if !plain || self.color[3] != u16::MAX {
            return None;
        }
        let [x, y, width, height] = self.bounds;
        let [clip_x, clip_y, clip_width, clip_height] = self.clip;
        let clip = Rect::new(clip_x, clip_y, clip_width, clip_height);
        let covered = Rect::new(x, y, width, height).intersect(&clip);
        let color = self
            .color
            .map(|channel| f32::from(channel) / f32::from(u16::MAX));
        Some((covered, color))
    }

    fn reach(&self) -> Rect {
        let [x, y, width, height] = self.bounds;
        let [clip_x, clip_y, clip_width, clip_height] = self.clip;
        let reach = match self.flags & IMAGE {
            SHADOW => Rect::new(x, y, width, height).inflate(self.params[0] * 3.0 + 2.0),
            SPRITE => Rect::new(x, y, self.params[2], self.params[3]).inflate(1.0),
            _ => Rect::new(x, y, width, height).inflate(1.0),
        };
        reach.intersect(&Rect::new(clip_x, clip_y, clip_width, clip_height))
    }
}

fn alpha_mask(format: ImageFormat) -> u32 {
    match format {
        ImageFormat::Alpha8 => ALPHA_MASK,
        ImageFormat::Rgba8 => 0,
    }
}

fn tint(format: ImageFormat, color: Color) -> Color {
    match format {
        ImageFormat::Alpha8 => color,
        ImageFormat::Rgba8 => Color {
            a: color.a,
            ..Color::WHITE
        },
    }
}

fn unorm(color: Color) -> [u16; 4] {
    color
        .to_array()
        .map(|channel| (channel.clamp(0.0, 1.0) * f32::from(u16::MAX)).round() as u16)
}

#[derive(Clone, Default)]
struct Geometry {
    instances: Vec<Instance>,
    batches: Vec<Batch>,
}

pub struct DrawList {
    id: u64,
    geometry: Arc<Geometry>,
    extent: Option<Rect>,
    revision: u64,
}

impl Default for DrawList {
    fn default() -> Self {
        DrawList {
            id: NEXT_LIST.fetch_add(1, Ordering::Relaxed),
            geometry: Arc::default(),
            extent: None,
            revision: 0,
        }
    }
}

impl Clone for DrawList {
    fn clone(&self) -> Self {
        Self {
            id: NEXT_LIST.fetch_add(1, Ordering::Relaxed),
            geometry: self.geometry.clone(),
            extent: self.extent,
            revision: self.revision,
        }
    }
}

impl DrawList {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        if let Some(geometry) = Arc::get_mut(&mut self.geometry) {
            geometry.instances.clear();
            geometry.batches.clear();
        } else {
            self.geometry = Arc::default();
        }
        self.extent = None;
        self.revision += 1;
    }

    pub fn replace(&mut self, other: DrawList) {
        if !Arc::ptr_eq(&self.geometry, &other.geometry) {
            if self.extent != other.extent
                || self.batches() != other.batches()
                || cast_slice::<Instance, u8>(self.instances())
                    != cast_slice::<Instance, u8>(other.instances())
            {
                self.revision += 1;
            }
            self.geometry = other.geometry;
            self.extent = other.extent;
        }
    }

    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    pub fn extent(&self) -> Option<Rect> {
        self.extent
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn is_empty(&self) -> bool {
        self.geometry.instances.is_empty()
    }

    pub fn len(&self) -> usize {
        self.geometry.instances.len()
    }

    pub fn append(&mut self, other: &DrawList, range: Range<usize>, offset: Point) {
        if range.is_empty() {
            return;
        }
        let everything = Rect::EVERYTHING.to_array();
        let geometry = Arc::make_mut(&mut self.geometry);
        let base = geometry.instances.len() as u32;
        for instance in &other.instances()[range.clone()] {
            let mut instance = *instance;
            instance.bounds[0] += offset.x;
            instance.bounds[1] += offset.y;
            if instance.clip != everything {
                instance.clip[0] += offset.x;
                instance.clip[1] += offset.y;
            }
            let reach = instance.reach();
            self.extent = Some(self.extent.map_or(reach, |known| known.union(&reach)));
            geometry.instances.push(instance);
        }
        let (start, end) = (range.start as u32, range.end as u32);
        for other in other.batches() {
            let (from, to) = (
                other.instances.start.max(start),
                other.instances.end.min(end),
            );
            if from < to {
                let instances = base + from - start..base + to - start;
                batch(&mut geometry.batches, other.texture.as_ref(), instances);
            }
        }
        self.revision += 1;
    }

    pub fn push_quad(&mut self, quad: Quad) {
        if quad.bounds.is_empty() || quad.clip.intersect(&quad.bounds).is_empty() {
            return;
        }
        let backing = if quad.backing {
            LAYER_FILL | LAYER_RADII
        } else {
            0
        };
        self.push(
            None,
            Instance {
                bounds: quad.bounds.to_array(),
                clip: quad.clip.to_array(),
                radii: quad.corner_radii.to_array(),
                params: quad.border_widths.to_array(),
                color: unorm(quad.background),
                border_color: unorm(quad.border_color),
                flags: backing,
            },
        );
    }

    pub fn push_shadow(&mut self, shadow: Shadow) {
        if shadow.color.a <= 0.0 {
            return;
        }
        self.push(
            None,
            Instance {
                bounds: shadow.bounds.to_array(),
                clip: shadow.clip.to_array(),
                radii: shadow.corner_radii.to_array(),
                params: [shadow.blur_radius.max(0.0) * 0.5, 0.0, 0.0, 0.0],
                color: unorm(shadow.color),
                flags: SHADOW | if shadow.backing { LAYER_RADII } else { 0 },
                ..Default::default()
            },
        );
    }

    pub fn push_sprite(&mut self, sprite: Sprite) {
        let Sprite {
            origin,
            clip,
            color,
            pixels,
        } = sprite;
        if color.a <= 0.0 {
            return;
        }
        let (texture, format, source) = match pixels {
            Pixels::Atlas(rect) => (
                BatchTexture::Atlas(rect.format),
                rect.format,
                [rect.x, rect.y, rect.width, rect.height],
            ),
            Pixels::Image(image) => {
                let (format, source) = (image.format(), [0, 0, image.width(), image.height()]);
                (BatchTexture::Image(image), format, source)
            }
        };
        let source = source.map(|texel| texel as f32);
        self.push(
            Some(texture),
            Instance {
                bounds: [origin.x, origin.y, 0.0, 0.0],
                clip: clip.to_array(),
                params: source,
                color: unorm(tint(format, color)),
                flags: SPRITE | alpha_mask(format),
                ..Default::default()
            },
        );
    }

    pub fn push_image(&mut self, image: ImageQuad) {
        let ImageQuad {
            bounds,
            clip,
            corner_radii,
            source,
            tint,
            image,
        } = image;
        if bounds.is_empty() || clip.intersect(&bounds).is_empty() || tint.a <= 0.0 {
            return;
        }
        let mask = alpha_mask(image.format());
        let instance = Instance::image(bounds, clip, corner_radii, source.to_array(), tint, mask);
        self.push(Some(BatchTexture::Image(image)), instance);
    }

    fn push(&mut self, texture: Option<BatchTexture>, instance: Instance) {
        let reach = instance.reach();
        let geometry = Arc::make_mut(&mut self.geometry);
        let index = geometry.instances.len() as u32;
        batch(&mut geometry.batches, texture.as_ref(), index..index + 1);
        geometry.instances.push(instance);
        self.extent = Some(self.extent.map_or(reach, |extent| extent.union(&reach)));
        self.revision += 1;
    }

    pub(crate) fn instances(&self) -> &[Instance] {
        &self.geometry.instances
    }

    pub(crate) fn batches(&self) -> &[Batch] {
        &self.geometry.batches
    }

    pub(crate) fn opaque_fill(&self) -> Option<(Rect, [f32; 4])> {
        let first = self.batches().first()?;
        if first.texture.is_some() || first.instances.start != 0 {
            return None;
        }
        self.instances().first()?.opaque_fill()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Node {
    pub transform: Affine,
    pub opacity: f32,
    pub scissor: Option<Rect>,
    pub offset: Option<(i32, i32)>,
    pub fill: [f32; 4],
    pub radii: Corners,
}

impl Default for Node {
    fn default() -> Self {
        Node {
            transform: Affine::IDENTITY,
            opacity: 1.0,
            scissor: None,
            offset: None,
            fill: [0.0; 4],
            radii: Corners::ZERO,
        }
    }
}

impl Node {
    pub(crate) fn shift(&self) -> Point {
        let (x, y) = self.offset.unwrap_or_default();
        Point::new(x as f32, y as f32)
    }

    pub(crate) fn hash_into<T: Hasher>(&self, hasher: &mut T) {
        let Affine { a, b, c, d, tx, ty } = self.transform;
        [a, b, c, d, tx, ty, self.opacity]
            .map(f32::to_bits)
            .hash(hasher);
        self.scissor
            .map(|rect| rect.to_array().map(f32::to_bits))
            .hash(hasher);
        self.offset.hash(hasher);
        self.fill.map(f32::to_bits).hash(hasher);
        self.radii.to_array().map(f32::to_bits).hash(hasher);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayerDraw {
    pub node: u32,
    pub list: Option<ListKey>,
    pub backdrop: Option<u32>,
}

impl LayerDraw {
    pub fn new(node: u32, list: ListKey) -> Self {
        LayerDraw {
            node,
            list: Some(list),
            backdrop: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Group {
    pub node: u32,
    pub key: u64,
    pub effect: Option<u32>,
    pub len: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceDraw {
    pub node: u32,
    pub id: SurfaceId,
    pub bounds: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    Draw(LayerDraw),
    Group(Group),
    Surface(SurfaceDraw),
}

#[derive(Clone, Copy)]
pub struct Scene<'a> {
    pub nodes: &'a [Node],
    pub effects: &'a [EffectDraw],
    pub commands: &'a [Command],
    pub lists: &'a DrawLists,
}

impl<'a> Scene<'a> {
    pub(crate) fn node(&self, index: u32) -> Option<&'a Node> {
        self.nodes.get(index as usize)
    }

    pub(crate) fn effect(&self, index: Option<u32>) -> Option<&'a EffectDraw> {
        self.effects.get(index? as usize)
    }

    pub(crate) fn next(&self, index: usize) -> usize {
        match &self.commands[index] {
            Command::Group(group) => index + 1 + group.len as usize,
            Command::Draw(_) | Command::Surface(_) => index + 1,
        }
    }

    pub(crate) fn direct(&self, index: usize) -> bool {
        let Command::Group(group) = &self.commands[index] else {
            return false;
        };
        self.node(group.node)
            .is_none_or(|node| node.offset.is_none())
    }
}
