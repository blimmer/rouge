use crate::animation::RectFence;
use crate::compositor::{LayerModel, Lead};
use crate::handle::{Demand, Handle, Watch, Watches, wake};
use crate::motion::UiContext;
use crate::tree::{ElementId, PaintRegion, Tree};
use rouge_reactive::{Memo, memo, use_context};
use rouge_render::{Affine, Corners, Point, Rect, Size};
use std::cell::{Cell, RefCell};

#[derive(Default)]
pub(crate) struct Geometry {
    pub(crate) element: ElementId,
    pub(crate) revision: u64,
    pub(crate) bounds: Rect,
    pub(crate) range: Option<Rect>,
    pub(crate) lead: Option<Lead>,
    pub(crate) window: Rect,
    pub(crate) corners: Corners,
    pub(crate) hidden: bool,
    pub(crate) occluded: bool,
    pub(crate) order: u32,
    pub(crate) clips: Vec<Lead>,
}

impl Geometry {
    fn ranged(&self, whole: Rect) -> Rect {
        (self.range).map_or(whole, |range| range.translate(whole.origin))
    }

    fn world(&self, layers: &LayerModel, at: f64) -> Option<(Affine, Rect)> {
        let Lead(layer, painted) = self.lead?;
        Some((layers.to_window(layer, at)?, self.ranged(painted)))
    }

    pub(crate) fn to_window(&self, rect: Rect, layers: &LayerModel, at: f64) -> Rect {
        let world = self.lead.and_then(|Lead(layer, painted)| {
            let local = rect.translate(painted.origin - self.bounds.origin);
            Some(layers.to_window(layer, at)?.apply_rect(&local))
        });
        world.unwrap_or(rect)
    }

    pub(crate) fn to_local(&self, point: Point, layers: &LayerModel, at: f64) -> Point {
        let local = self
            .world(layers, at)
            .and_then(|(world, painted)| Some(world.inverse()?.apply(point) - painted.origin));
        local.unwrap_or(point - self.bounds.origin)
    }

    pub(crate) fn window_bounds(&self, layers: &LayerModel, at: f64) -> Rect {
        self.world(layers, at)
            .map_or(self.ranged(self.bounds), |(world, painted)| {
                world.apply_rect(&painted)
            })
    }

    fn size(&self, _: &LayerModel, _: f64) -> Size {
        self.ranged(self.bounds).size
    }

    fn layout(&self, _: &LayerModel, _: f64) -> Rect {
        if self.hidden {
            Rect::ZERO
        } else {
            self.ranged(self.bounds)
        }
    }

    pub(crate) fn shown_bounds(&self, layers: &LayerModel, at: f64) -> Rect {
        if self.hidden {
            Rect::ZERO
        } else {
            self.window_bounds(layers, at)
        }
    }

    pub(crate) fn paint_region(&self, layers: &LayerModel, at: f64) -> PaintRegion {
        self.clip(self.window_bounds(layers, at), layers, at)
    }

    pub(crate) fn clip(&self, frame: Rect, layers: &LayerModel, at: f64) -> PaintRegion {
        let region = PaintRegion {
            frame,
            corners: self.corners,
            ..PaintRegion::default()
        };
        let clips = self.clips.iter();
        let bounds = clips.fold(
            frame.intersect(&self.window),
            |bounds, Lead(layer, clip)| match layers.to_window(*layer, at) {
                Some(world) if !bounds.is_empty() => bounds.intersect(&world.apply_rect(clip)),
                _ => bounds,
            },
        );
        if self.occluded || bounds.is_empty() {
            return region;
        }
        PaintRegion {
            bounds,
            order: self.order,
            ..region
        }
    }
}

#[derive(Default)]
struct Shared {
    element: Cell<Option<ElementId>>,
    geometry: RefCell<Option<Geometry>>,
    size: Demand<Size>,
    layout: Demand<Rect>,
    bounds: Demand<Rect>,
    region: Demand<PaintRegion>,
    watches: Watches,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Anchor {
    shared: Handle<Shared>,
}

#[track_caller]
pub fn anchor() -> Anchor {
    Anchor {
        shared: Handle::new(use_context::<UiContext>(), Shared::default()),
    }
}

impl Anchor {
    #[track_caller]
    pub fn size(&self) -> Size {
        self.get(|shared| &shared.size, Geometry::size)
    }

    #[track_caller]
    pub fn layout(&self) -> Rect {
        self.get(|shared| &shared.layout, Geometry::layout)
    }

    #[track_caller]
    pub fn bounds(&self) -> Rect {
        self.get(|shared| &shared.bounds, Geometry::shown_bounds)
    }

    #[track_caller]
    pub fn paint_region(&self) -> PaintRegion {
        self.get(|shared| &shared.region, Geometry::paint_region)
    }

    #[track_caller]
    pub fn fenced_memo<T: PartialEq + 'static>(
        &self,
        compute: impl Fn(Rect) -> (T, RectFence) + 'static,
    ) -> Memo<T> {
        let (watch, anchor) = (Watch::new(), *self);
        self.shared.with(|shared| shared.watches.push(watch));
        memo(move || {
            let seen = anchor.sample(Geometry::shown_bounds);
            Watch::read(watch, seen.origin, seen.size, || compute(seen))
        })
    }

    pub(crate) fn crossing(&self, layers: &LayerModel, at: f64) -> Option<f64> {
        let crossing = self.shared.with(|shared| {
            let (fence, size) = shared.watches.fence()?;
            let geometry = shared.geometry.borrow();
            let geometry = geometry.as_ref()?;
            let bounds = geometry.shown_bounds(layers, at);
            if size != Some(bounds.size) || !fence.contains(bounds.origin) {
                return Some(at);
            }
            if geometry.hidden {
                return None;
            }
            layers.origin_crossing(geometry.lead?.0, bounds.origin, fence, at)
        });
        crossing.flatten()
    }

    #[track_caller]
    fn get<T: Clone + Default + PartialEq + 'static>(
        &self,
        slot: impl FnOnce(&Shared) -> &Demand<T>,
        live: impl FnOnce(&Geometry, &LayerModel, f64) -> T,
    ) -> T {
        let anchor = *self;
        self.shared.demand(slot, |_| anchor.sample(live))
    }

    fn sample<T: Default>(&self, live: impl FnOnce(&Geometry, &LayerModel, f64) -> T) -> T {
        let sampled = self.shared.sample(|shared, layers, at| {
            let geometry = shared.geometry.borrow();
            geometry.as_ref().map(|geometry| live(geometry, layers, at))
        });
        sampled.flatten().unwrap_or_default()
    }

    pub(crate) fn attach(&self, context: &UiContext) {
        self.shared.attach(context);
    }

    pub(crate) fn bind(&self, id: ElementId) {
        self.shared.with(|shared| shared.element.set(Some(id)));
    }

    pub(crate) fn element(&self) -> Option<ElementId> {
        self.shared.with(|shared| shared.element.get()).flatten()
    }

    pub(crate) fn unbind(&self, id: ElementId) {
        self.shared.with(|shared| {
            if shared.element.get() == Some(id) {
                shared.element.set(None);
            }
            let bound = shared
                .geometry
                .borrow()
                .as_ref()
                .map(|geometry| geometry.element);
            if bound == Some(id) {
                shared.geometry.replace(None);
            }
        });
    }

    pub(crate) fn follows(&self) -> bool {
        let observed = self.shared.with(|shared| {
            shared.bounds.observed().is_some() || shared.region.observed().is_some()
        });
        observed.unwrap_or(false)
    }

    pub(crate) fn publish(&self, tree: &Tree, id: ElementId, within: Option<Rect>) {
        let seen = || self.sample(Geometry::shown_bounds);
        let crossed = self.shared.with(|shared| {
            {
                let mut slot = shared.geometry.borrow_mut();
                let stale = (slot.as_ref()).is_none_or(|geometry| {
                    geometry.element != id || geometry.revision != tree.revision()
                });
                let geometry = slot.get_or_insert_with(Geometry::default);
                if stale {
                    tree.fill_geometry(id, geometry);
                }
                geometry.range = within;
            }
            shared.size.publish(|| self.sample(Geometry::size));
            shared.layout.publish(|| self.sample(Geometry::layout));
            shared.bounds.publish(seen);
            shared
                .region
                .publish(|| self.sample(Geometry::paint_region));
            shared.watches.cross(|| {
                let seen = seen();
                (seen.origin, seen.size)
            })
        });
        wake(crossed);
    }
}
