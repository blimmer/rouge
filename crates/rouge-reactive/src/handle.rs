use crate::runtime::{NodeId, try_with_rt, with_rt};
use std::hash::{Hash, Hasher};
use std::panic::Location;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Handle {
    pub(crate) id: NodeId,
    #[cfg(debug_assertions)]
    created_at: &'static Location<'static>,
}

impl PartialEq for Handle {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Handle {}

impl Hash for Handle {
    fn hash<T: Hasher>(&self, state: &mut T) {
        self.id.hash(state);
    }
}

impl Handle {
    #[track_caller]
    pub(crate) fn new(id: NodeId) -> Self {
        Handle {
            id,
            #[cfg(debug_assertions)]
            created_at: Location::caller(),
        }
    }

    pub(crate) fn is_alive(&self) -> bool {
        try_with_rt(|rt| rt.is_alive(self.id)).unwrap_or(false)
    }

    pub(crate) fn is_observed(&self) -> bool {
        try_with_rt(|rt| rt.is_observed(self.id)).unwrap_or(false)
    }

    pub(crate) fn dispose(&self) {
        try_with_rt(|rt| rt.dispose(self.id));
    }

    #[cold]
    #[track_caller]
    pub(crate) fn panic_disposed(&self, what: &str, action: &str) -> ! {
        #[cfg(debug_assertions)]
        panic!(
            "rouge-reactive: tried to {action} a {what} that was already disposed \
             (created at {}). Its owning scope no longer exists; create the {what} in \
             a longer-lived scope, or use the `try_` variant.",
            self.created_at
        );
        #[cfg(not(debug_assertions))]
        panic!("rouge-reactive: tried to {action} a {what} that was already disposed");
    }

    #[track_caller]
    pub(crate) fn try_read<T: 'static, U>(
        &self,
        tracked: bool,
        f: impl FnOnce(&T) -> U,
    ) -> Option<U> {
        let at = Location::caller();
        let value = with_rt(|rt| rt.read(self.id, tracked, at))?;
        let guard = value.try_borrow().unwrap_or_else(|_| {
            panic!("rouge-reactive: value read while it is being mutated (read inside `update` of the same signal?)")
        });
        let typed = guard
            .downcast_ref::<Option<T>>()
            .expect("rouge-reactive: handle type does not match stored value")
            .as_ref()
            .expect("rouge-reactive: memo read from inside its own computation");
        Some(f(typed))
    }

    pub(crate) fn try_update<T: 'static, U>(&self, f: impl FnOnce(&mut T) -> U) -> Option<U> {
        let value = with_rt(|rt| rt.value(self.id))?;
        let result = {
            let mut guard = value.try_borrow_mut().unwrap_or_else(|_| {
                panic!("rouge-reactive: signal written while it is being read (write inside `with` of the same signal?)")
            });
            let typed = guard
                .downcast_mut::<Option<T>>()
                .expect("rouge-reactive: handle type does not match stored value")
                .as_mut()
                .expect("rouge-reactive: signals always hold a value");
            f(typed)
        };
        with_rt(|rt| rt.notify(self.id));
        Some(result)
    }
}

macro_rules! impl_handle {
    ($name:ident < $($param:ident),+ >) => {
        impl<$($param),+> Clone for $name<$($param),+> {
            fn clone(&self) -> Self {
                *self
            }
        }

        impl<$($param),+> Copy for $name<$($param),+> {}
    };
    ($name:ident < $($param:ident),+ >, $field:tt) => {
        $crate::handle::impl_handle!($name<$($param),+>);

        impl<$($param),+> PartialEq for $name<$($param),+> {
            fn eq(&self, other: &Self) -> bool {
                self.$field == other.$field
            }
        }

        impl<$($param),+> Eq for $name<$($param),+> {}

        impl<$($param),+> std::hash::Hash for $name<$($param),+> {
            fn hash<V: std::hash::Hasher>(&self, state: &mut V) {
                self.$field.hash(state);
            }
        }

        impl<$($param),+> std::fmt::Debug for $name<$($param),+> {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_tuple(stringify!($name))
                    .field(&self.$field)
                    .finish()
            }
        }
    };
}

pub(crate) use impl_handle;
