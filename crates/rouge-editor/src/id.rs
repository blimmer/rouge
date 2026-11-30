use serde::{Deserialize, Serialize};
use smallvec::{SmallVec, smallvec};
use std::iter::repeat;

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct ReplicaId(pub u64);

impl ReplicaId {
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u64 {
        self.0
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct OpId {
    pub lamport: u64,
    pub replica: ReplicaId,
}

impl OpId {
    pub const fn new(replica: ReplicaId, lamport: u64) -> Self {
        Self { lamport, replica }
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct ByteId {
    pub op: OpId,
    pub offset: u32,
}

impl ByteId {
    pub const fn new(op: OpId, offset: u32) -> Self {
        Self { op, offset }
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct BlockId(pub ByteId);

impl BlockId {
    pub const FIRST: Self = Self(ByteId::new(OpId::new(ReplicaId::new(0), 0), 0));
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct AtomId(pub ByteId);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version(SmallVec<[(ReplicaId, u64); 2]>);

impl Version {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, replica: ReplicaId) -> u64 {
        self.0
            .binary_search_by_key(&replica, |entry| entry.0)
            .map_or(0, |index| self.0[index].1)
    }

    pub fn observed(&self, op: OpId) -> bool {
        self.get(op.replica) >= op.lamport
    }

    pub fn observe(&mut self, op: OpId) {
        match self.0.binary_search_by_key(&op.replica, |entry| entry.0) {
            Ok(index) => self.0[index].1 = self.0[index].1.max(op.lamport),
            Err(index) => self.0.insert(index, (op.replica, op.lamport)),
        }
    }

    pub fn merge(&mut self, other: &Self) {
        for (replica, lamport) in other.entries() {
            self.observe(OpId::new(replica, lamport));
        }
    }

    pub fn dominates(&self, other: &Self) -> bool {
        other
            .entries()
            .all(|(replica, lamport)| self.get(replica) >= lamport)
    }

    pub fn entries(&self) -> impl Iterator<Item = (ReplicaId, u64)> + '_ {
        self.0.iter().copied()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Locator(SmallVec<[u64; 2]>);

impl Locator {
    pub(crate) fn min() -> Self {
        Self(smallvec![u64::MIN])
    }

    pub(crate) fn max() -> Self {
        Self(smallvec![u64::MAX])
    }

    pub(crate) fn between(left: &Self, right: &Self) -> Self {
        let left = left.0.iter().copied().chain(repeat(u64::MIN));
        let right = right.0.iter().copied().chain(repeat(u64::MAX));
        let mut out = SmallVec::new();
        for (low, high) in left.zip(right) {
            let mid = low + (high.saturating_sub(low) >> 48);
            out.push(mid);
            if mid > low {
                break;
            }
        }
        Self(out)
    }
}
