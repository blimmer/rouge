use super::overlay::around;
use crate::driver::Driver;
use rouge_core::inspect::{InspectError, Journal, Shot, Stage};
use rouge_core::{Ui, Wake};
use rouge_render::headless::Image;
use rouge_render::{Rect, Size};
use std::cell::{Cell, RefCell, RefMut};
use std::ops::DerefMut;
use std::path::PathBuf;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{TryRecvError, channel};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use winit::dpi::LogicalSize;
use winit::window::Window;

const FRAME: Duration = Duration::from_millis(8);
const POLL: Duration = Duration::from_millis(2);
const SETTLE: Duration = Duration::from_millis(250);
const IDLE: Duration = Duration::from_secs(5);
const FLUSH: Duration = Duration::from_millis(500);
const CAPTURE: Duration = Duration::from_secs(3);
const RESIZE: Duration = Duration::from_secs(1);
const MULTI_CLICK: f64 = 0.45;
const FILM_GAP: u32 = 2;

pub(crate) type Notify = Arc<dyn Fn() + Send + Sync>;

struct Sleep {
    until: Instant,
    wake: Rc<Cell<Option<Instant>>>,
}

impl Future for Sleep {
    type Output = ();

    fn poll(self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<()> {
        if Instant::now() >= self.until {
            return Poll::Ready(());
        }
        let sooner = self.wake.get().map_or(self.until, |at| at.min(self.until));
        self.wake.set(Some(sooner));
        Poll::Pending
    }
}

pub(crate) struct LiveStage {
    pub(crate) driver: Rc<RefCell<Driver>>,
    pub(crate) window: Arc<Window>,
    pub(crate) wake: Rc<Cell<Option<Instant>>>,
    pub(crate) notify: Notify,
    pub(crate) shots: PathBuf,
    pub(crate) frames: usize,
}

impl LiveStage {
    fn sleep(&self, time: Duration) -> impl Future<Output = ()> + use<> {
        Sleep {
            until: Instant::now() + time,
            wake: self.wake.clone(),
        }
    }

    pub(crate) fn journal<T>(&self, act: impl FnOnce(&mut Journal, &Ui) -> T) -> Option<T> {
        self.driver.borrow_mut().ui().journaled(act)
    }

    fn refresh(&mut self) {
        let mut driver = self.driver.borrow_mut();
        driver.settle();
        let ring = driver.ui().pointer().map(around);
        if let Some(overlay) = driver.overlay() {
            overlay.mark(Some("agent"), ring);
        }
        self.window.request_redraw();
    }

    pub(crate) async fn quiet(&mut self, budget: Duration) -> bool {
        let deadline = Instant::now() + budget;
        loop {
            self.refresh();
            let wait = {
                let mut driver = self.driver.borrow_mut();
                let ui = driver.ui();
                match ui.activity() {
                    Wake::Idle => return true,
                    Wake::Now => FRAME,
                    Wake::At(at) => Duration::from_secs_f64((at - ui.time()).max(0.0)) + FRAME,
                }
            };
            if Instant::now() + wait > deadline {
                return false;
            }
            self.frames += 1;
            self.sleep(wait).await;
        }
    }

    async fn frame(&mut self, area: Option<Rect>) -> Result<Image, InspectError> {
        let deadline = Instant::now() + FLUSH;
        self.refresh();
        while !self.driver.borrow().settled() && Instant::now() < deadline {
            self.sleep(POLL).await;
        }
        let (reply, captured) = channel();
        let notify = self.notify.clone();
        self.driver.borrow().capture(Box::new(move |image| {
            let _ = reply.send(image);
            notify();
        }));
        let deadline = Instant::now() + CAPTURE;
        let image = loop {
            match captured.try_recv() {
                Ok(image) => break image.ok_or(InspectError::Closed)??,
                Err(TryRecvError::Empty) if Instant::now() < deadline => self.sleep(POLL).await,
                Err(_) => return Err(InspectError::Closed),
            }
        };
        let scale = self.driver.borrow_mut().ui().scale();
        Ok(match area {
            Some(area) => image.crop(area.scale(scale)),
            None => image,
        })
    }

    async fn frames(
        &mut self,
        area: Option<Rect>,
        film: Option<(usize, f64)>,
    ) -> Result<Image, InspectError> {
        let Some((frames, seconds)) = film else {
            return self.frame(area).await;
        };
        let step = seconds / frames.saturating_sub(1).max(1) as f64;
        let mut strip = Vec::with_capacity(frames);
        for frame in 0..frames {
            if frame > 0 {
                self.sleep(Duration::from_secs_f64(step.max(0.0))).await;
            }
            strip.push(self.frame(area).await?);
        }
        Ok(Image::strip(&strip, FILM_GAP))
    }

    fn hide(&self, hidden: bool) {
        if let Some(overlay) = self.driver.borrow().overlay() {
            overlay.hide(hidden);
        }
    }
}

impl Stage for LiveStage {
    fn ui(&mut self) -> impl DerefMut<Target = Ui> {
        RefMut::map(self.driver.borrow_mut(), Driver::ui)
    }

    async fn advance(&mut self, seconds: f64) {
        if seconds > 0.0 {
            self.sleep(Duration::from_secs_f64(seconds)).await;
        }
        self.refresh();
    }

    async fn rest(&mut self) {
        let since = self.driver.borrow_mut().ui().since_press();
        if let Some(since) = since.filter(|since| (0.0..MULTI_CLICK).contains(since)) {
            self.sleep(Duration::from_secs_f64(MULTI_CLICK - since))
                .await;
        }
        self.refresh();
    }

    async fn run(&mut self, seconds: f64) {
        self.advance(seconds.max(0.0)).await;
    }

    async fn idle(&mut self, strict: bool) -> Result<(), InspectError> {
        self.frames = 0;
        if self.quiet(if strict { IDLE } else { SETTLE }).await || !strict {
            return Ok(());
        }
        Err(InspectError::NeverIdle {
            frames: self.frames,
            busy: self.driver.borrow_mut().ui().busy(),
        })
    }

    async fn resize(&mut self, size: Size) -> Result<(), InspectError> {
        let _ = (self.window).request_inner_size(LogicalSize::new(size.width, size.height));
        let deadline = Instant::now() + RESIZE;
        loop {
            let now = self.driver.borrow_mut().ui().size();
            let near = |a: f32, b: f32| (a - b).abs() <= 1.0;
            if near(now.width, size.width) && near(now.height, size.height) {
                self.refresh();
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(InspectError::Unsupported(format!(
                    "the window stayed {}x{}; the window manager did not allow {}x{}",
                    now.width, now.height, size.width, size.height
                )));
            }
            self.sleep(FRAME).await;
        }
    }

    async fn image(
        &mut self,
        name: &str,
        area: Option<Rect>,
        film: Option<(usize, f64)>,
    ) -> Result<String, InspectError> {
        self.hide(true);
        let image = self.frames(area, film).await;
        self.hide(false);
        self.refresh();
        let shot = Shot::keep(Some(&self.shots), name, &image?)?;
        let kept = (shot.name.clone(), shot.digest);
        self.journal(|journal, _| journal.last_mut().map(|turn| turn.entry.shots.push(kept)));
        Ok(shot.to_string())
    }
}
