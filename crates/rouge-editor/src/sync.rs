use crate::attrs::{AttrValue, Attrs};
use crate::id::{ByteId, OpId};
use crate::marks::MarkOp;
use crate::position::Anchor;
use crate::selection::Selection;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum SyncError {
    #[error("failed to decode sync payload: {0}")]
    Decode(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Span {
    pub(crate) start: ByteId,
    pub(crate) len: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Change {
    Insert {
        origin: Option<ByteId>,
        text: Arc<str>,
    },
    SetVisible {
        spans: Vec<Span>,
        visible: bool,
    },
    SetAttr {
        target: ByteId,
        name: Arc<str>,
        value: Option<AttrValue>,
    },
    Mark(MarkOp),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Op {
    pub(crate) id: OpId,
    pub(crate) prev: u64,
    pub(crate) change: Change,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncBatch {
    pub(crate) ops: Vec<Op>,
}

impl SyncBatch {
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    pub fn len(&self) -> usize {
        self.ops.len()
    }

    pub fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, SyncError> {
        serde_json::from_slice(bytes).map_err(|err| SyncError::Decode(err.to_string()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerPresence {
    pub selection: Selection<Anchor>,
    pub metadata: Attrs,
}

impl PeerPresence {
    pub fn new(selection: Selection<Anchor>) -> Self {
        Self {
            selection,
            metadata: Attrs::new(),
        }
    }

    pub fn with_metadata(mut self, metadata: Attrs) -> Self {
        self.metadata = metadata;
        self
    }
}
