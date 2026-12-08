use super::{ElementId, Extras, Tree};
use crate::animation::{Keyframes, LayoutTransition, Pose, PoseProp, Timing};
use crate::compositor::{EffectSlot, LayerId, Lead, Leader, Link, MotionId};
use crate::motion::{MotionMap, MotionOp};
use crate::style::{Dirty, REST, Style};
use rouge_render::{Color, Corners, EffectInstance, Point, Rect, SurfaceId};
use std::iter::successors;
use std::mem::{replace, take};

#[derive(Default)]
pub(crate) struct LayerSpec {
    pub keyframes: Option<Keyframes>,
    pub rasterize: bool,
    pub surface: Option<SurfaceId>,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Presence {
    pub enter: Option<(Pose, Timing)>,
    pub exit: Option<(Pose, Timing)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Slot {
    Own,
    Content,
}

pub(super) type LayerRef = (ElementId, Slot);

#[derive(Clone, Copy)]
struct Linked {
    leader: Leader,
    link: Link,
    committed: Option<(Lead, Link)>,
    shown: bool,
}

pub(super) struct LayerState {
    pub(super) id: LayerId,
    pub(super) dirty: bool,
    pub(super) frame: Option<Rect>,
    pub(super) nested: Vec<LayerRef>,
    backing: Option<(Color, Corners)>,
    linked: Option<Linked>,
    pinned: bool,
    settling: bool,
}

pub(super) type Bindings = [Option<(MotionId, MotionMap)>; 5];

impl Tree {
    pub(super) fn new_layer(
        &mut self,
        spec: LayerSpec,
        pinned: bool,
        extras: Option<&Extras>,
    ) -> LayerState {
        let mut layers = self.layers.write();
        let id = layers.create_layer();
        if let Some(extras) = extras {
            layers.set_transition(id, extras.transition);
            layers.set_layout_transition(id, extras.layout_transition);
        }
        if let Some(keyframes) = spec.keyframes {
            layers.animate(id, keyframes);
        }
        layers.set_rasterize(id, spec.rasterize);
        layers.set_surface(id, spec.surface);
        drop(layers);
        LayerState {
            id,
            dirty: true,
            frame: None,
            nested: Vec::new(),
            backing: None,
            linked: None,
            pinned,
            settling: false,
        }
    }

    pub(super) fn sync_backing(&mut self, id: ElementId) {
        if self
            .elements
            .get(id)
            .is_none_or(|element| element.layer(Slot::Own).is_none())
        {
            return;
        }
        let backing = self.backing_of(id, self.elements[id].effective_style());
        self.set_backing(id, backing);
    }

    fn backing_of(&self, id: ElementId, style: &Style) -> (Color, Corners) {
        let palette = self.palette_at(id);
        (
            style
                .background
                .map_or(Color::TRANSPARENT, |fill| fill.resolve(&palette)),
            style.corner_radii,
        )
    }

    fn own_mut(&mut self, id: ElementId) -> Option<&mut LayerState> {
        self.elements.get_mut(id)?.layers[Slot::Own as usize].as_deref_mut()
    }

    fn set_backing(&mut self, id: ElementId, backing: (Color, Corners)) {
        let Some(layer) = self.own_mut(id) else {
            return;
        };
        let previous = layer.backing.replace(backing);
        if previous == Some(backing) {
            return;
        }
        let (layer_id, animate) = (layer.id, previous.is_some() && layer.frame.is_some());
        for (prop, value) in Pose::new().background(backing.0).rounded(backing.1).iter() {
            self.layers.write().set_prop(layer_id, prop, value, animate);
        }
        self.mark(Dirty::Composite);
    }

    fn held(&self, layer: &LayerState) -> bool {
        layer.pinned || self.layers.read().is_bound(layer.id)
    }

    pub(super) fn sync_pose(&mut self, id: ElementId, old: &Style, fresh: bool, bound: Bindings) {
        let element = &self.elements[id];
        let new = element.effective_style();
        let (pose, was) = (new.pose, if fresh { REST } else { old.pose });
        let visible = !new.transparent() || !old.transparent();
        let animates = !fresh
            && visible
            && element
                .extras()
                .is_some_and(|extras| extras.transition.is_some());
        let fades = new.background != old.background || new.corner_radii != old.corner_radii;
        if element.layer(Slot::Own).is_none() {
            let binds = bound.iter().any(Option::is_some);
            if !binds && new.rests() && !(animates && (fades || pose != was)) {
                return;
            }
            let seed = self.backing_of(id, old);
            self.adopt_layer(
                id,
                LayerSpec::default(),
                false,
                self.seat_of(id),
                Some(seed),
            );
            if let Some(layer) = self.layer_id(id, Slot::Own) {
                let mut layers = self.layers.write();
                for (index, prop) in PoseProp::ALL.into_iter().enumerate() {
                    if was[index] != REST[index] {
                        layers.set_prop(layer, prop.layer(), was[index], false);
                    }
                }
            }
        }
        let Some(layer) = self.layer_id(id, Slot::Own) else {
            return;
        };
        let mut layers = self.layers.write();
        let mut changed = false;
        for (index, prop) in PoseProp::ALL.into_iter().enumerate() {
            let prop = prop.layer();
            let held = layers.binding(layer, prop);
            match bound[index] {
                Some(_) if held == bound[index] => continue,
                Some((motion, map)) => layers.bind_mapped(layer, prop, motion, map),
                None if held.is_some() => layers.set_prop(layer, prop, pose[index], true),
                None if pose[index] != was[index] => {
                    layers.set_prop(layer, prop, pose[index], !fresh);
                }
                None => continue,
            }
            changed = true;
        }
        drop(layers);
        if changed {
            self.mark(Dirty::Composite);
        }
        self.release_at_rest(id);
    }

    fn release_at_rest(&mut self, id: ElementId) {
        let element = &self.elements[id];
        let rests = element.effective_style().rests();
        let held = (element.layer(Slot::Own)).is_none_or(|layer| self.held(layer));
        if let Some(layer) = self.own_mut(id)
            && rests
            && !held
            && !replace(&mut layer.settling, true)
        {
            self.settling.push(id);
        }
    }

    pub(super) fn space_of(&self, id: ElementId) -> Option<(Point, LayerId)> {
        let mut current = self.elements.get(id)?.parent;
        while let Some(id) = current {
            let element = &self.elements[id];
            if let Some(layer) = element.layer(Slot::Content).or(element.layer(Slot::Own)) {
                return Some((element.bounds.origin, layer.id));
            }
            current = element.parent;
        }
        None
    }

    pub(super) fn lead(&self, id: ElementId) -> Option<Lead> {
        let element = self.elements.get(id)?;
        let layer = match element.layer(Slot::Own) {
            Some(own) => own.id,
            None => self.space_of(id)?.1,
        };
        Some(Lead(layer, element.painted))
    }

    fn seat_of(&self, id: ElementId) -> Option<Rect> {
        let (origin, _) = self.space_of(id)?;
        let element = &self.elements[id];
        Some(Rect {
            origin: element.bounds.origin - origin,
            size: element.bounds.size,
        })
    }

    fn rebase(&mut self, id: ElementId, by: Point, parent: LayerId) {
        let mut pending = vec![id];
        let mut top = true;
        while let Some(node) = pending.pop() {
            let top = replace(&mut top, false);
            let element = &mut self.elements[node];
            let [own, content] = &mut element.layers;
            let own = own.as_deref_mut().filter(|_| !top);
            if own.is_none() && !top {
                element.painted.origin = element.painted.origin + by;
            }
            let nested = own.or(content.as_deref_mut());
            if let Some(layer) = nested {
                let mut layers = self.layers.write();
                layers.set_parent(layer.id, Some(parent));
                if let Some(frame) = layer.frame {
                    let frame = frame.translate(by);
                    layer.frame = Some(frame);
                    layers.rebase_frame(layer.id, frame);
                }
                continue;
            }
            pending.extend(element.children.iter().copied());
        }
    }

    pub(super) fn adopt_layer(
        &mut self,
        id: ElementId,
        spec: LayerSpec,
        pinned: bool,
        seat: Option<Rect>,
        seed: Option<(Color, Corners)>,
    ) {
        self.mark_layer(id, false);
        let extras = self.elements[id].extras.take();
        let mut layer = self.new_layer(spec, pinned, extras.as_deref());
        self.elements[id].extras = extras;
        if let Some(frame) = seat {
            let outer = self.space_of(id).map(|(_, outer)| outer);
            self.layers.write().set_parent(layer.id, outer);
            self.rebase(id, Point::ZERO - frame.origin, layer.id);
            self.elements[id].painted.origin = Point::ZERO;
            if !frame.is_empty() {
                layer.frame = Some(frame);
                self.layers.write().rebase_frame(layer.id, frame);
            }
        }
        self.elements[id].layers[Slot::Own as usize] = Some(Box::new(layer));
        if let Some(seed) = seed {
            self.set_backing(id, seed);
        }
        self.sync_backing(id);
        self.relink();
        self.relaid_out();
        self.mark(Dirty::Paint);
        self.mark_access_subtree(id);
    }

    #[inline(never)]
    pub(super) fn glide(&mut self, id: ElementId, frame: Rect) {
        self.adopt_layer(id, LayerSpec::default(), false, Some(frame), None);
        self.release_at_rest(id);
    }

    fn demote(&mut self, id: ElementId) {
        let Some(layer) = self.elements[id].layers[Slot::Own as usize].take() else {
            return;
        };
        if let Some((origin, outer)) = self.space_of(id) {
            let at = self.elements[id].bounds.origin - origin;
            self.rebase(id, at, outer);
            self.elements[id].painted.origin = at;
        }
        self.relink();
        self.sync_links();
        self.layers.write().remove_layer(layer.id);
        self.mark_layer(id, false);
        self.relaid_out();
        self.mark(Dirty::Paint);
        self.mark_access_subtree(id);
    }

    pub(crate) fn demote_settled(&mut self) {
        for id in take(&mut self.settling) {
            let Some(rests) = self
                .elements
                .get(id)
                .map(|element| element.effective_style().rests())
            else {
                continue;
            };
            let held = (self.elements[id].layer(Slot::Own)).is_none_or(|layer| self.held(layer));
            let Some(layer) = self.own_mut(id) else {
                continue;
            };
            if held || !rests {
                layer.settling = false;
            } else {
                let layer_id = layer.id;
                if self.layers.read().layer_rest(layer_id).is_some() {
                    self.settling.push(id);
                } else {
                    self.demote(id);
                }
            }
        }
    }

    pub(crate) fn settle_deadline(&self, now: f64) -> Option<f64> {
        let layers = self.layers.read();
        let due = self.settling.iter().filter_map(|id| {
            let element = self.elements.get(*id)?;
            let layer = element.layer(Slot::Own)?;
            let rests =
                !layer.pinned && !layers.is_bound(layer.id) && element.effective_style().rests();
            rests.then(|| layers.layer_rest(layer.id).unwrap_or(now))
        });
        due.filter(|at| at.is_finite()).reduce(f64::min)
    }

    pub(super) fn layer_id(&self, id: ElementId, slot: Slot) -> Option<LayerId> {
        Some(self.elements.get(id)?.layer(slot)?.id)
    }

    pub(crate) fn set_layer_effect(
        &mut self,
        id: ElementId,
        slot: EffectSlot,
        effect: Option<EffectInstance>,
    ) {
        if let Some(layer) = self.layer_id(id, Slot::Own) {
            self.layers.write().set_effect(layer, slot, effect, true);
            self.mark(Dirty::Composite);
        }
    }

    pub(crate) fn set_layout_transition(&mut self, id: ElementId, transition: LayoutTransition) {
        let Some(element) = self.elements.get_mut(id) else {
            return;
        };
        element.extras.get_or_insert_default().layout_transition = Some(transition);
        if let Some(layer) = self.layer_id(id, Slot::Own) {
            self.layers
                .write()
                .set_layout_transition(layer, Some(transition));
        }
    }

    pub(crate) fn set_link(&mut self, id: ElementId, leader: Leader, link: Link) {
        let Some(layer) = self.own_mut(id) else {
            return;
        };
        let (committed, shown) = layer
            .linked
            .map_or((None, false), |linked| (linked.committed, linked.shown));
        layer.linked = Some(Linked {
            leader,
            link,
            committed,
            shown,
        });
        if !self.linked.contains(&id) {
            self.linked.push(id);
        }
        self.relink = true;
        self.mark(Dirty::Composite);
    }

    pub(super) fn relink(&mut self) {
        self.relink = true;
    }

    pub(crate) fn sync_links(&mut self) {
        if self.linked.is_empty() {
            return;
        }
        if !take(&mut self.relink) {
            return;
        }
        let mut linked = take(&mut self.linked);
        linked.retain(|id| {
            (self.elements.get(*id))
                .and_then(|element| element.layer(Slot::Own))
                .is_some_and(|layer| layer.linked.is_some())
        });
        for &id in &linked {
            self.sync_link(id);
        }
        self.linked = linked;
    }

    fn sync_link(&mut self, id: ElementId) {
        let element = &self.elements[id];
        let Some((layer, linked)) =
            (element.layer(Slot::Own)).and_then(|layer| Some((layer.id, layer.linked?)))
        else {
            return;
        };
        let shown = !element.bounds.is_empty();
        let lead = match linked.leader {
            Leader::Scroll(handle) => (self.scroll_handles.get(&handle.id()))
                .and_then(|&scroller| self.scroll_lead(scroller, id, linked.link)),
            Leader::Scroller => (self.scroller_of(id))
                .and_then(|scroller| self.scroll_lead(scroller, id, linked.link)),
            Leader::Rect(rect) => self.window_lead(rect),
            Leader::Anchor(anchor) => (anchor.element())
                .and_then(|leader| self.lead_of(leader, id))
                .or_else(|| self.window_lead(Rect::ZERO)),
        };
        let next = lead.map(|lead| (lead, linked.link));
        if linked.committed != next {
            let animate = linked.committed.is_some() && next.is_some() && linked.shown && shown;
            self.layers.write().set_link(layer, next, animate);
            self.mark(Dirty::Composite);
        }
        if let Some(state) = self.own_mut(id) {
            state.linked = Some(Linked {
                committed: next,
                shown,
                ..linked
            });
        }
    }

    fn scroll_lead(&self, scroller: ElementId, follower: ElementId, link: Link) -> Option<Lead> {
        let element = self.elements.get(scroller)?;
        let layer = element.layer(Slot::Content)?;
        let rect = match link {
            Link::Sticky { .. } => {
                let follower = self.elements.get(follower)?;
                let parent = self.elements.get(follower.parent?)?;
                let top = follower.bounds.origin.y - element.bounds.origin.y - element.border.top;
                Rect::new(
                    0.0,
                    top,
                    follower.bounds.size.width,
                    parent.bounds.max().y - follower.bounds.origin.y,
                )
            }
            _ => Rect {
                origin: Point::ZERO,
                size: layer.frame.unwrap_or_default().size,
            },
        };
        Some(Lead(layer.id, rect))
    }

    fn scroller_of(&self, id: ElementId) -> Option<ElementId> {
        successors(self.elements.get(id)?.parent, |id| {
            self.elements.get(*id)?.parent
        })
        .find(|id| self.elements[*id].scroll().is_some())
    }

    fn window_lead(&self, rect: Rect) -> Option<Lead> {
        Some(Lead(self.layer_id(self.root, Slot::Own)?, rect))
    }

    fn lead_of(&self, leader: ElementId, follower: ElementId) -> Option<Lead> {
        let mut chain = successors(Some(leader), |id| self.elements.get(*id)?.parent);
        let top = chain.try_fold(leader, |_, id| {
            (id != follower && !self.elements.get(id)?.hidden()).then_some(id)
        })?;
        self.lead(leader).filter(|_| top == self.root)
    }

    pub(super) fn promote(&mut self, id: ElementId, presence: Presence) {
        let Some(element) = self.elements.get(id) else {
            return;
        };
        if element.layer(Slot::Own).is_none() {
            self.adopt_layer(id, LayerSpec::default(), true, self.seat_of(id), None);
        }
        if let Some(layer) = self.own_mut(id) {
            layer.pinned = true;
        }
        if let (Some((from, timing)), Some(layer)) = (presence.enter, self.layer_id(id, Slot::Own))
        {
            self.layers.write().enter(layer, from, timing);
            self.mark(Dirty::Composite);
        }
    }

    pub(crate) fn motion(&mut self, id: MotionId, op: MotionOp) {
        match op {
            MotionOp::Create(motion) => {
                self.layers.write().create_motion(id, motion.initial());
                self.motions.insert(id, motion);
                return;
            }
            MotionOp::Set(seq, value) => {
                self.layers.set_motion(id, value);
                if let Some(motion) = self.motions.get(&id) {
                    motion.ack(seq);
                }
            }
            MotionOp::Animate {
                target,
                velocity,
                timing,
                done,
            } => self
                .layers
                .animate_motion(id, target, velocity, timing, done),
            MotionOp::Decay {
                velocity,
                decay,
                done,
            } => self.layers.decay_motion(id, velocity, decay, done),
            MotionOp::Stop => self.layers.stop_motion(id),
            MotionOp::Remove => {
                self.layers.remove_motion(id);
                self.motions.remove(&id);
            }
        }
        self.mark(Dirty::Composite);
    }
}
