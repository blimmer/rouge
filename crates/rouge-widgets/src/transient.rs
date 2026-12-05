use crate::tokens::Hold;
use rouge_core::{Each, Motion, View, each, motion};
use rouge_reactive::{Signal, Stored, signal, spawn, stored};

pub struct Transient<T: 'static> {
    shown: Signal<Option<(u64, T)>>,
    flashes: Stored<u64>,
    clock: Motion,
    hold: Hold,
}

impl<T> Clone for Transient<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Transient<T> {}

#[track_caller]
pub fn transient<T: Clone + PartialEq + 'static>(hold: Hold) -> Transient<T> {
    Transient {
        shown: signal(None),
        flashes: stored(0),
        clock: motion(0.0),
        hold,
    }
}

impl<T: Clone + PartialEq + 'static> Transient<T> {
    pub fn flash(self, value: T) {
        let flash = self.flashes.get();
        self.flashes.set(flash + 1);
        self.shown.set(Some((flash, value)));
        self.clock.set(0.0);
        let (spent, shown) = (self.clock.animate_to(1.0, self.hold), self.shown);
        spawn(async move {
            if spent.await {
                shown.set(None);
            }
        });
    }

    pub fn get(self) -> Option<T> {
        self.shown
            .with(|shown| shown.as_ref().map(|(_, value)| value.clone()))
    }

    pub fn is_shown(self) -> bool {
        self.shown.with(Option::is_some)
    }

    pub fn each<U: View>(self, children: impl Fn(T) -> U + 'static) -> Each<(u64, T), u64> {
        each(
            move || self.shown.get().into_iter().collect::<Vec<_>>(),
            |(flash, _)| *flash,
            move |shown| children(shown.get_untracked().1),
        )
    }
}
