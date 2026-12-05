use crate::AppError;
#[cfg(devtools)]
use crate::devtools::Overlay;
use crate::platform::warn;
use crate::profile::{Profile, ProfileSettings};
use crate::proof::with_proof_mark;
#[cfg(devtools)]
use rouge_core::Captured;
use rouge_core::access::TreeUpdate;
use rouge_core::text::TextSystem;
use rouge_core::{
    AnyView, Appearance, Clipboard, CompositorActor, CompositorEvent, Font, InputKind, Mailbox,
    Menu, Message, Pacing, Ui, Wake, WindowCommand, WindowConfig, WindowId,
};
use rouge_reactive::take_stale_reads;
use rouge_render::{Gpu, Point, Size, Surfaces, Target, Warmup};
#[cfg(devtools)]
use std::cell::Cell;
use std::mem::take;
#[cfg(devtools)]
use std::rc::Rc;
use std::sync::mpsc::Sender;
#[cfg(target_os = "android")]
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;
use web_time::Instant;
use wgpu::{Instance, PresentMode, Surface, SurfaceConfiguration, SurfaceTarget, TextureFormat};

pub(crate) async fn connect(
    shared: &mut Option<(Instance, Gpu)>,
    instance: impl Future<Output = Instance>,
    target: impl Into<SurfaceTarget<'static>>,
    warmup: &Warmup,
) -> Result<(Gpu, Surface<'static>), AppError> {
    let instance = match shared.as_ref() {
        Some((instance, _)) => instance.clone(),
        None => instance.await,
    };
    let surface = instance.create_surface(target)?;
    let gpu = match shared.as_ref() {
        Some((_, gpu)) if gpu.adapter.is_surface_supported(&surface) => gpu.clone(),
        Some(_) if cfg!(not(target_arch = "wasm32")) => return Err(AppError::UnsupportedSurface),
        _ => {
            let gpu = Gpu::new(instance.clone(), Some(&surface)).await?;
            let gpu = gpu.with_warmup(warmup.clone());
            shared.get_or_insert((instance, gpu.clone()));
            gpu
        }
    };
    Ok((gpu, surface))
}

pub(crate) struct Setup<'a> {
    pub(crate) pixels: (u32, u32),
    pub(crate) scale: f32,
    pub(crate) interval: Duration,
    pub(crate) pacing: Pacing,
    pub(crate) epoch: Instant,
    pub(crate) appearance: Appearance,
    pub(crate) input: InputKind,
    pub(crate) menus: &'a [Menu],
    pub(crate) fonts: &'a [Font],
    pub(crate) system_fonts: bool,
    pub(crate) profile: &'a ProfileSettings,
    #[cfg(devtools)]
    pub(crate) inspected: bool,
}

pub(crate) struct Inline {
    actor: CompositorActor,
    mailbox: Mailbox,
    epoch: Instant,
}

impl Inline {
    pub(crate) fn new(
        gpu: &Gpu,
        mailbox: Mailbox,
        epoch: Instant,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let surfaces = Surfaces::new(gpu).with_waker(wake);
        Inline {
            actor: CompositorActor::new(gpu.clone(), surfaces),
            mailbox,
            epoch,
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn turn(&mut self) -> Option<Instant> {
        self.turn_at(Instant::now())
    }

    pub(crate) fn turn_at(&mut self, at: Instant) -> Option<Instant> {
        let now = at.saturating_duration_since(self.epoch).as_secs_f64();
        let _ = self.mailbox.turn(&mut self.actor, now);
        self.next_wake()
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn finish_warmup(&mut self) {
        self.actor.finish_warmup();
    }

    pub(crate) fn next_wake(&mut self) -> Option<Instant> {
        let now = self.epoch.elapsed().as_secs_f64();
        let due = self.actor.next_wake(now)?;
        Some(Instant::now() + Duration::from_secs_f64((due - now).max(0.0)))
    }
}

pub(crate) struct Driver {
    window: WindowId,
    messages: Sender<Message>,
    config: WindowConfig,
    ui: Ui,
    token: bool,
    pixels: (u32, u32),
    scale: f32,
    unsent: bool,
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    shown: (u32, u32),
    max_texture: u32,
    frames: u64,
    exit_after_frames: Option<u64>,
    finished: bool,
    profile: Option<Profile>,
    #[cfg(target_os = "android")]
    swapchain: (Option<PresentMode>, TextureFormat),
    #[cfg(devtools)]
    inspection: Inspection,
}

#[cfg(devtools)]
struct Inspection {
    overlay: Option<Overlay>,
    uncommitted: bool,
}

impl Driver {
    pub(crate) fn open(
        window: WindowId,
        gpu: &Gpu,
        surface: Surface<'static>,
        setup: Setup<'_>,
        messages: Sender<Message>,
        clipboard: impl Clipboard + 'static,
        root: impl FnOnce() -> AnyView + 'static,
    ) -> Result<(Driver, Target), AppError> {
        let Setup {
            pixels: (width, height),
            scale,
            interval,
            pacing,
            epoch,
            appearance,
            input,
            menus,
            fonts,
            system_fonts,
            profile,
            #[cfg(devtools)]
            inspected,
        } = setup;
        let proof = profile.proof;
        #[cfg(devtools)]
        let overlay = Rc::new(Cell::new(None));
        #[cfg(devtools)]
        let shown = overlay.clone();
        let root = move || {
            let root = if proof {
                with_proof_mark(root())
            } else {
                root()
            };
            #[cfg(devtools)]
            let root = if inspected {
                let (root, overlay) = Overlay::wrap(root);
                shown.set(Some(overlay));
                root
            } else {
                root
            };
            root
        };
        let present_mode = profile.present_mode;
        let config = swapchain(gpu, &surface, (width, height), present_mode, None)?;
        let pixels = (config.width, config.height);
        let logical = Size::new(pixels.0 as f32 / scale, pixels.1 as f32 / scale);
        let mut text = TextSystem::with_system_fonts(system_fonts);
        for font in fonts {
            text.add_font(font.clone());
        }
        let mut ui = Ui::with_input(logical, input, appearance, text, root);
        ui.set_epoch(epoch);
        ui.resize(pixels, scale);
        ui.set_clipboard(clipboard);
        ui.bind_menus(menus);
        let environment = || {
            format!(
                "{:?}\n{:?} {}x{} at scale {}",
                gpu.adapter.get_info(),
                config.present_mode,
                config.width,
                config.height,
                ui.scale(),
            )
        };
        let exit_after_frames = profile.exit_after_frames;
        let stats = ui.stats();
        let profile = Profile::new(stats, profile, environment).unwrap_or_else(|error| {
            warn(&error);
            None
        });
        let driver = Driver {
            window,
            messages,
            config: WindowConfig {
                interval,
                visible: true,
                pacing,
            },
            ui,
            token: true,
            pixels,
            scale,
            unsent: false,
            #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
            shown: (0, 0),
            max_texture: gpu.device.limits().max_texture_dimension_2d,
            frames: 0,
            exit_after_frames,
            finished: false,
            profile,
            #[cfg(target_os = "android")]
            swapchain: (present_mode, config.format),
            #[cfg(devtools)]
            inspection: Inspection {
                overlay: overlay.take(),
                uncommitted: false,
            },
        };
        Ok((driver, Target::swapchain(gpu, surface, config)))
    }

    pub(crate) fn attach(&self, target: Target) {
        self.send(Message::Open(self.window, target, self.config));
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn close(&self) {
        self.send(Message::Close(self.window));
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn trim(&self) {
        self.send(Message::Trim(self.window));
    }

    fn send(&self, message: Message) {
        let _ = self.messages.send(message);
    }

    pub(crate) fn configure(&mut self, change: impl FnOnce(&mut WindowConfig)) {
        let before = self.config;
        change(&mut self.config);
        if self.config != before {
            self.send(Message::Configure(self.window, self.config));
        }
    }

    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    pub(crate) fn window(&self) -> WindowId {
        self.window
    }

    pub(crate) fn ui(&mut self) -> &mut Ui {
        &mut self.ui
    }

    pub(crate) fn resize(&mut self, (width, height): (u32, u32), scale: f32) -> Option<(u32, u32)> {
        let (width, height) = (width.min(self.max_texture), height.min(self.max_texture));
        if width == 0 || height == 0 {
            return None;
        }
        self.unsent |= (width, height) != self.pixels || scale != self.scale;
        (self.pixels, self.scale) = ((width, height), scale);
        self.ui.resize(self.pixels, scale);
        Some(self.pixels)
    }

    pub(crate) fn frame_due(&mut self, now: Instant) -> Option<Instant> {
        self.ui.flush();
        if !self.token {
            return None;
        }
        if self.counts_frames() || self.unsent {
            return Some(now);
        }
        #[cfg(devtools)]
        if self.inspection.uncommitted {
            return Some(now);
        }
        match self.ui.next_frame() {
            Wake::Idle => None,
            Wake::Now => Some(now),
            Wake::At(at) => Some(now + Duration::from_secs_f64((at - self.ui.time()).max(0.0))),
        }
    }

    pub(crate) fn step(&mut self) -> Option<TreeUpdate> {
        if self.token {
            self.advance();
        }
        self.ui.accessibility_update()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn refresh(&mut self) -> Option<TreeUpdate> {
        self.ui.update();
        self.ui.accessibility_update()
    }

    fn advance(&mut self) {
        if let Some(profile) = &mut self.profile {
            let ((width, height), scale) = (self.pixels, self.ui.scale());
            let center = Point::new(width as f32 / scale / 2.0, height as f32 / scale / 2.0);
            profile.before_update(&mut self.ui, center);
        }
        self.ui.update();
        if cfg!(debug_assertions) {
            for at in take_stale_reads() {
                warn(&format!(
                    "a signal was read at {}:{} while a view was built, so that view will not \
                     update; read it inside a closure or use get_untracked",
                    at.file(),
                    at.line()
                ));
                if let Some(journal) = self.ui.journal_mut() {
                    journal.note(format!("stale read ({}:{})", at.file(), at.line()));
                }
            }
        }
        let commit = self.ui.commit();
        #[cfg(devtools)]
        {
            self.inspection.uncommitted = false;
        }
        let resized = take(&mut self.unsent);
        if resized
            || !commit.is_empty()
            || self.counts_frames()
            || self.ui.next_frame() == Wake::Now
        {
            self.send(Message::Commit(self.window, commit));
            self.token = false;
        }
    }

    fn counts_frames(&self) -> bool {
        self.exit_after_frames.is_some() || self.profile.as_ref().is_some_and(Profile::wants_frames)
    }

    pub(crate) fn handle(&mut self, event: CompositorEvent) {
        let presented = matches!(event, CompositorEvent::Presented(_));
        #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
        if let CompositorEvent::Presented(frame) = &event {
            self.shown = frame.size;
        }
        self.ui.handle(event);
        if !presented {
            return;
        }
        self.token = true;
        if let Some(profile) = &mut self.profile {
            profile.after_frame(&mut self.ui);
        }
        self.frames += 1;
        if self.profile.as_ref().is_some_and(Profile::finished)
            || self.exit_after_frames.is_some_and(|n| self.frames >= n)
        {
            self.finished = true;
            self.profile = None;
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn finished(&self) -> bool {
        self.finished
    }

    pub(crate) fn commands(&mut self, pending: &mut Vec<WindowCommand>) {
        self.ui.flush();
        loop {
            let commands = self.ui.take_window_commands();
            if commands.is_empty() {
                return;
            }
            for command in commands {
                match command {
                    WindowCommand::Menu(item) => {
                        item.dispatch(&mut self.ui);
                    }
                    command => pending.push(command),
                }
            }
        }
    }
}

#[cfg(target_os = "android")]
impl Driver {
    pub(crate) fn detach(&self) -> Receiver<()> {
        let (reply, detached) = channel();
        self.send(Message::Detach(self.window, reply));
        detached
    }

    pub(crate) fn target(&self, gpu: &Gpu, surface: Surface<'static>) -> Result<Target, AppError> {
        let (pixels, (present_mode, format)) = (self.pixels, self.swapchain);
        let config = swapchain(gpu, &surface, pixels, present_mode, Some(format))?;
        Ok(Target::swapchain(gpu, surface, config))
    }

    pub(crate) fn reattach(&self, target: Target) {
        self.send(Message::Attach(self.window, target));
    }
}

fn swapchain(
    gpu: &Gpu,
    surface: &Surface<'static>,
    (width, height): (u32, u32),
    present_mode: Option<PresentMode>,
    format: Option<TextureFormat>,
) -> Result<SurfaceConfiguration, AppError> {
    let capabilities = surface.get_capabilities(&gpu.adapter);
    let mut config = surface
        .get_default_config(&gpu.adapter, width.max(1), height.max(1))
        .ok_or(AppError::UnsupportedSurface)?;
    let mut formats = capabilities.formats.iter().copied();
    config.format = match format {
        Some(format) if formats.any(|supported| supported == format) => format,
        Some(_) => return Err(AppError::UnsupportedSurface),
        None => (formats.find(|format| !format.is_srgb())).unwrap_or(config.format),
    };
    config.present_mode = PresentMode::AutoVsync;
    if let Some(mode) = present_mode {
        if capabilities.present_modes.contains(&mode)
            || matches!(mode, PresentMode::AutoVsync | PresentMode::AutoNoVsync)
        {
            config.present_mode = mode;
        } else {
            warn(&format!(
                "present mode {mode:?} is not supported here ({:?})",
                capabilities.present_modes
            ));
        }
    }
    Ok(config)
}

#[cfg(not(target_os = "android"))]
impl Driver {
    pub(crate) fn has_presented(&self) -> bool {
        self.frames > 0
    }
}

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
impl Driver {
    pub(crate) fn applied(&self) {
        self.send(Message::Applied(self.window));
    }

    pub(crate) fn hold(&self) {
        if self.unsent {
            self.send(Message::Resizing(self.window));
        }
    }

    pub(crate) fn settled(&self) -> bool {
        !self.unsent && self.shown == self.pixels
    }

    pub(crate) fn superseded(&self, size: (u32, u32)) -> bool {
        self.unsent || size != self.pixels
    }

    pub(crate) fn record_settle(&mut self, waited: Duration, settled: bool) {
        if let Some(profile) = &mut self.profile {
            profile.settled(waited, settled);
        }
    }
}

#[cfg(devtools)]
impl Driver {
    pub(crate) fn settle(&mut self) {
        self.ui.flush();
        self.ui.update();
        self.inspection.uncommitted = true;
    }

    pub(crate) fn flushed(&self) -> bool {
        self.token && !self.inspection.uncommitted
    }

    pub(crate) fn capture(&self, reply: Captured) {
        self.send(Message::Capture(self.window, self.ui.time(), reply));
    }

    pub(crate) fn overlay(&self) -> Option<Overlay> {
        self.inspection.overlay
    }
}
