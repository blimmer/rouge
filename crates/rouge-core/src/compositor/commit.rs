use super::model::{LayerDelta, LayerId};
use crate::timing::CompositeTiming;
use rouge_render::{
    AtlasUploads, Color, DrawList, SurfaceConfig, SurfaceId, SurfaceSource, SurfaceStatus,
};

pub enum SurfaceOp {
    Attach(SurfaceSource),
    Place(SurfaceId, SurfaceConfig),
    Detach(SurfaceId),
}

#[derive(Default)]
pub struct Commit {
    pub layers: LayerDelta,
    pub content: Vec<(LayerId, Vec<DrawList>)>,
    pub atlas: AtlasUploads,
    pub surfaces: Vec<SurfaceOp>,
    pub clear: Option<Color>,
    pub scale: Option<f32>,
    pub size: Option<(u32, u32)>,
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
