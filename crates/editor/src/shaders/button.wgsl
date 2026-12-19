// Port of Bevy Editor's button_fx.wesl.
struct Effect {
    state: vec4<f32>,
    pointer: vec4<f32>,
    metrics: vec4<f32>,
    activation: vec4<f32>,
    radii: vec4<f32>,
}
@group(0) @binding(0) var<uniform> effect: Effect;

@fragment
fn fragment(in: Fullscreen) -> @location(0) vec4<f32> {
    let hover = clamp(effect.state.x, 0.0, 1.0);
    let press = clamp(effect.state.y, 0.0, 1.0);
    let strength = clamp(effect.state.w, 0.0, 1.0);
    let ripple_active = select(0.0, 1.0, effect.state.z >= 0.0 && effect.state.z < 1.2);
    let age = max(effect.state.z, 0.0);
    let ripple_envelope = ripple_active * smoothstep(0.0, 0.055, age)
        * (1.0 - smoothstep(0.16, 0.86, age));
    let click_age = effect.activation.x;
    let afterglow = smoothstep(0.0, 0.025, click_age)
        * (1.0 - smoothstep(0.09, 0.52, click_age));
    if strength <= 0.0 || max(max(hover, press), max(ripple_envelope, afterglow)) <= 0.0001 {
        return vec4<f32>(0.0);
    }

    let size = max(effect.metrics.xy, vec2<f32>(1.0));
    let point = (in.uv - vec2<f32>(0.5)) * size;
    // Fit the effect inside the control's physical-pixel corner radius.
    let border = effect.activation.w;
    let inset = border + 0.6;
    let inner_half_size = max(size * 0.5 - vec2<f32>(inset), vec2<f32>(0.0));
    let corners = select(effect.radii.xy, effect.radii.zw, point.y > 0.0);
    let outer_radius = clamp(select(corners.x, corners.y, point.x > 0.0), 0.0, min(size.x, size.y) * 0.5);
    let radius = select(outer_radius, max(outer_radius - inset, 0.0), border > 0.0);
    let box = abs(point) - (inner_half_size - vec2<f32>(radius));
    let distance_to_edge = length(max(box, vec2<f32>(0.0)))
        + min(max(box.x, box.y), 0.0) - radius;
    let clip = 1.0 - smoothstep(-0.8, 0.25, distance_to_edge);
    if clip <= 0.0 {
        return vec4<f32>(0.0);
    }

    let scale = max(min(size.x, size.y), 1.0);
    let position = point / scale;
    let cursor_uv = clamp(effect.pointer.xy, vec2<f32>(0.0), vec2<f32>(1.0));
    let cursor = (cursor_uv - vec2<f32>(0.5)) * size / scale;
    let cursor_delta = position - cursor;
    let cursor_glow = exp(-dot(cursor_delta, cursor_delta) / 0.44);
    let time = effect.metrics.z;

    // Slow, broad folds feel like moving silk rather than a sweeping flash.
    let flow = position.x * 2.3 + position.y * 3.8 - time * 0.43
        + sin(position.y * 4.2 + time * 0.24) * 0.38;
    let fold = sin(flow);
    let cross_fold = cos(position.x * 1.7 - position.y * 4.1 + time * 0.31);
    let pearl = 0.5 + 0.5 * sin(fold * 2.1 + cross_fold * 0.65 + time * 0.16);
    let amethyst = vec3<f32>(0.37, 0.32, 0.67);
    let rose = vec3<f32>(0.72, 0.36, 0.46);
    let champagne = vec3<f32>(1.0, 0.83, 0.58);
    let ivory = vec3<f32>(1.0, 0.93, 0.82);
    let silk = mix(mix(amethyst, rose, pearl), champagne, cursor_glow * 0.5);
    let sheen = exp(-(fold - 0.18) * (fold - 0.18) * 22.0);
    let filament = exp(-(fold + 0.48) * (fold + 0.48) * 230.0);
    let breathing = 0.91 + 0.09 * sin(time * 1.15 + position.x * 0.4);

    let inner_edge = exp(-max(-distance_to_edge, 0.0) / 1.35);
    let edge_lustre = inner_edge * (0.3 + 0.7 * cursor_glow);
    let hover_alpha = hover * (1.0 - press * 0.32) * breathing;
    let silk_alpha = hover_alpha * (0.025 + cursor_glow * 0.064);
    let sheen_alpha = hover_alpha * (sheen * 0.026 + filament * 0.016)
        * (0.35 + cursor_glow * 0.65);
    let edge_alpha = (hover * 0.14 + press * 0.11) * edge_lustre;

    // A press settles gently into plum while a thin pearly wave travels out
    // from the actual touch point. All distances remain aspect-correct.
    let press_origin = clamp(effect.pointer.zw, vec2<f32>(0.0), vec2<f32>(1.0));
    let ripple_distance = length((in.uv - press_origin) * size);
    let ripple_progress = clamp(age / 0.86, 0.0, 1.0);
    let ripple_radius = length(size)
        * (1.0 - (1.0 - ripple_progress) * (1.0 - ripple_progress));
    let ripple_width = max(scale * 0.025, 1.6);
    let ripple_delta = (ripple_distance - ripple_radius) / ripple_width;
    let ripple_ring = exp(-ripple_delta * ripple_delta * 1.4);
    let ripple_alpha = ripple_ring * ripple_envelope * 0.17;
    let sink_alpha = press * (0.048 + cursor_glow * 0.026);

    // Keep the diagonal silk highlight travelling after a quick click has ended.
    let click_offset = (in.uv - effect.activation.yz) * size / scale;
    let across = click_offset.x + click_offset.y * 1.3;
    let sweep = abs(across) - click_age * 8.0;
    let band = exp(-sweep * sweep * 0.48);
    let grain = sin(across * 2.8 + click_age * 4.0);
    let threads = 0.45 + 0.55 * exp(-grain * grain * 5.0);
    let afterglow_alpha = afterglow * (band * threads * 0.13 + 0.025);
    let total_alpha = silk_alpha + sheen_alpha + edge_alpha + ripple_alpha + sink_alpha + afterglow_alpha;
    let light = silk * silk_alpha
        + ivory * sheen_alpha
        + mix(champagne, ivory, 0.55) * edge_alpha
        + ivory * ripple_alpha
        + vec3<f32>(0.17, 0.075, 0.13) * sink_alpha
        + mix(champagne, ivory, band) * afterglow_alpha;
    // The UI pipeline uses straight alpha; labels render above this material.
    return vec4<f32>(
        light / max(total_alpha, 0.00001),
        min(total_alpha, 0.34) * strength * clip,
    );
}
