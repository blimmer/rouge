use crate::gpu::create_texture;
use crate::{Color, Gpu};
use wgpu::{
    CurrentSurfaceTexture, Surface, SurfaceConfiguration, SurfaceTexture, Texture, TextureFormat,
    TextureUsages, TextureView, TextureViewDescriptor,
};

pub struct TargetFrame {
    pub view: TextureView,
    texture: Option<SurfaceTexture>,
    size: (u32, u32),
}

impl TargetFrame {
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn present(self, gpu: &Gpu) {
        if let Some(texture) = self.texture {
            gpu.queue.present(texture);
        }
    }
}

pub enum Acquire {
    Frame(TargetFrame),
    Retry,
    Skip,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Presenting {
    pub geometry: bool,
    pub clear: Color,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handoff {
    Shown,
    Pending,
}

pub trait Presenter: Send {
    fn acquiring(&mut self, _surface: &Surface<'static>, _frame: Presenting) {}

    fn present(&mut self, gpu: &Gpu, frame: TargetFrame, _presenting: Presenting) -> Handoff {
        frame.present(gpu);
        Handoff::Shown
    }
}

enum Backing {
    Offscreen(Texture),
    Swapchain {
        surface: Surface<'static>,
        config: SurfaceConfiguration,
    },
}

pub struct Target {
    backing: Backing,
    presenter: Option<Box<dyn Presenter>>,
}

impl Target {
    pub fn offscreen(gpu: &Gpu, width: u32, height: u32) -> Self {
        Target {
            backing: offscreen(gpu, width, height),
            presenter: None,
        }
    }

    pub fn offscreen_like(&self, gpu: &Gpu) -> Self {
        let (width, height) = self.size();
        Target {
            backing: Backing::Offscreen(create_texture(
                &gpu.device,
                "rouge capture target",
                (width.max(1), height.max(1)),
                self.format(),
                TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
            )),
            presenter: None,
        }
    }

    pub fn swapchain(gpu: &Gpu, surface: Surface<'static>, config: SurfaceConfiguration) -> Self {
        surface.configure(&gpu.device, &config);
        Target {
            backing: Backing::Swapchain { surface, config },
            presenter: None,
        }
    }

    pub fn with_presenter(mut self, presenter: impl Presenter + 'static) -> Self {
        self.presenter = Some(Box::new(presenter));
        self
    }

    pub fn format(&self) -> TextureFormat {
        match &self.backing {
            Backing::Offscreen(texture) => texture.format(),
            Backing::Swapchain { config, .. } => config.format,
        }
    }

    pub fn size(&self) -> (u32, u32) {
        match &self.backing {
            Backing::Offscreen(texture) => (texture.width(), texture.height()),
            Backing::Swapchain { config, .. } => (config.width, config.height),
        }
    }

    pub fn texture(&self) -> Option<&Texture> {
        match &self.backing {
            Backing::Offscreen(texture) => Some(texture),
            Backing::Swapchain { .. } => None,
        }
    }

    pub fn view(&self) -> Option<TextureView> {
        let texture = self.texture()?;
        Some(texture.create_view(&TextureViewDescriptor::default()))
    }

    pub fn resize(&mut self, gpu: &Gpu, width: u32, height: u32) {
        if (width, height) == self.size() || width == 0 || height == 0 {
            return;
        }
        match &mut self.backing {
            Backing::Offscreen(_) => self.backing = offscreen(gpu, width, height),
            Backing::Swapchain { surface, config } => {
                (config.width, config.height) = (width, height);
                surface.configure(&gpu.device, config);
            }
        }
    }

    pub fn acquire(&mut self, gpu: &Gpu, presenting: Presenting) -> Acquire {
        let (texture, surface) = match &self.backing {
            Backing::Offscreen(texture) => (texture.clone(), None),
            Backing::Swapchain { surface, config } => {
                if let Some(presenter) = &mut self.presenter {
                    presenter.acquiring(surface, presenting);
                }
                match surface.get_current_texture() {
                    CurrentSurfaceTexture::Success(frame)
                    | CurrentSurfaceTexture::Suboptimal(frame) => {
                        (frame.texture.clone(), Some(frame))
                    }
                    CurrentSurfaceTexture::Outdated | CurrentSurfaceTexture::Lost => {
                        surface.configure(&gpu.device, config);
                        return Acquire::Retry;
                    }
                    CurrentSurfaceTexture::Timeout => return Acquire::Retry,
                    _ => return Acquire::Skip,
                }
            }
        };
        Acquire::Frame(TargetFrame {
            size: (texture.width(), texture.height()),
            view: texture.create_view(&TextureViewDescriptor::default()),
            texture: surface,
        })
    }

    pub fn present(&mut self, gpu: &Gpu, frame: TargetFrame, presenting: Presenting) -> Handoff {
        if let Some(presenter) = &mut self.presenter {
            return presenter.present(gpu, frame, presenting);
        }
        frame.present(gpu);
        Handoff::Shown
    }
}

fn offscreen(gpu: &Gpu, width: u32, height: u32) -> Backing {
    Backing::Offscreen(create_texture(
        &gpu.device,
        "rouge offscreen target",
        (width.max(1), height.max(1)),
        TextureFormat::Rgba8Unorm,
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
    ))
}
