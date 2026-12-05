use super::layers::Slot;
use super::{Element, ElementId, Tree, Walk};
use crate::canvas::{PaintOp, TextHit};
use crate::event::DragAxis;
use rouge_reactive::batch;
use rouge_render::{Affine, Corners, Point, Rect, Size};
use std::borrow::Cow;
use std::cmp::Ordering;
use std::iter::successors;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PaintRegion {
    pub frame: Rect,
    pub corners: Corners,
    pub bounds: Rect,
    pub order: Vec<usize>,
}

impl Tree {
    pub(crate) fn publish(&mut self) {
        if !self.dirty.needs_layout() {
            self.settle_scroll_targets();
        }
        batch(|| {
            self.publish_motions();
            for index in 0..self.observers.len() {
                self.publish_observers(self.observers[index]);
            }
        });
    }

    pub(crate) fn following(&self) -> bool {
        self.layers.is_animating()
            && (self.followed.iter().any(|id| self.layers.is_moving(*id))
                || self.observers.iter().any(|id| self.follows(*id)))
    }

    pub(crate) fn publish_motions(&self) {
        batch(|| {
            for (id, value) in &self.motions {
                if let Some(current) = self.layers.motion(*id).filter(|_| value.is_alive()) {
                    value.set_if_changed(current);
                }
            }
        });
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
        Some(self.clipped_region(id, self.to_window(id, rect)).bounds)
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
        let Some(element) = self.elements.get(id) else {
            return point;
        };
        let transforms = self.transforms(id);
        let inverses = transforms.iter().filter_map(Affine::inverse);
        inverses.fold(point, |point, inverse| inverse.apply(point)) - element.bounds.origin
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
        let Some(element) = self.elements.get(id) else {
            return Rect::ZERO;
        };
        self.to_window(id, element.bounds)
    }

    fn shown_bounds(&self, id: ElementId) -> Rect {
        let hidden = successors(Some(id), |id| self.elements.get(*id)?.parent)
            .any(|id| self.elements.get(id).is_some_and(Element::hidden));
        if hidden {
            Rect::ZERO
        } else {
            self.window_bounds(id)
        }
    }

    pub(super) fn paint_region(&self, id: ElementId) -> PaintRegion {
        self.clipped_region(id, self.window_bounds(id))
    }

    fn clipped_region(&self, id: ElementId, rect: Rect) -> PaintRegion {
        let region = PaintRegion {
            frame: rect,
            corners: self.elements[id].effective_style().corner_radii,
            ..PaintRegion::default()
        };
        let chain = self.chain(id);
        let mut bounds = rect.intersect(&Rect::new(0.0, 0.0, self.size.width, self.size.height));
        let mut order = Vec::with_capacity(chain.len());
        for (i, &node) in chain.iter().enumerate() {
            let element = &self.elements[node];
            if element.unseen() || bounds.is_empty() {
                return region;
            }
            let Some(child) = chain.get(i + 1) else {
                break;
            };
            let Some(index) = element.children.iter().position(|id| id == child) else {
                return region;
            };
            order.push(index);
            if element.clips_children() {
                let r = element.bounds;
                let b = element.border;
                let clip = Rect::new(
                    r.origin.x + b.left,
                    r.origin.y + b.top,
                    r.size.width - b.left - b.right,
                    r.size.height - b.top - b.bottom,
                );
                bounds = bounds.intersect(&self.to_window(node, clip));
            }
        }
        PaintRegion {
            bounds,
            order,
            ..region
        }
    }

    pub(super) fn to_window(&self, id: ElementId, rect: Rect) -> Rect {
        let transforms = self.transforms(id);
        transforms
            .iter()
            .rev()
            .fold(rect, |rect, transform| transform.apply_rect(&rect))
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
        let pose = self.layers.pose(element.layer(slot)?.id)?;
        Some(pose.transform(element.bounds))
    }

    fn transforms(&self, id: ElementId) -> Vec<Affine> {
        let chain = self.chain(id);
        let steps = chain.iter().enumerate().flat_map(|(index, element)| {
            let own = self.enter(*element, Slot::Own);
            let content = self
                .enter(*element, Slot::Content)
                .filter(|_| index + 1 < chain.len());
            [own, content]
        });
        steps.flatten().collect()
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
            .any(|layer| self.layers.is_layer_moving(layer.id))
    }

    fn reach(&self, id: ElementId) -> usize {
        let Some(element) = self.elements.get(id) else {
            return 0;
        };
        let bounds = element.extras().is_some_and(|extras| {
            extras.bounds_observer.is_some()
                || extras.container.is_some()
                || extras.paint_region.is_some()
        });
        let tracked_text = element.kind.canvas().is_some_and(|canvas| {
            canvas
                .ops
                .iter()
                .any(|op| matches!(op, PaintOp::Text(shaped) if shaped.run.track.is_some()))
        });
        let scroll = element
            .scroll()
            .is_some_and(|scroll| scroll.observer.is_some());
        if bounds || tracked_text {
            usize::MAX
        } else {
            usize::from(scroll)
        }
    }

    fn publish_observers(&mut self, id: ElementId) {
        let Some(element) = self.elements.get(id) else {
            return;
        };
        if let Some(extras) = element.extras() {
            if let Some(observer) = extras.size_observer.filter(|o| o.is_alive()) {
                observer.set_if_changed(element.bounds.size);
            }
            let placed = extras.bounds_observer.or(extras.container);
            if placed.is_some() {
                let bounds = self.shown_bounds(id);
                if let Some(observer) = extras.bounds_observer.filter(|o| o.is_alive()) {
                    observer.set_if_changed(bounds);
                }
                if let Some(observer) = extras.container.filter(|o| o.is_alive())
                    && !element.bounds.is_empty()
                {
                    observer.set_if_changed(Rect {
                        origin: bounds.origin,
                        size: element.bounds.size,
                    });
                }
            }
            if let Some(observer) = extras.paint_region.filter(|o| o.is_alive()) {
                observer.set_if_changed(self.paint_region(id));
            }
        }
        if let Some(canvas) = element.kind.canvas() {
            for op in &canvas.ops {
                if let PaintOp::Text(shaped) = op
                    && let Some((observer, rect)) = shaped.tracked()
                    && observer.is_alive()
                {
                    let local = Rect::new(
                        element.bounds.origin.x + rect.origin.x,
                        element.bounds.origin.y + rect.origin.y,
                        rect.size.width,
                        rect.size.height,
                    );
                    observer.set_if_changed(self.to_window(id, local));
                }
            }
        }
        if let Some(scope) = element.edit_scope()
            && let Some(observer) = scope.selection_signal.filter(|o| o.is_alive())
        {
            observer.set_if_changed(scope.selection_range());
        }
        self.publish_scroll(id);
    }
}
