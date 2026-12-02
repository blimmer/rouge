use crate::gpu::create_texture;
use crate::{
    Atlas, Color, Gpu, GpuError, Rect, RenderMemory, RenderStats, Renderer, Scene, Surfaces, Trim,
    Viewport,
};
use image::ExtendedColorType::Rgba8;
use image::codecs::png::PngEncoder;
use image::{ImageEncoder, ImageError};
use pollster::block_on;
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

pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Image {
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
    pub fn new(viewport: Viewport) -> Result<Self, GpuError> {
        Ok(Self::with_gpu(headless_gpu()?, viewport))
    }

    pub fn with_gpu(gpu: Gpu, viewport: Viewport) -> Self {
        let format = TextureFormat::Rgba8Unorm;
        let texture = create_texture(
            &gpu.device,
            "rouge headless target",
            (viewport.width, viewport.height),
            format,
            TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
        );
        let view = texture.create_view(&TextureViewDescriptor::default());
        let mut renderer = Renderer::new(&gpu, format);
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

    pub fn wait(&self) -> Result<(), GpuError> {
        self.gpu.device.poll(PollType::wait_indefinitely())?;
        Ok(())
    }

    pub fn image(&self) -> Result<Image, GpuError> {
        read_texture(&self.gpu, &self.texture)
    }
}

pub fn read_texture(gpu: &Gpu, texture: &Texture) -> Result<Image, GpuError> {
    let (width, height) = (texture.width(), texture.height());
    let unpadded = width * 4;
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
        .flat_map(|row| &row[..unpadded as usize])
        .copied()
        .collect();
    Ok(Image {
        width,
        height,
        pixels,
    })
}
