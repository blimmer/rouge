use super::Area;
use crate::{Affine, Corners, Rect};
use bytemuck::{Pod, Zeroable, bytes_of};
use std::ops::Range;
use wgpu::{
    BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayout, BindingResource, Buffer,
    BufferBinding, BufferDescriptor, BufferSize, BufferUsages, Device, Queue,
};

pub(super) const PAGE_BYTES: usize = 16 << 10;
const ROW_BYTES: usize = 16;

pub(super) fn matrix(transform: &Affine) -> [f32; 4] {
    [transform.a, transform.b, transform.c, transform.d]
}

pub(super) fn texels(origin: (f32, f32), size: (f32, f32), dims: (u32, u32)) -> [f32; 4] {
    let (width, height) = (dims.0 as f32, dims.1 as f32);
    [
        origin.0 / width,
        origin.1 / height,
        size.0 / width,
        size.1 / height,
    ]
}

pub(super) fn texel_bounds(
    origin: (f32, f32),
    size: (f32, f32),
    dims: (u32, u32),
    inset: f32,
) -> [f32; 4] {
    texels(
        (origin.0 + inset, origin.1 + inset),
        (origin.0 + size.0 - inset, origin.1 + size.1 - inset),
        dims,
    )
}

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
pub(super) struct Mapping {
    pub(super) map: [f32; 4],
    pub(super) bounds: [f32; 4],
}

impl Mapping {
    pub(super) fn new(
        origin: (f32, f32),
        size: (u32, u32),
        used: (u32, u32),
        dims: (u32, u32),
    ) -> Mapping {
        let scale = |used: u32, size: u32, dims: u32| used as f32 / (size as f32 * dims as f32);
        Mapping {
            map: [
                origin.0,
                origin.1,
                scale(used.0, size.0, dims.0),
                scale(used.1, size.1, dims.1),
            ],
            bounds: texel_bounds((0.0, 0.0), (used.0 as f32, used.1 as f32), dims, 0.0),
        }
    }

    pub(super) fn region(&self) -> Rect {
        let [x, y, sx, sy] = self.map;
        let [.., width, height] = self.bounds;
        Rect::new(x, y, (width / sx).round(), (height / sy).round())
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct Layer {
    pub(super) matrix: [f32; 4],
    pub(super) placement: [f32; 4],
    pub(super) surface: [f32; 4],
    pub(super) radii: [f32; 4],
}

impl Layer {
    pub(super) fn new(
        transform: &Affine,
        opacity: f32,
        area: Area,
        scale: f32,
        radii: Corners,
    ) -> Layer {
        Layer {
            matrix: matrix(transform),
            placement: [transform.tx, transform.ty, opacity, scale],
            surface: area.surface(),
            radii: radii.to_array(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct DrawRecord {
    pub(super) layer: Layer,
    pub(super) fill: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct EffectRecord {
    pub(super) layer: Layer,
    pub(super) rect: [f32; 4],
    pub(super) inverse: [f32; 4],
    pub(super) bounds: [f32; 4],
    pub(super) content: Mapping,
    pub(super) backdrop: Mapping,
    pub(super) margin: [f32; 4],
    pub(super) params: [f32; 16],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct RegionRecord {
    pub(super) rect: [f32; 4],
    pub(super) bounds: [f32; 4],
    pub(super) options: [f32; 4],
}

impl RegionRecord {
    pub(super) fn full(options: [f32; 4]) -> RegionRecord {
        RegionRecord {
            rect: [0.0, 0.0, 1.0, 1.0],
            bounds: [0.0, 0.0, 1.0, 1.0],
            options,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Record {
    pub(super) page: u32,
    pub(super) row: u32,
}

impl Record {
    pub(super) fn vertices(self) -> Range<u32> {
        self.row * 4..self.row * 4 + 4
    }
}

#[derive(Default)]
pub(super) struct Records {
    pub(super) bytes: Vec<u8>,
}

impl Records {
    pub(super) fn push<T: Pod>(&mut self, record: &T) -> Record {
        let record = bytes_of(record);
        let mut start = self.bytes.len();
        let page = start - start % PAGE_BYTES;
        if start + record.len() > page + PAGE_BYTES {
            start = page + PAGE_BYTES;
            self.bytes.resize(start, 0);
        }
        self.bytes.extend_from_slice(record);
        Record {
            page: (start - start % PAGE_BYTES) as u32,
            row: (start % PAGE_BYTES / ROW_BYTES) as u32,
        }
    }
}

pub(super) struct RecordsBuffer {
    pub(super) buffer: Buffer,
    pub(super) bind_group: BindGroup,
}

impl RecordsBuffer {
    pub(super) fn new(device: &Device, layout: &BindGroupLayout) -> Self {
        Self::allocate(device, layout, PAGE_BYTES as u64)
    }

    pub(super) fn upload(
        &mut self,
        device: &Device,
        queue: &Queue,
        layout: &BindGroupLayout,
        records: &Records,
    ) {
        let needed = records.bytes.len().next_multiple_of(PAGE_BYTES) as u64;
        if needed > self.buffer.size() {
            *self = Self::allocate(device, layout, needed.next_power_of_two());
        }
        queue.write_buffer(&self.buffer, 0, &records.bytes);
    }

    fn allocate(device: &Device, layout: &BindGroupLayout, size: u64) -> Self {
        let buffer = device.create_buffer(&BufferDescriptor {
            label: Some("rouge records"),
            size,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("rouge records"),
            layout,
            entries: &[BindGroupEntry {
                binding: 0,
                resource: BindingResource::Buffer(BufferBinding {
                    buffer: &buffer,
                    offset: 0,
                    size: BufferSize::new(PAGE_BYTES as u64),
                }),
            }],
        });
        RecordsBuffer { buffer, bind_group }
    }
}
