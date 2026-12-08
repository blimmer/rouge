use crate::handle::{Handle, impl_handle};
use crate::runtime::{Graph, NodeId, Value, with_rt};
use crate::sender::SignalSender;
use slotmap::Key;
use std::cell::RefCell;
use std::fmt::{Display, Formatter, Result as FmtResult};
use std::marker::PhantomData;
use std::mem::replace;
use std::panic::Location;
use std::rc::Rc;

pub enum ReadWrite {}

pub enum ReadOnly {}

pub struct Signal<T, U = ReadWrite> {
    handle: Handle,
    marker: PhantomData<*const (T, U)>,
}

pub type ReadSignal<T> = Signal<T, ReadOnly>;

impl_handle!(Signal<T, U>, handle);

impl<T: Display + 'static, U> Display for Signal<T, U> {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        self.with(|value| value.fmt(f))
    }
}

#[track_caller]
pub fn signal<T: 'static>(value: T) -> Signal<T> {
    let value: Value = Rc::new(RefCell::new(Some(value)));
    let at = Location::caller();
    Signal::new(with_rt(|rt| {
        rt.create_node(rt.current_owner(), Some(value), None, at)
    }))
}

impl<T: 'static, U> Signal<T, U> {
    #[track_caller]
    pub(crate) fn new(id: NodeId) -> Self {
        Signal {
            handle: Handle::new(id),
            marker: PhantomData,
        }
    }

    pub(crate) fn node(&self) -> NodeId {
        self.handle.id
    }

    #[track_caller]
    fn read<V>(&self, tracked: bool, f: impl FnOnce(&T) -> V) -> V {
        match self.handle.try_read(tracked, f) {
            Some(result) => result,
            None => self.handle.panic_disposed("signal or memo", "read"),
        }
    }

    #[track_caller]
    pub fn get(&self) -> T
    where
        T: Clone,
    {
        self.read(true, T::clone)
    }

    #[track_caller]
    pub fn get_untracked(&self) -> T
    where
        T: Clone,
    {
        self.read(false, T::clone)
    }

    #[track_caller]
    pub fn with<V>(&self, f: impl FnOnce(&T) -> V) -> V {
        self.read(true, f)
    }

    #[track_caller]
    pub fn with_untracked<V>(&self, f: impl FnOnce(&T) -> V) -> V {
        self.read(false, f)
    }

    #[track_caller]
    pub fn try_get(&self) -> Option<T>
    where
        T: Clone,
    {
        self.handle.try_read(true, T::clone)
    }

    pub fn id(&self) -> u64 {
        self.handle.id.data().as_ffi()
    }

    pub fn is_alive(&self) -> bool {
        self.handle.is_alive()
    }

    pub fn is_observed(&self) -> bool {
        self.handle.is_observed()
    }

    pub fn read_only(&self) -> ReadSignal<T> {
        Signal {
            handle: self.handle,
            marker: PhantomData,
        }
    }
}

impl<U> Signal<bool, U> {
    pub fn pick<V: Clone + 'static>(self, on: V, off: V) -> impl Fn() -> V + Clone + 'static {
        let source = self.read_only();
        move || {
            if source.get() {
                on.clone()
            } else {
                off.clone()
            }
        }
    }
}

impl Signal<bool> {
    pub fn toggle(&self) {
        self.update(bool::toggle);
    }
}

impl<T: 'static> Signal<T> {
    #[track_caller]
    fn write<U>(&self, f: impl FnOnce(&mut T) -> U) -> Option<U> {
        let result = self.try_update(f);
        if result.is_none() && cfg!(debug_assertions) {
            self.handle.panic_disposed("signal", "write to");
        }
        result
    }

    #[track_caller]
    pub fn set(&self, value: T) {
        self.write(|v| replace(v, value));
    }

    #[track_caller]
    pub fn set_if_changed(&self, value: T) -> bool
    where
        T: PartialEq,
    {
        match self.handle.try_read(false, |v: &T| *v != value) {
            Some(false) => false,
            _ => self.write(|v| replace(v, value)).is_some(),
        }
    }

    #[track_caller]
    pub fn update(&self, f: impl FnOnce(&mut T)) {
        self.write(f);
    }

    pub fn try_update<U>(&self, f: impl FnOnce(&mut T) -> U) -> Option<U> {
        self.handle.try_update(f)
    }

    pub fn try_set(&self, value: T) -> Result<(), T> {
        if !self.is_alive() {
            return Err(value);
        }
        self.set(value);
        Ok(())
    }

    #[track_caller]
    pub fn sender(&self) -> SignalSender<T> {
        SignalSender::new(self.handle, with_rt(Graph::mailbox))
    }
}
