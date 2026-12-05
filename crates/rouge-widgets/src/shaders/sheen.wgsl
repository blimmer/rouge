fn effect(in: EffectInput) -> vec4<f32> {
    let content = sample_content(in.local);
    let top = 1.0 - smoothstep(0.0, 0.6, in.uv.y);
    let rim = smoothstep(-1.5, -0.25, in.distance) * (1.0 - smoothstep(0.1, 0.55, in.uv.y));
    let bottom = smoothstep(0.5, 1.0, in.uv.y);
    let light = param(0) * ((top * 0.55 + rim * 0.9) * in.coverage);
    let shade = param(1) * (bottom * in.coverage);
    let tint = light + shade * (1.0 - light.a);
    return tint + content * (1.0 - tint.a);
}
