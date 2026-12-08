use std::time::Duration;

const MIN_INTERVAL: f64 = 1.0 / 240.0;
const MAX_INTERVAL: f64 = 0.1;
const MIN_LEAD_FRACTION: f64 = 0.25;
const MAX_LEAD_FRACTION: f64 = 0.9;
const WORK_MARGIN: f64 = 1.25;
const WORK_DECAY: f64 = 0.1;
const RESIZE_SESSION: f64 = 0.1;
const RESIZE_GAP: f64 = 2.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pacing {
    #[default]
    Compositor,
    Host,
}

pub(super) struct FramePacing {
    pacing: Pacing,
    interval: f64,
    presented: Option<f64>,
    resized: Option<f64>,
    work: f64,
}

impl FramePacing {
    pub(super) fn new(interval: Duration, pacing: Pacing) -> Self {
        let mut frames = FramePacing {
            pacing,
            interval: 1.0 / 60.0,
            presented: None,
            resized: None,
            work: 0.0,
        };
        frames.set(interval, pacing);
        frames
    }

    pub(super) fn set(&mut self, interval: Duration, pacing: Pacing) {
        self.pacing = pacing;
        if !interval.is_zero() {
            self.interval = interval.as_secs_f64().clamp(MIN_INTERVAL, MAX_INTERVAL);
        }
    }

    pub(super) fn reset(&mut self) {
        self.presented = None;
    }

    pub(super) fn record(&mut self, presented: f64, work: Duration, resized: bool) {
        self.presented = Some(presented);
        if resized {
            self.resized = Some(presented);
        }
        let work = work.as_secs_f64().min(self.interval);
        if work >= self.work {
            self.work = work;
        } else {
            self.work += (work - self.work) * WORK_DECAY;
        }
    }

    pub(super) fn geometric(&self, now: f64) -> bool {
        self.resized.is_some_and(|at| now < at + RESIZE_SESSION)
    }

    pub(super) fn due_at(&self) -> f64 {
        let gap = (self.resized).map_or(f64::NEG_INFINITY, |at| at + self.interval * RESIZE_GAP);
        let Some(presented) = self.presented.filter(|_| self.pacing == Pacing::Compositor) else {
            return gap;
        };
        let min_lead = self.interval * MIN_LEAD_FRACTION;
        let max_lead = self.interval * MAX_LEAD_FRACTION;
        let lead = (self.work * WORK_MARGIN).clamp(min_lead, max_lead);
        (presented + (self.interval - lead)).max(gap)
    }
}
