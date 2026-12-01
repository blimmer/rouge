mod attrs;
mod auto_indent;
mod document;
mod editor;
mod id;
mod line_ending;
mod marks;
mod mirror;
mod node;
mod position;
mod rope;
mod schema;
mod selection;
mod session;
mod sum_tree;
mod sync;
pub mod testing;
mod text_crdt;
mod text_diff;
mod transaction;
mod tree_map;

pub use attrs::{AttrKind, AttrSpec, AttrValue, Attrs};
pub use auto_indent::AutoIndent;
pub use document::{BlockRef, Document};
pub use editor::{Editor, Filter, Origin, TransactionId, Update, ViewId};
pub use id::{AtomId, BlockId, ByteId, OpId, ReplicaId, Version};
pub use line_ending::LineEnding;
pub use marks::{ATOM_CHAR, ATOM_STR, Atom, Mark, Ranged};
pub use mirror::Mirror;
pub use node::{Fragment, Node, Place};
pub use position::{Anchor, Bias, BlockChange, Edit, Patch, Point, ToOffset, Utf16Point};
pub use rope::{Chunks, Rope, TextDimension};
pub use schema::{
    Allowed, AtomKindId, AtomSpec, KindId, KindSpec, MarkId, MarkSpec, Schema, SchemaBuilder,
    SchemaError, TextModel,
};
pub use selection::{Selection, SelectionGoal, SelectionRange};
pub use session::{Message, Session};
pub use sync::{PeerPresence, SyncBatch, SyncError};
use thiserror::Error;
pub use transaction::{HistoryMode, Transaction};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum EditError {
    #[error("block {0:?} is not in the document")]
    UnknownBlock(BlockId),
    #[error("the change would violate the document schema")]
    InvalidStructure,
    #[error("invalid byte range or UTF-8 boundary")]
    InvalidRange,
    #[error("invalid line or column point")]
    InvalidPoint,
    #[error("a selection needs at least one range and a primary index within its ranges")]
    InvalidSelection,
    #[error("the view is not attached to this editor")]
    UnknownView,
    #[error("the transaction was rejected by a filter")]
    Rejected,
}
