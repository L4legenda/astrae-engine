// Both transitions run over the actual portrait. All distances are in UI points.
fn beacon(p: vec2<f32>) -> f32 {
    let r = length(p);
    let rays = exp(-abs(p) * 1.75 - abs(p.yx) * vec2<f32>(0.17, 0.11));
    return 1.5 * exp(-square(r / 2.0)) + 0.35 * exp(-r / 6.0) + rays.x + rays.y;
}

// A projected orbit, with a fine track and a short luminous wake. Correcting
// the distance by its gradient keeps the stroke thin at the ends of the ellipse.
fn orbit(p: vec2<f32>, axes: vec2<f32>, tilt: f32, angle: f32, limb: f32) -> f32 {
    let axis = vec2<f32>(cos(tilt), sin(tilt));
    let q = vec2<f32>(dot(p, axis), dot(p, vec2<f32>(-axis.y, axis.x)));
    let uv = q / axes;
    let r = max(length(uv), 0.0001);
    let n = uv / r;
    let d = (r - 1.0) / max(length(n / axes), 0.0001);
    let head = vec2<f32>(cos(angle), sin(angle));
    let behind = smoothstep(-0.05, 0.12, n.x * head.y - n.y * head.x);
    let tail = behind * exp((dot(head, n) - 1.0) * 3.6);
    let track = (0.15 + tail * 0.83) * exp(-square(d / 0.73))
              + 0.19 * tail * exp(-abs(d) / 3.2);
    let visible = max(smoothstep(-2.0, 2.0, q.y), smoothstep(-1.0, 1.0, limb));
    return (track + beacon(q - head * axes)) * visible;
}

fn eclipse(p: vec2<f32>, size: vec2<f32>, t: f32, sdf: f32) -> vec4<f32> {
    let gold = material.tint.rgb;
    let ice = vec3<f32>(0.28, 0.62, 1.0);
    let scale = min(size.x, size.y);
    // Keep the initial flash short and let the satellites travel farther before the reveal.
    let rise = smoothstep(0.016, 0.192, t);
    let open = smoothstep(0.29, 0.94, t);
    let settle = 1.0 - smoothstep(0.75, 1.0, t);
    let pos = p + vec2<f32>(0.0, 13.0 * (1.0 - open));
    // The dark disk grows into the exact rounded silhouette of the card.
    let extent = mix(vec2<f32>(scale * 0.32 * rise), size, open);
    let corner = mix(min(extent.x, extent.y) * 0.5, 14.0, smoothstep(0.53, 0.94, t));
    let limb = rounded_rect_distance(pos, extent, corner);
    let inside = 1.0 - smoothstep(-0.8, 0.8, limb);
    let veil = (1.0 - smoothstep(-0.4, 0.9, sdf)) * smoothstep(0.18, 0.31, t);
    let disk = inside * rise * (1.0 - smoothstep(0.31, 0.49, t));
    let mask = max(disk, veil * (1.0 - inside)) * settle;
    let sky = mix(vec3<f32>(0.004, 0.007, 0.016), vec3<f32>(0.001, 0.0015, 0.005), inside);

    let sun = vec2<f32>(cos(5.6 * t - 3.75), sin(5.6 * t - 3.75));
    let facing = dot(pos / max(1.0, length(pos)), sun);
    let arc = exp((facing - 1.0) * 4.2);
    let rim = exp(-square(limb / 1.05)) + 0.48 * exp(-abs(limb) / 4.0);
    let corona = exp(-abs(limb) / select(5.0, 13.0, limb > 0.0)) * (0.13 + 0.37 * arc);
    var light = mix(ice, gold, smoothstep(-0.8, 0.3, facing))
              * (rim * (0.46 + 1.3 * arc) + corona) * rise * settle;
    light += vec3<f32>(1.0, 0.88, 0.62) * beacon(pos - sun * (0.5 * extent.x))
           * smoothstep(0.016, 0.072, t) * (1.0 - smoothstep(0.30, 0.46, t));

    let travel = smoothstep(0.024, 0.176, t) * (1.0 - smoothstep(0.42, 0.69, t));
    if travel > 0.0 {
        let span = scale * (0.14 + 0.25 * rise + 0.11 * open);
        let tilt = 0.22 * smoothstep(0.12, 0.64, t);
        light += travel * (
            gold * orbit(pos, span * vec2<f32>(1.0, 0.32), -0.42 - tilt, 13.125 * t - 1.8, limb)
          + ice * orbit(pos, span * vec2<f32>(0.84, 0.38), 0.61 + tilt, 15.0 * t + 1.1, limb));
    }
    light *= 1.0 - smoothstep(0.0, 6.0, sdf);
    // Keep a few extra alpha levels for the dim outer halo on 8-bit surfaces.
    // Stronger trails use peak coverage so they don't darken the portrait.
    let peak = min(1.0, max(light.r, max(light.g, light.b)));
    let alpha = max(mask, max(peak, 0.25 * sqrt(peak)));
    return output_color(vec4<f32>((sky * mask + light) / max(alpha, 0.001), alpha * material.metrics.w));
}

// Removal sheds two layers of drifting stars behind a curved wave.
fn seed(cell: vec2<f32>) -> vec3<f32> {
    var p = fract(cell.xyx * vec3<f32>(0.1031, 0.1030, 0.0973));
    p += dot(p, p.yxz + 33.33);
    return fract((p.xxy + p.yxx) * p.zyx);
}

fn cloud(p: vec2<f32>) -> f32 {
    let id = floor(p);
    let w = smoothstep(vec2<f32>(0.0), vec2<f32>(1.0), fract(p));
    return mix(mix(seed(id).x, seed(id + vec2<f32>(1, 0)).x, w.x),
               mix(seed(id + vec2<f32>(0, 1)).x, seed(id + vec2<f32>(1, 1)).x, w.x), w.y);
}

fn sparks(p: vec2<f32>, spacing: f32, t: f32) -> f32 {
    let cell = p / spacing;
    let rnd = seed(floor(cell));
    let local = (fract(cell) - 0.5 - (rnd.xy - 0.5) * 0.62) * spacing;
    let d2 = dot(local, local);
    let flicker = 0.65 + 0.35 * sin(19.0 * t + rnd.y * 31.0);
    let point = exp(-d2 / (0.23 + 0.62 * rnd.z));
    let rays = exp(-abs(local.x * local.y) * 1.8 - d2 * 0.085);
    let flare = select(0.0, rays + 0.24 * exp(-d2 * 0.12), rnd.z > 0.89 && spacing > 16.0);
    return (point + flare) * flicker * rnd.z * rnd.z;
}

@fragment
fn fragment(in: Fullscreen) -> @location(0) vec4<f32> {
    let size = material.metrics.xy;
    let t = material.metrics.z;
    let p = (local_uv(in.uv) - 0.5) * material.target_info.yz;
    let uv = p / size + 0.5;
    let sdf = rounded_rect_distance(p, size, 14.0);
    if material.motion.x > 0.5 {
        return eclipse(p, size, t, sdf);
    }
    let inside = 1.0 - smoothstep(-0.6, 0.6, sdf);
    let drift = p + vec2<f32>(t * 34.0, t * 88.0);
    let mist = cloud(drift / 36.0);
    let grain = cloud(p / 8.0) - 0.5;
    // Sweep from the trash button towards the upper left. The noise is
    // fixed in card space so individual flecks peel away without flicker.
    let bend = 0.053 * sin(uv.x * 5.6 + t * 4.0) + 0.032 * sin(uv.x * 11.0 - t * 6.0);
    let front = (1.65 * t - 0.10 + 0.80 * uv.y + 0.20 * uv.x - 1.0 + bend) * size.y;
    let d = front + (cloud(p / 27.0) - 0.5) * 29.0 + grain * 10.0;
    let eaten = smoothstep(-2.0, 3.0, d) * inside * (1.0 - smoothstep(0.68, 0.86, t));
    let edge = exp(-abs(d) * 0.52) + 0.38 * exp(-abs(d) * 0.088);
    let nebula = exp(-square((d - 26.0) / 34.0)) * mist;
    let curl = vec2<f32>(sin(drift.y * 0.044 + t * 3.0), cos(drift.x * 0.065 + t * 4.0));
    let field = sparks(drift + 7.0 * curl, 7.5, t) * 0.92
              + sparks(p + 4.0 * curl + vec2<f32>(-21.0 * t, 53.0 * t), 22.0, t) * 1.6;
    let stars = field * smoothstep(-20.0, 5.0, d) * (1.0 - smoothstep(38.0, 170.0, d));
    let envelope = smoothstep(0.0, 0.09, t) * (1.0 - smoothstep(0.65, 1.0, t))
                 * (1.0 - smoothstep(-6.0, 5.0, sdf));
    let sky = vec3<f32>(0.003, 0.004, 0.009);
    let gold = material.tint.rgb;
    let plasma = mix(vec3<f32>(0.17, 0.08, 0.46), gold, smoothstep(0.32, 0.87, mist));
    let light = edge * (gold + vec3<f32>(0.38, 0.18, 0.07)) + plasma * nebula * 0.32
              + stars * mix(vec3<f32>(0.56, 0.67, 1.0), vec3<f32>(1.0, 0.86, 0.57), mist);
    let alpha = max(eaten, min(1.0, (edge + nebula * 0.42 + stars) * envelope));
    let rgb = sky + light * envelope / max(alpha, 0.001);
    return output_color(vec4<f32>(rgb, alpha * material.metrics.w));
}
