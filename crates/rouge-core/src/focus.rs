use crate::handle::{Demand, Handle};
use crate::motion::UiContext;
use crate::view::Patch;
use rouge_reactive::expect_context;
use std::cell::Cell;

#[derive(Default)]
struct Shared {
    focused: Cell<bool>,
    seen: Demand<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusHandle {
    shared: Handle<Shared>,
}

#[track_caller]
pub fn focus_handle() -> FocusHandle {
    let context = expect_context::<UiContext>();
    FocusHandle {
        shared: Handle::new(Some(context), Shared::default()),
    }
}

impl FocusHandle {
    pub(crate) fn id(&self) -> u64 {
        self.shared.id()
    }

    pub(crate) fn publish(&self, focused: bool) {
        self.shared.with(|shared| {
            shared.focused.set(focused);
            shared.seen.publish(|| focused);
        });
    }

    pub fn focus(&self) {
        self.shared.push(Patch::Focus(self.id(), true));
    }

    pub fn blur(&self) {
        self.shared.push(Patch::Focus(self.id(), false));
    }

    #[track_caller]
    pub fn is_focused(&self) -> bool {
        self.shared
            .demand(|shared| &shared.seen, |shared| shared.focused.get())
    }
}
