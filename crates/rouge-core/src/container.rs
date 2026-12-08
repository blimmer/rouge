use crate::anchor::Anchor;
use crate::tree::ElementId;
use rouge_reactive::{Memo, ReadSignal, Scope, expect_context, memo, provide_context, untrack};
use rouge_render::{Edges, Rect, Size};
use std::cell::Cell;
use std::rc::Rc;

pub const COMPACT_WIDTH: f32 = 600.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum InputKind {
    #[default]
    Pointer,
    Touch,
}

impl InputKind {
    pub fn is_touch(self) -> bool {
        self == InputKind::Touch
    }

    pub fn provide(input: ReadSignal<InputKind>) {
        provide_context(Input(input));
    }
}

#[derive(Clone, Copy)]
struct Input(ReadSignal<InputKind>);

pub fn input() -> ReadSignal<InputKind> {
    expect_context::<Input>().0
}

#[derive(Clone, Copy)]
struct Window {
    size: ReadSignal<Size>,
    safe_area: ReadSignal<Edges>,
    keyboard_inset: ReadSignal<f32>,
}

#[derive(Default)]
struct Slots {
    last: Cell<Rect>,
    size: Cell<Option<Memo<Size>>>,
    compact: Cell<Option<Memo<bool>>>,
    safe_area: Cell<Option<Memo<Edges>>>,
    keyboard_inset: Cell<Option<Memo<f32>>>,
}

#[derive(Clone, Copy)]
pub struct Container {
    window: Window,
    anchor: Option<Anchor>,
    owner: Scope,
    compact_below: f32,
}

#[derive(Clone, Copy)]
pub(crate) struct Host {
    pub(crate) container: Container,
    pub(crate) element: Option<ElementId>,
}

impl Container {
    pub(crate) fn window(
        owner: Scope,
        size: ReadSignal<Size>,
        safe_area: ReadSignal<Edges>,
        keyboard_inset: ReadSignal<f32>,
    ) {
        provide_context(Rc::new(Slots::default()));
        let window = Container {
            window: Window {
                size,
                safe_area,
                keyboard_inset,
            },
            anchor: None,
            owner,
            compact_below: COMPACT_WIDTH,
        };
        window.provide();
        window.host(None);
    }

    pub(crate) fn nested(owner: Scope, anchor: Anchor, compact_below: f32) -> Container {
        let parent = Container::current();
        let last = Cell::new(untrack(|| parent.bounds(true)));
        provide_context(Rc::new(Slots {
            last,
            ..Slots::default()
        }));
        Container {
            window: parent.window,
            anchor: Some(anchor),
            owner,
            compact_below,
        }
    }

    pub(crate) fn provide(self) {
        provide_context(self);
    }

    pub(crate) fn host(self, element: Option<ElementId>) {
        provide_context(Host {
            container: self,
            element,
        });
    }

    pub fn current() -> Container {
        expect_context::<Container>()
    }

    pub fn overlay_host() -> Container {
        expect_context::<Host>().container
    }

    pub fn localize(self, rect: Rect) -> Rect {
        Rect {
            origin: rect.origin - self.bounds(true).origin,
            size: rect.size,
        }
    }

    pub fn size(self) -> Memo<Size> {
        self.cached(|slots| &slots.size, move || self.bounds(false).size)
    }

    pub fn is_compact(self) -> Memo<bool> {
        self.cached(
            |slots| &slots.compact,
            move || self.bounds(false).size.width < self.compact_below,
        )
    }

    pub fn safe_area(self) -> Memo<Edges> {
        self.cached(
            |slots| &slots.safe_area,
            move || {
                let (insets, gaps) = (self.window.safe_area.get(), self.gaps());
                Edges {
                    top: (insets.top - gaps.top).max(0.0),
                    right: (insets.right - gaps.right).max(0.0),
                    bottom: (insets.bottom - gaps.bottom).max(0.0),
                    left: (insets.left - gaps.left).max(0.0),
                }
            },
        )
    }

    pub fn keyboard_inset(self) -> Memo<f32> {
        self.cached(
            |slots| &slots.keyboard_inset,
            move || (self.window.keyboard_inset.get() - self.gaps().bottom).max(0.0),
        )
    }

    fn cached<T: PartialEq + 'static>(
        self,
        slot: impl Fn(&Slots) -> &Cell<Option<Memo<T>>>,
        compute: impl Fn() -> T + Copy + 'static,
    ) -> Memo<T> {
        self.owner
            .try_run(|| {
                let slots = expect_context::<Rc<Slots>>();
                let slot = slot(&slots);
                if let Some(cached) = slot.get().filter(Memo::is_alive) {
                    return cached;
                }
                let created = memo(compute);
                slot.set(Some(created));
                created
            })
            .unwrap_or_else(|| memo(compute))
    }

    fn bounds(self, placed: bool) -> Rect {
        let Some(anchor) = self.anchor else {
            let size = self.window.size.get();
            return Rect::new(0.0, 0.0, size.width, size.height);
        };
        let Some(slots) = self.owner.try_run(expect_context::<Rc<Slots>>) else {
            return Rect::ZERO;
        };
        let (previous, size) = (slots.last.get(), anchor.size());
        if size.width <= 0.0 || size.height <= 0.0 {
            return previous;
        }
        let origin = if placed {
            anchor.bounds().origin
        } else {
            previous.origin
        };
        slots.last.set(Rect { origin, size });
        Rect { origin, size }
    }

    fn gaps(self) -> Edges {
        let (inner, outer) = (self.bounds(true), self.window.size.get());
        Edges {
            top: inner.origin.y,
            right: outer.width - inner.max().x,
            bottom: outer.height - inner.max().y,
            left: inner.origin.x,
        }
    }
}

pub fn container_size() -> Memo<Size> {
    Container::current().size()
}

pub fn is_compact() -> Memo<bool> {
    Container::current().is_compact()
}

pub fn safe_area() -> Memo<Edges> {
    Container::current().safe_area()
}

pub fn keyboard_inset() -> Memo<f32> {
    Container::current().keyboard_inset()
}
