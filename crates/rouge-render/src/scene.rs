use crate::atlas::AtlasRect;
use crate::image::{ImageData, ImageFormat};
use crate::{Color, Corners, Edges, Point, Rect, Size};
use bytemuck::{Pod, Zeroable, cast_slice};
use slotmap::{SlotMap, new_key_type};
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use wgpu::{VertexAttribute, vertex_attr_array};

const REMOVED_LOG: usize = 4096;
static NEXT_LIST: AtomicU64 = AtomicU64::new(1);

new_key_type! {
    pub struct ListKey;
}

pub struct DrawLists {
    id: u64,
    lists: SlotMap<ListKey, DrawList>,
    removed: Vec<u64>,
    forgotten: u64,
}

impl Default for DrawLists {
    fn default() -> Self {
        DrawLists {
            id: NEXT_LIST.fetch_add(1, Ordering::Relaxed),
            lists: SlotMap::default(),
            removed: Vec::new(),
            forgotten: 0,
        }
    }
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
        let list = self.lists.remove(key)?;
        if self.removed.len() == REMOVED_LOG {
            self.forgotten += REMOVED_LOG as u64;
            self.removed.clear();
        }
        self.removed.push(list.id);
        Some(list)
    }

    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    pub(crate) fn removed_since(&self, seen: u64) -> (&[u64], u64) {
        let known = seen.saturating_sub(self.forgotten) as usize;
        let removed = self.removed.get(known..).unwrap_or_default();
        (removed, self.forgotten + self.removed.len() as u64)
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

    pub fn append(&mut self, other: &DrawList, offset: Point) {
        let Some(extent) = other.extent else {
            return;
        };
        let everything = Rect::EVERYTHING.to_array();
        let geometry = Arc::make_mut(&mut self.geometry);
        let base = geometry.instances.len() as u32;
        if offset == Point::ZERO {
            geometry.instances.extend_from_slice(other.instances());
        } else {
            let moved = other.instances().iter().map(|instance| {
                let mut instance = *instance;
                instance.bounds[0] += offset.x;
                instance.bounds[1] += offset.y;
                if instance.clip != everything {
                    instance.clip[0] += offset.x;
                    instance.clip[1] += offset.y;
                }
                instance
            });
            geometry.instances.extend(moved);
        }
        for other in other.batches() {
            let instances = base + other.instances.start..base + other.instances.end;
            batch(&mut geometry.batches, other.texture.as_ref(), instances);
        }
        let extent = extent.translate(offset);
        self.extent = Some(self.extent.map_or(extent, |known| known.union(&extent)));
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
            quad.bounds.inflate(1.0).intersect(&quad.clip),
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
        let reach = shadow.blur_radius.max(0.0) * 1.5 + 2.0;
        self.push(
            None,
            shadow.bounds.inflate(reach).intersect(&shadow.clip),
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
        let reach = Rect {
            origin,
            size: Size::new(source[2], source[3]),
        };
        self.push(
            Some(texture),
            reach.inflate(1.0).intersect(&clip),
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
        self.push(
            Some(BatchTexture::Image(image)),
            bounds.inflate(1.0).intersect(&clip),
            Instance {
                bounds: bounds.to_array(),
                clip: clip.to_array(),
                radii: corner_radii.to_array(),
                params: source.to_array(),
                color: unorm(tint),
                flags: IMAGE | mask,
                ..Default::default()
            },
        );
    }

    fn push(&mut self, texture: Option<BatchTexture>, reach: Rect, instance: Instance) {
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
