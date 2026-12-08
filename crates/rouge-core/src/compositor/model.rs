use super::link::{Lead, Link};
use crate::animation::{
    Animated, Keyframes, LayerProp, LayoutTransition, Pose, RectFence, SpanFence, Spring, Timing,
};
use crate::motion::MotionMap;
use rouge_render::{Affine, Corners, EffectInstance, Point, Rect, Size, SurfaceId, blur_reach};
use rustc_hash::FxHashMap;
use slotmap::{SecondaryMap, SlotMap, new_key_type};
use std::collections::{BTreeMap, BTreeSet};
use std::iter::successors;
use std::mem::{replace, take};

const RUBBER_BAND: f32 = 0.25;
const BOUNCE: Spring = Spring::new(220.0, 30.0);
const CLOCK_PERIOD: f64 = 3600.0;
const FLIP: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const LINK_DEPTH: u8 = 8;

new_key_type! {
    pub(crate) struct LayerId;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct MotionId(pub(crate) u64);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollExtent {
    pub viewport: Size,
    pub content: Size,
}

impl ScrollExtent {
    pub fn max_offset(&self) -> Point {
        Point::new(
            (self.content.width - self.viewport.width).max(0.0),
            (self.content.height - self.viewport.height).max(0.0),
        )
    }

    pub fn clamp(&self, offset: Point) -> Point {
        let max = self.max_offset();
        Point::new(offset.x.clamp(0.0, max.x), offset.y.clamp(0.0, max.y))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ScrollState {
    pub(crate) offset: Point,
    pub(crate) extent: ScrollExtent,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LayerPose {
    pub(crate) translate: Point,
    pub(crate) scroll: Point,
    pub(crate) stretch: Size,
    pub(crate) scale: f32,
    pub(crate) rotate: f32,
    pub(crate) opacity: f32,
}

impl LayerPose {
    pub(crate) fn transform(&self, bounds: Rect) -> Affine {
        let offset = self.translate - self.scroll;
        self.shape(bounds)
            .then(&Affine::translate(offset.x, offset.y))
    }

    pub(crate) fn shape(&self, bounds: Rect) -> Affine {
        let spin =
            Affine::scale(self.scale, self.scale).then(&Affine::rotate(self.rotate.to_radians()));
        Affine::scale(self.stretch.width, self.stretch.height)
            .about(bounds.origin)
            .then(&spin.about(bounds.center()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum EffectSlot {
    Content(usize),
    Mask,
    Blend,
    Backdrop,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Nested {
    pub(crate) layer: LayerId,
    pub(crate) clip: Option<Rect>,
    pub(crate) segment: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Channel {
    Prop(LayerProp),
    Flip(usize),
    Scroll(usize),
    Effect(EffectSlot, usize),
    Ambient,
    Keyframes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Key {
    Layer(LayerId, Channel),
    Motion(MotionId),
}

#[derive(Clone, Debug)]
pub(crate) enum Track {
    Curve(Animated),
    Bound(MotionId, MotionMap),
    Keyframes(Keyframes, f64),
    Ambient,
}

impl Track {
    fn end(&self) -> Option<f64> {
        match self {
            Track::Curve(curve) => curve.end(),
            Track::Bound(..) => None,
            Track::Keyframes(keyframes, start) if keyframes.is_finished(f64::INFINITY) => {
                Some(start + f64::from(keyframes.length()))
            }
            Track::Keyframes(..) | Track::Ambient => Some(f64::INFINITY),
        }
    }

    fn done(&self, at: f64) -> bool {
        match self {
            Track::Curve(curve) => curve.end().is_some_and(|end| at >= end),
            Track::Keyframes(keyframes, start) => keyframes.is_finished((at - start).max(0.0)),
            Track::Bound(..) | Track::Ambient => false,
        }
    }

    fn next_change(&self, at: f64, ambient: bool) -> Option<f64> {
        let end = self.end().filter(|end| ambient || end.is_finite())?;
        let Track::Keyframes(keyframes, start) = self else {
            return (end > at).then_some(at);
        };
        let elapsed = (at - start).max(0.0);
        let next = keyframes.next_change(elapsed)?;
        Some(if next > elapsed { start + next } else { at })
    }
}

fn channels(
    tracks: &BTreeMap<Key, Track>,
    id: LayerId,
    first: Channel,
    last: Channel,
) -> impl Iterator<Item = (Channel, &Track)> {
    let range = tracks.range(Key::Layer(id, first)..);
    range.map_while(move |(key, track)| match *key {
        Key::Layer(layer, channel) if layer == id && channel <= last => Some((channel, track)),
        _ => None,
    })
}

fn tracks_of(
    tracks: &BTreeMap<Key, Track>,
    id: LayerId,
) -> impl Iterator<Item = (Channel, &Track)> {
    channels(
        tracks,
        id,
        Channel::Prop(LayerProp::TranslateX),
        Channel::Keyframes,
    )
}

fn flings(id: LayerId) -> [Key; 2] {
    [0, 1].map(|axis| Key::Layer(id, Channel::Scroll(axis)))
}

fn coast(offset: f32, velocity: f32, max: f32, at: f64) -> Animated {
    let mut curve = Animated::new(offset);
    curve.glide(velocity, if velocity > 0.0 { max } else { 0.0 }, BOUNCE, at);
    curve
}

fn release(offset: f32, velocity: f32, max: f32, at: f64) -> Animated {
    if offset < 0.0 || offset > max {
        let mut curve = Animated::new(offset);
        curve.fling(velocity, offset.clamp(0.0, max), BOUNCE, at);
        curve
    } else if max > 0.0 {
        coast(offset, velocity, max, at)
    } else {
        Animated::new(offset)
    }
}

fn carry(curve: &Animated, delta: f32, max: f32, at: f64) -> Animated {
    let (offset, velocity) = curve.state(at);
    if curve.is_gliding(at) {
        coast(offset + delta, velocity, max, at)
    } else {
        release(offset + delta, velocity, max, at)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Applied {
    pub(crate) effect: EffectInstance,
    clock: f64,
}

impl Applied {
    fn is_ambient(&self) -> bool {
        self.effect.clock().is_some()
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Core {
    parent: Option<LayerId>,
    frame: Option<Rect>,
    props: [f32; LayerProp::ALL.len()],
    transition: Option<Timing>,
    layout_transition: Option<LayoutTransition>,
    pub(crate) rasterize: bool,
    pub(crate) surface: Option<SurfaceId>,
    scroll: Option<ScrollState>,
    pub(crate) link: Option<(Lead, Link)>,
    pub(crate) exiting: bool,
}

impl Core {
    fn shape(&self) -> (Option<SurfaceId>, Option<Size>, bool, bool, bool) {
        let size = self.surface.and(self.frame).map(|frame| frame.size);
        let linked = self.link.is_some();
        (self.surface, size, self.rasterize, self.exiting, linked)
    }
}

impl Default for Core {
    fn default() -> Self {
        Core {
            parent: None,
            frame: None,
            props: LayerProp::ALL.map(LayerProp::initial),
            transition: None,
            layout_transition: None,
            rasterize: false,
            surface: None,
            scroll: None,
            link: None,
            exiting: false,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Layer {
    pub(crate) core: Core,
    pub(crate) effects: BTreeMap<EffectSlot, Applied>,
    pub(crate) nested: Vec<Nested>,
    pub(crate) orphans: Vec<LayerId>,
}

impl Layer {
    pub(crate) fn bounds(&self) -> Rect {
        Rect {
            origin: Point::ZERO,
            size: self.core.frame.unwrap_or_default().size,
        }
    }

    pub(crate) fn local(&self, pose: &LayerPose) -> Affine {
        let origin = self.core.frame.unwrap_or_default().origin;
        pose.transform(self.bounds())
            .then(&Affine::translate(origin.x, origin.y))
    }

    fn reshapes(&self, other: &Layer) -> bool {
        self.core.shape() != other.core.shape()
            || self.nested != other.nested
            || self.orphans != other.orphans
            || !self.effects.keys().eq(other.effects.keys())
    }

    pub(crate) fn stages(&self) -> impl Iterator<Item = (EffectSlot, &Applied)> {
        let stages = self.effects.range(..EffectSlot::Backdrop);
        stages.map(|(slot, applied)| (*slot, applied))
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Look {
    pub(crate) pose: LayerPose,
    pub(crate) fill: [f32; 4],
    pub(crate) radii: Corners,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct LayerDelta {
    time: f64,
    root: Option<LayerId>,
    settles: Option<f64>,
    layers: Vec<(LayerId, Option<Layer>)>,
    cores: Vec<(LayerId, Core)>,
    tracks: Vec<(Key, Option<Track>)>,
    motions: Vec<(MotionId, Option<f32>)>,
}

impl LayerDelta {
    pub(crate) fn is_empty(&self) -> bool {
        self.layers.is_empty()
            && self.cores.is_empty()
            && self.tracks.is_empty()
            && self.motions.is_empty()
    }
}

#[derive(Debug, Default)]
pub(crate) struct LayerChanges {
    pub(crate) removed: Vec<LayerId>,
    pub(crate) surfaces: Vec<(SurfaceId, bool)>,
    pub(crate) touched: Vec<LayerId>,
    pub(crate) reshaped: Vec<LayerId>,
    pub(crate) rerooted: bool,
}

#[derive(Default)]
pub(crate) struct LayerModel {
    now: f64,
    ids: SlotMap<LayerId, ()>,
    layers: SecondaryMap<LayerId, Layer>,
    motions: FxHashMap<MotionId, f32>,
    tracks: BTreeMap<Key, Track>,
    root: Option<LayerId>,
    surface_layers: usize,
    settles: Option<f64>,
    dirty: bool,
    touched: SecondaryMap<LayerId, bool>,
    touched_tracks: BTreeSet<Key>,
    touched_motions: BTreeSet<MotionId>,
}

impl LayerModel {
    pub(crate) fn apply(&mut self, delta: LayerDelta) -> LayerChanges {
        let mut changes = LayerChanges::default();
        let tracked = delta.tracks.iter().filter_map(|(key, _)| match key {
            Key::Layer(id, _) => Some(*id),
            Key::Motion(_) => None,
        });
        let cored = delta.cores.iter().map(|(id, _)| *id);
        changes.rerooted = delta.root != self.root;
        changes.touched = (delta.layers.iter().map(|(id, _)| *id))
            .chain(cored)
            .chain(tracked)
            .collect();
        for (id, layer) in delta.layers {
            let surface = layer.as_ref().and_then(|layer| layer.core.surface);
            let old = if let Some(layer) = layer {
                if self.layers.get(id).is_none_or(|old| old.reshapes(&layer)) {
                    changes.reshaped.push(id);
                }
                self.layers.insert(id, layer)
            } else {
                changes.reshaped.push(id);
                changes.removed.push(id);
                self.forget(id);
                self.layers.remove(id)
            };
            let was = old.and_then(|old| old.core.surface);
            self.resurface(was, surface, &mut changes);
        }
        for (id, core) in delta.cores {
            if let Some(layer) = self.layers.get_mut(id) {
                let was = replace(&mut layer.core, core);
                if was.shape() != core.shape() {
                    changes.reshaped.push(id);
                }
                self.resurface(was.surface, core.surface, &mut changes);
            }
        }
        for (key, track) in delta.tracks {
            match track {
                Some(track) => self.tracks.insert(key, track),
                None => self.tracks.remove(&key),
            };
        }
        for (id, motion) in delta.motions {
            match motion {
                Some(motion) => self.motions.insert(id, motion),
                None => self.motions.remove(&id),
            };
        }
        self.now = self.now.max(delta.time);
        self.root = delta.root;
        self.settles = delta.settles;
        changes
    }

    fn resurface(
        &mut self,
        was: Option<SurfaceId>,
        surface: Option<SurfaceId>,
        changes: &mut LayerChanges,
    ) {
        if was != surface {
            changes.surfaces.extend(was.map(|was| (was, false)));
            changes
                .surfaces
                .extend(surface.map(|surface| (surface, true)));
            self.surface_layers += usize::from(surface.is_some());
            self.surface_layers -= usize::from(was.is_some());
        }
    }

    pub(super) fn take_delta(&mut self) -> LayerDelta {
        let mut delta = LayerDelta {
            time: self.now,
            root: self.root,
            ..LayerDelta::default()
        };
        if take(&mut self.dirty) {
            self.settles = self.tracks.values().filter_map(Track::end).reduce(f64::max);
            for (id, whole) in self.touched.drain() {
                match self.layers.get(id) {
                    Some(layer) if !whole => delta.cores.push((id, layer.core)),
                    layer => delta.layers.push((id, layer.cloned())),
                }
            }
            let tracks = take(&mut self.touched_tracks).into_iter();
            delta.tracks = tracks
                .map(|key| (key, self.tracks.get(&key).cloned()))
                .collect();
            let motions = take(&mut self.touched_motions).into_iter();
            delta.motions = motions
                .map(|id| (id, self.motions.get(&id).copied()))
                .collect();
        }
        delta.settles = self.settles;
        delta
    }

    pub(crate) fn time(&self) -> f64 {
        self.now
    }

    pub(crate) fn is_animating(&self) -> bool {
        self.tracks.values().any(|track| track.end().is_some())
    }

    pub(super) fn has_motion(&self, id: MotionId) -> bool {
        self.motions.contains_key(&id)
    }

    pub(crate) fn is_moving(&self, id: MotionId) -> bool {
        self.tracks.contains_key(&Key::Motion(id))
    }

    pub(crate) fn has_surfaces(&self) -> bool {
        self.surface_layers > 0
    }

    pub(crate) fn root(&self) -> Option<LayerId> {
        self.root
    }

    pub(crate) fn pose(&self, id: LayerId, at: f64) -> Option<LayerPose> {
        let layer = self.layers.get(id)?;
        Some(self.look(id, layer, at).pose)
    }

    pub(crate) fn scroll(&self, id: LayerId, at: f64) -> Option<ScrollState> {
        let scroll = self.layers.get(id)?.core.scroll?;
        let offset = self.scroll_offset(id, at)?;
        Some(ScrollState { offset, ..scroll })
    }

    pub(crate) fn scroll_crossing(&self, id: LayerId, fence: RectFence, at: f64) -> Option<f64> {
        if !fence.contains(self.scroll_offset(id, at)?) {
            return Some(at);
        }
        let spans = flings(id).into_iter().zip([fence.x, fence.y]);
        let exits = spans.filter_map(|(key, span)| self.running(key)?.exit(span, at));
        exits.reduce(f64::min)
    }

    pub(crate) fn origin_crossing(
        &self,
        layer: LayerId,
        origin: Point,
        fence: RectFence,
        at: f64,
    ) -> Option<f64> {
        let chain = || successors(Some(layer), |id| self.layers.get(*id)?.core.parent);
        let mut moving = chain().filter(|id| self.is_layer_moving(*id));
        let mover = moving.next()?;
        let rigid = chain().all(|id| {
            self.pose(id, at)
                .is_some_and(|pose| pose.scale == 1.0 && pose.rotate == 0.0)
        });
        let flung = self.layers.get(mover)?.core.link.is_none()
            && tracks_of(&self.tracks, mover).all(|(channel, track)| {
                matches!(
                    channel,
                    Channel::Scroll(_) | Channel::Effect(..) | Channel::Ambient
                ) || track.done(at)
            });
        if moving.next().is_some() || !rigid || !flung {
            return Some(at);
        }
        let scroll = self.scroll_offset(mover, at)?;
        let reach = |span: SpanFence, origin: f32, scroll: f32| {
            SpanFence::between(scroll + origin - span.hi, scroll + origin - span.lo)
        };
        let fence = RectFence {
            x: reach(fence.x, origin.x, scroll.x),
            y: reach(fence.y, origin.y, scroll.y),
        };
        self.scroll_crossing(mover, fence, at)
    }

    pub(crate) fn scroll_offset(&self, id: LayerId, at: f64) -> Option<Point> {
        self.layers.get(id)?.core.scroll?;
        let [x, y] = flings(id).map(|key| self.value(key, at));
        Some(Point::new(x, y))
    }

    pub(crate) fn to_window(&self, id: LayerId, at: f64) -> Option<Affine> {
        self.world(id, at, 0, false)
    }

    fn world(&self, id: LayerId, at: f64, depth: u8, resting: bool) -> Option<Affine> {
        let mut transform = Affine::IDENTITY;
        let mut current = Some(id);
        while let Some(layer_id) = current {
            let layer = self.layers.get(layer_id)?;
            let mut pose = self.posed(layer_id, layer, at, depth).pose;
            if resting && !layer.core.exiting {
                let rest = |prop: LayerProp, value: f32| {
                    let key = Key::Layer(layer_id, Channel::Prop(prop));
                    match self.tracks.get(&key) {
                        Some(Track::Curve(_)) => layer.core.props[prop as usize],
                        _ => value,
                    }
                };
                pose.scale = rest(LayerProp::Scale, pose.scale);
                pose.rotate = rest(LayerProp::Rotate, pose.rotate);
            }
            transform = transform.then(&layer.local(&pose));
            current = layer.core.parent;
        }
        Some(transform)
    }

    pub(crate) fn motion(&self, id: MotionId, at: f64) -> Option<f32> {
        (self.has_motion(id)).then(|| self.value(Key::Motion(id), at))
    }

    pub(crate) fn is_layer_moving(&self, id: LayerId) -> bool {
        self.moving_within(id, 0)
    }

    fn moving_within(&self, id: LayerId, depth: u8) -> bool {
        self.layers.get(id).is_some_and(|layer| {
            tracks_of(&self.tracks, id).any(|(_, track)| match track {
                Track::Bound(motion, _) => self.is_moving(*motion),
                _ => track.end().is_some(),
            }) || layer
                .core
                .link
                .filter(|_| depth < LINK_DEPTH)
                .is_some_and(|(lead, _)| self.lead_moving(lead, depth + 1))
        })
    }

    fn lead_moving(&self, Lead(layer, _): Lead, depth: u8) -> bool {
        let mut current = Some(layer);
        while let Some(id) = current {
            if self.moving_within(id, depth) {
                return true;
            }
            current = self.layers.get(id).and_then(|layer| layer.core.parent);
        }
        false
    }

    pub(crate) fn layer_rest(&self, id: LayerId) -> Option<f64> {
        let ends = tracks_of(&self.tracks, id).map(|(_, track)| track.end());
        ends.map(|end| end.unwrap_or(f64::INFINITY))
            .reduce(f64::max)
    }

    pub(crate) fn rests_at(&self) -> Option<f64> {
        let ends = self.tracks.values().filter_map(Track::end);
        ends.filter(|end| end.is_finite()).reduce(f64::max)
    }

    pub(crate) fn next_change(&self, since: f64) -> Option<f64> {
        self.settles.filter(|end| *end > since)?;
        (self.tracks.values())
            .filter_map(|track| track.next_change(since, false))
            .reduce(f64::min)
    }

    pub(crate) fn has_ambient(&self) -> bool {
        self.settles.is_some_and(f64::is_infinite)
    }

    pub(crate) fn motion_end(&self, id: MotionId) -> Option<f64> {
        self.tracks.get(&Key::Motion(id))?.end()
    }

    pub(crate) fn layer(&self, id: LayerId) -> Option<&Layer> {
        self.layers.get(id)
    }

    pub(crate) fn fading(&self, id: LayerId) -> bool {
        let opacity = Key::Layer(id, Channel::Prop(LayerProp::Opacity));
        self.tracks.contains_key(&opacity)
    }

    pub(crate) fn animated(&self) -> impl Iterator<Item = LayerId> + '_ {
        let mut last = None;
        self.tracks.keys().filter_map(move |key| match *key {
            Key::Layer(id, _) if last.replace(id) != Some(id) => Some(id),
            _ => None,
        })
    }

    pub(crate) fn look(&self, id: LayerId, layer: &Layer, at: f64) -> Look {
        self.posed(id, layer, at, 0)
    }

    fn posed(&self, id: LayerId, layer: &Layer, at: f64, depth: u8) -> Look {
        let (props, [x, y, width, height]) = self.values(id, layer, at);
        let value = |prop: LayerProp| props[prop as usize];
        let mut pose = LayerPose {
            translate: Point::new(
                value(LayerProp::TranslateX) + x,
                value(LayerProp::TranslateY) + y,
            ),
            scroll: self.scroll_offset(id, at).unwrap_or(Point::ZERO),
            stretch: Size::new(width, height),
            scale: value(LayerProp::Scale),
            rotate: value(LayerProp::Rotate),
            opacity: value(LayerProp::Opacity).clamp(0.0, 1.0),
        };
        pose.translate = pose.translate + self.follow(layer, at, depth);
        let [top_left, top_right, bottom_right, bottom_left] =
            LayerProp::RADII.map(|prop| value(prop).max(0.0));
        Look {
            pose,
            fill: LayerProp::FILL.map(value),
            radii: Corners {
                top_left,
                top_right,
                bottom_right,
                bottom_left,
            },
        }
    }

    fn follow(&self, layer: &Layer, at: f64, depth: u8) -> Point {
        let Some((Lead(source, rect), link)) = layer.core.link.filter(|_| depth < LINK_DEPTH)
        else {
            return Point::ZERO;
        };
        if !link.is_spatial() {
            let scroll = self.scroll_offset(source, at);
            let size = layer.core.frame.unwrap_or_default().size;
            return scroll.map_or(Point::ZERO, |scroll| link.scrolled(scroll, rect, size));
        }
        let parent = |resting| {
            (layer.core.parent)
                .and_then(|id| self.world(id, at, depth + 1, resting))
                .unwrap_or(Affine::IDENTITY)
        };
        let inverse = |world: Affine| world.inverse().unwrap_or(Affine::IDENTITY);
        let (posed, resting) = (parent(false), parent(true));
        let target = self
            .world(source, at, depth + 1, false)
            .map(|world| world.apply_rect(&rect));
        let target = inverse(resting).apply_rect(&target.unwrap_or(Rect::ZERO));
        let frame = layer.core.frame.unwrap_or_default();
        let origin = link.origin(target, frame.size);
        let origin = if posed == resting {
            origin
        } else {
            inverse(posed).apply(resting.apply(origin))
        };
        origin - frame.origin
    }

    fn values(
        &self,
        id: LayerId,
        layer: &Layer,
        at: f64,
    ) -> ([f32; LayerProp::ALL.len()], [f32; 4]) {
        let (mut props, mut flip) = (layer.core.props, FLIP);
        for (channel, track) in tracks_of(&self.tracks, id) {
            match (channel, track) {
                (Channel::Prop(prop), Track::Curve(curve)) => {
                    props[prop as usize] = curve.value(at);
                }
                (Channel::Prop(prop), Track::Bound(motion, map)) => {
                    props[prop as usize] =
                        (self.motion(*motion, at)).map_or(prop.initial(), |value| map.apply(value));
                }
                (Channel::Flip(axis), Track::Curve(curve)) => flip[axis] = curve.value(at),
                (Channel::Keyframes, Track::Keyframes(keyframes, start)) => {
                    let progress = keyframes.progress((at - start).max(0.0));
                    for prop in LayerProp::ALL {
                        if let Some(value) = keyframes.sample(prop, progress) {
                            props[prop as usize] = value;
                        }
                    }
                }
                _ => {}
            }
        }
        (props, flip)
    }

    pub(crate) fn instance(
        &self,
        id: LayerId,
        slot: EffectSlot,
        applied: &Applied,
        at: f64,
    ) -> EffectInstance {
        let mut values = *applied.effect.values();
        let (first, last) = (Channel::Effect(slot, 0), Channel::Effect(slot, usize::MAX));
        for (channel, track) in channels(&self.tracks, id, first, last) {
            if let (Channel::Effect(_, index), Track::Curve(curve)) = (channel, track) {
                values[index] = curve.value(at);
            }
        }
        let elapsed = (at - applied.clock).max(0.0) % CLOCK_PERIOD;
        applied.effect.with_values(values).at(elapsed as f32)
    }

    pub(crate) fn effect_margin(&self, id: LayerId, layer: &Layer, at: f64, scale: f32) -> f32 {
        let scale = if scale > 0.0 { scale } else { 1.0 };
        let mut content = 0.0_f32;
        let mut backdrop = 0.0_f32;
        for (slot, applied) in &layer.effects {
            let instance = self.instance(id, *slot, applied, at);
            let reach = blur_reach(instance.content_blur() * scale) / scale;
            let spread = instance.margin().max(0.0) + reach;
            if *slot == EffectSlot::Backdrop {
                backdrop = backdrop.max(spread);
            } else {
                content += spread;
            }
        }
        content.max(backdrop)
    }

    pub(crate) fn swept_bounds(
        &self,
        id: LayerId,
        layer: &Layer,
        content: Rect,
        pose: &LayerPose,
        at: f64,
    ) -> Rect {
        let kf = match self.tracks.get(&Key::Layer(id, Channel::Keyframes)) {
            Some(Track::Keyframes(kf, start)) => Some((kf, kf.progress((at - start).max(0.0)))),
            _ => None,
        };
        let range = |prop, current: f32| match kf
            .and_then(|(kf, progress)| Some((kf.range(prop)?, kf.sample(prop, progress)?)))
        {
            Some(((lo, hi), sampled)) => (current + lo - sampled, current + hi - sampled),
            None => (current, current),
        };
        let (tx, ty) = (
            range(LayerProp::TranslateX, pose.translate.x),
            range(LayerProp::TranslateY, pose.translate.y),
        );
        let scale = kf
            .and_then(|(kf, _)| kf.range(LayerProp::Scale))
            .map_or(pose.scale.abs(), |(lo, hi)| lo.abs().max(hi.abs()));
        let rotates =
            pose.rotate != 0.0 || kf.is_some_and(|(kf, _)| kf.range(LayerProp::Rotate).is_some());
        let pivot = layer.bounds().center();
        let (sx, sy) = (pose.stretch.width, pose.stretch.height);
        let (x0, x1) = (
            (content.origin.x * sx - pivot.x) * scale,
            (content.max().x * sx - pivot.x) * scale,
        );
        let (y0, y1) = (
            (content.origin.y * sy - pivot.y) * scale,
            (content.max().y * sy - pivot.y) * scale,
        );
        let (mut min, mut max) = (
            Point::new(x0.min(x1), y0.min(y1)),
            Point::new(x0.max(x1), y0.max(y1)),
        );
        if rotates {
            let r = min
                .x
                .abs()
                .max(max.x.abs())
                .hypot(min.y.abs().max(max.y.abs()));
            (min, max) = (Point::new(-r, -r), Point::new(r, r));
        }
        let base = layer.core.frame.unwrap_or_default().origin + pivot - pose.scroll;
        Rect::from_min_max(
            base + Point::new(tx.0, ty.0) + min,
            base + Point::new(tx.1, ty.1) + max,
        )
    }

    pub(crate) fn ambient_next_change(&self, id: LayerId, at: f64) -> Option<f64> {
        let forever =
            tracks_of(&self.tracks, id).filter(|(_, track)| track.end() == Some(f64::INFINITY));
        forever
            .filter_map(|(_, track)| track.next_change(at, true))
            .reduce(f64::min)
    }

    pub(crate) fn exited(&self, id: LayerId, layer: &Layer, at: f64) -> bool {
        layer.core.exiting
            && self
                .prop_curves(id)
                .all(|curve| curve.end().is_none_or(|end| end <= at))
    }

    fn prop_curves(&self, id: LayerId) -> impl Iterator<Item = &Animated> {
        let (first, last) = (LayerProp::TranslateX, LayerProp::RadiusBottomLeft);
        let props = channels(&self.tracks, id, Channel::Prop(first), Channel::Prop(last));
        props.filter_map(|(_, track)| match track {
            Track::Curve(curve) => Some(curve),
            _ => None,
        })
    }

    fn running(&self, key: Key) -> Option<Animated> {
        match self.tracks.get(&key)? {
            Track::Curve(curve) => Some(*curve),
            _ => None,
        }
    }

    fn rest(&self, key: Key) -> f32 {
        let layer = match key {
            Key::Layer(id, _) => self.layers.get(id),
            Key::Motion(id) => return self.motions.get(&id).copied().unwrap_or_default(),
        };
        match (key, layer) {
            (Key::Layer(id, Channel::Prop(prop)), Some(layer)) => match self.tracks.get(&key) {
                Some(Track::Bound(..)) => self.values(id, layer, self.now).0[prop as usize],
                _ => layer.core.props[prop as usize],
            },
            (Key::Layer(_, Channel::Flip(axis)), _) => FLIP[axis],
            (Key::Layer(_, Channel::Scroll(axis)), Some(layer)) => layer
                .core
                .scroll
                .map_or(0.0, |scroll| scroll.offset.to_array()[axis]),
            (Key::Layer(_, Channel::Effect(slot, index)), Some(layer)) => {
                (layer.effects.get(&slot)).map_or(0.0, |applied| applied.effect.values()[index])
            }
            _ => 0.0,
        }
    }

    fn rest_mut(&mut self, key: Key) -> Option<&mut f32> {
        match key {
            Key::Layer(id, Channel::Prop(prop)) => {
                Some(&mut self.layers.get_mut(id)?.core.props[prop as usize])
            }
            Key::Layer(id, Channel::Scroll(axis)) => {
                let offset = &mut self.layers.get_mut(id)?.core.scroll.as_mut()?.offset;
                Some(if axis == 0 {
                    &mut offset.x
                } else {
                    &mut offset.y
                })
            }
            Key::Motion(id) => self.motions.get_mut(&id),
            Key::Layer(..) => None,
        }
    }

    fn value(&self, key: Key, at: f64) -> f32 {
        (self.running(key)).map_or_else(|| self.rest(key), |curve| curve.value(at))
    }

    fn put(&mut self, key: Key, track: Option<Track>) -> Option<Track> {
        let old = match track {
            Some(track) => self.tracks.insert(key, track),
            None => self.tracks.remove(&key),
        };
        if old.is_some() || self.tracks.contains_key(&key) {
            self.touched_tracks.insert(key);
        }
        old
    }

    fn retarget(&mut self, key: Key, f: impl FnOnce(&mut Animated, f64)) -> bool {
        let mut curve = self
            .running(key)
            .unwrap_or_else(|| Animated::new(self.rest(key)));
        f(&mut curve, self.now);
        if let Some(rest) = self.rest_mut(key) {
            *rest = curve.target();
        }
        let running = curve.is_animating();
        self.put(key, running.then_some(Track::Curve(curve)));
        running
    }

    fn glide(&mut self, id: LayerId, axis: usize, delta: f32, timing: Timing) {
        if delta != 0.0 {
            self.retarget(Key::Layer(id, Channel::Flip(axis)), |flip, at| {
                flip.shift(delta, at);
                flip.animate_to(0.0, timing, at);
            });
        }
    }

    fn mark(&mut self, id: LayerId, whole: bool) {
        let whole = whole || self.touched.get(id).copied().unwrap_or(false);
        self.touched.insert(id, whole);
    }

    fn touch(&mut self, id: LayerId, whole: bool) {
        self.dirty = true;
        self.mark(id, whole);
    }

    fn update(&mut self, id: LayerId, f: impl FnOnce(&mut Self, f64)) {
        if !self.layers.contains_key(id) {
            return;
        }
        f(self, self.now);
        self.touch(id, false);
    }

    fn edit(&mut self, id: LayerId, f: impl FnOnce(&mut Core)) {
        self.update(id, |model, _| f(&mut model.layers[id].core));
    }

    fn bake(&mut self, id: LayerId, keyframes: &Keyframes, progress: f32) {
        for prop in LayerProp::ALL {
            if let Some(value) = keyframes.sample(prop, progress) {
                let key = Key::Layer(id, Channel::Prop(prop));
                self.retarget(key, |curve, _| *curve = Animated::new(value));
            }
        }
        self.mark(id, false);
    }

    pub(crate) fn create_layer(&mut self) -> LayerId {
        let id = self.ids.insert(());
        self.layers.insert(id, Layer::default());
        self.touch(id, true);
        id
    }

    pub(crate) fn set_root(&mut self, id: LayerId) {
        self.root = Some(id);
    }

    pub(crate) fn set_prop(&mut self, id: LayerId, prop: LayerProp, value: f32, animate: bool) {
        self.update(id, |model, _| {
            let transition = model.layers[id].core.transition.filter(|_| animate);
            model.retarget(
                Key::Layer(id, Channel::Prop(prop)),
                |curve, at| match transition {
                    Some(timing) => curve.animate_to(value, timing, at),
                    None => *curve = Animated::new(value),
                },
            );
        });
    }

    pub(crate) fn binding(&self, id: LayerId, prop: LayerProp) -> Option<(MotionId, MotionMap)> {
        match self.tracks.get(&Key::Layer(id, Channel::Prop(prop)))? {
            Track::Bound(motion, map) => Some((*motion, *map)),
            _ => None,
        }
    }

    pub(crate) fn is_bound(&self, id: LayerId) -> bool {
        tracks_of(&self.tracks, id).any(|(_, track)| matches!(track, Track::Bound(..)))
    }

    pub(crate) fn bind_mapped(
        &mut self,
        id: LayerId,
        prop: LayerProp,
        motion: MotionId,
        map: MotionMap,
    ) {
        self.update(id, |model, _| {
            let key = Key::Layer(id, Channel::Prop(prop));
            model.put(key, Some(Track::Bound(motion, map)));
        });
    }

    pub(crate) fn set_transition(&mut self, id: LayerId, timing: Option<Timing>) {
        self.edit(id, |core| core.transition = timing);
    }

    pub(crate) fn set_layout_transition(
        &mut self,
        id: LayerId,
        transition: Option<LayoutTransition>,
    ) {
        self.edit(id, |core| core.layout_transition = transition);
    }

    pub(crate) fn animate(&mut self, id: LayerId, keyframes: Keyframes) {
        self.update(id, |model, at| {
            let start = keyframes.start(at);
            let key = Key::Layer(id, Channel::Keyframes);
            model.put(key, Some(Track::Keyframes(keyframes, start)));
        });
    }

    pub(crate) fn set_effect(
        &mut self,
        id: LayerId,
        slot: EffectSlot,
        effect: Option<EffectInstance>,
        animate: bool,
    ) {
        if effect.is_none()
            && self
                .layers
                .get(id)
                .is_some_and(|layer| !layer.effects.contains_key(&slot))
        {
            return;
        }
        self.update(id, |model, at| {
            let layer = &model.layers[id];
            let transition = layer.core.transition.filter(|_| animate);
            let running = (layer.effects.get(&slot).copied())
                .filter(|applied| effect.is_some_and(|effect| applied.effect.same_shader(&effect)));
            let values = (0..EffectInstance::VALUES)
                .map(|index| Key::Layer(id, Channel::Effect(slot, index)));
            match (running, transition, effect) {
                (Some(_), Some(timing), Some(effect)) => {
                    for (key, target) in values.zip(*effect.values()) {
                        model.retarget(key, |value, at| value.animate_to(target, timing, at));
                    }
                }
                _ => {
                    for key in values {
                        model.put(key, None);
                    }
                }
            }
            let clock = running.map_or(at, |applied| applied.clock);
            let effects = &mut model.layers[id].effects;
            match effect {
                Some(effect) => effects.insert(slot, Applied { effect, clock }),
                None => effects.remove(&slot),
            };
            let ambient = effects.values().any(Applied::is_ambient);
            model.put(
                Key::Layer(id, Channel::Ambient),
                ambient.then_some(Track::Ambient),
            );
            model.touch(id, true);
        });
    }

    pub(crate) fn set_rasterize(&mut self, id: LayerId, rasterize: bool) {
        self.edit(id, |core| core.rasterize = rasterize);
    }

    pub(crate) fn set_surface(&mut self, id: LayerId, surface: Option<SurfaceId>) {
        self.update(id, |model, _| {
            let was = replace(&mut model.layers[id].core.surface, surface);
            model.surface_layers += usize::from(surface.is_some());
            model.surface_layers -= usize::from(was.is_some());
        });
    }

    pub(crate) fn set_link(&mut self, id: LayerId, link: Option<(Lead, Link)>, animate: bool) {
        self.update(id, |model, at| {
            let before = model.follow(&model.layers[id], at, 0);
            let core = &mut model.layers[id].core;
            let spatial =
                |link: Option<(Lead, Link)>| link.is_some_and(|(_, link)| link.is_spatial());
            let glide =
                (core.layout_transition).filter(|_| animate && spatial(core.link) && spatial(link));
            core.link = link;
            let Some(transition) = glide else {
                return;
            };
            let moved = before - model.follow(&model.layers[id], at, 0);
            model.glide(id, 0, moved.x, transition.timing);
            model.glide(id, 1, moved.y, transition.timing);
        });
    }

    pub(crate) fn freeze_link(&mut self, id: LayerId) {
        let spatial = (self.layers.get(id))
            .and_then(|layer| layer.core.link)
            .is_some_and(|(_, link)| link.is_spatial());
        if !spatial {
            return;
        }
        self.update(id, |model, at| {
            let offset = model.follow(&model.layers[id], at, 0);
            model.layers[id].core.link = None;
            let axes = [
                (LayerProp::TranslateX, offset.x),
                (LayerProp::TranslateY, offset.y),
            ];
            for (prop, by) in axes {
                let key = Key::Layer(id, Channel::Prop(prop));
                model.retarget(key, |curve, at| {
                    *curve = Animated::new(curve.value(at) + by);
                });
            }
        });
    }

    pub(crate) fn set_frame(&mut self, id: LayerId, frame: Rect) {
        self.update(id, |model, _| {
            let core = &mut model.layers[id].core;
            let placed = core.frame.replace(frame).filter(|old| !old.is_empty());
            let (Some(old), Some(transition)) = (placed, core.layout_transition) else {
                return;
            };
            let pinned = core.link.is_some_and(|(_, link)| link.is_spatial());
            let (moved, timing) = (old.origin - frame.origin, transition.timing);
            if !pinned {
                model.glide(id, 0, moved.x, timing);
                model.glide(id, 1, moved.y, timing);
            }
            let sizes = [
                (old.size.width, frame.size.width),
                (old.size.height, frame.size.height),
            ];
            for (axis, (old, new)) in [2, 3].into_iter().zip(sizes) {
                if transition.size && old > 0.0 && new > 0.0 && old != new {
                    model.retarget(Key::Layer(id, Channel::Flip(axis)), |flip, at| {
                        flip.stretch(old / new, at);
                        flip.animate_to(1.0, timing, at);
                    });
                }
            }
        });
    }

    pub(crate) fn set_parent(&mut self, id: LayerId, parent: Option<LayerId>) {
        if (self.layers.get(id)).is_some_and(|layer| layer.core.parent != parent) {
            self.edit(id, |core| core.parent = parent);
        }
    }

    pub(crate) fn rebase_frame(&mut self, id: LayerId, frame: Rect) {
        self.edit(id, |core| core.frame = Some(frame));
    }

    pub(super) fn set_nested(&mut self, id: LayerId, nested: Vec<Nested>) {
        let held = |model: &Self| {
            let layers = &model.layers;
            let adopted = |child: &Nested| {
                (layers.get(child.layer)).is_some_and(|layer| layer.core.parent == Some(id))
            };
            (layers.get(id)).is_some_and(|layer| layer.nested == nested)
                && nested.iter().all(adopted)
        };
        if held(self) {
            return;
        }
        self.update(id, |model, _| {
            let layers = &mut model.layers;
            let leaving = |old: &&Nested| {
                (layers.get(old.layer)).is_some_and(|c| c.core.exiting && c.core.parent == Some(id))
                    && nested.iter().all(|new| new.layer != old.layer)
            };
            let orphans: Vec<_> = (layers[id].nested.iter())
                .filter(leaving)
                .map(|old| old.layer)
                .collect();
            let mut adopted = Vec::new();
            for child in &nested {
                if let Some(layer) = layers.get_mut(child.layer)
                    && layer.core.parent.replace(id) != Some(id)
                {
                    adopted.push(child.layer);
                }
            }
            layers[id].nested = nested;
            layers[id].orphans.extend(orphans);
            for child in adopted {
                model.mark(child, false);
            }
            model.touch(id, true);
        });
    }

    fn flinging(&self, id: LayerId) -> bool {
        flings(id).iter().any(|key| self.tracks.contains_key(key))
    }

    fn scroll_rest(&mut self, id: LayerId, offset: impl FnOnce(ScrollState) -> Point) {
        self.update(id, |model, _| {
            for key in flings(id) {
                model.retarget(key, |fling, at| *fling = Animated::new(fling.value(at)));
            }
            if let Some(scroll) = model.layers[id].core.scroll.as_mut() {
                scroll.offset = offset(*scroll);
            }
        });
    }

    pub(crate) fn set_scroll_extent(&mut self, id: LayerId, viewport: Size, content: Size) {
        self.update(id, |model, at| {
            let flinging = model.flinging(id);
            let scroll = model.layers[id].core.scroll.get_or_insert_default();
            scroll.extent = ScrollExtent { viewport, content };
            if !flinging {
                scroll.offset = scroll.extent.clamp(scroll.offset);
                return;
            }
            for (key, max) in flings(id)
                .into_iter()
                .zip(scroll.extent.max_offset().to_array())
            {
                if model.running(key).is_some_and(|fling| fling.is_gliding(at)) {
                    model.retarget(key, |fling, at| {
                        let (offset, velocity) = fling.state(at);
                        *fling = release(offset, velocity, max, at);
                    });
                }
            }
        });
    }

    pub(crate) fn scroll_by(&mut self, id: LayerId, delta: Point) {
        self.scroll_rest(id, |scroll| scroll.extent.clamp(scroll.offset + delta));
    }

    pub(crate) fn scroll_to(&mut self, id: LayerId, offset: Point) {
        self.scroll_rest(id, |scroll| scroll.extent.clamp(offset));
    }

    pub(crate) fn scroll_carry(&mut self, id: LayerId, delta: Point) -> bool {
        let mut carried = false;
        self.update(id, |model, _| {
            let scroll = model.layers[id].core.scroll;
            let Some(scroll) = scroll.filter(|_| model.flinging(id)) else {
                return;
            };
            let axes = flings(id).into_iter().zip(delta.to_array());
            for ((key, delta), max) in axes.zip(scroll.extent.max_offset().to_array()) {
                model.retarget(key, |fling, at| {
                    *fling = if fling.is_animating() {
                        carry(fling, delta, max, at)
                    } else {
                        Animated::new(fling.value(at) + delta)
                    };
                });
            }
            carried = true;
        });
        carried
    }

    pub(crate) fn scroll_drag(&mut self, id: LayerId, delta: Point) {
        self.scroll_rest(id, |scroll| {
            let (max, viewport) = (scroll.extent.max_offset(), scroll.extent.viewport);
            let pull = |offset: f32, delta: f32, max: f32, extent: f32| {
                if max <= 0.0 {
                    return offset;
                }
                let over = (-offset).max(offset - max).max(0.0);
                let outward = (offset <= 0.0 && delta < 0.0) || (offset >= max && delta > 0.0);
                let give = 1.0 + over / (RUBBER_BAND * extent.max(1.0));
                offset
                    + if outward {
                        delta / (give * give)
                    } else {
                        delta
                    }
            };
            Point::new(
                pull(scroll.offset.x, delta.x, max.x, viewport.width),
                pull(scroll.offset.y, delta.y, max.y, viewport.height),
            )
        });
    }

    pub(crate) fn scroll_release(&mut self, id: LayerId, velocity: Point) {
        self.update(id, |model, _| {
            let Some(scroll) = model.layers[id].core.scroll else {
                return;
            };
            let axes = flings(id).into_iter().zip(velocity.to_array());
            for ((key, velocity), max) in axes.zip(scroll.extent.max_offset().to_array()) {
                model.retarget(key, |fling, at| {
                    *fling = release(fling.value(at), velocity, max, at);
                });
            }
        });
    }

    pub(crate) fn enter(&mut self, id: LayerId, from: Pose, timing: Timing) {
        self.update(id, |model, _| {
            for (prop, value) in from.iter() {
                model.retarget(Key::Layer(id, Channel::Prop(prop)), |curve, at| {
                    let target = curve.target();
                    *curve = Animated::new(value);
                    curve.animate_to(target, timing, at);
                });
            }
        });
    }

    pub(crate) fn exit(&mut self, id: LayerId, to: Pose, timing: Timing) {
        if !self.layers.contains_key(id) {
            return;
        }
        let keyed = self.put(Key::Layer(id, Channel::Keyframes), None);
        if let Some(Track::Keyframes(keyframes, start)) = keyed {
            self.bake(
                id,
                &keyframes,
                keyframes.progress((self.now - start).max(0.0)),
            );
        }
        for prop in LayerProp::ALL {
            let key = Key::Layer(id, Channel::Prop(prop));
            if let Some(Track::Bound(..)) = self.tracks.get(&key) {
                self.retarget(key, |_, _| {});
            }
        }
        for (prop, value) in to.iter() {
            self.retarget(Key::Layer(id, Channel::Prop(prop)), |curve, at| {
                curve.animate_to(value, timing, at);
            });
        }
        if self.prop_curves(id).next().is_none() {
            self.remove_subtree(id);
        } else {
            self.layers[id].core.exiting = true;
            self.touch(id, false);
        }
    }

    fn moved(&mut self, id: MotionId) {
        self.dirty = true;
        self.touched_motions.insert(id);
    }

    pub(crate) fn create_motion(&mut self, id: MotionId, value: f32) {
        self.motions.insert(id, value);
        self.put(Key::Motion(id), None);
        self.moved(id);
    }

    pub(super) fn remove_motion(&mut self, id: MotionId) {
        self.motions.remove(&id);
        self.put(Key::Motion(id), None);
        self.moved(id);
    }

    pub(super) fn drive_motion(
        &mut self,
        id: MotionId,
        drive: impl FnOnce(&mut Animated, f64),
    ) -> bool {
        if !self.motions.contains_key(&id) {
            return false;
        }
        let moving = self.retarget(Key::Motion(id), drive);
        self.moved(id);
        moving
    }

    fn forget(&mut self, id: LayerId) {
        let keys: Vec<Key> = tracks_of(&self.tracks, id)
            .map(|(channel, _)| Key::Layer(id, channel))
            .collect();
        for key in keys {
            self.tracks.remove(&key);
        }
    }

    fn unlink(&mut self, id: LayerId) -> Option<Layer> {
        let layer = self.layers.remove(id)?;
        self.ids.remove(id);
        self.forget(id);
        self.touch(id, true);
        let parent = layer.core.parent.filter(|parent| {
            let orphans = self.layers.get_mut(*parent).map(|above| &mut above.orphans);
            orphans.is_some_and(|orphans| {
                let before = orphans.len();
                orphans.retain(|orphan| *orphan != id);
                orphans.len() != before
            })
        });
        if let Some(parent) = parent {
            self.touch(parent, true);
        }
        if self.root == Some(id) {
            self.root = None;
        }
        self.surface_layers -= usize::from(layer.core.surface.is_some());
        Some(layer)
    }

    pub(crate) fn remove_layer(&mut self, id: LayerId) {
        let Some(layer) = self.unlink(id) else { return };
        for orphan in layer.orphans {
            self.remove_subtree(orphan);
        }
    }

    fn remove_subtree(&mut self, id: LayerId) {
        let Some(layer) = self.unlink(id) else { return };
        let children = layer
            .nested
            .iter()
            .map(|nested| nested.layer)
            .chain(layer.orphans);
        for child in children {
            if (self.layers.get(child)).is_some_and(|c| c.core.parent == Some(id)) {
                self.remove_subtree(child);
            }
        }
    }

    pub(super) fn advance(&mut self, time: f64) {
        if time <= self.now {
            return;
        }
        self.now = time;
        let mut finished = Vec::new();
        let mut leaving = Vec::new();
        let (layers, touched) = (&self.layers, &mut self.touched_tracks);
        self.tracks.retain(|key, track| {
            if !track.done(time) {
                return true;
            }
            touched.insert(*key);
            if let Key::Layer(id, _) = *key {
                if let Track::Keyframes(keyframes, _) = track {
                    finished.push((id, take(keyframes)));
                }
                if layers.get(id).is_some_and(|layer| layer.core.exiting) && !leaving.contains(&id)
                {
                    leaving.push(id);
                }
            }
            false
        });
        for (id, keyframes) in finished {
            self.bake(id, &keyframes, 1.0);
        }
        for id in leaving {
            if self.prop_curves(id).next().is_none() {
                self.remove_subtree(id);
            }
        }
    }
}
