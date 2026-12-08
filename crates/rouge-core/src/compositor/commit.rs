use super::model::{LayerDelta, LayerId};
use crate::timing::CompositeTiming;
use rouge_render::{
    AtlasUploads, Color, DrawList, SurfaceConfig, SurfaceId, SurfaceSource, SurfaceStatus,
};

pub(crate) enum SurfaceOp {
    Attach(SurfaceSource),
    Place(SurfaceId, SurfaceConfig),
    Detach(SurfaceId),
}

#[derive(Default)]
pub struct Commit {
    pub(crate) seq: u64,
    pub(crate) layers: LayerDelta,
    pub(crate) content: Vec<(LayerId, Vec<DrawList>)>,
    pub(crate) atlas: AtlasUploads,
    pub(crate) surfaces: Vec<SurfaceOp>,
    pub(crate) clear: Option<Color>,
    pub(crate) scale: Option<f32>,
    pub(crate) size: Option<(u32, u32)>,
}

impl Commit {
    pub fn is_empty(&self) -> bool {
        self.layers.is_empty()
            && self.content.is_empty()
            && self.atlas.is_empty()
            && self.surfaces.is_empty()
            && self.clear.is_none()
            && self.scale.is_none()
            && self.size.is_none()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub seq: u64,
    pub size: (u32, u32),
    pub composite: Option<CompositeTiming>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CompositorEvent {
    Presented(Frame),
    Handed,
    Surface(SurfaceId, SurfaceStatus),
    Closed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Credit {
    sent: u64,
    acknowledged: u64,
    required: u64,
}

impl Credit {
    pub fn send(&mut self, commit: Commit) -> Commit {
        self.sent += 1;
        Commit {
            seq: self.sent,
            ..commit
        }
    }

    pub fn acknowledge(&mut self, frame: &Frame) {
        self.acknowledged = self.acknowledged.max(frame.seq);
    }

    pub fn require(&mut self) {
        self.required = self.sent + 1;
    }

    pub fn due(&self) -> bool {
        self.required > self.sent
    }

    pub fn available(&self) -> bool {
        self.acknowledged == self.sent || self.due()
    }

    pub fn settled(&self) -> bool {
        self.acknowledged >= self.required
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Debt {
    received: u64,
    answered: u64,
    shown: u64,
    required: u64,
}

impl Debt {
    pub(crate) fn receive(&mut self, seq: u64) {
        self.received = seq;
    }

    pub(crate) fn answer(
        &mut self,
        size: (u32, u32),
        composite: Option<CompositeTiming>,
    ) -> Option<Frame> {
        (self.answered < self.received).then(|| {
            self.answered = self.received;
            Frame {
                seq: self.received,
                size,
                composite,
            }
        })
    }

    pub(crate) fn require(&mut self) {
        self.required = self.received + 1;
    }

    pub(crate) fn held(&self) -> bool {
        self.received < self.required
    }

    pub(crate) fn due(&self) -> bool {
        self.shown < self.received
    }

    pub(crate) fn settled(&self) -> bool {
        self.answered >= self.required
    }

    pub(crate) fn show(&mut self) {
        self.shown = self.received;
    }

    pub(crate) fn lose(&mut self) {
        self.shown = 0;
    }

    pub(crate) fn lost(&self) -> bool {
        self.shown == 0
    }
}
