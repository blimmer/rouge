use crate::tree::FrameStats;
use rouge_render::{RenderMemory, RenderStats, write_counters};
use std::fmt::{Display, Formatter, Result as FmtResult};
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum WorkError {
    #[error("work over budget: {}; all work: {work}", over.join(", "))]
    Over { over: Vec<String>, work: String },
    #[error("no work counter named {name:?}; counters are: {}", known.join(", "))]
    Unknown { name: String, known: Vec<String> },
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Work {
    pub frame: FrameStats,
    pub render: RenderStats,
    pub memory: RenderMemory,
}

impl Work {
    pub fn counters(&self) -> Vec<(String, u64)> {
        let frame = self
            .frame
            .counters()
            .map(|(name, count)| (name.to_owned(), count));
        let render = self
            .render
            .counters()
            .map(|(name, count)| (format!("render.{name}"), count));
        let memory = [("memory.total".to_owned(), self.memory.total())];
        frame.into_iter().chain(render).chain(memory).collect()
    }

    pub fn get(&self, name: &str) -> Option<u64> {
        let found = self.counters().into_iter().find(|(known, _)| known == name);
        found.map(|(_, count)| count)
    }

    pub fn at_most(&self, limits: &[(&str, u64)]) -> Result<(), WorkError> {
        let mut over = Vec::new();
        for (name, limit) in limits {
            let count = self.get(name).ok_or_else(|| WorkError::Unknown {
                name: (*name).to_owned(),
                known: self.counters().into_iter().map(|(name, _)| name).collect(),
            })?;
            if count > *limit {
                over.push(format!("{name} {count} > {limit}"));
            }
        }
        if over.is_empty() {
            return Ok(());
        }
        Err(WorkError::Over {
            over,
            work: self.to_string(),
        })
    }
}

impl Display for Work {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        write_counters(f, self.counters())
    }
}
