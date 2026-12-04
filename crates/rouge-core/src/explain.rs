use crate::style::Dirty as Invalidated;
use crate::tree::FrameStats;
use rouge_reactive::{TraceEvent, TraceKind};
use std::fmt::{Display, Formatter, Result as FmtResult};
use std::panic::Location;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchEvent {
    pub origin: Option<u64>,
    pub target: String,
    pub change: &'static str,
    pub created: u64,
    pub invalidated: Invalidated,
}

impl Display for PatchEvent {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        write!(f, "{}: {}", self.target, self.change)?;
        if self.created > 0 {
            write!(f, " (+{} elements)", self.created)?;
        }
        write!(f, " -> {}", self.invalidated)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Explanation {
    pub reactive: Vec<TraceEvent>,
    pub patches: Vec<PatchEvent>,
    pub stale_reads: Vec<&'static Location<'static>>,
    pub work: FrameStats,
}

impl Explanation {
    pub fn patched(&self, target: &str) -> impl Iterator<Item = &PatchEvent> {
        self.patches
            .iter()
            .filter(move |patch| patch.target.contains(target))
    }
}

impl Display for Explanation {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        let mut depths: Vec<(u64, usize)> = Vec::new();
        let mut shown = vec![false; self.patches.len()];
        for event in &self.reactive {
            let parent = event
                .cause
                .and_then(|cause| depths.iter().rev().find(|(node, _)| *node == cause));
            let depth = parent.map_or(0, |(_, depth)| depth + 1);
            depths.push((event.node, depth));
            writeln!(f, "{:width$}{event}", "", width = depth * 2)?;
            if event.kind != TraceKind::Effect {
                continue;
            }
            for (index, patch) in self.patches.iter().enumerate() {
                if patch.origin == Some(event.node) && !shown[index] {
                    shown[index] = true;
                    writeln!(f, "{:width$}{patch}", "", width = depth * 2 + 2)?;
                }
            }
        }
        for (patch, _) in self.patches.iter().zip(shown).filter(|(_, shown)| !shown) {
            writeln!(f, "{patch}")?;
        }
        for at in &self.stale_reads {
            writeln!(
                f,
                "stale read ({}:{}): a signal was read while a view was built, so the view \
                 will not update; read it inside a closure or use get_untracked",
                at.file(),
                at.line()
            )?;
        }
        write!(f, "work: {}", self.work)
    }
}
