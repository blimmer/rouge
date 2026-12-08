use super::layers::Slot;
use super::{Element, ElementId, Tree};
use crate::compositor::{LayerId, ScrollExtent};
use crate::scroll::ScrollHandle;
use crate::style::Dirty;
use rouge_render::Point;
use std::mem::take;

#[derive(Default)]
pub(crate) struct ScrollSpec {
    pub handles: Vec<ScrollHandle>,
    pub(super) pending: Option<Point>,
    pub(super) extent: ScrollExtent,
}

impl Element {
    pub(super) fn scroll(&self) -> Option<&ScrollSpec> {
        self.extras()?.scroll.as_ref()
    }

    pub(super) fn scroll_mut(&mut self) -> Option<&mut ScrollSpec> {
        self.extras.as_mut()?.scroll.as_mut()
    }
}

impl Tree {
    pub(crate) fn scroll_handle(&mut self, handle: u64, seq: u64, offset: Point, anchored: bool) {
        if let Some(&id) = self.scroll_handles.get(&handle) {
            self.scroll_to(id, offset, anchored);
            if let Some(scroll) = self.elements.get(id).and_then(Element::scroll) {
                let bound = scroll.handles.iter().filter(|bound| bound.id() == handle);
                self.acked.extend(bound.map(|bound| (*bound, seq)));
            }
        }
    }

    pub(crate) fn scroll_to(&mut self, id: ElementId, offset: Point, anchored: bool) {
        let Some(layer) = self.layer_id(id, Slot::Content) else {
            return;
        };
        if anchored {
            let current = self
                .layers
                .read()
                .scroll(layer, self.now())
                .map_or(Point::ZERO, |s| s.offset);
            if self.layers.write().scroll_carry(layer, offset - current) {
                self.mark(Dirty::Composite);
                return;
            }
        }
        if let Some(scroll) = self.elements.get_mut(id).and_then(Element::scroll_mut) {
            scroll.pending = Some(offset);
            self.scrolled.push(id);
        }
        self.layers.write().scroll_to(layer, offset);
        self.mark(Dirty::Composite);
    }

    pub(crate) fn drag_scroll_step(
        &self,
        source: ElementId,
        pointer: Point,
        seconds: f32,
    ) -> Option<(LayerId, f32)> {
        let region = self.elements.get(source)?.extras()?.drag_scroll_region?;
        let region = region.try_get().flatten().filter(|r| r.contains(pointer))?;
        let (id, layer) = self
            .chain(source)
            .into_iter()
            .rev()
            .find_map(|id| Some((id, self.layer_id(id, Slot::Content)?)))?;
        let viewport = self.paint_region(id).bounds;
        if !viewport.contains(pointer) {
            return None;
        }
        let band = (viewport.size.height * 0.25).min(40.0);
        let top = (1.0 - (pointer.y - viewport.origin.y) / band).max(0.0);
        let bottom = (1.0 - (viewport.max().y - pointer.y) / band).max(0.0);
        let travel = (bottom - top) * 720.0 * seconds;
        let travel = travel.clamp(
            (region.origin.y - viewport.origin.y).min(0.0),
            (region.max().y - viewport.max().y).max(0.0),
        );
        if travel == 0.0 {
            return None;
        }
        let state = self.layers.read().scroll(layer, self.now())?;
        let delta = state.extent.clamp(state.offset + Point::new(0.0, travel)).y - state.offset.y;
        (delta != 0.0).then_some((layer, delta))
    }

    pub(crate) fn scroll_targets(&self) -> Vec<LayerId> {
        let path = self.hover_path.iter().rev();
        path.filter_map(|id| Some(self.elements.get(*id)?.layer(Slot::Content)?.id))
            .collect()
    }

    pub(crate) fn scroll_by(&mut self, layer: LayerId, delta: Point) {
        self.layers.write().scroll_by(layer, delta);
        self.mark(Dirty::Composite);
    }

    pub(crate) fn scroll_drag(&mut self, layer: LayerId, delta: Point) {
        self.layers.write().scroll_drag(layer, delta);
        self.mark(Dirty::Composite);
    }

    pub(crate) fn scroll_release(&mut self, layer: LayerId, velocity: Point) {
        self.layers.write().scroll_release(layer, velocity);
        self.mark(Dirty::Composite);
    }

    pub(super) fn publish_scroll(&self, id: ElementId) {
        let Some(element) = self.elements.get(id) else {
            return;
        };
        let Some(scroll) = element.scroll() else {
            return;
        };
        let Some(state) = element
            .layer(Slot::Content)
            .and_then(|layer| self.layers.read().scroll(layer.id, self.now()))
        else {
            return;
        };
        for handle in &scroll.handles {
            handle.publish(state);
        }
    }

    pub(crate) fn fence_crossing(&self, now: f64) -> Option<f64> {
        let layers = self.layers.read();
        let fenced = self.observers.iter().filter_map(|&id| {
            let element = self.elements.get(id)?;
            let anchored = element
                .anchors()
                .filter_map(|(anchor, _)| anchor.crossing(&layers, now));
            let scrolled = element.scroll().and_then(|scroll| {
                let layer = element.layer(Slot::Content)?.id;
                let crossings = (scroll.handles.iter())
                    .filter_map(|handle| layers.scroll_crossing(layer, handle.fence()?, now));
                crossings.reduce(f64::min)
            });
            anchored.chain(scrolled).reduce(f64::min)
        });
        fenced.reduce(f64::min)
    }

    pub(crate) fn clear_pending_scroll(&mut self) {
        for id in take(&mut self.scrolled) {
            if let Some(scroll) = self.elements.get_mut(id).and_then(Element::scroll_mut) {
                scroll.pending = None;
            }
        }
        for (handle, seq) in take(&mut self.acked) {
            handle.ack(seq);
        }
    }
}
