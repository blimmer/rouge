use crate::runtime::{Graph, try_with_rt, with_rt};
use std::fmt::{Display, Formatter, Result as FmtResult};
use std::panic::Location;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TraceKind {
    Wrote,
    Memo,
    Effect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TraceEvent {
    pub kind: TraceKind,
    pub node: u64,
    pub at: Option<&'static Location<'static>>,
    pub cause: Option<u64>,
}

impl Display for TraceEvent {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        let what = match self.kind {
            TraceKind::Wrote => "signal written",
            TraceKind::Memo => "memo ran",
            TraceKind::Effect => "effect ran",
        };
        match self.at {
            Some(at) => write!(f, "{what} ({}:{})", at.file(), at.line()),
            None => write!(f, "{what}"),
        }
    }
}

pub fn start_trace() {
    with_rt(Graph::start_trace);
}

pub fn take_trace() -> Vec<TraceEvent> {
    try_with_rt(Graph::take_trace).unwrap_or_default()
}

pub fn observer() -> Option<u64> {
    try_with_rt(Graph::observer).flatten()
}

pub fn run_once<T>(f: impl FnOnce() -> T) -> T {
    with_rt(|rt| rt.run_once(f))
}

pub fn take_stale_reads() -> Vec<&'static Location<'static>> {
    try_with_rt(Graph::take_stale_reads).unwrap_or_default()
}
