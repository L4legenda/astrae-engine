// Sweep through the original egui row, leaving a short wave of luminous dust.
struct Row {
    size: vec2f,
    progress: f32,
    seed: f32,
    dpi: f32,
    srgb: f32,
    _pad: vec2f,
}
@group(0) @binding(0) var<uniform> row: Row;

fn noise(cell: vec2f) -> vec3f {
    var p = fract((cell.xyx + row.seed) * vec3f(0.1031, 0.1030, 0.0973));
    p += dot(p, p.yzx + 33.33);
    return fract((p.xxy + p.yzz) * p.zyx);
}

// Each particle stays inside a moving cell. Two scales drift at different speeds.
fn dust(pixel: vec2f, cell: f32, t: f32) -> f32 {
    let grid = (pixel + vec2f(-42.0, 28.0) * t * (cell * 0.23)) / cell;
    let n = noise(floor(grid));
    let d = (fract(grid) - 0.25 - n.xy * 0.5) * cell;
    let r = max(0.49 / row.dpi, 0.23 + 0.092 * cell * n.z);
    let rr = dot(d, d) / (r * r);
    return (exp2(-rr) + 0.10 * exp2(-rr * 0.18)) * (0.25 + n.z);
}

@fragment
fn fragment(input: Fullscreen) -> @location(0) vec4f {
    let p = input.uv * row.size;
    let t = row.progress;
    let y = p.y - row.size.y * 0.5;
    let travel = smoothstep(0.0, 0.66, t);
    let x = p.x - mix(row.size.x + 31.0, -44.0, travel);
    let ripple = 5.0 * sin(y * 0.14 + t * 9.0) + 2.5 * sin(y * 0.42 - t * 12.0);
    let grain = noise(floor(p / 2.2)).x;
    let edge = x + ripple + (grain - 0.5) * 13.0;
    let erase = smoothstep(-1.0, 1.0, edge);
    let hot = exp2(-abs(edge) * 0.48);
    let glow = exp2(-abs(x + ripple) * 0.115);
    let tail = smoothstep(-9.0, 10.0, x) * exp2(-max(0.0, x) / 55.0);
    let wave = y - sin(x * 0.089 - t * 15.0) * 9.0 - 3.0 * sin(x * 0.17 + t * 8.0);
    let particles = dust(p, 5.0, t) + 0.9 * dust(p, 9.5, t);
    let filament = exp2(-abs(wave) * 1.25) + 0.42 * exp2(-abs(wave + 6.0) * 1.4);
    let trail = tail * (0.75 * filament + particles * (1.5 + exp2(-abs(wave) * 0.1)));
    let fade = (1.0 - smoothstep(0.50, 0.69, t)) * smoothstep(0.0, 0.08, t)
        * smoothstep(0.0, 7.0, row.size.y * 0.5 - abs(y));
    let color = mix(vec3f(1.0, 0.32, 0.055), vec3f(0.86, 0.035, 0.42), smoothstep(-9.0, 28.0, x));
    let tint = mix(color, vec3f(0.09, 0.58, 1.0), smoothstep(25.0, 92.0, x));
    let light = fade * (tint * (0.38 * glow + trail + hot) + vec3f(1.0, 0.72, 0.38) * hot);
    let alpha = max(erase, min(1.0, max(max(light.r, light.g), light.b)));
    // Linear value of PANEL (12, 14, 17), also used under the cleared pixels.
    var rgb = vec3f(0.003677, 0.004391, 0.005605) + light / max(alpha, 0.001);
    if row.srgb < 0.5 {
        rgb = 1.055 * pow(rgb, vec3f(1.0 / 2.4)) - 0.055;
    }
    return vec4f(rgb, alpha);
}
