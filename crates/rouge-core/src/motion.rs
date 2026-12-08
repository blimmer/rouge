use crate::animation::{Decay, Timing};
use crate::compositor::{LayerModel, MotionId};
use crate::handle::{Demand, Handle, Optimistic};
use crate::prop::PropFrom;
use crate::view::{Patch, Queue};
use rouge_reactive::{expect_context, on_cleanup};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::{Rc, Weak};
use std::task::{Context, Poll, Waker};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
#[cfg(target_arch = "wasm32")]
use web_time::Instant;

#[derive(Clone, Copy)]
pub(crate) struct Clock {
    pub(crate) epoch: Instant,
    pub(crate) pinned: Option<f64>,
}

impl Clock {
    pub(crate) fn new(epoch: Instant) -> Self {
        Clock {
            epoch,
            pinned: None,
        }
    }

    pub(crate) fn now(self) -> f64 {
        self.pinned
            .unwrap_or_else(|| self.epoch.elapsed().as_secs_f64())
    }
}

#[derive(Clone)]
pub(crate) struct UiContext {
    pub(crate) queue: Queue,
    pub(crate) layers: Weak<RefCell<LayerModel>>,
    pub(crate) clock: Rc<Cell<Clock>>,
}

impl UiContext {
    pub(crate) fn new(
        queue: Queue,
        layers: Weak<RefCell<LayerModel>>,
        clock: Rc<Cell<Clock>>,
    ) -> Self {
        UiContext {
            queue,
            layers,
            clock,
        }
    }
}

pub(crate) enum MotionOp {
    Create(Motion),
    Set(u64, f32),
    Animate {
        target: f32,
        velocity: Option<f32>,
        timing: Timing,
        done: Completion,
    },
    Decay {
        velocity: f32,
        decay: Decay,
        done: Completion,
    },
    Stop,
    Remove,
}

#[derive(Default)]
struct Shared {
    value: Demand<f32>,
    pending: Optimistic<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Motion {
    shared: Handle<Shared>,
}

#[track_caller]
pub fn motion(initial: f32) -> Motion {
    let context = expect_context::<UiContext>();
    let queue = context.queue.clone();
    let handle = Motion {
        shared: Handle::new(Some(context), Shared::default()),
    };
    handle.shared.with(|shared| shared.pending.hold(initial));
    let id = handle.id();
    queue.push(Patch::Motion(id, MotionOp::Create(handle)));
    on_cleanup(move || queue.push(Patch::Motion(id, MotionOp::Remove)));
    handle
}

impl Motion {
    pub(crate) fn id(&self) -> MotionId {
        MotionId(self.shared.id())
    }

    pub(crate) fn initial(&self) -> f32 {
        let held = self.shared.with(|shared| shared.pending.take());
        held.flatten().unwrap_or_default()
    }

    fn command(&self, op: MotionOp) {
        self.shared.push(Patch::Motion(self.id(), op));
    }

    #[track_caller]
    pub fn get(&self) -> f32 {
        let (id, handle) = (self.id(), self.shared);
        self.shared.demand(
            |shared| &shared.value,
            |shared| {
                let live = shared
                    .pending
                    .pending()
                    .or_else(|| handle.sample(|_, layers, at| layers.motion(id, at))?);
                live.unwrap_or_default()
            },
        )
    }

    pub(crate) fn publish(&self, layers: &LayerModel, at: f64) {
        let id = self.id();
        self.shared.with(|shared| {
            if let Some(slot) = shared.value.observed()
                && let Some(current) = layers.motion(id, at)
            {
                slot.set_if_changed(current);
            }
        });
    }

    pub(crate) fn follows(&self) -> bool {
        let observed = self.shared.with(|shared| shared.value.observed().is_some());
        observed.unwrap_or(false)
    }

    pub(crate) fn ack(&self, seq: u64) {
        self.shared.with(|shared| shared.pending.ack(seq));
    }

    pub fn set(&self, value: f32) {
        let seq = self.shared.with(|shared| {
            let seq = shared.pending.propose(value);
            shared.value.publish(|| value);
            seq
        });
        if let Some(seq) = seq {
            self.command(MotionOp::Set(seq, value));
        }
    }

    pub fn animate_to(&self, target: f32, timing: impl Into<Timing>) -> Animation {
        self.animate(target, None, timing.into())
    }

    pub fn fling_to(&self, target: f32, velocity: f32, timing: impl Into<Timing>) -> Animation {
        self.animate(target, Some(velocity), timing.into())
    }

    fn animate(&self, target: f32, velocity: Option<f32>, timing: Timing) -> Animation {
        let (done, animation) = Animation::pending();
        self.command(MotionOp::Animate {
            target,
            velocity,
            timing,
            done,
        });
        animation
    }

    pub fn map(self, from: [f32; 2], to: [f32; 2]) -> MappedMotion {
        MappedMotion {
            motion: self,
            map: MotionMap::between(from, to),
        }
    }

    pub fn decay(&self, velocity: f32, decay: Decay) -> Animation {
        let (done, animation) = Animation::pending();
        self.command(MotionOp::Decay {
            velocity,
            decay,
            done,
        });
        animation
    }

    pub fn stop(&self) {
        self.command(MotionOp::Stop);
    }
}

#[derive(Default)]
struct Outcome {
    completed: Option<bool>,
    waker: Option<Waker>,
}

pub struct Completion(Rc<RefCell<Outcome>>);

impl Completion {
    pub(crate) fn complete(self, completed: bool) {
        self.finish(completed);
    }

    fn finish(&self, completed: bool) {
        let waker = {
            let mut outcome = self.0.borrow_mut();
            if outcome.completed.is_some() {
                return;
            }
            outcome.completed = Some(completed);
            outcome.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

impl Drop for Completion {
    fn drop(&mut self) {
        self.finish(false);
    }
}

pub struct Animation(Rc<RefCell<Outcome>>);

impl Animation {
    pub fn pending() -> (Completion, Animation) {
        let outcome = Rc::new(RefCell::new(Outcome::default()));
        (Completion(outcome.clone()), Animation(outcome))
    }
}

impl Future for Animation {
    type Output = bool;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<bool> {
        let mut outcome = self.0.borrow_mut();
        if let Some(completed) = outcome.completed {
            return Poll::Ready(completed);
        }
        outcome.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MotionMap {
    scale: f32,
    offset: f32,
    low: f32,
    high: f32,
}

impl MotionMap {
    pub(crate) const IDENTITY: MotionMap = MotionMap {
        scale: 1.0,
        offset: 0.0,
        low: f32::NEG_INFINITY,
        high: f32::INFINITY,
    };

    fn between([start, end]: [f32; 2], [first, last]: [f32; 2]) -> Self {
        let span = end - start;
        let scale = if span == 0.0 {
            0.0
        } else {
            (last - first) / span
        };
        MotionMap {
            scale,
            offset: first - start * scale,
            low: first.min(last),
            high: first.max(last),
        }
    }

    pub(crate) fn apply(self, value: f32) -> f32 {
        (value * self.scale + self.offset).clamp(self.low, self.high)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MappedMotion {
    motion: Motion,
    map: MotionMap,
}

impl MappedMotion {
    pub(crate) fn binding(&self) -> (MotionId, MotionMap) {
        (self.motion.id(), self.map)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MotionProp {
    Value(f32),
    Motion(Motion),
    Mapped(MappedMotion),
}

impl MotionProp {
    pub(crate) fn binding(self) -> Option<(MotionId, MotionMap)> {
        match self {
            MotionProp::Value(_) => None,
            MotionProp::Motion(motion) => Some((motion.id(), MotionMap::IDENTITY)),
            MotionProp::Mapped(mapped) => Some(mapped.binding()),
        }
    }
}

impl PropFrom<MappedMotion> for MotionProp {
    fn prop_from(value: MappedMotion) -> Self {
        MotionProp::Mapped(value)
    }
}

impl PropFrom<f32> for MotionProp {
    fn prop_from(value: f32) -> Self {
        MotionProp::Value(value)
    }
}

impl PropFrom<Motion> for MotionProp {
    fn prop_from(value: Motion) -> Self {
        MotionProp::Motion(value)
    }
}
