// Composite after temporal resolve so the moving light never enters the history.
// The mist and drifting dust live in screen space, the wave on real surfaces.
fn reveal_dust(p: vec2<f32>, t: f32) -> f32 {
    // Bend the lattice, vary focus and let motes rise at different speeds.
    let drift = vec2<f32>(sin(p.y * 13.0 + t), sin(p.x * 11.0 - t));
    let q = p * 16.0 + drift * 0.3 + vec2<f32>(-0.18, 0.93) * t;
    let cell = floor(q);
    let seed = hash12(cell + 73.4);
    let focus = hash12(cell + 43.1);
    let center = vec2<f32>(seed, hash12(cell + 12.7)) * 0.68 + 0.16;
    let d = fract(q) - center + vec2<f32>(0.0, 0.18 * (focus - 0.5) * t);
    let pulse = max(0.0, sin(37.0 * seed + t * (2.0 + 4.0 * focus)));
    let radius = dot(d, d);
    let core = exp2(-radius * (780.0 + 4800.0 * focus));
    let blur = exp2(-radius * 91.0);
    return (core + 0.09 * blur) * pulse * pulse * (0.2 + 0.8 * seed);
}

fn reveal(color: vec3<f32>, mask: f32, uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let scene_weight = clamp(mask, 0.0, 1.0);
    if (scene_weight == 0.0) {
        return color;
    }
    let t = post.reveal_screen.z;
    let amplitude = 1.0 - smoothstep(0.78, 1.0, t);
    let extent = post.reveal_sphere.w;
    let wave = clamp((t - 0.135) / 0.865, 0.0, 1.0);
    let travel = wave * wave * (2.65 - 1.65 * wave);
    let radius = (extent + 0.7) * travel;
    let warm = vec3<f32>(1.0, 0.70, 0.37);
    let jade = vec3<f32>(0.21, 0.86, 0.73);

    // A small pool of light anchors the subject in the darkness before the room appears.
    let plane = (uv - post.reveal_screen.xy) * vec2<f32>(post.reveal_screen.w, 1.0);
    let halo = plane + vec2<f32>(0.0, 0.067);
    let pool = plane * vec2<f32>(1.0, 3.2);
    let footlight = exp2(-dot(pool, pool) * 320.0);
    let haze = exp2(-dot(halo, halo) * 19.0);
    let aura = exp2(-dot(halo, halo) * 72.0);
    let dust = reveal_dust(plane, t);
    let sparks = reveal_dust(plane * 1.65 + 5.45, t * 0.73);
    let breath = 0.5 - 0.5 * cos(6.2831853 * min(1.0, t * 2.5));
    var veil = vec3<f32>(0.0013, 0.004, 0.007) + jade * (0.027 * haze + 0.044 * aura);
    veil += warm * (footlight * (0.11 + 0.12 * breath) + dust * (0.063 + 0.52 * haze));
    veil += jade * (sparks * (0.012 + 0.16 * haze) + breath * aura * 0.05);

    var result = veil;
    if (depth < 1.0 && wave > 0.0) {
        let p = world_from_uv(uv, depth) - post.reveal_sphere.xyz;
        let dist = length(p);
        let width = 0.23 + 0.023 * extent;
        if (dist < radius - 2.7 * width) {
            return color;
        }
        if (dist < radius + 2.2 * width) {
            // Slightly uneven concentric filaments, continuous across walls and floor.
            let a = dot(p, vec3<f32>(2.1, 3.2, -1.7)) + 5.0 * t;
            let b = dot(p, vec3<f32>(-3.7, 1.8, -5.1)) - 6.0 * t;
            let flow = sin(a) * 0.12 + sin(b) * 0.06 + sin(3.0 * a + b) * 0.024;
            let s = (radius - dist) / width + flow;
            let ignite = smoothstep(0.0, 0.32, radius);
            let edge = exp2(-s * s * 130.0);
            let echo = s - 0.37 + 0.12 * sin(b + a);
            let silk = exp2(-echo * echo * 150.0) * (0.5 + 0.5 * sin(a - b));
            let glow = exp2(-s * s * 3.2);
            let mist = exp2(-s * s * 0.94) * (1.0 - smoothstep(1.3, 2.0, abs(s)));
            let lit = mix(vec3<f32>(0.73, 1.0, 0.93), warm, 0.5 + 0.5 * sin(a));
            let light = jade * (0.17 * glow + 0.055 * mist) + lit * (0.72 * edge + 0.16 * silk);
            let luminance = dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
            let wash = mix(jade * luminance, color, smoothstep(-0.35, 1.25, s));
            result = mix(veil, wash, smoothstep(-0.66, 0.78, s) * ignite);
            result += (light + warm * ((dust * 2.8 + 1.45 * sparks) * mist)) * ignite;
        }
    }
    return mix(color, result, amplitude * scene_weight);
}
