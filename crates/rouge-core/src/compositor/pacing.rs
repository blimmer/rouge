use std::time::Duration;

const MIN_INTERVAL: f64 = 1.0 / 240.0;
const MAX_INTERVAL: f64 = 0.1;
const MIN_LEAD_FRACTION: f64 = 0.25;
const MAX_LEAD_FRACTION: f64 = 0.9;
const WORK_MARGIN: f64 = 1.25;
const WORK_DECAY: f64 = 0.1;

pub(super) struct FramePacing {
    interval: f64,
    presented: Option<f64>,
    work: f64,
}

impl FramePacing {
    pub(super) fn new(interval: Duration) -> Self {
        let mut pacing = FramePacing {
            interval: 1.0 / 60.0,
            presented: None,
            work: 0.0,
        };
        pacing.set_interval(interval);
        pacing
    }

    pub(super) fn set_interval(&mut self, interval: Duration) {
        if !interval.is_zero() {
            self.interval = interval.as_secs_f64().clamp(MIN_INTERVAL, MAX_INTERVAL);
        }
    }

    pub(super) fn interval(&self) -> f64 {
        self.interval
    }

    pub(super) fn presented(&self) -> Option<f64> {
        self.presented
    }

    pub(super) fn reset(&mut self) {
        self.presented = None;
    }

    pub(super) fn record(&mut self, presented: f64, work: Duration) {
        self.presented = Some(presented);
        let work = work.as_secs_f64().min(self.interval);
        if work >= self.work {
            self.work = work;
        } else {
            self.work += (work - self.work) * WORK_DECAY;
        }
    }

    pub(super) fn due_at(&self) -> f64 {
        let Some(presented) = self.presented else {
            return f64::NEG_INFINITY;
        };
        let min_lead = self.interval * MIN_LEAD_FRACTION;
        let max_lead = self.interval * MAX_LEAD_FRACTION;
        let lead = (self.work * WORK_MARGIN).clamp(min_lead, max_lead);
        presented + (self.interval - lead)
    }
}
