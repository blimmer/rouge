use super::lift::{Input, Lifter, Snapshot};
use crate::ui::{Ui, Wake};
use rouge_inspect::{Actor, Entry, Turn};
use std::collections::VecDeque;

const DRIFT_GAP: f64 = 1.0;
const SETTLE: f64 = 0.25;

pub struct Journal {
    turns: VecDeque<Turn>,
    next: u64,
    limit: usize,
    slack: f32,
    before: Option<Snapshot>,
    opened: Option<f64>,
    checked: f64,
    pub(crate) lifting: bool,
    lifter: Lifter,
}

impl Default for Journal {
    fn default() -> Self {
        Journal::new(usize::MAX)
    }
}

impl Journal {
    pub fn new(limit: usize) -> Journal {
        Journal {
            turns: VecDeque::new(),
            next: 1,
            limit: limit.max(1),
            slack: 0.0,
            before: None,
            opened: None,
            checked: 0.0,
            lifting: false,
            lifter: Lifter::default(),
        }
    }

    pub fn slack(mut self, slack: f32) -> Journal {
        self.slack = slack;
        self
    }

    pub fn head(&self) -> u64 {
        self.next - 1
    }

    pub fn turns(&self) -> impl DoubleEndedIterator<Item = &Turn> + ExactSizeIterator {
        self.turns.iter()
    }

    pub fn since(&self, seq: u64) -> impl Iterator<Item = &Turn> {
        self.turns.iter().filter(move |turn| turn.seq > seq)
    }

    pub fn last_mut(&mut self) -> Option<&mut Turn> {
        self.turns.back_mut()
    }

    pub fn is_open(&self) -> bool {
        self.opened.is_some()
    }

    pub fn lifting(&self) -> bool {
        self.lifter.pending()
    }

    pub fn note(&mut self, note: impl Into<String>) {
        if let Some(turn) = self.turns.back_mut() {
            turn.notes.push(note.into());
        }
    }

    pub fn open(&mut self, ui: &Ui, actor: Actor, step: String) -> u64 {
        self.lifted(ui.time(), true);
        self.close(ui);
        let before = ui.snapshot();
        self.lifter.rebase(&before);
        self.before = Some(before);
        self.opened = Some(ui.time());
        self.push(actor, step)
    }

    pub fn close(&mut self, ui: &Ui) {
        if self.is_open() {
            self.record(ui.snapshot(), false);
        }
    }

    pub fn settle(&mut self, ui: &Ui, flush: bool) -> bool {
        let now = ui.time();
        let acted = self.lifted(now, flush);
        match self.opened {
            Some(_) if self.lifter.pending() => acted,
            Some(at) if flush || ui.activity() != Wake::Now || now - at >= SETTLE => {
                self.close(ui);
                true
            }
            Some(_) => acted,
            None => self.drift(ui) || acted,
        }
    }

    pub(crate) fn input(&mut self, ui: &Ui, input: Input<'_>) {
        if self.lifting {
            self.lifter.input(ui, input);
        }
    }

    fn lifted(&mut self, now: f64, flush: bool) -> bool {
        let lifted = self.lifter.take(now, flush);
        let acted = !lifted.is_empty();
        for (step, before) in lifted {
            self.record(before, !self.is_open());
            self.opened = Some(now);
            self.push(Actor::User, step.to_string());
        }
        acted
    }

    fn drift(&mut self, ui: &Ui) -> bool {
        if self.lifter.pending() {
            return false;
        }
        let Some((_, spent)) = &self.before else {
            self.before = Some(ui.snapshot());
            return false;
        };
        let now = ui.time();
        let busy = ui.activity() == Wake::Now && now - self.checked < DRIFT_GAP;
        if *spent == ui.stats() || busy {
            return false;
        }
        self.checked = now;
        self.record(ui.snapshot(), true)
    }

    fn record(&mut self, now: Snapshot, drifted: bool) -> bool {
        self.opened = None;
        let Some((before, spent)) = self.before.replace(now) else {
            return false;
        };
        let Some((after, stats)) = &self.before else {
            return false;
        };
        let changes = before.diff(after).beyond(self.slack);
        let work = (*stats - spent).to_string();
        if drifted {
            if changes.is_motion() {
                return false;
            }
            self.push(Actor::App, "async".to_owned());
        }
        if let Some(turn) = self.turns.back_mut() {
            if !changes.is_empty() {
                turn.entry.changes = changes.to_string();
            }
            turn.entry.work = work;
        }
        true
    }

    fn push(&mut self, actor: Actor, step: String) -> u64 {
        let seq = self.next;
        self.next += 1;
        self.turns.push_back(Turn {
            seq,
            actor,
            notes: Vec::new(),
            entry: Entry {
                step,
                stable: true,
                ..Entry::default()
            },
        });
        while self.turns.len() > self.limit {
            self.turns.pop_front();
        }
        seq
    }
}
