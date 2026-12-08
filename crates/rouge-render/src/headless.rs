use crate::gpu::create_texture;
use crate::{
    Atlas, Color, Gpu, GpuError, Pipelines, Rect, RenderMemory, RenderStats, Renderer, Scene,
    Surfaces, Trim, Viewport,
};
use half::f16;
use image::ExtendedColorType::Rgba8;
use image::codecs::png::PngEncoder;
use image::imageops::replace;
use image::{ImageBuffer, ImageEncoder, ImageError, Rgba, RgbaImage};
use pollster::block_on;
use std::fmt::{Debug, Display, Formatter, Result as FmtResult};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use thiserror::Error;
use wgpu::{
    BufferDescriptor, BufferUsages, COPY_BYTES_PER_ROW_ALIGNMENT, CommandEncoderDescriptor,
    Instance, InstanceDescriptor, InstanceFlags, MapMode, PollType, TexelCopyBufferInfo,
    TexelCopyBufferLayout, Texture, TextureFormat, TextureUsages, TextureView,
    TextureViewDescriptor,
};

#[derive(Debug, Error)]
#[error("failed to encode a PNG: {0}")]
pub struct EncodeError(#[from] ImageError);

const DIFF_CELL: u32 = 8;

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Debug for Image {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        f.debug_struct("Image")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("digest", &self.digest())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImageDiff {
    pub width: u32,
    pub height: u32,
    pub changed: u64,
    pub resized: bool,
    pub regions: Vec<Rect>,
}

impl ImageDiff {
    pub fn is_empty(&self) -> bool {
        self.changed == 0 && !self.resized
    }

    pub fn bounds(&self) -> Option<Rect> {
        self.regions
            .iter()
            .copied()
            .reduce(|all, region| all.union(&region))
    }
}

impl Display for ImageDiff {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        if self.is_empty() {
            return write!(f, "no pixels changed");
        }
        write!(f, "{} px changed", self.changed)?;
        if self.resized {
            write!(f, ", size changed")?;
        }
        for (index, region) in self.regions.iter().enumerate() {
            let lead = if index == 0 { " in" } else { ";" };
            write!(f, "{lead} {region}")?;
        }
        Ok(())
    }
}

impl From<RgbaImage> for Image {
    fn from(image: RgbaImage) -> Image {
        Image {
            width: image.width(),
            height: image.height(),
            pixels: image.into_raw(),
        }
    }
}

impl Image {
    fn view(&self) -> ImageBuffer<Rgba<u8>, &[u8]> {
        ImageBuffer::from_raw(self.width, self.height, self.pixels.as_slice())
            .expect("an image holds four bytes for each pixel")
    }

    pub fn crop(&self, area: Rect) -> Image {
        let left = (area.origin.x.max(0.0).floor() as u32).min(self.width);
        let top = (area.origin.y.max(0.0).floor() as u32).min(self.height);
        let right = (area.max().x.max(0.0).ceil() as u32).clamp(left, self.width);
        let bottom = (area.max().y.max(0.0).ceil() as u32).clamp(top, self.height);
        let row = |y: u32| {
            let start = ((y * self.width + left) * 4) as usize;
            &self.pixels[start..start + ((right - left) * 4) as usize]
        };
        Image {
            width: right - left,
            height: bottom - top,
            pixels: (top..bottom).flat_map(row).copied().collect(),
        }
    }

    pub fn digest(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.hash(&mut hasher);
        hasher.finish()
    }

    pub fn strip(frames: &[Image], gap: u32) -> Image {
        let height = frames.iter().map(|frame| frame.height).max().unwrap_or(0);
        let gaps = gap * (frames.len() as u32).saturating_sub(1);
        let width = frames.iter().map(|frame| frame.width).sum::<u32>() + gaps;
        let mut strip = RgbaImage::new(width, height);
        let mut left = 0;
        for frame in frames {
            replace(&mut strip, &frame.view(), left, 0);
            left += i64::from(frame.width + gap);
        }
        strip.into()
    }

    pub fn diff(&self, other: &Image, tolerance: u8) -> ImageDiff {
        let (width, height) = (self.width.max(other.width), self.height.max(other.height));
        let differs = |x: u32, y: u32| {
            let inside = |image: &Image| x < image.width && y < image.height;
            if !inside(self) || !inside(other) {
                return inside(self) != inside(other);
            }
            let (a, b) = (self.pixel(x, y), other.pixel(x, y));
            a.iter().zip(b).any(|(a, b)| a.abs_diff(b) > tolerance)
        };
        let mask: Vec<bool> = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .map(|(x, y)| differs(x, y))
            .collect();
        let changed = mask.iter().filter(|changed| **changed).count() as u64;
        ImageDiff {
            width,
            height,
            changed,
            resized: (self.width, self.height) != (other.width, other.height),
            regions: regions(&mask, width, height),
        }
    }

    pub fn any(&self, area: Rect, test: impl Fn([u8; 4]) -> bool) -> bool {
        let x = area.origin.x as u32..((area.origin.x + area.size.width) as u32).min(self.width);
        let y = area.origin.y as u32..((area.origin.y + area.size.height) as u32).min(self.height);
        y.flat_map(|y| x.clone().map(move |x| (x, y)))
            .any(|(x, y)| test(self.pixel(x, y)))
    }

    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        assert!(x < self.width && y < self.height, "pixel out of bounds");
        let i = ((y * self.width + x) * 4) as usize;
        [
            self.pixels[i],
            self.pixels[i + 1],
            self.pixels[i + 2],
            self.pixels[i + 3],
        ]
    }

    pub fn to_png(&self) -> Result<Vec<u8>, EncodeError> {
        let mut png = Vec::new();
        PngEncoder::new(&mut png).write_image(&self.pixels, self.width, self.height, Rgba8)?;
        Ok(png)
    }
}

fn regions(mask: &[bool], width: u32, height: u32) -> Vec<Rect> {
    let (columns, rows) = (width.div_ceil(DIFF_CELL), height.div_ceil(DIFF_CELL));
    let cell = |x: u32, y: u32| (y / DIFF_CELL * columns + x / DIFF_CELL) as usize;
    let mut boxes: Vec<Option<[u32; 4]>> = vec![None; (columns * rows) as usize];
    for y in 0..height {
        for x in 0..width {
            if mask[(y * width + x) as usize] {
                let [left, top, right, bottom] = boxes[cell(x, y)].unwrap_or([x, y, x, y]);
                boxes[cell(x, y)] = Some([left.min(x), top.min(y), right.max(x), bottom.max(y)]);
            }
        }
    }
    let mut found = Vec::new();
    for start in 0..boxes.len() {
        let Some(mut bounds) = boxes[start].take() else {
            continue;
        };
        let mut pending = vec![start as u32];
        while let Some(index) = pending.pop() {
            let (column, row) = (index % columns, index / columns);
            let across = column.saturating_sub(1)..=(column + 1).min(columns - 1);
            for near_row in row.saturating_sub(1)..=(row + 1).min(rows - 1) {
                for near_column in across.clone() {
                    let near = near_row * columns + near_column;
                    if let Some([left, top, right, bottom]) = boxes[near as usize].take() {
                        bounds = [
                            bounds[0].min(left),
                            bounds[1].min(top),
                            bounds[2].max(right),
                            bounds[3].max(bottom),
                        ];
                        pending.push(near);
                    }
                }
            }
        }
        let [left, top, right, bottom] = bounds;
        found.push(Rect::new(
            left as f32,
            top as f32,
            (right - left + 1) as f32,
            (bottom - top + 1) as f32,
        ));
    }
    found
}

pub fn assert_near(actual: [u8; 4], expected: [u8; 4], what: &str) {
    for (a, e) in actual.iter().zip(expected) {
        assert!(
            (i32::from(*a) - i32::from(e)).abs() <= 2,
            "{what}: expected {expected:?}, got {actual:?}"
        );
    }
}

pub fn headless_gpu() -> Result<Gpu, GpuError> {
    let mut descriptor = InstanceDescriptor::new_without_display_handle();
    descriptor.flags = InstanceFlags::from_build_config().difference(InstanceFlags::DEBUG);
    block_on(Gpu::new(Instance::new(descriptor), None))
}

pub struct Headless {
    gpu: Gpu,
    renderer: Renderer,
    surfaces: Surfaces,
    texture: Texture,
    view: TextureView,
    viewport: Viewport,
    clock: f64,
}

impl Headless {
    pub fn with_gpu(gpu: Gpu, viewport: Viewport) -> Self {
        let pipelines = Rc::new(Pipelines::new(&gpu, TextureFormat::Rgba8Unorm));
        Self::sharing(gpu, pipelines, viewport)
    }

    pub fn sharing(gpu: Gpu, pipelines: Rc<Pipelines>, viewport: Viewport) -> Self {
        let (texture, view) = target(&gpu, pipelines.format(), viewport);
        let mut renderer = Renderer::new(&gpu, pipelines);
        while renderer.warm_next() {}
        let surfaces = Surfaces::new(&gpu);
        Headless {
            gpu,
            renderer,
            surfaces,
            texture,
            view,
            viewport,
            clock: 0.0,
        }
    }

    pub fn gpu(&self) -> &Gpu {
        &self.gpu
    }

    pub fn pipelines(&self) -> &Rc<Pipelines> {
        self.renderer.pipelines()
    }

    pub fn surfaces(&mut self) -> &mut Surfaces {
        &mut self.surfaces
    }

    pub fn render(&mut self, clear: Color, scene: Scene<'_>, atlas: &mut Atlas) -> RenderStats {
        self.renderer.upload_atlas(&atlas.take_uploads());
        let view = &self.view;
        let (clock, viewport) = (self.clock, self.viewport);
        (self.renderer).draw(clock, viewport, clear, scene, &self.surfaces, |_| {
            Some(view.clone())
        });
        self.surfaces.maintain();
        self.renderer.stats()
    }

    pub fn resize(&mut self, viewport: Viewport) {
        if (viewport.width, viewport.height) != (self.viewport.width, self.viewport.height) {
            (self.texture, self.view) = target(&self.gpu, self.renderer.format(), viewport);
        }
        self.viewport = viewport;
    }

    pub fn memory(&self) -> RenderMemory {
        self.renderer.memory()
    }

    pub fn advance(&mut self, seconds: f64) {
        self.clock += seconds;
    }

    pub fn next_expiry(&self) -> Option<f64> {
        self.renderer.next_expiry()
    }

    pub fn trim(&mut self, trim: Trim) {
        self.renderer.trim(trim);
    }

    pub fn image(&self) -> Result<Image, GpuError> {
        read_texture(&self.gpu, &self.texture)
    }
}

fn target(gpu: &Gpu, format: TextureFormat, viewport: Viewport) -> (Texture, TextureView) {
    let texture = create_texture(
        &gpu.device,
        "rouge headless target",
        (viewport.width, viewport.height),
        format,
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
    );
    let view = texture.create_view(&TextureViewDescriptor::default());
    (texture, view)
}

pub fn read_texture(gpu: &Gpu, texture: &Texture) -> Result<Image, GpuError> {
    let (width, height) = (texture.width(), texture.height());
    let format = texture.format();
    let decode: fn(&[u8]) -> [u8; 4] = match format {
        TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb => {
            |texel| [texel[0], texel[1], texel[2], texel[3]]
        }
        TextureFormat::Bgra8Unorm | TextureFormat::Bgra8UnormSrgb => {
            |texel| [texel[2], texel[1], texel[0], texel[3]]
        }
        TextureFormat::Rgba16Float => |texel| {
            let channel = |at: usize| unit(f16::from_le_bytes([texel[at], texel[at + 1]]).to_f32());
            [channel(0), channel(2), channel(4), channel(6)]
        },
        TextureFormat::Rgb10a2Unorm => |texel| {
            let packed = u32::from_le_bytes([texel[0], texel[1], texel[2], texel[3]]);
            let channel = |shift: u32| unit(((packed >> shift) & 0x3ff) as f32 / 1023.0);
            [
                channel(0),
                channel(10),
                channel(20),
                unit((packed >> 30) as f32 / 3.0),
            ]
        },
        _ => return Err(GpuError::Format(format)),
    };
    let texel = format.block_copy_size(None).unwrap_or(4);
    let unpadded = width * texel;
    let padded = unpadded.next_multiple_of(COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = gpu.device.create_buffer(&BufferDescriptor {
        label: Some("rouge headless readback"),
        size: u64::from(padded * height),
        usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu
        .device
        .create_command_encoder(&CommandEncoderDescriptor::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        TexelCopyBufferInfo {
            buffer: &buffer,
            layout: TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(height),
            },
        },
        texture.size(),
    );
    gpu.queue.submit([encoder.finish()]);

    let slice = buffer.slice(..);
    slice.map_async(MapMode::Read, |_| {});
    gpu.device.poll(PollType::wait_indefinitely())?;
    let data = slice.get_mapped_range()?;
    let pixels = data
        .chunks(padded as usize)
        .flat_map(|row| row[..unpadded as usize].chunks_exact(texel as usize))
        .flat_map(decode)
        .collect();
    Ok(Image {
        width,
        height,
        pixels,
    })
}

fn unit(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}
