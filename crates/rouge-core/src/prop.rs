use crate::Cursor;
use crate::animation::{LayoutTransition, Spring, Timing, Tween};
use crate::length::Length;
use rouge_reactive::{Signal, memo};
use rouge_render::{BlendMode, Color, EffectInstance, Mask, ShaderEffect};
use std::borrow::Cow;
use std::rc::Rc;

pub enum Prop<T> {
    Static(T),
    Dynamic(Rc<dyn Fn() -> T>),
}

impl<T: Clone> Clone for Prop<T> {
    fn clone(&self) -> Self {
        match self {
            Prop::Static(value) => Prop::Static(value.clone()),
            Prop::Dynamic(compute) => Prop::Dynamic(compute.clone()),
        }
    }
}

impl<T: Clone> Prop<T> {
    pub fn get(&self) -> T {
        match self {
            Prop::Static(value) => value.clone(),
            Prop::Dynamic(compute) => compute(),
        }
    }
}

impl<T: 'static> Prop<T> {
    pub fn map<U>(self, f: impl Fn(T) -> U + 'static) -> Prop<U> {
        match self {
            Prop::Static(value) => Prop::Static(f(value)),
            Prop::Dynamic(compute) => Prop::Dynamic(Rc::new(move || f(compute()))),
        }
    }
}

impl<T: Clone + PartialEq + 'static> Prop<T> {
    pub fn memo(self) -> Prop<T> {
        match self {
            Prop::Static(value) => Prop::Static(value),
            Prop::Dynamic(compute) => {
                let shared = memo(move || compute());
                Prop::Dynamic(Rc::new(move || shared.get()))
            }
        }
    }
}

impl<T: Default> Default for Prop<T> {
    fn default() -> Self {
        Prop::Static(T::default())
    }
}

pub trait PropFrom<T> {
    fn prop_from(value: T) -> Self;
}

impl<T> PropFrom<T> for T {
    fn prop_from(value: T) -> Self {
        value
    }
}

impl PropFrom<f32> for Length {
    fn prop_from(value: f32) -> Self {
        Length::Px(value)
    }
}

impl PropFrom<i32> for Length {
    fn prop_from(value: i32) -> Self {
        Length::Px(value as f32)
    }
}

impl PropFrom<Cursor> for Option<Cursor> {
    fn prop_from(value: Cursor) -> Self {
        Some(value)
    }
}

impl PropFrom<Timing> for LayoutTransition {
    fn prop_from(value: Timing) -> Self {
        value.into()
    }
}

impl PropFrom<Spring> for LayoutTransition {
    fn prop_from(value: Spring) -> Self {
        value.into()
    }
}

impl PropFrom<Tween> for LayoutTransition {
    fn prop_from(value: Tween) -> Self {
        value.into()
    }
}

impl PropFrom<&str> for String {
    fn prop_from(value: &str) -> Self {
        value.to_owned()
    }
}

impl PropFrom<&'static str> for Cow<'static, str> {
    fn prop_from(value: &'static str) -> Self {
        Cow::Borrowed(value)
    }
}

impl PropFrom<String> for Cow<'static, str> {
    fn prop_from(value: String) -> Self {
        Cow::Owned(value)
    }
}

impl PropFrom<u32> for Color {
    fn prop_from(value: u32) -> Self {
        Color::rgb(value)
    }
}

impl PropFrom<Mask> for Option<Mask> {
    fn prop_from(value: Mask) -> Self {
        Some(value)
    }
}

impl PropFrom<BlendMode> for Option<BlendMode> {
    fn prop_from(value: BlendMode) -> Self {
        Some(value)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct AnyEffect(pub(crate) Option<EffectInstance>);

impl AnyEffect {
    pub fn new(effect: impl ShaderEffect) -> Self {
        AnyEffect(Some(EffectInstance::new(&effect)))
    }

    pub const fn none() -> Self {
        AnyEffect(None)
    }
}

impl<T: ShaderEffect> PropFrom<T> for AnyEffect {
    fn prop_from(effect: T) -> Self {
        Self::new(effect)
    }
}

pub trait IntoProp<T, U> {
    fn into_prop(self) -> Prop<T>;
}

#[doc(hidden)]
pub(crate) mod markers {
    pub struct Value;
    pub struct Func;
    pub struct Reactive;
    pub struct Same;
}

impl<T: PropFrom<U>, U> IntoProp<T, markers::Value> for U {
    fn into_prop(self) -> Prop<T> {
        Prop::Static(T::prop_from(self))
    }
}

impl<T: PropFrom<U>, U, V: Fn() -> U + 'static> IntoProp<T, markers::Func> for V {
    fn into_prop(self) -> Prop<T> {
        Prop::Dynamic(Rc::new(move || T::prop_from(self())))
    }
}

impl<T: Clone + 'static, U, V: PropFrom<T>> IntoProp<V, markers::Reactive> for Signal<T, U> {
    fn into_prop(self) -> Prop<V> {
        let source = self.read_only();
        Prop::Dynamic(Rc::new(move || V::prop_from(source.get())))
    }
}

impl<T> IntoProp<T, markers::Same> for Prop<T> {
    fn into_prop(self) -> Prop<T> {
        self
    }
}
