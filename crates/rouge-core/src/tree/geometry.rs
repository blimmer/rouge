use super::layers::Slot;
use super::{ElementId, Tree, Walk};
use crate::anchor::Geometry;
use crate::canvas::{PaintOp, TextHit};
use crate::compositor::{LayerId, LayerModel, Lead};
use crate::event::DragAxis;
use crate::scroll::ScrollHandle;
use rouge_reactive::{Signal, batch};
use rouge_render::{Affine, Corners, Point, Rect, Size};
use std::borrow::Cow;
use std::cmp::Ordering;
use std::iter::successors;
use std::mem::take;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PaintRegion {
    pub frame: Rect,
    pub corners: Corners,
    pub bounds: Rect,
    pub order: u32,
}

impl Tree {
    pub(crate) fn publish(&self) {
        if self.motions.is_empty() && self.observers.is_empty() {
            return;
        }
        batch(|| {
            self.publish_motions();
            for &id in &self.observers {
                self.publish_observers(id);
            }
        });
    }

    pub(crate) fn now(&self) -> f64 {
        self.clock.get().now()
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(super) fn relaid_out(&mut self) {
        self.revision += 1;
    }

    pub(crate) fn following(&self) -> bool {
        let layers = self.layers.read();
        layers.is_animating()
            && ((self.motions.iter()).any(|(id, motion)| motion.follows() && layers.is_moving(*id))
                || self.observers.iter().any(|id| self.follows(*id)))
    }

    pub(crate) fn publish_motions(&self) {
        if self.motions.is_empty() {
            return;
        }
        batch(|| {
            let (layers, at) = (self.layers.read(), self.now());
            for motion in self.motions.values() {
                motion.publish(&layers, at);
            }
        });
    }

    pub(crate) fn fill_geometry(&self, id: ElementId, geometry: &mut Geometry) {
        *geometry = Geometry {
            element: id,
            revision: self.revision,
            window: Rect::new(0.0, 0.0, self.size.width, self.size.height),
            clips: take(&mut geometry.clips),
            ..Geometry::default()
        };
        geometry.clips.clear();
        let Some(target) = self.elements.get(id) else {
            return;
        };
        geometry.bounds = target.bounds;
        geometry.corners = target.effective_style().corner_radii;
        geometry.order = target.order;
        geometry.hidden = target.hidden();
        geometry.occluded = target.unseen();
        geometry.lead = self.lead(id);
        let mut open: Option<Rect> = None;
        let mut clip = |layer: LayerId, rect: Rect| match geometry.clips.last_mut() {
            Some(Lead(last, held)) if *last == layer => *held = held.intersect(&rect),
            _ => geometry.clips.push(Lead(layer, rect)),
        };
        let ancestors = successors(target.parent, |id| self.elements[*id].parent);
        for element in ancestors.map(|id| &self.elements[id]) {
            geometry.hidden |= element.hidden();
            geometry.occluded |= element.unseen();
            let [own, content] = [Slot::Own, Slot::Content].map(|slot| element.layer(slot));
            if let Some(layer) = content.or(own)
                && let Some(rect) = open.take()
            {
                clip(layer.id, rect);
            }
            if !element.clips_children() {
                continue;
            }
            let (r, b) = (element.painted, element.border);
            let rect = Rect::new(
                r.origin.x + b.left,
                r.origin.y + b.top,
                r.size.width - b.left - b.right,
                r.size.height - b.top - b.bottom,
            );
            match own {
                Some(layer) => clip(layer.id, rect),
                None => open = Some(open.map_or(rect, |open| open.intersect(&rect))),
            }
        }
    }

    fn with_geometry<T>(
        &self,
        id: ElementId,
        read: impl FnOnce(&Geometry, &LayerModel, f64) -> T,
    ) -> T {
        let mut geometry = Geometry::default();
        self.fill_geometry(id, &mut geometry);
        read(&geometry, &self.layers.read(), self.now())
    }

    pub(crate) fn named_bounds(&self) -> Vec<(String, Rect)> {
        self.visible_preorder(self.root)
            .filter_map(|id| Some((self.test_id(id)?.into_owned(), self.window_bounds(id))))
            .collect()
    }

    pub(crate) fn bounds_of_all(&self, name: &str) -> Vec<Rect> {
        self.named_rects(name)
            .map(|(id, rect)| self.to_window(id, rect))
            .collect()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn visible_bounds_of(&self, name: &str) -> Option<Rect> {
        let (id, rect) = self.named_rects(name).next()?;
        let clipped = |geometry: &Geometry, layers: &LayerModel, at| {
            geometry.clip(geometry.to_window(rect, layers, at), layers, at)
        };
        Some(self.with_geometry(id, clipped).bounds)
    }

    pub(crate) fn test_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .visible_preorder(self.root)
            .flat_map(|id| {
                let regions = self.elements[id]
                    .kind
                    .canvas()
                    .into_iter()
                    .flat_map(|canvas| &canvas.ops)
                    .filter_map(|op| match op {
                        PaintOp::Region { name, .. } => Some(name.clone()),
                        PaintOp::Text(run) => run.run.name.clone(),
                        _ => None,
                    });
                let own = self.test_id(id).map(Cow::into_owned);
                own.into_iter().chain(regions)
            })
            .collect();
        ids.sort();
        ids.dedup();
        ids
    }

    pub(crate) fn texts(&self) -> Vec<String> {
        self.visible_preorder(self.root)
            .filter_map(|id| self.elements[id].kind.text())
            .map(|text| text.content.clone())
            .filter(|text| !text.trim().is_empty())
            .collect()
    }

    pub(crate) fn blocker(&self, name: &str, index: usize, point: Point) -> Option<String> {
        let (target, _) = self.named_rects(name).nth(index)?;
        let path = self.hit_test(point);
        if path.contains(&target) {
            return None;
        }
        Some(match path.last() {
            Some(hit) => self.describe(*hit),
            None if self.paint_region(target).bounds.is_empty() => {
                "nothing: it is clipped or outside the window".into()
            }
            None => "nothing: no element accepts the pointer there".into(),
        })
    }

    pub(super) fn named_rects<'a>(
        &'a self,
        name: &'a str,
    ) -> impl Iterator<Item = (ElementId, Rect)> + 'a {
        self.visible_preorder(self.root).flat_map(move |id| {
            let element = &self.elements[id];
            let own = (self.test_id(id).as_deref() == Some(name)).then_some(element.bounds);
            let canvas = element
                .kind
                .canvas()
                .into_iter()
                .flat_map(|canvas| &canvas.ops)
                .filter_map(move |op| {
                    let rect = match op {
                        PaintOp::Region { name: region, rect } if region == name => *rect,
                        PaintOp::Text(run) if run.run.name.as_deref() == Some(name) => run.bounds(),
                        _ => return None,
                    };
                    Some(rect.translate(element.bounds.origin))
                });
            own.into_iter().chain(canvas).map(move |rect| (id, rect))
        })
    }

    pub(crate) fn text_of(&self, name: &str) -> Option<String> {
        let found = self
            .visible_preorder(self.root)
            .find(|id| self.test_id(*id).as_deref() == Some(name))?;
        Some(
            self.visible_preorder(found)
                .filter_map(|id| self.elements[id].kind.text())
                .map(|data| data.content.as_str())
                .collect(),
        )
    }

    pub(crate) fn text_bounds(&self, needle: &str) -> Option<Rect> {
        self.visible_preorder(self.root).find_map(|id| {
            let element = &self.elements[id];
            let text = element.kind.text()?;
            let start = text.content.find(needle)?;
            let layout = text.layout.as_ref()?;
            let rect = layout
                .selection_rects(layout.select(start, start + needle.len()))
                .into_iter()
                .next()?;
            let origin = element.bounds.origin + text.inset;
            let local = Rect::new(
                origin.x + rect.x,
                origin.y + rect.y,
                rect.width,
                rect.height,
            );
            Some(self.to_window(id, local))
        })
    }

    pub(crate) fn text_hit(&self, id: ElementId, point: Point) -> Option<TextHit> {
        let kind = &self.elements.get(id)?.kind;
        let local = self.to_local(id, point);
        if let Some(text) = kind.text() {
            let point = local - text.inset;
            let index = text.layout.as_ref()?.index_at(point.x, point.y)?;
            return Some(TextHit { tag: 0, index });
        }
        kind.canvas()?.ops.iter().rev().find_map(|op| match op {
            PaintOp::Text(run) => run.hit(local),
            _ => None,
        })
    }

    pub(crate) fn to_local(&self, id: ElementId, point: Point) -> Point {
        self.with_geometry(id, |geometry, layers, at| {
            geometry.to_local(point, layers, at)
        })
    }

    pub(crate) fn drag_axis(&self, id: ElementId) -> Option<DragAxis> {
        self.elements.get(id)?.flags.drag_axis
    }

    pub(crate) fn size_of(&self, id: ElementId) -> Size {
        self.elements
            .get(id)
            .map_or(Size::ZERO, |element| element.bounds.size)
    }

    pub(crate) fn window_bounds(&self, id: ElementId) -> Rect {
        self.with_geometry(id, Geometry::window_bounds)
    }

    pub(crate) fn shown_bounds(&self, id: ElementId) -> Rect {
        self.with_geometry(id, Geometry::shown_bounds)
    }

    pub(crate) fn paint_region(&self, id: ElementId) -> PaintRegion {
        self.with_geometry(id, Geometry::paint_region)
    }

    pub(super) fn to_window(&self, id: ElementId, rect: Rect) -> Rect {
        self.with_geometry(id, |geometry, layers, at| {
            geometry.to_window(rect, layers, at)
        })
    }

    pub(super) fn test_id(&self, id: ElementId) -> Option<Cow<'_, str>> {
        let own = self.elements[id].extras()?.test_id.as_deref()?;
        let mut parts: Vec<&str> =
            successors(self.elements[id].parent, |id| self.elements[*id].parent)
                .filter_map(|id| {
                    self.elements[id]
                        .extras()
                        .filter(|extras| extras.test_scope)
                })
                .filter_map(|extras| extras.test_id.as_deref())
                .collect();
        if parts.is_empty() {
            return Some(Cow::Borrowed(own));
        }
        parts.reverse();
        parts.push(own);
        Some(Cow::Owned(parts.join("-")))
    }

    pub(super) fn enter(&self, id: ElementId, slot: Slot) -> Option<Affine> {
        let element = &self.elements[id];
        let pose = (self.layers.read()).pose(element.layer(slot)?.id, self.now())?;
        Some(pose.transform(element.bounds))
    }

    pub(super) fn nearest<T>(
        &self,
        candidates: impl Iterator<Item = (ElementId, T)>,
        position: Point,
        target: Option<ElementId>,
    ) -> Option<T> {
        let gap = |value: f32, low: f32, high: f32| (low - value).max(value - high).max(0.0);
        let scored = candidates.map(|(id, item)| {
            let rect = self.window_bounds(id);
            let vertical = gap(position.y, rect.origin.y, rect.max().y);
            let horizontal = gap(position.x, rect.origin.x, rect.max().x);
            ((target != Some(id), vertical, horizontal), item)
        });
        let nearest = scored.min_by(|(a, _), (b, _)| a.partial_cmp(b).unwrap_or(Ordering::Equal));
        nearest.map(|(_, item)| item)
    }

    pub(super) fn scroll_ancestor(&self, id: ElementId) -> Option<ElementId> {
        let mut chain = self.chain(id).into_iter().rev();
        chain.find(|id| self.elements[*id].scroll().is_some())
    }

    pub(super) fn visible_preorder(&self, from: ElementId) -> impl Iterator<Item = ElementId> + '_ {
        self.walk([from], |_, element| {
            if element.hidden() {
                Walk::Prune
            } else {
                Walk::Both
            }
        })
    }

    fn follows(&self, id: ElementId) -> bool {
        successors(Some(id), |id| self.elements.get(*id)?.parent)
            .take(self.reach(id))
            .filter_map(|id| self.elements.get(id))
            .flat_map(|element| element.layers.iter().flatten())
            .any(|layer| self.layers.read().is_layer_moving(layer.id))
    }

    fn reach(&self, id: ElementId) -> usize {
        let Some(element) = self.elements.get(id) else {
            return 0;
        };
        let bounds = element.anchors().any(|(anchor, _)| anchor.follows());
        let scroll = element
            .scroll()
            .is_some_and(|scroll| scroll.handles.iter().any(ScrollHandle::follows));
        if bounds {
            usize::MAX
        } else {
            usize::from(scroll)
        }
    }

    fn publish_observers(&self, id: ElementId) {
        let Some(element) = self.elements.get(id) else {
            return;
        };
        for (anchor, range) in element.anchors() {
            anchor.publish(self, id, range);
        }
        if let Some(scope) = element.edit_scope()
            && let Some(observer) = scope.selection_signal.filter(Signal::is_alive)
        {
            observer.set_if_changed(scope.selection_range());
        }
        self.publish_scroll(id);
    }
}
