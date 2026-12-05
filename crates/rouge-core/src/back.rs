use rouge_reactive::{Scope, Signal, expect_context, on_cleanup, provide_context, run_in, signal};
use std::rc::Rc;

type Handler = Rc<dyn Fn() -> bool>;

#[derive(Clone, Copy)]
pub(crate) struct BackStack {
    handlers: Signal<Vec<(u64, Handler)>>,
    next: Signal<u64>,
}

impl BackStack {
    pub(crate) fn provide() -> BackStack {
        let stack = BackStack {
            handlers: signal(Vec::new()),
            next: signal(0),
        };
        provide_context(stack);
        stack
    }

    pub(crate) fn go_back(self) -> bool {
        let handlers = self.handlers.get_untracked();
        handlers.iter().rev().any(|(_, handler)| handler())
    }
}

#[track_caller]
pub fn on_back(handler: impl Fn() -> bool + 'static) {
    let (stack, owner) = (expect_context::<BackStack>(), Scope::current());
    let id = stack.next.get_untracked();
    stack.next.set(id + 1);
    let handler: Handler = Rc::new(move || run_in(owner, &handler).unwrap_or(false));
    stack
        .handlers
        .update(|handlers| handlers.push((id, handler)));
    on_cleanup(move || {
        stack
            .handlers
            .try_update(|handlers| handlers.retain(|(held, _)| *held != id));
    });
}
