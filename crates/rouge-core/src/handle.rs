use crate::animation::RectFence;
use crate::compositor::LayerModel;
use crate::motion::UiContext;
use crate::view::Patch;
use rouge_reactive::{Signal, Stored, observer, signal, stored};
use rouge_render::{Point, Size};
use std::cell::{Cell, RefCell, RefMut};
use std::fmt::{Debug, Formatter, Result};
use std::hash::{Hash, Hasher};

type Bound = RefCell<Option<UiContext>>;

pub(crate) struct Handle<T: 'static>(Stored<(Bound, T)>);

impl<T> Clone for Handle<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Handle<T> {}

impl<T> PartialEq for Handle<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl<T> Eq for Handle<T> {}

impl<T> Hash for Handle<T> {
    fn hash<U: Hasher>(&self, state: &mut U) {
        self.0.hash(state);
    }
}

impl<T> Debug for Handle<T> {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        self.0.fmt(f)
    }
}

impl<T> Handle<T> {
    #[track_caller]
    pub(crate) fn new(context: Option<UiContext>, shared: T) -> Self {
        Handle(stored((RefCell::new(context), shared)))
    }

    pub(crate) fn id(&self) -> u64 {
        self.0.id()
    }

    pub(crate) fn attach(&self, context: &UiContext) {
        self.0
            .try_with(|(bound, _)| bound.replace(Some(context.clone())));
    }

    pub(crate) fn push(&self, patch: Patch) {
        self.0.try_with(|(bound, _)| {
            if let Some(context) = bound.borrow().as_ref() {
                context.queue.push(patch);
            }
        });
    }

    pub(crate) fn with<U>(&self, f: impl FnOnce(&T) -> U) -> Option<U> {
        self.0.try_with(|(_, shared)| f(shared))
    }

    pub(crate) fn sample<U>(&self, read: impl FnOnce(&T, &LayerModel, f64) -> U) -> Option<U> {
        self.0.try_with(|(bound, shared)| {
            let bound = bound.borrow();
            let context = bound.as_ref()?;
            let layers = context.layers.upgrade()?;
            Some(read(shared, &layers.borrow(), context.clock.get().now()))
        })?
    }

    #[track_caller]
    pub(crate) fn demand<U: Clone + Default + PartialEq + 'static>(
        &self,
        slot: impl FnOnce(&T) -> &Demand<U>,
        live: impl FnOnce(&T) -> U,
    ) -> U {
        let owner = self.0;
        (owner.try_with(|(_, shared)| slot(shared).read(owner, live(shared)))).unwrap_or_default()
    }
}

pub(crate) struct Watch {
    tick: Signal<u64>,
    fence: Cell<Option<(RectFence, Size)>>,
}

impl Watch {
    #[track_caller]
    pub(crate) fn new() -> Stored<Watch> {
        stored(Watch {
            tick: signal(0),
            fence: Cell::new(None),
        })
    }

    pub(crate) fn read<T>(
        watch: Stored<Watch>,
        at: Point,
        size: Size,
        compute: impl FnOnce() -> (T, RectFence),
    ) -> T {
        let (value, fence) = compute();
        let tick = watch.try_with(|watch| {
            watch.fence.set(Some((fence.around(at), size)));
            watch.tick
        });
        if let Some(tick) = tick {
            tick.get();
        }
        value
    }
}

#[derive(Default)]
pub(crate) struct Watches(RefCell<Vec<Stored<Watch>>>);

impl Watches {
    pub(crate) fn push(&self, watch: Stored<Watch>) {
        self.0.borrow_mut().push(watch);
    }

    fn live(&self) -> RefMut<'_, Vec<Stored<Watch>>> {
        let mut watches = self.0.borrow_mut();
        watches.retain(Stored::is_alive);
        watches
    }

    pub(crate) fn fence(&self) -> Option<(RectFence, Option<Size>)> {
        let watches = self.live();
        let held = |watch: &Stored<Watch>| {
            watch.try_with(|watch| watch.fence.get().filter(|_| watch.tick.is_observed()))?
        };
        (watches.iter().filter_map(held))
            .map(|(fence, size)| (fence, Some(size)))
            .reduce(|(fence, size), (other, other_size)| {
                (
                    fence.intersect(other),
                    if size == other_size { size } else { None },
                )
            })
    }

    pub(crate) fn cross(&self, at: impl FnOnce() -> (Point, Size)) -> Vec<Signal<u64>> {
        let watches = self.live();
        let held = |watch: &Stored<Watch>| watch.try_with(|watch| watch.fence.get())?;
        if watches.iter().all(|watch| held(watch).is_none()) {
            return Vec::new();
        }
        let (origin, size) = at();
        let crossed = watches.iter().filter_map(|watch| {
            watch.try_with(|watch| {
                let (fence, held) = watch.fence.get()?;
                (!fence.contains(origin) || held != size).then(|| {
                    watch.fence.set(None);
                    watch.tick
                })
            })?
        });
        crossed.collect()
    }
}

pub(crate) fn wake(crossed: Option<Vec<Signal<u64>>>) {
    for crossed in crossed.into_iter().flatten() {
        crossed.try_update(|count| *count += 1);
    }
}

#[derive(Default)]
pub(crate) struct Optimistic<T> {
    seq: Cell<u64>,
    pending: Cell<Option<(u64, T)>>,
}

impl<T: Copy> Optimistic<T> {
    pub(crate) fn propose(&self, value: T) -> u64 {
        let seq = self.seq.get() + 1;
        self.seq.set(seq);
        self.pending.set(Some((seq, value)));
        seq
    }

    pub(crate) fn ack(&self, seq: u64) {
        if self.pending.get().is_some_and(|(at, _)| at == seq) {
            self.pending.set(None);
        }
    }

    pub(crate) fn pending(&self) -> Option<T> {
        self.pending.get().map(|(_, value)| value)
    }

    pub(crate) fn take(&self) -> Option<T> {
        self.pending.take().map(|(_, value)| value)
    }

    pub(crate) fn hold(&self, value: T) {
        if self.pending.get().is_none() {
            self.pending.set(Some((0, value)));
        }
    }
}

pub(crate) struct Demand<T>(Cell<Option<Signal<T>>>);

impl<T> Default for Demand<T> {
    fn default() -> Self {
        Demand(Cell::new(None))
    }
}

impl<T: Clone + PartialEq + 'static> Demand<T> {
    #[track_caller]
    pub(crate) fn read<U: 'static>(&self, owner: Stored<U>, live: T) -> T {
        if observer().is_none() {
            return live;
        }
        if let Some(slot) = self.0.get().filter(Signal::is_alive) {
            slot.set_if_changed(live);
            return slot.get();
        }
        let Some(slot) = owner.try_run(|| signal(live.clone())) else {
            return live;
        };
        self.0.set(Some(slot));
        slot.get()
    }

    pub(crate) fn observed(&self) -> Option<Signal<T>> {
        self.0
            .get()
            .filter(|slot| slot.is_alive() && slot.is_observed())
    }

    pub(crate) fn publish(&self, live: impl FnOnce() -> T) {
        if let Some(slot) = self.observed() {
            slot.set_if_changed(live());
        }
    }
}
