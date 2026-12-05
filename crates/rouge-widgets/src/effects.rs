use crate::tokens::{MotionScale, Radius};
use rouge_core::view;
use rouge_core::{Color, Div, Inputs, Point, ShaderEffect, Styled, Theme, Warmup, div};

pub(crate) const RIPPLE_SECONDS: f32 = 0.5;
const SHIMMER_SECONDS: f32 = 1.6;
const SHIMMER_SPAN: f32 = 240.0;

pub(crate) struct Ripple {
    pub(crate) center: Point,
    pub(crate) ink: Color,
}

impl ShaderEffect for Ripple {
    const WGSL: &'static str = include_str!("shaders/ripple.wgsl");
    const INPUTS: Inputs = Inputs::CONTENT;
    const CLOCK: Option<usize> = Some(0);

    fn uniforms(&self, uniforms: &mut [f32; 16]) {
        uniforms[1..4].copy_from_slice(&[RIPPLE_SECONDS, self.center.x, self.center.y]);
        uniforms[4..8].copy_from_slice(&self.ink.premultiplied());
    }
}

struct Shimmer {
    glint: Color,
}

impl ShaderEffect for Shimmer {
    const WGSL: &'static str = include_str!("shaders/shimmer.wgsl");
    const INPUTS: Inputs = Inputs::CONTENT;
    const CLOCK: Option<usize> = Some(0);

    fn uniforms(&self, uniforms: &mut [f32; 16]) {
        uniforms[1..3].copy_from_slice(&[SHIMMER_SECONDS, SHIMMER_SPAN]);
        uniforms[4..8].copy_from_slice(&self.glint.premultiplied());
    }
}

pub(crate) struct Sheen {
    pub(crate) light: Color,
    pub(crate) shade: Color,
}

impl ShaderEffect for Sheen {
    const WGSL: &'static str = include_str!("shaders/sheen.wgsl");
    const INPUTS: Inputs = Inputs::CONTENT;

    fn uniforms(&self, uniforms: &mut [f32; 16]) {
        uniforms[0..4].copy_from_slice(&self.light.premultiplied());
        uniforms[4..8].copy_from_slice(&self.shade.premultiplied());
    }
}

pub fn bundled_effects(warmup: Warmup) -> Warmup {
    warmup
        .effect::<Ripple>()
        .effect::<Shimmer>()
        .effect::<Sheen>()
}

pub(crate) fn shimmering(block: Div) -> Div {
    if MotionScale::current() == MotionScale::None {
        return block;
    }
    let theme = Theme::current();
    block.effect(move || Shimmer {
        glint: theme.get().surface_selected,
    })
}

pub(crate) fn overlay(radius: Radius) -> Div {
    view! { <div absolute inset=0.0 pass_through rounded=radius bg=Color::TRANSPARENT/> }
}
