// Port of Bevy Editor's project_manager/action.wesl to the editor's egui render pass.
struct ActionEffect {
    // Hover, press, ripple age, intensity.
    state: vec4<f32>,
    // Pointer and the ripple origin, in local UVs.
    cursor: vec4<f32>,
    // Size in physical pixels, time, corner radius in physical pixels.
    metrics: vec4<f32>,
    // Primary action, selection, keyboard focus, sRGB render target.
    details: vec4<f32>,
}

@group(0) @binding(0) var<uniform> effect: ActionEffect;

@fragment
fn fragment(in: Fullscreen) -> @location(0) vec4<f32> {
    let size = max(effect.metrics.xy, vec2<f32>(1.0));
    let point = (in.uv - vec2<f32>(0.5)) * size;
    let distance = rounded_rect_distance(point, size - vec2<f32>(0.8), effect.metrics.w);
    let clip = 1.0 - smoothstep(-0.8, 0.3, distance);
    if clip <= 0.0 { return vec4<f32>(0.0); }

    let hover = effect.state.x;
    let press = effect.state.y;
    let primary = effect.details.x;
    let selected = effect.details.y;
    let focused = effect.details.z;
    let time = effect.metrics.z;
    let scale = min(size.x, size.y);
    let delta = (in.uv - effect.cursor.xy) * size / scale;
    let spotlight = exp(-dot(delta, delta) * 2.8);
    let gold = vec3<f32>(1.0, 0.78, 0.43);
    let violet = vec3<f32>(0.51, 0.43, 0.86);
    let ivory = vec3<f32>(1.0, 0.94, 0.80);
    let edge = exp(-max(-distance, 0.0) / 1.2);
    let phase = atan2(point.y, point.x) - time * 0.7;
    let runner = pow(0.5 + 0.5 * cos(phase), 7.0);
    let edge_alpha = edge * (selected * (0.10 + 0.21 * runner)
        + hover * (0.06 + 0.18 * spotlight) + focused * 0.26);
    let glow_alpha = hover * (0.018 + 0.11 * spotlight) * (1.0 - primary * 0.5);

    let sweep_position = fract(time * 0.13) * 1.8 - 0.4;
    let sweep_delta = in.uv.x + in.uv.y * 0.22 - sweep_position;
    let sheen = exp(-sweep_delta * sweep_delta * 85.0);
    let sheen_alpha = primary * (0.014 + sheen * 0.07) * (0.6 + hover * 0.4);

    let age = clamp(effect.state.z, 0.0, 0.85);
    let progress = age / 0.85;
    let radius = length(size) * (1.0 - pow(1.0 - progress, 2.0));
    let ripple_distance = length((in.uv - effect.cursor.zw) * size);
    let wave = (ripple_distance - radius) / max(scale * 0.035, 1.8);
    let envelope = smoothstep(0.0, 0.035, age) * (1.0 - smoothstep(0.12, 0.75, age));
    let ripple_alpha = exp(-wave * wave) * envelope * 0.30;
    let press_alpha = press * 0.075;
    let alpha = glow_alpha + edge_alpha + sheen_alpha + ripple_alpha + press_alpha;
    let light = mix(violet, gold, spotlight * 0.65) * glow_alpha
        + mix(gold, ivory, runner) * edge_alpha
        + ivory * (sheen_alpha + ripple_alpha)
        + vec3<f32>(0.19, 0.10, 0.20) * press_alpha;
    // The base gradient shares the rounded mask with the animated edge.
    if primary > 0.5 || selected > 0.0 {
        let t = 2.0 * dot(in.uv, size) / (size.x + size.y);
        let start = select(vec3<f32>(57.,47.,34.), mix(vec3<f32>(232.,195.,137.), vec3<f32>(251.,223.,168.),hover), primary > 0.5);
        let mid = select(vec3<f32>(32.,30.,35.), vec3<f32>(193.,149.,92.), primary > 0.5);
        let end = select(vec3<f32>(11.,14.,17.), vec3<f32>(179.,136.,84.), primary > 0.5);
        let base = mix(mix(start,mid,min(t,1.0)),end,max(t-1.0,0.0)) / 255.0;
        let linear = select(base / 12.92, pow((base + 0.055) / 1.055, vec3<f32>(2.4)), base > vec3<f32>(0.04045));
        let fill = select(base, linear, effect.details.w > 0.5);
        let color = fill * (1.0 - min(alpha,0.46)) + light;
        return vec4<f32>(color, clip * max(primary, selected * (1.0 - hover * 0.4)));
    }
    return vec4<f32>(light / max(alpha, 0.00001), min(alpha, 0.46) * clip * effect.state.w);
}
