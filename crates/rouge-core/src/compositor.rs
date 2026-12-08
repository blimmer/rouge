mod actor;
mod commit;
mod layers;
mod link;
mod mailbox;
mod model;
mod pacing;
#[cfg(not(target_arch = "wasm32"))]
mod thread;

use model::{Applied, Layer, Look};
use rouge_render::{
    Affine, Command, DrawList, DrawLists, EffectDraw, Group, LayerDraw, ListKey, Node, Point, Rect,
    Scene, SurfaceDraw, Surfaces, device_rect,
};
use slotmap::secondary::Entry;
use slotmap::{Key, SecondaryMap};
use std::mem::take;
use tracing::trace_span;

#[cfg(not(target_arch = "wasm32"))]
pub use actor::Captured;
pub use actor::{CompositorActor, Message, WindowConfig, WindowId};
pub(crate) use commit::SurfaceOp;
pub use commit::{Commit, CompositorEvent, Credit, Frame};
pub(crate) use layers::Layers;
pub(crate) use link::Lead;
pub use link::{Leader, Link};
pub use mailbox::{Events, Mailbox, mailbox};
pub use model::ScrollExtent;
pub(crate) use model::{
    EffectSlot, LayerDelta, LayerId, LayerModel, MotionId, Nested, ScrollState,
};
pub use pacing::Pacing;
#[cfg(not(target_arch = "wasm32"))]
pub use thread::{ThreadError, spawn};

const STAGE_BITS: u32 = 8;
const ROOT: u32 = u32::MAX;

#[derive(Default)]
pub(crate) struct Content {
    pub(crate) lists: Vec<DrawList>,
    pub(crate) nested: Vec<Nested>,
}

#[derive(Default)]
pub(crate) struct Compositor {
    model: LayerModel,
    lists: DrawLists,
    keys: SecondaryMap<LayerId, Vec<ListKey>>,
    plan: Plan,
    nodes: Vec<Node>,
    effects: Vec<EffectDraw>,
    touched: Vec<LayerId>,
    reshaped: Vec<LayerId>,
    stale: bool,
    emitted: usize,
    next_change: Option<f64>,
}

#[derive(Default)]
struct Plan {
    places: Vec<Place>,
    spans: Vec<Span>,
    index: SecondaryMap<LayerId, u32>,
    linked: Vec<u32>,
    commands: Vec<Command>,
    effects: Vec<(u32, EffectSlot)>,
}

#[derive(Clone, Copy)]
struct Place {
    layer: LayerId,
    parent: u32,
    clip: Option<Rect>,
    inner: bool,
    look: Look,
    local: Affine,
    exited: bool,
    grouping: Grouping,
    ambient: Option<f64>,
}

#[derive(Clone, Copy, Default)]
struct Span {
    last: u32,
    commands: [u32; 2],
    effects: [u32; 2],
    reads: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Grouping {
    Never,
    Able,
    Translucent,
    Always,
}

impl Place {
    fn new(model: &LayerModel, id: LayerId, layer: &Layer, at: f64) -> Self {
        let mut place = Place {
            layer: id,
            parent: ROOT,
            clip: None,
            inner: false,
            look: model.look(id, layer, at),
            local: Affine::IDENTITY,
            exited: false,
            grouping: Grouping::Never,
            ambient: None,
        };
        place.settle(model, layer, at);
        place
    }

    fn refresh(&mut self, model: &LayerModel, at: f64) -> bool {
        if let Some(layer) = model.layer(self.layer) {
            self.look = model.look(self.layer, layer, at);
            self.settle(model, layer, at);
        }
        match self.grouping {
            Grouping::Able => !self.fades(model),
            Grouping::Translucent => self.fades(model),
            Grouping::Never | Grouping::Always => true,
        }
    }

    fn fades(&self, model: &LayerModel) -> bool {
        self.look.pose.opacity < 1.0 || model.fading(self.layer)
    }

    fn settle(&mut self, model: &LayerModel, layer: &Layer, at: f64) {
        self.local = layer.local(&self.look.pose);
        self.exited = layer.core.exiting && model.exited(self.layer, layer, at);
        self.ambient = model
            .has_ambient()
            .then(|| model.ambient_next_change(self.layer, at))
            .flatten();
    }

    fn opacity(&self) -> f32 {
        if self.exited {
            0.0
        } else {
            self.look.pose.opacity
        }
    }

    fn groups(&self) -> bool {
        match self.grouping {
            Grouping::Never | Grouping::Able => false,
            Grouping::Translucent => self.look.pose.opacity < 1.0,
            Grouping::Always => true,
        }
    }
}

impl Compositor {
    pub(crate) fn model(&self) -> &LayerModel {
        &self.model
    }

    pub(crate) fn next_change(&self) -> Option<f64> {
        self.next_change
    }

    pub(crate) fn emitted(&self) -> usize {
        self.emitted
    }

    pub(crate) fn apply(
        &mut self,
        layers: LayerDelta,
        content: Vec<(LayerId, Vec<DrawList>)>,
        surfaces: &mut Surfaces,
    ) {
        let changes = self.model.apply(layers);
        self.stale |= changes.rerooted;
        self.reshaped.extend(changes.reshaped);
        self.touched.extend(changes.touched);
        let places = &self.plan.places;
        if self.touched.len() > places.len() {
            let outer = places.iter().filter(|place| !place.inner);
            self.touched = outer.map(|place| place.layer).collect();
        }
        for id in changes.removed {
            for key in self.keys.remove(id).into_iter().flatten() {
                self.lists.remove(key);
            }
        }
        for (id, lists) in content {
            if self.set_lists(id, lists) {
                self.reshaped.push(id);
            }
        }
        if self.reshaped.len() > self.plan.places.len() {
            self.stale = true;
            self.reshaped.clear();
        }
        for (id, bound) in changes.surfaces {
            if bound {
                surfaces.bind(id);
            } else {
                surfaces.unbind(id);
            }
        }
    }

    fn set_lists(&mut self, id: LayerId, content: Vec<DrawList>) -> bool {
        if self.model.layer(id).is_none() {
            return false;
        }
        let Some(keys) = self.keys.entry(id).map(Entry::or_default) else {
            return false;
        };
        let lists = &mut self.lists;
        let mut reshaped = keys.len() != content.len();
        for key in keys.drain(content.len().min(keys.len())..) {
            lists.remove(key);
        }
        for (index, list) in content.into_iter().enumerate() {
            match keys.get(index).and_then(|key| lists.get_mut(*key)) {
                Some(existing) => {
                    reshaped |= shape(existing) != shape(&list);
                    existing.replace(list);
                }
                None => keys.push(lists.insert(list)),
            }
        }
        reshaped
    }

    pub(crate) fn scene(&mut self, viewport: Option<Rect>, scale: f32, at: f64) -> Scene<'_> {
        let _scene = trace_span!("scene").entered();
        let at = at.max(self.model.time());
        if !self.stale {
            self.refresh(at);
        }
        self.emitted = 0;
        if self.stale || !self.reshaped.is_empty() {
            self.build(at);
        }
        self.sweep(viewport, scale, at);
        Scene {
            nodes: &self.nodes,
            effects: &self.effects,
            commands: &self.plan.commands,
            lists: &self.lists,
        }
    }

    fn refresh(&mut self, at: f64) {
        let Plan {
            places,
            index,
            linked,
            ..
        } = &mut self.plan;
        let live = self.touched.drain(..).chain(self.model.animated());
        let placed = live.filter_map(|id| index.get(id).copied());
        for node in placed.chain(linked.iter().copied()) {
            let place = &mut places[node as usize];
            if !place.refresh(&self.model, at) {
                self.reshaped.push(place.layer);
            }
        }
    }

    fn build(&mut self, at: f64) {
        let old = take(&mut self.plan);
        let drawn = take(&mut self.effects);
        let mut reusable = vec![!self.stale; old.places.len()];
        for id in self.reshaped.drain(..) {
            let mut node = old.index.get(id).copied().unwrap_or(ROOT);
            while let Some(kept) = reusable.get_mut(node as usize).filter(|kept| **kept) {
                *kept = false;
                node = old.places[node as usize].parent;
            }
        }
        self.touched.clear();
        let mut build = Build {
            model: &self.model,
            lists: &self.lists,
            keys: &self.keys,
            plan: &mut self.plan,
            effects: &mut self.effects,
            old: &old,
            drawn: &drawn,
            reusable: &reusable,
            copied: 0,
            at,
        };
        if let Some(root) = self.model.root() {
            build.visit(root, ROOT, None);
        }
        self.emitted = build.plan.commands.len() - build.copied;
        self.stale = false;
    }

    fn sweep(&mut self, viewport: Option<Rect>, scale: f32, at: f64) {
        let mut next_change = self.model.next_change(at);
        self.nodes.clear();
        for place in &self.plan.places {
            let parent = self.nodes.get(place.parent as usize).copied();
            let parent = parent.unwrap_or_default();
            let node = if place.inner {
                inside(&parent, scale)
            } else {
                let transform = place.local.then(&parent.transform);
                let scissor = match place.clip {
                    Some(clip) => {
                        let clip = device_rect(&parent.transform, &clip, scale);
                        Some(
                            parent
                                .scissor
                                .map_or(clip, |scissor| scissor.intersect(&clip)),
                        )
                    }
                    None => parent.scissor,
                };
                let offset = place.groups().then(|| {
                    (
                        (transform.tx * scale).round() as i32,
                        (transform.ty * scale).round() as i32,
                    )
                });
                Node {
                    transform,
                    opacity: place.opacity() * parent.opacity,
                    scissor,
                    offset,
                    fill: place.look.fill,
                    radii: place.look.radii,
                }
            };
            if let Some(ambient) = place.ambient.filter(|_| !place.exited)
                && self.shown(place, &parent, node.scissor, viewport, scale, at)
            {
                next_change = Some(next_change.map_or(ambient, |next| next.min(ambient)));
            }
            self.nodes.push(node);
        }
        for (effect, &(index, slot)) in self.effects.iter_mut().zip(&self.plan.effects) {
            let place = &self.plan.places[index as usize];
            let Some(layer) = self.model.layer(place.layer) else {
                continue;
            };
            if let Some(applied) = layer.effects.get(&slot) {
                *effect = effect_draw(&self.model, place, layer, (slot, applied), at);
            }
        }
        self.next_change = next_change;
    }

    fn shown(
        &self,
        place: &Place,
        parent: &Node,
        scissor: Option<Rect>,
        viewport: Option<Rect>,
        scale: f32,
        at: f64,
    ) -> bool {
        let bounds = match (scissor, viewport) {
            (Some(scissor), Some(viewport)) => Some(scissor.intersect(&viewport)),
            (scissor, viewport) => scissor.or(viewport),
        };
        let Some(layer) = self.model.layer(place.layer) else {
            return false;
        };
        bounds.is_none_or(|bounds| {
            !bounds.is_empty() && {
                let swept = self.subtree_bounds(place.layer, layer, &place.look, at, scale);
                !device_rect(&parent.transform, &swept, scale)
                    .intersect(&bounds)
                    .is_empty()
            }
        })
    }

    fn subtree_bounds(&self, id: LayerId, layer: &Layer, look: &Look, at: f64, scale: f32) -> Rect {
        let mut content = (layer.core.surface.is_some() || !layer.effects.is_empty())
            .then(|| layer.bounds())
            .filter(|rect| !rect.is_empty());
        let merge = |acc: &mut Option<Rect>, rect: Rect| {
            if !rect.is_empty() {
                *acc = Some(acc.map_or(rect, |prev| prev.union(&rect)));
            }
        };
        for key in self.keys.get(id).map_or(&[][..], Vec::as_slice) {
            if let Some(extent) = self.lists.get(*key).and_then(DrawList::extent) {
                merge(&mut content, extent);
            }
        }
        let nested = layer
            .nested
            .iter()
            .map(|nested| (nested.layer, nested.clip));
        let orphans = layer.orphans.iter().map(|orphan| (*orphan, None));
        for (child, clip) in nested.chain(orphans) {
            if let Some(inner) = self.model.layer(child)
                && !self.model.exited(child, inner, at)
            {
                let look = self.model.look(child, inner, at);
                let bounds = self.subtree_bounds(child, inner, &look, at, scale);
                merge(
                    &mut content,
                    clip.map_or(bounds, |clip| bounds.intersect(&clip)),
                );
            }
        }
        content.map_or(Rect::ZERO, |content| {
            let swept = self.model.swept_bounds(id, layer, content, &look.pose, at);
            let margin = self.model.effect_margin(id, layer, at, scale);
            if margin > 0.0 {
                swept.inflate(margin)
            } else {
                swept
            }
        })
    }
}

struct Build<'a> {
    model: &'a LayerModel,
    lists: &'a DrawLists,
    keys: &'a SecondaryMap<LayerId, Vec<ListKey>>,
    plan: &'a mut Plan,
    effects: &'a mut Vec<EffectDraw>,
    old: &'a Plan,
    drawn: &'a [EffectDraw],
    reusable: &'a [bool],
    copied: usize,
    at: f64,
}

impl<'a> Build<'a> {
    fn visit(&mut self, id: LayerId, parent: u32, clip: Option<Rect>) {
        let Some(layer) = self.model.layer(id) else {
            return;
        };
        if let Some(from) = self
            .kept(id)
            .filter(|from| self.old.places[*from].clip == clip)
        {
            return self.reuse(from, parent);
        }
        let node = self.plan.places.len();
        let span = (self.plan.commands.len(), self.plan.effects.len());
        let reads = self.fresh(id, layer, parent, clip);
        let plan = &mut *self.plan;
        plan.spans[node] = Span {
            last: plan.places.len() as u32 - 1,
            commands: [span.0, plan.commands.len()].map(|at| at as u32),
            effects: [span.1, plan.effects.len()].map(|at| at as u32),
            reads,
        };
    }

    fn kept(&self, id: LayerId) -> Option<usize> {
        let from = *self.old.index.get(id)? as usize;
        self.reusable.get(from).copied()?.then_some(from)
    }

    fn reuse(&mut self, from: usize, parent: u32) {
        let (old, plan) = (self.old, &mut *self.plan);
        let span = old.spans[from];
        let shift = |to: usize, from: u32| (to as u32).wrapping_sub(from);
        let nodes = shift(plan.places.len(), from as u32);
        let commands = shift(plan.commands.len(), span.commands[0]);
        let effects = shift(plan.effects.len(), span.effects[0]);
        let node = |at: u32| at.wrapping_add(nodes);
        let effect = |at: u32| at.wrapping_add(effects);
        let last = span.last as usize;
        for (at, (place, span)) in
            (from..=last).zip(old.places[from..=last].iter().zip(&old.spans[from..=last]))
        {
            let place = Place {
                parent: if at == from {
                    parent
                } else {
                    node(place.parent)
                },
                ..*place
            };
            if !place.inner {
                plan.index.insert(place.layer, plan.places.len() as u32);
            }
            plan.places.push(place);
            plan.spans.push(Span {
                last: node(span.last),
                commands: span.commands.map(|at| at.wrapping_add(commands)),
                effects: span.effects.map(effect),
                ..*span
            });
        }
        let linked = |bound: usize| old.linked.partition_point(|at| (*at as usize) < bound);
        let links = &old.linked[linked(from)..linked(last + 1)];
        plan.linked.extend(links.iter().map(|at| node(*at)));
        let [start, end] = span.commands.map(|at| at as usize);
        self.copied += end - start;
        plan.commands.extend(
            old.commands[start..end]
                .iter()
                .map(|command| match *command {
                    Command::Draw(draw) => Command::Draw(LayerDraw {
                        node: node(draw.node),
                        backdrop: draw.backdrop.map(effect),
                        ..draw
                    }),
                    Command::Group(group) => Command::Group(Group {
                        node: node(group.node),
                        effect: group.effect.map(effect),
                        ..group
                    }),
                    Command::Surface(surface) => Command::Surface(SurfaceDraw {
                        node: node(surface.node),
                        ..surface
                    }),
                }),
        );
        let [first, end] = span.effects.map(|at| at as usize);
        let staged = old.effects[first..end].iter();
        plan.effects
            .extend(staged.map(|(at, slot)| (node(*at), *slot)));
        self.effects.extend_from_slice(&self.drawn[first..end]);
    }

    fn fresh(&mut self, id: LayerId, layer: &Layer, parent: u32, clip: Option<Rect>) -> bool {
        let model = self.model;
        let node = self.plan.places.len() as u32;
        let mut place = Place {
            parent,
            clip,
            ..Place::new(self.model, id, layer, self.at)
        };
        let stages: Vec<(EffectSlot, &Applied)> = layer.stages().collect();
        let solo = !self.has_nested_backdrop(layer);
        place.grouping = if !stages.is_empty() || (layer.core.rasterize && solo) {
            Grouping::Always
        } else if solo && self.primitives(id, layer, 2) >= 2 {
            if place.fades(model) {
                Grouping::Translucent
            } else {
                Grouping::Able
            }
        } else {
            Grouping::Never
        };
        self.plan.index.insert(id, node);
        if layer.core.link.is_some() {
            self.plan.linked.push(node);
        }
        self.plan.places.push(place);
        self.plan.spans.push(Span::default());
        let backdrop = (layer.effects.get(&EffectSlot::Backdrop))
            .map(|applied| self.effect(node, layer, (EffectSlot::Backdrop, applied)));
        if let Grouping::Never | Grouping::Able = place.grouping {
            self.content(id, layer, node, backdrop);
            return !solo || reads(layer);
        }
        if backdrop.is_some() {
            let draw = LayerDraw {
                node,
                list: None,
                backdrop,
            };
            self.plan.commands.push(Command::Draw(draw));
        }
        let inner = node + 1;
        self.plan.places.push(Place {
            inner: true,
            parent: node,
            ambient: None,
            ..place
        });
        self.plan.spans.push(Span::default());
        let first = self.plan.commands.len();
        let groups = stages.len().max(1);
        for stage in (0..groups).rev() {
            let effect = stages
                .get(stage)
                .map(|stage| self.effect(node, layer, *stage));
            self.plan.commands.push(Command::Group(Group {
                node: if stage + 1 == groups { node } else { inner },
                key: (id.data().as_ffi() << STAGE_BITS) | stage as u64,
                effect,
                len: 0,
            }));
        }
        self.content(id, layer, inner, None);
        let end = self.plan.commands.len();
        for (index, command) in self.plan.commands[first..first + groups]
            .iter_mut()
            .enumerate()
        {
            if let Command::Group(group) = command {
                group.len = (end - first - index - 1) as u32;
            }
        }
        !solo || reads(layer)
    }

    fn content(&mut self, id: LayerId, layer: &Layer, node: u32, mut backdrop: Option<u32>) {
        let mut surface = layer.core.surface.map(|id| {
            Command::Surface(SurfaceDraw {
                node,
                id,
                bounds: layer.bounds(),
            })
        });
        let mut nested = layer.nested.iter().peekable();
        for (segment, key) in self.lists_of(id).iter().enumerate() {
            let empty = self.lists.get(*key).is_none_or(DrawList::is_empty);
            if !empty || backdrop.is_some() {
                let draw = LayerDraw {
                    node,
                    list: Some(*key),
                    backdrop: backdrop.take(),
                };
                self.plan.commands.push(Command::Draw(draw));
            }
            self.plan.commands.extend(surface.take());
            while let Some(nested) = nested.next_if(|nested| nested.segment <= segment) {
                self.visit(nested.layer, node, nested.clip);
            }
        }
        self.plan.commands.extend(surface);
        for nested in nested {
            self.visit(nested.layer, node, nested.clip);
        }
        for orphan in &layer.orphans {
            self.visit(*orphan, node, None);
        }
    }

    fn effect(&mut self, node: u32, layer: &Layer, stage: (EffectSlot, &Applied)) -> u32 {
        let index = self.plan.effects.len() as u32;
        let place = &self.plan.places[node as usize];
        let drawn = effect_draw(self.model, place, layer, stage, self.at);
        self.effects.push(drawn);
        self.plan.effects.push((node, stage.0));
        index
    }

    fn lists_of(&self, id: LayerId) -> &'a [ListKey] {
        self.keys.get(id).map_or(&[], Vec::as_slice)
    }

    fn children<'b>(&'b self, layer: &'b Layer) -> impl Iterator<Item = (LayerId, &'b Layer)> {
        let ids = layer
            .nested
            .iter()
            .map(|nested| &nested.layer)
            .chain(&layer.orphans);
        ids.filter_map(|id| Some((*id, self.model.layer(*id)?)))
    }

    fn primitives(&self, id: LayerId, layer: &Layer, limit: usize) -> usize {
        let lists = self
            .lists_of(id)
            .iter()
            .filter_map(|key| self.lists.get(*key));
        let mut count =
            lists.map(DrawList::len).sum::<usize>() + usize::from(layer.core.surface.is_some());
        for (child_id, child) in self.children(layer) {
            if count >= limit {
                break;
            }
            count += self.primitives(child_id, child, limit - count);
        }
        count
    }

    fn has_nested_backdrop(&self, layer: &Layer) -> bool {
        self.children(layer).any(|(id, child)| match self.kept(id) {
            Some(from) => self.old.spans[from].reads,
            None => reads(child) || self.has_nested_backdrop(child),
        })
    }
}

fn reads(layer: &Layer) -> bool {
    layer.effects.range(EffectSlot::Blend..).next().is_some()
}

fn effect_draw(
    model: &LayerModel,
    place: &Place,
    layer: &Layer,
    (slot, applied): (EffectSlot, &Applied),
    at: f64,
) -> EffectDraw {
    EffectDraw {
        effect: model.instance(place.layer, slot, applied, at),
        bounds: layer.bounds(),
        corner_radii: place.look.radii,
    }
}

fn inside(outer: &Node, scale: f32) -> Node {
    let Some((x, y)) = outer.offset else {
        return *outer;
    };
    let shift = Point::new(x as f32, y as f32);
    Node {
        transform: Affine {
            tx: (outer.transform.tx * scale - shift.x) / scale,
            ty: (outer.transform.ty * scale - shift.y) / scale,
            ..outer.transform
        },
        opacity: 1.0,
        scissor: outer
            .scissor
            .map(|scissor| scissor.translate(Point::new(-shift.x, -shift.y))),
        offset: Some((0, 0)),
        ..*outer
    }
}

fn shape(list: &DrawList) -> usize {
    list.len().min(2)
}
