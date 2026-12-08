use crate::runtime::{Compute, Value, with_rt};
use crate::signal::{ReadSignal, Signal};
use std::cell::RefCell;
use std::panic::Location;
use std::rc::Rc;

pub type Memo<T> = ReadSignal<T>;

#[track_caller]
pub fn memo<T: PartialEq + 'static>(f: impl Fn() -> T + 'static) -> Memo<T> {
    let slot = Rc::new(RefCell::new(None));
    let compute: Compute = {
        let slot = slot.clone();
        Rc::new(move || {
            let new = Some(f());
            if *slot.borrow() == new {
                return false;
            }
            slot.replace(new);
            true
        })
    };
    let value: Value = slot;
    let at = Location::caller();
    ReadSignal::new(with_rt(|rt| {
        rt.create_node(rt.current_owner(), Some(value), Some(compute), at)
    }))
}

impl<T: 'static, U> Signal<T, U> {
    #[track_caller]
    pub fn select<V: PartialEq + 'static>(&self, f: impl Fn(&T) -> V + 'static) -> Memo<V> {
        let source = self.read_only();
        memo(move || source.with(&f))
    }
}
