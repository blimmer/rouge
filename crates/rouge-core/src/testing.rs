use crate::access::{Action, ActionData, ActionRequest, NodeId, Role, Toggled, TreeId};
use crate::animation::{Ease, Tween};
use crate::compositor::{
    CompositorActor, CompositorEvent, Credit, Message, Pacing, WindowConfig, WindowId,
};
use crate::container::InputKind;
use crate::event::{FileDropPhase, KeyConvention, PointerButton, TouchPhase};
use crate::explain::Explanation;
use crate::inspect::{
    Actor, DRAG_STEPS, Gesture, Journal, Missing, Stage, Step, Target as On, drag_pointer,
    immediate, locate, perform, press_chords, settle_pointer, steps,
};
use crate::outline::OutlineNode;
use crate::text::{Font, TextSystem};
use crate::theme::{Palette, Theme};
use crate::ui::{Ui, Wake};
use crate::view::View;
use crate::window::{Appearance, Menu, WindowCommand};
use accesskit_consumer::{NodeRef, Tree as AccessTree, TreeChangeHandler, common_filter};
use rouge_reactive::take_stale_reads;
use rouge_render::headless::{Image, ImageDiff, headless_gpu};
use rouge_render::{
    Color, Command, Point, Rect, RenderMemory, RenderStats, Size, Surfaces, Target, TextureFormat,
    Warmup,
};
use rouge_theme::UiPalette;
use std::error::Error;
use std::future::ready;
use std::iter::from_fn;
use std::mem::take;
use std::ops::{Deref, DerefMut};
use std::panic::Location;
use std::path::PathBuf;
use std::thread::sleep;
use std::time::Duration;

mod room;
mod transcript;
mod work;

pub use crate::inspect::{InspectError as TestError, Shot};

pub use room::{Member, Room, RoomBuilder};
pub use rouge_inspect::Entry;
pub use rouge_reactive::testing::{TestResult, counter, recorder};
pub use rouge_render::headless::assert_near;
pub use transcript::Transcript;
pub use work::{Work, WorkError};

pub const LINEAR: Tween = Tween::new(1.0).ease(Ease::Linear);

pub const RED: [u8; 4] = [255, 0, 0, 255];
pub const GREEN: [u8; 4] = [0, 255, 0, 255];
pub const BLUE: [u8; 4] = [0, 0, 255, 255];
pub const WHITE: [u8; 4] = [255, 255, 255, 255];
pub const BLACK: [u8; 4] = [0, 0, 0, 255];
pub const CLEAR: [u8; 4] = [0, 0, 0, 0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Coast {
    pub frames: usize,
    pub quiet: usize,
}

const STEP: f64 = 0.05;
const CLICK_PAUSE: f64 = 1.0;
const WINDOW: WindowId = WindowId(0);
const FILM_GAP: u32 = 2;
const ELEMENTS_SHOWN: usize = 6;
const MAX_SCROLLS: usize = 100;
const MAX_IDLE_FRAMES: usize = 2000;

pub struct TestUiBuilder {
    setup: Vec<Box<dyn FnOnce()>>,
    menus: Vec<Menu>,
    palette: Option<Palette>,
    fonts: Vec<Font>,
    system_fonts: bool,
    size: Size,
    scale: f32,
    clear: Color,
    interval: f64,
    input: InputKind,
    convention: KeyConvention,
    appearance: Appearance,
    warmup: Warmup,
}

impl Default for TestUiBuilder {
    fn default() -> Self {
        TestUiBuilder {
            setup: Vec::new(),
            menus: Vec::new(),
            palette: None,
            fonts: Vec::new(),
            system_fonts: true,
            size: Size::new(200.0, 100.0),
            scale: 1.0,
            clear: Color::TRANSPARENT,
            interval: STEP,
            input: InputKind::default(),
            convention: KeyConvention::default(),
            appearance: Appearance::Light,
            warmup: Warmup::default(),
        }
    }
}

impl TestUiBuilder {
    pub fn setup(mut self, setup: impl FnOnce() + 'static) -> Self {
        self.setup.push(Box::new(setup));
        self
    }

    pub fn size(mut self, width: f32, height: f32) -> Self {
        self.size = Size::new(width, height);
        self
    }

    pub fn scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    pub fn clear(mut self, clear: Color) -> Self {
        self.clear = clear;
        self
    }

    pub fn refresh_rate(mut self, hertz: f64) -> Self {
        self.interval = 1.0 / hertz;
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

    pub fn input(mut self, input: InputKind) -> Self {
        self.input = input;
        self
    }

    pub fn convention(mut self, convention: KeyConvention) -> Self {
        self.convention = convention;
        self
    }

    pub fn appearance(mut self, appearance: Appearance) -> Self {
        self.appearance = appearance;
        self
    }

    pub fn menus(mut self, menus: Vec<Menu>) -> Self {
        self.menus = menus;
        self
    }

    pub fn palette<T: Into<Color>>(mut self, palette: UiPalette<T>) -> Self {
        self.palette = Some(palette.map(Into::into));
        self
    }

    pub fn warm(mut self, warmup: Warmup) -> Self {
        self.warmup = warmup;
        self
    }

    pub fn build<T: View>(self, root: impl FnOnce() -> T) -> TestUi {
        self.build_with(|| (root(), ())).0
    }

    pub fn build_with<T: View, U>(self, root: impl FnOnce() -> (T, U)) -> (TestUi, U) {
        let mut extra = None;
        let (palette, input) = (self.palette, self.input);
        let mut text = TextSystem::with_system_fonts(self.system_fonts);
        for font in self.fonts {
            text.add_font(font);
        }
        let mut ui = Ui::with_input(
            self.size,
            input,
            self.convention,
            self.appearance,
            text,
            || {
                if let Some(palette) = palette {
                    Theme::current().set(palette);
                }
                for setup in self.setup {
                    setup();
                }
                let (view, value) = root();
                extra = Some(value);
                view
            },
        );
        ui.pin_clock(0.0);
        ui.set_device_scale(self.scale);
        ui.bind_menus(&self.menus);
        let mut ui = TestUi {
            ui,
            clear: self.clear,
            interval: self.interval,
            warmup: self.warmup,
            actor: None,
            credit: Credit::default(),
            clock: 0.0,
            commands: Vec::new(),
            access: None,
            shots: None,
        };
        ui.advance(0.0);
        (ui, extra.expect("the root view was built"))
    }
}

pub struct TestUi {
    ui: Ui,
    clear: Color,
    interval: f64,
    warmup: Warmup,
    actor: Option<CompositorActor>,
    credit: Credit,
    clock: f64,
    commands: Vec<WindowCommand>,
    access: Option<AccessTree>,
    shots: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AccessNode {
    pub role: Role,
    pub name: String,
    pub value: Option<String>,
    pub description: Option<String>,
    pub placeholder: Option<String>,
    pub bounds: Rect,
    pub focused: bool,
    pub disabled: bool,
    pub toggled: Option<Toggled>,
    pub selected: Option<bool>,
    pub expanded: Option<bool>,
    pub numeric_value: Option<f64>,
    pub actions: Vec<Action>,
    id: NodeId,
}

impl TestUi {
    pub fn new<T: View>(root: impl FnOnce() -> T) -> TestUi {
        TestUiBuilder::default().build(root)
    }

    pub fn canvas<T: View>(root: impl FnOnce() -> T) -> TestUi {
        TestUiBuilder::default().clear(Color::WHITE).build(root)
    }

    fn actor(&mut self) -> Result<&mut CompositorActor, TestError> {
        if self.actor.is_none() {
            let config = WindowConfig {
                interval: Duration::from_secs_f64(self.interval),
                visible: true,
                pacing: Pacing::Compositor,
            };
            let (width, height) = self.ui.pixel_size();
            let gpu = headless_gpu()?.with_warmup(take(&mut self.warmup));
            let target = Target::offscreen(&gpu, width, height);
            let mut actor = CompositorActor::new(gpu.clone(), Surfaces::new(&gpu));
            actor.handle(Message::Open(WINDOW, target, config));
            actor.finish_warmup();
            self.actor = Some(actor);
        }
        self.actor.as_mut().ok_or(TestError::Closed)
    }

    pub fn set_size(&mut self, size: Size) {
        self.log(|| Step::Size(size).to_string());
        self.ui.set_size(size);
    }

    pub fn surfaces(&mut self) -> Result<&mut Surfaces, TestError> {
        Ok(self.actor()?.surfaces())
    }

    fn sync(&mut self) -> Result<(), TestError> {
        let mut commit = self.credit.send(self.ui.commit());
        commit.clear = Some(self.clear);
        self.actor()?.handle(Message::Commit(WINDOW, commit));
        Ok(())
    }

    fn present(&mut self, at: f64) -> Result<&mut CompositorActor, TestError> {
        self.actor()?.draw(WINDOW, at);
        let actor = self.actor.as_mut().ok_or(TestError::Closed)?;
        receive(actor, &mut self.ui, &mut self.credit);
        Ok(actor)
    }

    pub fn draw(&mut self) -> Result<RenderStats, TestError> {
        self.sync()?;
        Ok(self.present(self.clock)?.stats())
    }

    pub fn composite(&mut self, seconds: f64) -> Result<Image, TestError> {
        let actor = self.present(self.clock + seconds)?;
        Ok(actor.image(WINDOW).ok_or(TestError::Closed)??)
    }

    pub fn compositor_frames(&mut self, seconds: f64) -> Result<usize, TestError> {
        let end = self.clock + seconds;
        let mut now = self.clock;
        let mut frames = 0;
        while let Some(at) = self.actor()?.next_wake(now)
            && at < end
        {
            now = at.max(now);
            let drew = self.actor()?.frame(now);
            let actor = self.actor.as_mut().ok_or(TestError::Closed)?;
            receive(actor, &mut self.ui, &mut self.credit);
            frames += usize::from(drew);
        }
        Ok(frames)
    }

    pub fn memory(&mut self) -> Result<RenderMemory, TestError> {
        Ok(self.actor()?.memory(WINDOW).unwrap_or_default())
    }

    pub fn trim_memory(&mut self) -> Result<(), TestError> {
        self.actor()?.handle(Message::Trim(WINDOW));
        Ok(())
    }

    pub fn reconnect_gpu(&mut self) -> Result<(), TestError> {
        let (width, height) = self.ui.pixel_size();
        let gpu = headless_gpu()?;
        let actor = self.actor()?;
        let target = Target::offscreen_with_format(&gpu, width, height, TextureFormat::Bgra8Unorm);
        actor.handle(Message::Reconnect(gpu));
        actor.handle(Message::Attach(WINDOW, target));
        actor.finish_warmup();
        self.ui.repaint_all();
        self.ui.update_at(self.clock);
        Ok(())
    }

    pub fn wait(&self) -> Result<(), TestError> {
        if let Some(actor) = &self.actor {
            actor.gpu().wait()?;
        }
        Ok(())
    }

    pub fn commands(&mut self) -> Result<Vec<Command>, TestError> {
        self.sync()?;
        let clock = self.clock;
        Ok(self.actor()?.commands(WINDOW, clock).unwrap_or_default())
    }

    pub fn render(&mut self) -> Result<Image, TestError> {
        self.sync()?;
        self.composite(0.0)
    }

    pub fn pixel(&mut self, x: u32, y: u32) -> Result<[u8; 4], TestError> {
        Ok(self.render()?.pixel(x, y))
    }

    pub fn first_x(&mut self, color: [u8; 4], y: u32) -> Result<u32, TestError> {
        let image = self.render()?;
        let found = (0..image.width).find(|x| image.pixel(*x, y) == color);
        Ok(found.unwrap_or(image.width))
    }

    pub fn bounds(&mut self, x: f32, y: f32) -> Result<Rect, TestError> {
        self.ui
            .bounds_at(Point::new(x, y))
            .ok_or(TestError::NoElement { x, y })
    }

    pub fn passes(&mut self) -> (u64, u64) {
        let stats = self.ui.stats();
        (stats.layouts, stats.paints)
    }

    pub fn advance(&mut self, seconds: f64) -> bool {
        self.advance_to(self.clock + seconds)
    }

    fn advance_to(&mut self, at: f64) -> bool {
        self.ui.flush();
        self.clock = at;
        let changed = self.ui.update_at(self.clock);
        loop {
            let commands = self.ui.take_window_commands();
            if commands.is_empty() {
                return changed;
            }
            for command in commands {
                match command {
                    WindowCommand::Menu(item) => {
                        item.dispatch(&mut self.ui);
                    }
                    WindowCommand::Focus => self.ui.set_focused(true),
                    command => self.commands.push(command),
                }
            }
            self.ui.update_at(self.clock);
        }
    }

    pub fn take_window_commands(&mut self) -> Vec<WindowCommand> {
        let mut commands = take(&mut self.commands);
        commands.extend(self.ui.take_window_commands());
        commands
    }

    pub fn run(&mut self, seconds: f64) {
        self.advance(0.0);
        self.advance_frames((seconds / STEP).round() as usize);
    }

    pub fn advance_frames(&mut self, frames: usize) {
        for _ in 0..frames {
            self.advance(STEP);
        }
    }

    pub fn wait_for_idle(&mut self) -> Result<(), TestError> {
        self.advance(0.0);
        for _ in 0..MAX_IDLE_FRAMES {
            let at = match self.ui.activity() {
                Wake::Idle => return Ok(()),
                Wake::At(at) if at > self.clock => at,
                Wake::At(_) | Wake::Now => self.clock + STEP,
            };
            self.advance_to(at);
        }
        Err(TestError::NeverIdle {
            frames: MAX_IDLE_FRAMES,
            busy: self.ui.busy(),
        })
    }

    pub fn wait_until(&mut self, mut done: impl FnMut(&mut TestUi) -> bool) -> bool {
        for _ in 0..400 {
            self.advance(STEP);
            if done(self) {
                return true;
            }
            sleep(Duration::from_millis(2));
        }
        false
    }

    pub fn rect_of(&mut self, name: &str) -> Result<Rect, TestError> {
        self.advance(0.0);
        locate(&self.ui, name, 0)
    }

    pub fn visible_rect_of(&mut self, name: &str) -> Result<Rect, TestError> {
        self.advance(0.0);
        self.ui
            .tree
            .visible_bounds_of(name)
            .ok_or_else(|| self.missing(name))
    }

    pub fn center_of(&mut self, name: &str) -> Result<Point, TestError> {
        Ok(self.rect_of(name)?.center())
    }

    pub fn click_on(&mut self, name: &str) -> Result<(), TestError> {
        self.click_nth(name, 0)
    }

    pub fn click_nth(&mut self, name: &str, index: usize) -> Result<(), TestError> {
        self.point(Gesture::Click, On::Id(name.to_owned(), index))
    }

    pub fn click_text(&mut self, needle: &str) -> Result<(), TestError> {
        self.point(Gesture::Click, On::Text(needle.to_owned()))
    }

    pub fn double_click_on(&mut self, name: &str) -> Result<(), TestError> {
        self.point(Gesture::DoubleClick, On::Id(name.to_owned(), 0))
    }

    pub fn right_click_on(&mut self, name: &str) -> Result<(), TestError> {
        self.point(Gesture::RightClick, On::Id(name.to_owned(), 0))
    }

    pub fn click_at(&mut self, x: f32, y: f32) {
        let _ = self.point(Gesture::Click, On::Point(Point::new(x, y)));
    }

    pub fn click(&mut self, position: Point) {
        self.ui.pointer_moved(position);
        self.ui.pointer_down(PointerButton::Primary);
        self.ui.pointer_up(PointerButton::Primary);
    }

    pub fn hover_on(&mut self, name: &str) -> Result<(), TestError> {
        self.point(Gesture::Hover, On::Id(name.to_owned(), 0))
    }

    pub fn click_times(&mut self, position: Point, count: u32) {
        self.advance(CLICK_PAUSE);
        immediate(settle_pointer(self, position));
        for _ in 0..count {
            self.ui.pointer_down(PointerButton::Primary);
            self.ui.pointer_up(PointerButton::Primary);
        }
        self.advance(0.0);
    }

    pub fn drag(&mut self, from: Point, to: Point) {
        self.advance(CLICK_PAUSE);
        immediate(drag_pointer(self, from, to));
    }

    pub fn drag_on(&mut self, name: &str, to: Point) -> Result<(), TestError> {
        let target = On::Id(name.to_owned(), 0);
        self.step(&Step::Drag { target, to }).map(drop)
    }

    pub fn swipe(&mut self, from: Point, to: Point) {
        self.swipe_over(from, to, 0.0);
    }

    pub fn flick(&mut self, delta: Point, over: f64) {
        let lead = Point::new(
            if delta.x == 0.0 {
                0.0
            } else {
                10.0_f32.copysign(delta.x)
            },
            if delta.y == 0.0 {
                0.0
            } else {
                10.0_f32.copysign(delta.y)
            },
        );
        self.ui.scroll_drag(lead);
        self.advance(over);
        self.ui.scroll_drag(delta);
        self.ui.scroll_release();
        self.advance(0.0);
    }

    pub fn coast(&mut self, max_frames: usize) -> Result<Coast, Box<dyn Error>> {
        self.coast_with(max_frames, |_, _, _| Ok(()))
    }

    pub fn coast_with(
        &mut self,
        max_frames: usize,
        mut step: impl FnMut(&mut Self, Wake, bool) -> TestResult,
    ) -> Result<Coast, Box<dyn Error>> {
        let (mut frames, mut quiet) = (0, 0);
        while self.is_animating() && frames < max_frames {
            let wake = self.next_frame();
            if wake == Wake::Now {
                return Err(format!("woke every frame: {:?}", self.busy()).into());
            }
            let before = self.ui.stats();
            self.advance(1.0 / 60.0);
            frames += 1;
            let slept = wake == Wake::Idle || matches!(wake, Wake::At(at) if at > self.time());
            if slept {
                let work = Work {
                    frame: self.ui.stats() - before,
                    ..Work::default()
                };
                work.at_most(&[("layouts", 0), ("paints", 0), ("reactive.effects_run", 0)])?;
                quiet += 1;
            }
            step(self, wake, slept)?;
        }
        Ok(Coast { frames, quiet })
    }

    pub fn swipe_over(&mut self, from: Point, to: Point, seconds: f64) {
        self.ui.touch(TouchPhase::Start, from);
        self.advance(0.0);
        let pause = seconds / f64::from(DRAG_STEPS);
        for point in steps(from, to) {
            self.advance(pause);
            self.ui.touch(TouchPhase::Move, point);
        }
        self.ui.touch(TouchPhase::End, to);
        self.advance(0.0);
    }

    pub fn tap_on(&mut self, name: &str) -> Result<(), TestError> {
        self.point(Gesture::Tap, On::Id(name.to_owned(), 0))
    }

    pub fn tap(&mut self, point: Point) {
        self.ui.touch(TouchPhase::Start, point);
        self.ui.touch(TouchPhase::End, point);
        self.advance(0.0);
    }

    pub fn scroll_on(&mut self, name: &str, delta: Point) -> Result<(), TestError> {
        self.step(&scroll(name, delta)).map(drop)
    }

    pub fn scroll_into_view(&mut self, scroller: &str, name: &str) -> Result<(), TestError> {
        for _ in 0..MAX_SCROLLS {
            self.advance(0.0);
            let view = locate(&self.ui, scroller, 0)?;
            let target = locate(&self.ui, name, 0)?;
            let delta = if target.max().y > view.max().y {
                view.max().y - target.max().y
            } else if target.origin.y < view.origin.y {
                view.origin.y - target.origin.y
            } else {
                return Ok(());
            };
            immediate(perform(self, &scroll(scroller, Point::new(0.0, delta))))?;
        }
        Err(TestError::NotScrolledIntoView(name.to_owned()))
    }

    pub fn drop_files_on(&mut self, name: &str, paths: Vec<PathBuf>) -> Result<(), TestError> {
        self.wait_for_idle()?;
        let point = self.center_of(name)?;
        self.ui.pointer_moved(point);
        self.ui.file_drop(FileDropPhase::Hover, paths.clone());
        self.ui.file_drop(FileDropPhase::Drop, paths);
        self.advance(0.0);
        Ok(())
    }

    #[track_caller]
    pub fn press(&mut self, chords: &str) -> bool {
        self.log(|| format!("press {chords}"));
        immediate(press_chords(self, chords))
    }

    pub fn type_text(&mut self, text: &str) {
        let _ = self.step(&Step::Type(text.to_owned()));
    }

    fn point(&mut self, gesture: Gesture, target: On) -> Result<(), TestError> {
        self.step(&Step::Pointer(gesture, target)).map(drop)
    }

    fn step(&mut self, step: &Step) -> Result<String, TestError> {
        self.log(|| step.to_string());
        let done = immediate(perform(self, step));
        self.noted(done)
    }

    fn missing(&self, name: &str) -> TestError {
        TestError::NoTestId(Missing::new(name, &self.ui.tree.test_ids()))
    }

    pub fn explain<T>(&mut self, act: impl FnOnce(&mut TestUi) -> T) -> (T, Explanation) {
        self.advance(0.0);
        self.ui.start_explaining();
        let value = act(self);
        self.advance(0.0);
        (value, self.ui.take_explanation())
    }

    pub fn stale_reads(&mut self) -> Vec<&'static Location<'static>> {
        take_stale_reads()
    }

    pub fn measure<T>(
        &mut self,
        act: impl FnOnce(&mut TestUi) -> T,
    ) -> Result<(T, Work), TestError> {
        self.advance(0.0);
        self.draw()?;
        let before = self.ui.stats();
        let value = act(self);
        self.advance(0.0);
        let frame = self.ui.stats() - before;
        let render = self.draw()?;
        let memory = self.memory()?;
        Ok((
            value,
            Work {
                frame,
                render,
                memory,
            },
        ))
    }

    pub fn render_of(&mut self, name: &str) -> Result<Image, TestError> {
        let area = self.rect_of(name)?;
        self.render_area(Some(area))
    }

    fn render_area(&mut self, area: Option<Rect>) -> Result<Image, TestError> {
        self.advance(0.0);
        let image = self.render()?;
        let scale = self.ui.scale();
        Ok(match area {
            Some(area) => image.crop(area.scale(scale)),
            None => image,
        })
    }

    pub fn shots_into(&mut self, dir: impl Into<PathBuf>) {
        self.shots = Some(dir.into());
    }

    pub fn shot(&mut self, name: &str) -> Result<Shot, TestError> {
        let image = self.render_area(None)?;
        self.keep(name, &image)
    }

    pub fn shot_of(&mut self, name: &str, of: &str) -> Result<Shot, TestError> {
        let image = self.render_of(of)?;
        self.keep(name, &image)
    }

    pub fn film(&mut self, frames: usize, seconds: f64) -> Result<Image, TestError> {
        self.film_area(None, frames, seconds)
    }

    pub fn film_of(&mut self, of: &str, frames: usize, seconds: f64) -> Result<Image, TestError> {
        let area = self.rect_of(of)?;
        self.film_area(Some(area), frames, seconds)
    }

    fn film_area(
        &mut self,
        area: Option<Rect>,
        frames: usize,
        seconds: f64,
    ) -> Result<Image, TestError> {
        let step = seconds / frames.saturating_sub(1).max(1) as f64;
        let mut strip = Vec::with_capacity(frames);
        for frame in 0..frames {
            if frame > 0 {
                self.advance(step);
            }
            strip.push(self.render_area(area)?);
        }
        Ok(Image::strip(&strip, FILM_GAP))
    }

    fn keep(&mut self, name: &str, image: &Image) -> Result<Shot, TestError> {
        let shot = Shot::keep(self.shots.as_deref(), name, image)?;
        if let Some(entry) = self.entry() {
            entry.shots.push((shot.name.clone(), shot.digest));
        }
        Ok(shot)
    }

    pub fn adapter(&mut self) -> Result<String, TestError> {
        let info = self.actor()?.gpu().adapter.get_info();
        Ok(format!("{} ({:?})", info.name, info.backend))
    }

    pub fn elements_in(&mut self, diff: &ImageDiff) -> Vec<String> {
        self.advance(0.0);
        let scale = self.ui.scale().recip();
        let regions: Vec<Rect> = diff.regions.iter().map(|at| at.scale(scale)).collect();
        let over = |bounds: &Rect| regions.iter().any(|at| !at.intersect(bounds).is_empty());
        let outline = self.ui.outline();
        let shown = |node: &&OutlineNode| node.visible && node.depth > 0 && over(&node.bounds);
        let touched: Vec<_> = outline.nodes.iter().filter(shown).collect();
        let deepest = touched.iter().enumerate().filter(|(index, node)| {
            let next = touched.get(index + 1);
            next.is_none_or(|next| next.depth <= node.depth)
        });
        let heads = deepest.map(|(_, node)| node.head());
        heads.take(ELEMENTS_SHOWN).collect()
    }

    pub fn record(&mut self) {
        self.ui.record(Journal::default());
    }

    pub fn transcript(&mut self) -> Transcript {
        self.close_entry();
        self.advance(0.0);
        let size = self.ui.pixel_size();
        let mut environment = vec![
            ("rouge", env!("CARGO_PKG_VERSION").to_owned()),
            ("window", format!("{}x{}", size.0, size.1)),
            ("scale", self.ui.scale().to_string()),
        ];
        if self.actor.is_some()
            && let Ok(adapter) = self.adapter()
        {
            environment.push(("adapter", adapter));
        }
        Transcript {
            environment,
            entries: self.ui.journal().map_or_default(|journal| {
                let entries = journal.turns().map(|turn| turn.entry.clone());
                entries.collect()
            }),
            outline: format!("{:#}", self.ui.outline()),
            skipped: 0,
        }
    }

    pub fn play(&mut self, line: &str) -> Result<String, TestError> {
        let line = line.trim();
        self.log(|| line.to_owned());
        let step = line.parse::<Step>().map_err(TestError::from);
        let reply = step.and_then(|step| Ok((immediate(perform(self, &step))?, step.is_stable())));
        if let (Some(entry), Ok((text, stable))) = (self.entry(), &reply) {
            entry.output.clone_from(text);
            entry.stable = *stable;
        }
        self.noted(reply).map(|(text, _)| text)
    }

    pub fn run_script(&mut self, script: &str) -> Transcript {
        if self.ui.journal().is_none() {
            self.record();
        }
        let mut lines = script
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'));
        let failed = lines.by_ref().any(|line| self.play(line).is_err());
        let skipped = if failed { lines.count() } else { 0 };
        Transcript {
            skipped,
            ..self.transcript()
        }
    }

    fn entry(&mut self) -> Option<&mut Entry> {
        Some(&mut self.ui.journal_mut()?.last_mut()?.entry)
    }

    fn log(&mut self, step: impl FnOnce() -> String) {
        if self.ui.journal().is_none() {
            return;
        }
        self.close_entry();
        self.advance(0.0);
        self.ui
            .journaled(|journal, ui| journal.open(ui, Actor::Agent, step()));
    }

    fn close_entry(&mut self) {
        if !self.ui.journal().is_some_and(Journal::is_open) {
            return;
        }
        self.advance(0.0);
        self.ui.journaled(Journal::close);
    }

    fn noted<T>(&mut self, result: Result<T, TestError>) -> Result<T, TestError> {
        if let (Some(entry), Err(error)) = (self.entry(), &result) {
            entry.error = Some(error.to_string());
        }
        result
    }

    pub fn access_nodes(&mut self) -> Vec<AccessNode> {
        self.access_snapshots().collect()
    }

    fn access_snapshots(&mut self) -> impl Iterator<Item = AccessNode> + '_ {
        self.advance(0.0);
        let scale = self.ui.scale();
        let root = self.access_tree().state().root();
        let mut pending: Vec<_> = root.filtered_children(common_filter).rev().collect();
        from_fn(move || {
            let node = pending.pop()?;
            pending.extend(node.filtered_children(common_filter).rev());
            Some(access_node(&node, scale))
        })
    }

    pub fn access_node(&mut self, role: Role, name: &str) -> Result<AccessNode, TestError> {
        let found = self
            .access_snapshots()
            .find(|node| node.role == role && node.name == name);
        found.ok_or_else(|| {
            let known: Vec<String> = self
                .access_snapshots()
                .filter(|node| node.role == role)
                .map(|node| node.name)
                .collect();
            TestError::NoAccessNode {
                role,
                name: Missing::new(name, &known),
            }
        })
    }

    pub fn perform(&mut self, role: Role, name: &str, action: Action) -> Result<bool, TestError> {
        self.request(role, name, action, None)
    }

    pub fn perform_with(
        &mut self,
        role: Role,
        name: &str,
        action: Action,
        data: ActionData,
    ) -> Result<bool, TestError> {
        self.request(role, name, action, Some(data))
    }

    fn request(
        &mut self,
        role: Role,
        name: &str,
        action: Action,
        data: Option<ActionData>,
    ) -> Result<bool, TestError> {
        let node = self.access_node(role, name)?;
        let handled = self.ui.accessibility_action(ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node: node.id,
            data,
        });
        self.advance(0.0);
        Ok(handled)
    }

    pub fn stop_accessibility(&mut self) {
        self.access = None;
        self.ui.stop_accessibility();
    }

    pub fn access_tree(&mut self) -> &AccessTree {
        let ui = &mut self.ui;
        match &mut self.access {
            Some(tree) => {
                if let Some(update) = ui.accessibility_update() {
                    tree.update_and_process_changes(update, &mut Unobserved);
                }
                tree
            }
            access => access.insert(AccessTree::new(ui.accessibility_tree(), true)),
        }
    }
}

impl Stage for TestUi {
    fn ui(&mut self) -> impl DerefMut<Target = Ui> {
        &mut self.ui
    }

    async fn advance(&mut self, seconds: f64) {
        TestUi::advance(self, seconds);
    }

    async fn rest(&mut self) {
        TestUi::advance(self, CLICK_PAUSE);
    }

    async fn run(&mut self, seconds: f64) {
        TestUi::run(self, seconds);
    }

    fn idle(&mut self, _strict: bool) -> impl Future<Output = Result<(), TestError>> {
        ready(self.wait_for_idle())
    }

    fn resize(&mut self, size: Size) -> impl Future<Output = Result<(), TestError>> {
        self.ui.set_size(size);
        TestUi::advance(self, 0.0);
        ready(Ok(()))
    }

    fn image(
        &mut self,
        name: &str,
        area: Option<Rect>,
        film: Option<(usize, f64)>,
    ) -> impl Future<Output = Result<String, TestError>> {
        let image = match film {
            Some((frames, seconds)) => self.film_area(area, frames, seconds),
            None => self.render_area(area),
        };
        let kept = image.and_then(|image| self.keep(name, &image));
        ready(kept.map(|shot| shot.to_string()))
    }
}

fn scroll(name: &str, delta: Point) -> Step {
    let target = On::Id(name.to_owned(), 0);
    Step::Scroll { target, delta }
}

impl Deref for TestUi {
    type Target = Ui;

    fn deref(&self) -> &Ui {
        &self.ui
    }
}

impl DerefMut for TestUi {
    fn deref_mut(&mut self) -> &mut Ui {
        &mut self.ui
    }
}

const ACTIONS: [Action; 8] = [
    Action::Click,
    Action::Focus,
    Action::Increment,
    Action::Decrement,
    Action::SetValue,
    Action::SetTextSelection,
    Action::ReplaceSelectedText,
    Action::ScrollIntoView,
];

struct Unobserved;

impl TreeChangeHandler for Unobserved {
    fn node_added(&mut self, _node: &NodeRef<'_>) {}

    fn node_updated(&mut self, _old: &NodeRef<'_>, _new: &NodeRef<'_>) {}

    fn focus_moved(&mut self, _old: Option<&NodeRef<'_>>, _new: Option<&NodeRef<'_>>) {}

    fn node_removed(&mut self, _node: &NodeRef<'_>) {}
}

fn access_node(node: &NodeRef<'_>, scale: f32) -> AccessNode {
    let (id, _) = node.locate();
    let bounds = node.bounding_box().map_or(Rect::ZERO, |bounds| {
        Rect::new(
            bounds.x0 as f32 / scale,
            bounds.y0 as f32 / scale,
            (bounds.x1 - bounds.x0) as f32 / scale,
            (bounds.y1 - bounds.y0) as f32 / scale,
        )
    });
    let data = node.data();
    AccessNode {
        role: node.role(),
        name: node.label().unwrap_or_default(),
        value: node.value(),
        description: node.description(),
        placeholder: data.placeholder().map(str::to_owned),
        bounds,
        focused: node.is_focused(),
        disabled: node.is_disabled(),
        toggled: node.toggled(),
        selected: node.is_selected(),
        expanded: data.is_expanded(),
        numeric_value: node.numeric_value(),
        actions: ACTIONS
            .into_iter()
            .filter(|action| data.supports_action(*action))
            .collect(),
        id,
    }
}

fn receive(actor: &mut CompositorActor, ui: &mut Ui, credit: &mut Credit) {
    for (_, event) in actor.events() {
        if let CompositorEvent::Presented(frame) = &event {
            credit.acknowledge(frame);
        }
        ui.handle(event);
    }
}
