use crate::tree::ElementId;
use rouge_reactive::{Memo, ReadSignal, Signal, expect_context, memo, provide_context};
use rouge_render::{Edges, Rect, Size};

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
pub struct Container {
    bounds: ReadSignal<Rect>,
    size: Memo<Size>,
    compact: Memo<bool>,
    safe_area: Memo<Edges>,
    keyboard_inset: Memo<f32>,
}

#[derive(Clone, Copy)]
pub(crate) struct Host {
    pub(crate) container: Container,
    pub(crate) element: Option<ElementId>,
}

#[derive(Clone, Copy)]
struct Window(Container);

impl Container {
    pub(crate) fn window(
        size: ReadSignal<Size>,
        safe_area: ReadSignal<Edges>,
        keyboard_inset: ReadSignal<f32>,
    ) -> Container {
        let bounds = memo(move || {
            let size = size.get();
            Rect::new(0.0, 0.0, size.width, size.height)
        });
        let window = Container {
            bounds,
            size,
            compact: memo(move || size.get().width < COMPACT_WIDTH),
            safe_area,
            keyboard_inset,
        };
        provide_context(Window(window));
        window.provide();
        window.host(None);
        window
    }

    pub(crate) fn nested(measured: Signal<Rect>, compact_below: f32) -> Container {
        let window = expect_context::<Window>().0;
        measured.set(Container::current().bounds.get_untracked());
        let bounds = measured.read_only();
        let size = memo(move || bounds.get().size);
        let gaps = memo(move || {
            let (inner, outer) = (bounds.get(), window.bounds.get());
            Edges {
                top: inner.origin.y - outer.origin.y,
                right: outer.max().x - inner.max().x,
                bottom: outer.max().y - inner.max().y,
                left: inner.origin.x - outer.origin.x,
            }
        });
        let safe_area = memo(move || {
            let (insets, gaps) = (window.safe_area.get(), gaps.get());
            Edges {
                top: (insets.top - gaps.top).max(0.0),
                right: (insets.right - gaps.right).max(0.0),
                bottom: (insets.bottom - gaps.bottom).max(0.0),
                left: (insets.left - gaps.left).max(0.0),
            }
        });
        let keyboard_inset =
            memo(move || (window.keyboard_inset.get() - gaps.get().bottom).max(0.0));
        Container {
            bounds,
            size,
            compact: memo(move || size.get().width < compact_below),
            safe_area,
            keyboard_inset,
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
            origin: rect.origin - self.bounds.get().origin,
            size: rect.size,
        }
    }

    pub fn bounds(self) -> ReadSignal<Rect> {
        self.bounds
    }

    pub fn size(self) -> ReadSignal<Size> {
        self.size
    }

    pub fn is_compact(self) -> Memo<bool> {
        self.compact
    }

    pub fn safe_area(self) -> ReadSignal<Edges> {
        self.safe_area
    }

    pub fn keyboard_inset(self) -> ReadSignal<f32> {
        self.keyboard_inset
    }
}

pub fn container_size() -> ReadSignal<Size> {
    Container::current().size
}

pub fn is_compact() -> Memo<bool> {
    Container::current().compact
}

pub fn safe_area() -> ReadSignal<Edges> {
    Container::current().safe_area
}

pub fn keyboard_inset() -> ReadSignal<f32> {
    Container::current().keyboard_inset
}
