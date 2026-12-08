use super::model::{LayerId, LayerModel, MotionId};
use super::{Commit, Content};
use crate::animation::{Animated, Decay, Timing};
use crate::motion::Completion;
use rouge_render::DrawList;
use std::cell::{Ref, RefCell, RefMut};
use std::mem::take;
use std::rc::{Rc, Weak};

#[derive(Default)]
pub(crate) struct Layers {
    model: Rc<RefCell<LayerModel>>,
    content: Vec<(LayerId, Vec<DrawList>)>,
    waiting: Vec<(MotionId, Completion)>,
}

impl Layers {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn read(&self) -> Ref<'_, LayerModel> {
        self.model.borrow()
    }

    pub(crate) fn write(&mut self) -> RefMut<'_, LayerModel> {
        self.model.borrow_mut()
    }

    pub(crate) fn share(&self) -> Weak<RefCell<LayerModel>> {
        Rc::downgrade(&self.model)
    }

    pub(crate) fn completion_deadline(&self) -> Option<f64> {
        let model = self.read();
        self.waiting
            .iter()
            .filter_map(|(id, _)| model.motion_end(*id))
            .reduce(f64::min)
    }

    pub(crate) fn commit(&mut self) -> Commit {
        let layers = self.write().take_delta();
        Commit {
            layers,
            content: take(&mut self.content),
            ..Commit::default()
        }
    }

    pub(crate) fn advance(&mut self, time: f64) {
        self.write().advance(time);
        self.resolve(true, |model, id| !model.is_moving(id));
    }

    pub(crate) fn set_content(&mut self, id: LayerId, content: Content) {
        self.write().set_nested(id, content.nested);
        self.content.push((id, content.lists));
    }

    pub(crate) fn set_motion(&mut self, id: MotionId, value: f32) {
        self.interrupt(id);
        self.write()
            .drive_motion(id, |motion, _| *motion = Animated::new(value));
    }

    pub(crate) fn stop_motion(&mut self, id: MotionId) {
        self.interrupt(id);
        self.write()
            .drive_motion(id, |motion, at| *motion = Animated::new(motion.value(at)));
    }

    pub(crate) fn remove_motion(&mut self, id: MotionId) {
        self.interrupt(id);
        self.write().remove_motion(id);
    }

    pub(crate) fn animate_motion(
        &mut self,
        id: MotionId,
        target: f32,
        velocity: Option<f32>,
        timing: Timing,
        done: Completion,
    ) {
        self.drive(id, done, |motion, at| match (velocity, timing) {
            (Some(velocity), Timing::Spring(spring)) => motion.fling(velocity, target, spring, at),
            _ => motion.animate_to(target, timing, at),
        });
    }

    pub(crate) fn decay_motion(
        &mut self,
        id: MotionId,
        velocity: f32,
        decay: Decay,
        done: Completion,
    ) {
        self.drive(id, done, |motion, at| motion.decay(velocity, decay, at));
    }

    fn drive(&mut self, id: MotionId, done: Completion, start: impl FnOnce(&mut Animated, f64)) {
        if !self.read().has_motion(id) {
            return;
        }
        self.interrupt(id);
        if self.write().drive_motion(id, start) {
            self.waiting.push((id, done));
        } else {
            done.complete(true);
        }
    }

    fn interrupt(&mut self, id: MotionId) {
        self.resolve(false, |_, waiting| waiting == id);
    }

    fn resolve(&mut self, completed: bool, finished: impl Fn(&LayerModel, MotionId) -> bool) {
        if self.waiting.is_empty() {
            return;
        }
        let pending = take(&mut self.waiting);
        let (finished, waiting): (Vec<_>, _) = {
            let model = self.read();
            pending
                .into_iter()
                .partition(|(id, _)| finished(&model, *id))
        };
        self.waiting = waiting;
        for (_, done) in finished {
            done.complete(completed);
        }
    }
}
