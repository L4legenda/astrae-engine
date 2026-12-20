// Adapted from bevy-editor image_animation_fx.wesl for Astrae UI.
// Kind (0 panel, 1 film strip), time in seconds, physical pixels per logical pixel, opacity.
// Theme accent in linear RGB.
// Eased playback (0..1), film travel in logical pixels, emphasis, unused.

fn hash(p: vec2<f32>) -> f32 {
    return fract(sin(dot(p, vec2<f32>(127.1, 311.7))) * 43758.5453);
}

fn round_box(p: vec2<f32>, half_size: vec2<f32>, radius: f32) -> f32 {
    let q = abs(p) - half_size + vec2<f32>(radius);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - radius;
}

// Dark glass with a fine rim. A soft light rests on the top-left of the rim; while frames
// play, a warm glint circles the panel.
fn panel(in: UiQuad, distance: f32, density: f32) -> vec3<f32> {
    let playing = material.motion.x;
    let time = material.metrics.y;
    let uv = in.uv;
    var body = mix(vec3<f32>(0.058, 0.055, 0.068), vec3<f32>(0.026, 0.027, 0.036), smoothstep(0.0, 1.0, uv.y));
    let haze = exp(-length((uv - vec2<f32>(0.12, -0.25)) * vec2<f32>(1.0, 1.8)) * 2.4);
    body += material.tint.rgb * haze * (0.030 + 0.045 * playing);
    body += (hash(floor(uv * in.size / density)) - 0.5) * 0.007;
    let inner = exp(-abs(distance + 1.8) * 1.1) * (1.0 - uv.y) * 0.075;
    let rim = exp(-abs(distance + 0.6) * 2.0);
    let p = (uv - vec2<f32>(0.5)) * vec2<f32>(1.0, in.size.y / max(in.size.x, 1.0));
    let angle = atan2(p.y, p.x);
    let rest = pow(max(cos(angle + 2.35), 0.0), 3.0);
    let glint = pow(max(cos(angle - time * 1.7), 0.0), 22.0) * playing;
    let rim_color = mix(vec3<f32>(0.150, 0.142, 0.165), material.tint.rgb, clamp(rest * 0.55 + glint, 0.0, 1.0));
    return mix(body + vec3<f32>(inner), rim_color, rim * (0.6 + 0.4 * glint));
}

// A recessed film strip: sprocket holes along both edges travel while frames play.
fn film(in: UiQuad, density: f32) -> vec3<f32> {
    let playing = material.motion.x;
    let size = in.size / density;
    let lp = in.uv * size;
    var color = vec3<f32>(0.016, 0.017, 0.023);
    // Recess: darker under the top edge, a faint lip at the bottom.
    color *= 1.0 - 0.55 * exp(-lp.y / 7.0);
    color += vec3<f32>(0.020) * exp(-(size.y - lp.y) / 2.0);
    let period = 15.0;
    let x = (fract((lp.x + material.motion.y) / period) - 0.5) * period;
    var holes = 0.0;
    var lip = 0.0;
    for (var row = 0; row < 2; row += 1) {
        let center = select(size.y - 6.5, 6.5, row == 0);
        let d = round_box(vec2<f32>(x, lp.y - center), vec2<f32>(3.6, 2.4), 1.4);
        holes = max(holes, 1.0 - smoothstep(-0.45, 0.45, d));
        lip = max(lip, exp(-abs(d) * 1.6) * select(0.0, 1.0, lp.y > center));
    }
    let hole = vec3<f32>(0.070, 0.066, 0.078) + material.tint.rgb * 0.10 * playing;
    color = mix(color, hole, holes * 0.85);
    color += vec3<f32>(0.035) * lip;
    // Rails between the holes and the frames.
    let rail = exp(-abs(lp.y - 12.5) * 1.3) + exp(-abs(size.y - 12.5 - lp.y) * 1.3);
    color += vec3<f32>(0.016) * rail + material.tint.rgb * rail * 0.025 * playing;
    // Fade toward the sides so a long strip reads as scrollable.
    let side = min(lp.x, size.x - lp.x);
    color *= mix(0.55, 1.0, smoothstep(0.0, 26.0, side));
    return color;
}

fn shade(in: UiQuad) -> vec4<f32> {
    let density = max(material.metrics.z, 0.5);
    let point = (in.uv - vec2<f32>(0.5)) * in.size;
    let distance = inset_box(point, in.size, in.radius, 0.55 * density) / density;
    let coverage = 1.0 - smoothstep(-0.6, 0.55, distance);
    var color: vec3<f32>;
    if material.metrics.x < 0.5 {
        color = panel(in, distance, density);
    } else {
        color = film(in, density);
    }
    return vec4<f32>(color, coverage * material.metrics.w);
}

@fragment
fn fragment(in: Fullscreen) -> @location(0) vec4<f32> {
    return output_color(shade(quad(in.uv)));
}
