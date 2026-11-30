use rouge_reactive::{Callback, Stored, expect_context, stored};
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompositeTiming {
    pub encode: Duration,
    pub acquire: Duration,
    pub present: Duration,
}

impl CompositeTiming {
    pub fn total(&self) -> Duration {
        self.encode + self.acquire + self.present
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameTiming {
    pub advance: Duration,
    pub flush: Duration,
    pub publish: Duration,
    pub layout: Duration,
    pub paint: Duration,
    pub surfaces: Duration,
    pub commit: Duration,
    pub composite: CompositeTiming,
}

impl FrameTiming {
    pub fn ui(&self) -> Duration {
        self.advance
            + self.flush
            + self.publish
            + self.layout
            + self.paint
            + self.surfaces
            + self.commit
    }

    pub fn total(&self) -> Duration {
        self.ui() + self.composite.total()
    }

    pub(crate) fn absorb(&mut self, later: FrameTiming) {
        self.advance += later.advance;
        self.flush += later.flush;
        self.publish += later.publish;
        self.layout += later.layout;
        self.paint += later.paint;
        self.surfaces += later.surfaces;
        self.commit += later.commit;
    }
}

#[derive(Clone, Copy)]
pub(crate) struct FrameObservers(Stored<Vec<Callback<(FrameTiming,)>>>);

impl FrameObservers {
    pub(crate) fn new() -> Self {
        FrameObservers(stored(Vec::new()))
    }

    pub(crate) fn notify(self, timing: FrameTiming) {
        let observers = self.0.with(Clone::clone);
        if observers.iter().any(|observer| !observer.is_alive()) {
            self.0.update(|held| held.retain(Callback::is_alive));
        }
        for observer in observers {
            observer.call(timing);
        }
    }
}

#[track_caller]
pub fn on_frame_timing(observer: impl Fn(FrameTiming) + 'static) {
    let observers = expect_context::<FrameObservers>().0;
    let observer = Callback::from(observer);
    observers.update(|held| held.push(observer));
}
