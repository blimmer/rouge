use super::Area;
use crate::gpu::create_texture;
use crate::image::{ImageData, ImageFormat};
use crate::scene::{DrawList, DrawLists, Instance, ListKey};
use bytemuck::cast_slice;
use rustc_hash::FxHashMap;
use std::hash::Hash;
use std::mem::replace;
use wgpu::{
    BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayout, BindingResource, Buffer,
    BufferDescriptor, BufferUsages, CommandEncoderDescriptor, Device, Extent3d, Origin3d, Queue,
    Sampler, TexelCopyBufferLayout, TexelCopyTextureInfo, Texture, TextureFormat, TextureUsages,
    TextureView, TextureViewDescriptor,
};

pub(super) const GROUP_TEXTURE_STEP: u32 = 64;
const IMAGE_BUDGET_BYTES: u64 = 256 << 20;
const INSTANCE_MIN_BYTES: u64 = 64 << 10;
const QUADS_MIN_BYTES: u64 = 1 << 10;
const IDLE_SECONDS: f64 = 10.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Stamp {
    pub(super) frame: u64,
    pub(super) at: f64,
}

impl Stamp {
    pub(super) fn expires(self) -> f64 {
        self.at + IDLE_SECONDS
    }
}

pub(super) struct StampTable<T, U> {
    entries: FxHashMap<T, (U, Stamp)>,
    frame: u64,
    touched: usize,
}

impl<T, U> Default for StampTable<T, U> {
    fn default() -> Self {
        StampTable {
            entries: FxHashMap::default(),
            frame: 0,
            touched: 0,
        }
    }
}

impl<T: Copy + Eq + Hash, U> StampTable<T, U> {
    pub(super) fn get(&self, key: T) -> Option<&U> {
        self.entries.get(&key).map(|(value, _)| value)
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &U> {
        self.entries.values().map(|(value, _)| value)
    }

    pub(super) fn touch(&mut self, key: T, now: Stamp) -> Option<&mut U> {
        let (value, used) = self.entries.get_mut(&key)?;
        count(&mut self.frame, &mut self.touched, used, now);
        Some(value)
    }

    pub(super) fn get_or_insert(&mut self, key: T, now: Stamp, make: impl FnOnce() -> U) -> &mut U {
        let entry = self.entries.entry(key);
        let (value, used) = entry.or_insert_with(|| (make(), Stamp::default()));
        count(&mut self.frame, &mut self.touched, used, now);
        value
    }

    pub(super) fn remove(&mut self, key: T) -> Option<U> {
        let (value, used) = self.entries.remove(&key)?;
        self.touched -= usize::from(used.frame == self.frame);
        Some(value)
    }

    pub(super) fn retain(
        &mut self,
        mut keep: impl FnMut(&T, &U, Stamp) -> bool,
        dropped: impl FnMut(U),
    ) {
        let (frame, touched) = (self.frame, &mut self.touched);
        let gone = |key: &T, (value, used): &mut (U, Stamp)| {
            let gone = !keep(key, value, *used);
            *touched -= usize::from(gone && used.frame == frame);
            gone
        };
        self.entries
            .extract_if(gone)
            .map(|(_, (value, _))| value)
            .for_each(dropped);
    }

    pub(super) fn expire(&mut self, now: f64, current: u64, dropped: impl FnMut(U)) {
        let live = |used: Stamp| used.frame >= current || used.expires() > now;
        self.retain(|_, _, used| live(used), dropped);
    }

    pub(super) fn idle(&self, current: u64) -> bool {
        let touched = if self.frame == current {
            self.touched
        } else {
            0
        };
        self.entries.len() > touched
    }

    pub(super) fn next_expiry(&self, current: u64) -> Option<f64> {
        (self.entries.values())
            .map(|(_, used)| *used)
            .filter(|used| used.frame < current)
            .map(Stamp::expires)
            .reduce(f64::min)
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.touched = 0;
    }
}

fn count(frame: &mut u64, touched: &mut usize, used: &mut Stamp, now: Stamp) {
    if *frame != now.frame {
        (*frame, *touched) = (now.frame, 0);
    }
    *touched += usize::from(replace(used, now).frame != now.frame);
}

pub(super) struct GroupTarget {
    pub(super) target: Option<Target>,
    pub(super) blurred: Option<Target>,
    pub(super) blur: (u32, u32),
    pub(super) area: Area,
    pub(super) signature: u64,
}

pub(super) struct BackdropTarget {
    pub(super) target: Option<Target>,
    pub(super) signature: u64,
    pub(super) covered: Option<u64>,
}

pub(super) struct Target {
    pub(super) texture: Texture,
    pub(super) view: TextureView,
    pub(super) bind_group: BindGroup,
}

impl Target {
    pub(super) fn dims(&self) -> (u32, u32) {
        (self.texture.width(), self.texture.height())
    }

    pub(super) fn bytes(&self) -> u64 {
        let texel = self.texture.format().block_copy_size(None).unwrap_or(4);
        u64::from(self.texture.width()) * u64::from(self.texture.height()) * u64::from(texel)
    }
}

pub(super) struct Textures {
    pub(super) layout: BindGroupLayout,
    pub(super) sampler: Sampler,
    pub(super) format: TextureFormat,
}

impl Textures {
    pub(super) fn bind(&self, device: &Device, label: &str, view: &TextureView) -> BindGroup {
        device.create_bind_group(&BindGroupDescriptor {
            label: Some(label),
            layout: &self.layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::TextureView(view),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }

    pub(super) fn target(
        &self,
        device: &Device,
        label: &str,
        size: (u32, u32),
        format: TextureFormat,
        usage: TextureUsages,
    ) -> Target {
        let usage = usage | TextureUsages::TEXTURE_BINDING;
        let texture = create_texture(device, label, size, format, usage);
        let view = texture.create_view(&TextureViewDescriptor::default());
        let bind_group = self.bind(device, label, &view);
        Target {
            texture,
            view,
            bind_group,
        }
    }

    pub(super) fn offscreen(&self, device: &Device, label: &str, size: (u32, u32)) -> Target {
        self.target(
            device,
            label,
            size,
            self.format,
            TextureUsages::RENDER_ATTACHMENT,
        )
    }

    pub(super) fn sampled(
        &self,
        device: &Device,
        label: &str,
        size: (u32, u32),
        format: ImageFormat,
    ) -> Target {
        let format = match format {
            ImageFormat::Rgba8 => TextureFormat::Rgba8Unorm,
            ImageFormat::Alpha8 => TextureFormat::R8Unorm,
        };
        self.target(device, label, size, format, TextureUsages::COPY_DST)
    }

    pub(super) fn ensure(
        &self,
        device: &Device,
        slot: &mut Option<Target>,
        label: &str,
        size: (u32, u32),
    ) -> bool {
        if slot.as_ref().is_some_and(|target| target.dims() == size) {
            return false;
        }
        *slot = Some(self.offscreen(device, label, size));
        true
    }
}

#[derive(Clone, Copy)]
pub(super) struct Slot {
    id: u64,
    revision: u64,
    start: u32,
    capacity: u32,
}

pub(super) struct Instances {
    buffer: Buffer,
    used: u64,
    slots: StampTable<ListKey, Slot>,
    free: FxHashMap<u32, Vec<u32>>,
    swept: u64,
}

impl Instances {
    pub(super) fn new(device: &Device) -> Self {
        Instances {
            buffer: instance_buffer(device, INSTANCE_MIN_BYTES),
            used: 0,
            slots: StampTable::default(),
            free: FxHashMap::default(),
            swept: 0,
        }
    }

    pub(super) fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    pub(super) fn bytes(&self) -> u64 {
        self.buffer.size()
    }

    pub(super) fn slots(&self) -> &StampTable<ListKey, Slot> {
        &self.slots
    }

    pub(super) fn sweep(&mut self, lists: &DrawLists) {
        if replace(&mut self.swept, lists.removed()) == lists.removed() {
            return;
        }
        let free = &mut self.free;
        self.slots.retain(
            |key, slot, _| lists.get(*key).is_some_and(|list| list.id() == slot.id),
            |slot| free.entry(slot.capacity).or_default().push(slot.start),
        );
    }

    pub(super) fn sync(
        &mut self,
        device: &Device,
        queue: &Queue,
        (key, list): (ListKey, &DrawList),
        frame: Stamp,
    ) -> (u32, u64) {
        let bytes: &[u8] = cast_slice(list.instances());
        let uploaded = bytes.len() as u64;
        let len = list.len() as u32;
        let (id, revision) = (list.id(), list.revision());
        if let Some(slot) = self.slots.touch(key, frame) {
            if (slot.id, slot.revision) == (id, revision) {
                return (slot.start, 0);
            }
            if len <= slot.capacity {
                (slot.id, slot.revision) = (id, revision);
                queue.write_buffer(&self.buffer, u64::from(slot.start) * Instance::SIZE, bytes);
                return (slot.start, uploaded);
            }
            self.free.entry(slot.capacity).or_default().push(slot.start);
        }
        let capacity = len.next_power_of_two();
        let start = match self.free.get_mut(&capacity).and_then(Vec::pop) {
            Some(start) => start,
            None => self.reserve(device, queue, capacity),
        };
        queue.write_buffer(&self.buffer, u64::from(start) * Instance::SIZE, bytes);
        let slot = Slot {
            id,
            revision,
            start,
            capacity,
        };
        *self.slots.get_or_insert(key, frame, || slot) = slot;
        (start, uploaded)
    }

    fn reserve(&mut self, device: &Device, queue: &Queue, capacity: u32) -> u32 {
        let offset = self.used;
        self.used += u64::from(capacity) * Instance::SIZE;
        if self.used > self.buffer.size() {
            let buffer = instance_buffer(device, self.used.next_power_of_two());
            if offset > 0 {
                let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor {
                    label: Some("rouge instances grow"),
                });
                encoder.copy_buffer_to_buffer(&self.buffer, 0, &buffer, 0, offset);
                queue.submit([encoder.finish()]);
            }
            self.buffer = buffer;
        }
        (offset / Instance::SIZE) as u32
    }

    pub(super) fn expire(&mut self, now: f64, current: u64) {
        let free = &mut self.free;
        (self.slots).expire(now, current, |slot| {
            free.entry(slot.capacity).or_default().push(slot.start);
        });
        let capacities = self.slots.values().map(|slot| u64::from(slot.capacity));
        let live = capacities.sum::<u64>() * Instance::SIZE;
        if self.used > INSTANCE_MIN_BYTES && self.used > live * 2 {
            self.reset();
        }
    }

    pub(super) fn clear(&mut self, device: &Device) {
        self.buffer = instance_buffer(device, INSTANCE_MIN_BYTES);
        self.reset();
    }

    fn reset(&mut self) {
        self.used = 0;
        self.slots.clear();
        self.free.clear();
    }
}

pub(super) struct Quads {
    buffer: Buffer,
    written: Vec<u8>,
}

impl Quads {
    pub(super) fn new(device: &Device) -> Self {
        Quads {
            buffer: instance_buffer(device, QUADS_MIN_BYTES),
            written: Vec::new(),
        }
    }

    pub(super) fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    pub(super) fn bytes(&self) -> u64 {
        self.buffer.size()
    }

    pub(super) fn sync(&mut self, device: &Device, queue: &Queue, quads: &[Instance]) -> u64 {
        let bytes: &[u8] = cast_slice(quads);
        if self.written.starts_with(bytes) {
            return 0;
        }
        let needed = bytes.len() as u64;
        if needed > self.buffer.size() {
            self.buffer = instance_buffer(device, needed.next_power_of_two());
        }
        queue.write_buffer(&self.buffer, 0, bytes);
        self.written.clear();
        self.written.extend_from_slice(bytes);
        needed
    }
}

pub(super) struct CachedImage {
    target: Target,
    bytes: u64,
}

#[derive(Default)]
pub(super) struct Images {
    cached: StampTable<u64, CachedImage>,
    bytes: u64,
    idle: Vec<(u64, u64)>,
}

impl Images {
    pub(super) fn sync(
        &mut self,
        textures: &Textures,
        device: &Device,
        queue: &Queue,
        image: &ImageData,
        frame: Stamp,
    ) -> u64 {
        let mut uploaded = 0;
        self.cached.get_or_insert(image.id(), frame, || {
            let size = (image.width(), image.height());
            let target = textures.sampled(device, "rouge image", size, image.format());
            write_region(queue, &target.texture, (0, 0), image);
            uploaded = image.byte_len();
            CachedImage {
                target,
                bytes: uploaded,
            }
        });
        self.bytes += uploaded;
        uploaded
    }

    pub(super) fn get(&self, id: u64) -> Option<&Target> {
        self.cached.get(id).map(|image| &image.target)
    }

    pub(super) fn bytes(&self) -> u64 {
        self.bytes
    }

    pub(super) fn cached(&self) -> &StampTable<u64, CachedImage> {
        &self.cached
    }

    pub(super) fn expire(&mut self, now: f64, current: u64) {
        let bytes = &mut self.bytes;
        (self.cached).expire(now, current, |image| *bytes -= image.bytes);
    }

    pub(super) fn fit(&mut self, frame: u64) {
        if self.bytes <= IMAGE_BUDGET_BYTES {
            return;
        }
        self.idle.clear();
        let idle = (self.cached.entries.iter()).filter(|(_, (_, used))| used.frame < frame);
        self.idle
            .extend(idle.map(|(id, (_, used))| (used.frame, *id)));
        self.idle.sort_unstable();
        for (_, id) in &self.idle {
            if self.bytes <= IMAGE_BUDGET_BYTES {
                break;
            }
            if let Some(image) = self.cached.remove(*id) {
                self.bytes -= image.bytes;
            }
        }
    }
}

fn instance_buffer(device: &Device, size: u64) -> Buffer {
    device.create_buffer(&BufferDescriptor {
        label: Some("rouge instances"),
        size,
        usage: BufferUsages::VERTEX | BufferUsages::COPY_DST | BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    })
}

pub(super) fn write_region(
    queue: &Queue,
    texture: &Texture,
    (x, y): (u32, u32),
    image: &ImageData,
) {
    queue.write_texture(
        TexelCopyTextureInfo {
            origin: Origin3d { x, y, z: 0 },
            ..texture.as_image_copy()
        },
        image.pixels(),
        TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(image.width() * image.format().bytes_per_pixel()),
            rows_per_image: None,
        },
        Extent3d {
            width: image.width(),
            height: image.height(),
            depth_or_array_layers: 1,
        },
    );
}
