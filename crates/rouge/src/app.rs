use crate::platform::{Current, Error as PlatformError, Options, Platform};
#[cfg(not(target_arch = "wasm32"))]
use rouge_core::ThreadError;
use rouge_core::{AnyView, Decorations, Font, Menu, ShaderEffect, View, Warmup};
use rouge_render::{GpuError, Size};
use rouge_widgets::bundled_effects;
#[cfg(not(target_arch = "wasm32"))]
use rouge_widgets::bundled_fonts;
#[cfg(target_arch = "wasm32")]
use rouge_widgets::standalone_fonts;
#[cfg(not(target_arch = "wasm32"))]
use std::borrow::Cow;
#[cfg(not(target_arch = "wasm32"))]
use std::env::var_os;
use std::mem::take;
use thiserror::Error;
#[cfg(feature = "tokio-rt")]
use tokio::runtime::Handle;
use wgpu::CreateSurfaceError;
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
use winit::error::{EventLoopError, OsError};

#[cfg(not(target_arch = "wasm32"))]
mod script;

#[cfg(all(not(target_arch = "wasm32"), feature = "persist"))]
pub(crate) use script::SCRIPT;

#[derive(Clone, Debug)]
pub struct WindowOptions {
    pub(crate) title: String,
    pub(crate) size: Size,
    pub(crate) resizable: bool,
    pub(crate) min_size: Option<Size>,
    pub(crate) maximized: bool,
    pub(crate) decorations: Decorations,
    pub(crate) canvas: Option<String>,
}

impl Default for WindowOptions {
    fn default() -> Self {
        WindowOptions {
            title: "Rouge".into(),
            size: Size::new(800.0, 600.0),
            resizable: true,
            min_size: None,
            maximized: false,
            decorations: Decorations::Server,
            canvas: None,
        }
    }
}

impl WindowOptions {
    pub fn min_size(mut self, width: f32, height: f32) -> Self {
        self.min_size = Some(Size::new(width, height));
        self
    }

    pub fn maximized(mut self, maximized: bool) -> Self {
        self.maximized = maximized;
        self
    }

    pub fn decorations(mut self, decorations: Decorations) -> Self {
        self.decorations = decorations;
        self
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    pub fn size(mut self, width: f32, height: f32) -> Self {
        self.size = Size::new(width, height);
        self
    }

    pub fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    pub fn canvas(mut self, id: impl Into<String>) -> Self {
        self.canvas = Some(id.into());
        self
    }
}

#[derive(Debug, Error)]
pub enum AppError {
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    #[error("event loop error: {0}")]
    EventLoop(#[from] EventLoopError),
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    #[error("failed to create window: {0}")]
    Window(#[from] OsError),
    #[cfg(target_arch = "wasm32")]
    #[error("browser operation failed: {0}")]
    Browser(String),
    #[error("failed to create rendering surface: {0}")]
    Surface(#[from] CreateSurfaceError),
    #[error("the GPU adapter cannot present to the window surface")]
    UnsupportedSurface,
    #[error(transparent)]
    Platform(#[from] PlatformError),
    #[error(transparent)]
    Gpu(#[from] GpuError),
    #[cfg(not(target_arch = "wasm32"))]
    #[error(transparent)]
    Compositor(#[from] ThreadError),
    #[cfg(not(target_arch = "wasm32"))]
    #[error("the script failed: {0}")]
    Script(String),
}

pub(crate) type RootFn = Box<dyn FnOnce() -> AnyView>;

pub struct App {
    pub(crate) windows: Vec<(WindowOptions, RootFn)>,
    pub(crate) menus: Vec<Menu>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) icon: Option<Cow<'static, [u8]>>,
    pub(crate) fonts: Vec<Font>,
    pub(crate) system_fonts: bool,
    pub(crate) warmup: Warmup,
    #[cfg(feature = "tokio-rt")]
    pub(crate) tokio: Option<Handle>,
    pub(crate) platform: Options,
}

impl Default for App {
    fn default() -> Self {
        #[cfg(target_arch = "wasm32")]
        crate::platform::web::detect_apple();
        App {
            windows: Vec::new(),
            menus: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            icon: None,
            #[cfg(not(target_arch = "wasm32"))]
            fonts: bundled_fonts().collect(),
            #[cfg(target_arch = "wasm32")]
            fonts: standalone_fonts().collect(),
            system_fonts: true,
            warmup: bundled_effects(Warmup::builtin()),
            #[cfg(feature = "tokio-rt")]
            tokio: None,
            platform: Options::default(),
        }
    }
}

impl App {
    pub fn menus(mut self, menus: Vec<Menu>) -> Self {
        self.menus = menus;
        self
    }

    pub fn new() -> App {
        App::default()
    }

    /// Sets the app icon from PNG bytes on supported desktop platforms.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn icon(mut self, png: impl Into<Cow<'static, [u8]>>) -> Self {
        self.icon = Some(png.into());
        self
    }

    pub fn fonts<T: Into<Font>>(mut self, fonts: impl IntoIterator<Item = T>) -> Self {
        self.fonts.extend(fonts.into_iter().map(Into::into));
        self
    }

    pub fn system_fonts(mut self, enabled: bool) -> Self {
        self.system_fonts = enabled;
        self
    }

    pub fn effect<T: ShaderEffect>(mut self) -> Self {
        self.warmup = take(&mut self.warmup).effect::<T>();
        self
    }

    #[cfg(feature = "tokio-rt")]
    pub fn tokio(mut self, handle: Handle) -> Self {
        self.tokio = Some(handle);
        self
    }

    pub fn window<T: View>(
        mut self,
        options: WindowOptions,
        root: impl FnOnce() -> T + 'static,
    ) -> Self {
        self.windows
            .push((options, Box::new(move || root().into_any())));
        self
    }

    pub fn run(mut self) -> Result<(), AppError> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(path) = var_os(script::SCRIPT) {
            return self.run_script_at(&path);
        }
        let options = take(&mut self.platform);
        Current::run(self, options)
    }
}
