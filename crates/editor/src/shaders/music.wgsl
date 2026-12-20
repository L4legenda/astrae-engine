// One pass in panel coordinates. The only clock is the music drawer's
// smoothed transport, so all layers stop together on pause or window drag.
struct Music {
    size: vec2f, // logical points
    time: f32,
    seed: f32,
    bands: vec3f,
    reveal: f32, // 0..1 during creation, 2 during playback
    dpi: f32,
    srgb: f32,
    header: f32,
    _pad: f32,
}
@group(0) @binding(0) var<uniform> music: Music;

fn sq(x: f32) -> f32 { return x * x; }

// Cool and warm stops in linear light. The ribbons sample different parts
// of the gradient as they move past one another.
fn spectrum(u: f32) -> vec3f {
    var c = mix(vec3f(0.045, 0.105, 1.0), vec3f(0.006, 0.86, 1.0), smoothstep(-0.09, 0.19, u));
    c = mix(c, vec3f(0.085, 0.073, 1.0), smoothstep(0.19, 0.38, u));
    c = mix(c, vec3f(0.56, 0.026, 1.0), smoothstep(0.38, 0.54, u));
    c = mix(c, vec3f(1.0, 0.023, 0.27), smoothstep(0.54, 0.72, u));
    return mix(c, vec3f(1.0, 0.52, 0.065), smoothstep(0.72, 0.95, u));
}

fn ribbon(uv: vec2f, k: f32, envelope: f32) -> vec3f {
    let x = uv.x;
    let t = music.time;
    let seed = music.seed;
    let bass = music.bands.x;
    let mid = music.bands.y;
    let high = music.bands.z;
    let phase = seed + k * 2.0944;
    let drift = t * (0.76 + k * 0.13);
    let swing = x * 14.0 - drift + phase + 0.67 * sin(x * 7.1 + t * 0.41 + seed);
    let fold = 21.0 * x + drift * 0.64 + phase * 1.7;
    let swell = sin(swing) * 0.68 + sin(fold) * 0.32;
    let ripples = sin(x * 39.0 - t * 1.72 + phase) * (0.018 + 0.026 * mid);
    let center = 0.51 + envelope * ((0.25 + 0.088 * bass) * swell + ripples)
        + 0.034 * sin(9.0 * x + seed - t * 0.47);
    // Signed width makes the two luminous edges exchange places at a twist.
    let twist = sin(10.8 * x + phase * 0.8 + drift * 0.48 + 0.62 * sin(fold));
    let half = (0.021 + envelope * (0.108 + 0.044 * mid)) * twist;
    let y = (uv.y - center) * music.size.y;
    let radius = half * music.size.y;
    let d = vec2f(y - radius, y + radius);
    // Distance to each edge, perpendicular to the local slope in points.
    let slope = dpdx(d) * music.dpi;
    let dist = abs(d) * inverseSqrt(vec2f(1.0) + slope * slope);
    let edge = min(dist.x, dist.y);
    let width = max(0.54 / music.dpi, 0.45);
    let core = exp2(-sq(edge / width));
    let halo = 0.24 / (1.0 + sq(edge * 0.48)) + 0.055 / (1.0 + sq(edge * 0.09));

    // Closely spaced filaments blend into a continuous surface near folds.
    let v = y / max(abs(radius), 1.0);
    let inside = 1.0 - smoothstep(0.92, 1.02, abs(v));
    let thread = v * 5.5 + 0.39 * sin(fold - v * 2.0 + drift);
    let spacing = max(fwidth(thread), 0.001);
    let line = abs(fract(thread + 0.5) - 0.5) / spacing;
    let silk = exp2(-sq(line * 2.1)) * (1.0 - smoothstep(0.24, 0.6, spacing));
    let body = inside * (0.026 + 0.11 * silk + 0.042 * v * v);

    let flow = x * 12.57 - t * (1.8 + k * 0.41) + phase;
    let pulse = exp2((cos(flow) - 1.0) * 7.0);
    let glint = exp2((cos(flow) - 1.0) * 390.0);
    let tint = spectrum(x + (k - 1.0) * (0.11 + 0.092 * mid)
        + 0.098 * sin(swing * 0.52 + t * 0.88 + bass * 0.55));
    let strength = (1.0 - 0.21 * k) * (0.74 + 0.42 * bass + 0.36 * mid + 0.98 * pulse);
    let haze = 0.045 * exp2(-sq(y / (music.size.y * 0.19)));
    let spark = glint * exp2(-sq(dist.x * 0.28)) * (0.33 + high * 1.5);
    return strength * (tint * (body + halo + haze + core * 1.05)
        + vec3f(core * (0.105 + pulse * 0.24) + spark));
}

// Each slowly drifting cell owns a single point with a soft, pulsing halo.
fn dust(pixel: vec2f, cell_size: f32, speed: f32) -> f32 {
    let t = music.time;
    let grid = (pixel - vec2f(1.0, -0.32) * t * speed) / cell_size;
    let cell = floor(grid) + vec2f(music.seed, speed);
    var p = fract(cell.xyx * vec3f(0.1031, 0.1030, 0.0973));
    p += dot(p, p.yzx + 33.33);
    let random = fract((p.xxy + p.yzz) * p.zyx);
    let delta = (fract(grid) - (0.26 + random.xy * 0.48)) * cell_size;
    let d2 = dot(delta, delta);
    let size = 0.35 + random.z * random.z * 0.81;
    let twinkle = 0.55 + 0.45 * sin(t * (0.8 + random.z) + random.x * 44.0);
    return (exp2(-d2 / sq(size)) + 0.09 * exp2(-d2 / 8.0))
        * twinkle * (0.15 + random.z * 0.85) * (1.0 - smoothstep(9.0, 21.0, d2));
}

@fragment
fn fragment(input: Fullscreen) -> @location(0) vec4f {
    let uv = input.uv;
    let pixel = uv * music.size;
    let spread = sqrt(max(0.0, 4.0 * uv.x * (1.0 - uv.x)));
    let envelope = 0.12 + 0.88 * spread;
    var light = ribbon(uv, 0.0, envelope) + ribbon(uv, 1.0, envelope) + ribbon(uv, 2.0, envelope);
    let tint = spectrum(uv.x + 0.07 * sin(music.time * 0.6 + music.seed));
    let sparkle = dust(pixel, 18.0, 7.0) * 0.35 + dust(pixel, 39.0, 14.0);
    light += mix(tint, vec3f(1.0), 0.32) * sparkle * (0.65 + 1.7 * music.bands.z);
    let dx = (music.reveal - uv.x) * music.size.x;
    light *= 0.11 + 0.89 * smoothstep(-28.0, 28.0, dx);
    light += tint * exp2(-sq(dx / 12.0) - sq((uv.y - 0.5) * 4.5)) * 0.48;
    let title = (1.0 - smoothstep(175.0, 380.0, pixel.x))
        * (1.0 - smoothstep(0.85, 1.65, pixel.y / music.header));
    let vignette = (0.16 + spread * 0.84) * (1.0 - smoothstep(0.39, 0.53, abs(uv.y - 0.5)));
    let bg = vec3f(0.004, 0.0045, 0.01);
    let color = bg + (1.0 - exp(-light * vignette)) * (1.0 - title * 0.96);
    // Match egui on both linear UNORM swapchains and sRGB capture targets.
    if music.srgb < 0.5 {
        return vec4f(1.055 * pow(color, vec3f(1.0 / 2.4)) - 0.055, 1.0);
    }
    return vec4f(color, 1.0);
}
