// Adapted from bevy-editor image_layer_flyout_fx.wesl for Astrae UI.
fn shade(in: UiQuad) -> vec4<f32> {
    let density = max(material.metrics.z, 0.5);
    let point = (in.uv - vec2<f32>(0.5)) * in.size;
    let distance = inset_box(point, in.size, in.radius, 0.55 * density) / density;
    let coverage = 1.0 - smoothstep(-0.6, 0.55, distance);
    let edge = exp(-abs(distance) / 0.9);
    let travel = mix(-0.25, 1.45, material.metrics.x);
    let glint = exp(-square((in.uv.y + (1.0 - in.uv.x) * 0.2 - travel) / 0.16));
    let sweep = glint * sin(material.metrics.x * 3.14159);
    let top_light = (1.0 - in.uv.y) * 0.005;
    let body = material.tint.rgb + vec3<f32>(top_light) + material.motion.rgb * sweep * 0.035;
    let rim = mix(vec3<f32>(0.070, 0.064, 0.074), material.motion.rgb, sweep * 0.67);
    return vec4<f32>(mix(body, rim, edge), coverage * material.metrics.y);
}

@fragment
fn fragment(in: Fullscreen) -> @location(0) vec4<f32> {
    return output_color(shade(quad(in.uv)));
}
