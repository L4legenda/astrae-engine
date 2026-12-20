// Adapted from bevy-editor image_layer_parameter.wesl for Astrae UI.
fn spectrum(h: f32) -> vec3<f32> {
    return clamp(abs(fract(h + vec3<f32>(0.0, 0.666667, 0.333333)) * 6.0 - 3.0) - 1.0,
        vec3<f32>(0.0), vec3<f32>(1.0));
}

fn shade(in: UiQuad) -> vec4<f32> {
    let size = in.size / max(material.metrics.w, 0.5);
    let x = in.uv.x;
    let y = abs(in.uv.y - 0.5) * size.y;
    let track = 1.0 - smoothstep(2.0, 2.8, y);
    let gold = vec3<f32>(0.70, 0.46, 0.22);
    let neutral = vec3<f32>(0.072, 0.075, 0.09);
    let below = min(material.metrics.x, material.metrics.y);
    let above = max(material.metrics.x, material.metrics.y);
    let px = 0.8 / max(size.x, 1.0);
    let amount = smoothstep(below - px, below + px, x) * (1.0 - smoothstep(above - px, above + px, x));
    var tint = neutral;
    if material.metrics.z > 1.5 {
        tint = mix(neutral, spectrum(x - 0.5), 0.42 + amount * 0.16);
    } else if material.metrics.z > 0.5 {
        tint = mix(neutral, mix(material.tint.rgb, material.motion.rgb, x), 0.66 + amount * 0.18);
    } else {
        tint = mix(neutral, gold, amount * 0.59);
    }
    var alpha = track;
    if material.metrics.y > 0.01 && material.metrics.y < 0.99 {
        let mark = (1.0 - smoothstep(0.5, 1.1, abs(x - material.metrics.y) * size.x))
            * (1.0 - smoothstep(4.0, 5.0, y));
        tint = mix(tint, vec3<f32>(0.61, 0.60, 0.62), mark);
        alpha = max(alpha, mark * 0.9);
    }
    return vec4<f32>(tint, alpha);
}

@fragment
fn fragment(in: Fullscreen) -> @location(0) vec4<f32> {
    return output_color(shade(quad(in.uv)));
}
