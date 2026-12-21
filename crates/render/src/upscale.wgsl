// Reconstruct at display resolution from the current subpixel sample and
// the previous unjittered frame. Store perceptual colour and log distance
// in four bytes per output pixel. Do not accumulate UI or the detail overlay.
fn history_depth(distance: f32) -> f32 {
    return min(log2(1.0 + distance) * 0.125, 1.0);
}

// Bilinear reprojection alone progressively softens fine geometry in a
// camera pan. Approximate a Catmull-Rom filter with five bilinear taps.
fn resample_edge(uv: vec2<f32>) -> vec4<f32> {
    let texel = temporal.reconstruction.xy;
    let coord = uv / texel - 0.5;
    let f = fract(coord);
    let base = floor(coord) + 0.5;
    let left = -0.5 * f * (1.0 - f) * (1.0 - f);
    let right = -0.5 * f * f * (1.0 - f);
    let middle = 1.0 - left - right;
    let inner = f * (0.5 + f * (2.0 - 1.5 * f));
    let mid = (base + inner / middle) * texel;
    let start = (base - 1.0) * texel;
    let end = (base + 2.0) * texel;
    let central = textureSampleLevel(history, linear_sampler, mid, 0.0);
    let x = textureSampleLevel(history, linear_sampler, vec2<f32>(start.x, mid.y), 0.0).rgb * left.x
          + textureSampleLevel(history, linear_sampler, vec2<f32>(end.x, mid.y), 0.0).rgb * right.x;
    let y = textureSampleLevel(history, linear_sampler, vec2<f32>(mid.x, start.y), 0.0).rgb * left.y
          + textureSampleLevel(history, linear_sampler, vec2<f32>(mid.x, end.y), 0.0).rgb * right.y;
    let rgb = (central.rgb * middle.x * middle.y + x * middle.y + y * middle.x)
        / (middle.x + middle.y - middle.x * middle.y);
    return vec4<f32>(saturate(rgb), central.a);
}

@fragment
fn upscale(@builtin(position) position: vec4<f32>) -> TemporalOutput {
    let uv = position.xy * temporal.reconstruction.xy;
    let size = temporal.viewport.xy;
    let jitter = temporal.reconstruction.zw;
    let source = uv * size + jitter;
    let limit = vec2<i32>(size) - vec2<i32>(1);
    let p = clamp(vec2<i32>(source), vec2<i32>(0), limit);
    let offset = source - (vec2<f32>(p) + 0.5);
    let d = select(vec2<i32>(-1), vec2<i32>(1), offset >= vec2<f32>(0.0));
    let q = clamp(p + d, vec2<i32>(0), limit);
    let c = textureLoad(current, p, 0).rgb;
    let cx = textureLoad(current, vec2<i32>(q.x, p.y), 0).rgb;
    let cy = textureLoad(current, vec2<i32>(p.x, q.y), 0).rgb;
    let xy = textureLoad(current, q, 0).rgb;
    let f = abs(offset);
    let spatial = mix(mix(c, cx, f.x), mix(cy, xy, f.x), f.y);

    let low = min(min(c, cx), min(cy, xy));
    let high = max(max(c, cx), max(cy, xy));
    let edge = max_channel(high - low);
    // When the camera and colour are stable, reuse depth on nearly flat
    // surfaces. Always reproject fine geometry, pans and new silhouettes.
    if (temporal.previous_eye.w > 0.5 && edge < 0.012) {
        let stable = textureLoad(history, vec2<i32>(position.xy), 0);
        if (max_channel(abs(stable.rgb - spatial)) < 0.016) {
            let color = mix(stable.rgb, spatial, 0.5);
            return TemporalOutput(vec4<f32>(color * color, 1.0), vec4<f32>(color, stable.a));
        }
    }
    // Reproject a silhouette with the foreground velocity, even if this
    // phase happened to sample the wall just outside a moving object.
    var point = p;
    var z = textureLoad(depth, p, 0);
    if (edge > 0.05) {
        let x = vec2<i32>(q.x, p.y);
        let y = vec2<i32>(p.x, q.y);
        let zx = textureLoad(depth, x, 0);
        let zy = textureLoad(depth, y, 0);
        let zq = textureLoad(depth, q, 0);
        if (zx < z) { point = x; z = zx; }
        if (zy < z) { point = y; z = zy; }
        if (zq < z) { point = q; z = zq; }
    }
    let center = vec2<f32>(point) + 0.5;
    let object = textureLoad(object_motion, point, 0);
    let ndc = (center / size) * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    let h = temporal.inverse_current_view_projection * vec4<f32>(ndc, z, 1.0);
    let world = h.xyz / max(h.w, 1e-6);
    let depth_now = history_depth(length(world - temporal.current_eye.xyz));
    var result = TemporalOutput(vec4<f32>(spatial * spatial, 1.0), vec4<f32>(spatial, depth_now));
    if (temporal.viewport.z < 0.5 || object.w < 0.0 || z >= 1.0) {
        return result;
    }
    var old: vec4<f32>;
    var moving = 0.0;
    var expected = depth_now;
    let surface_moved = any(object.xyz != vec3<f32>(0.0));
    if (temporal.previous_eye.w > 0.5 && !surface_moved) {
        old = textureLoad(history, vec2<i32>(position.xy), 0);
    } else {
        let prior = world + object.xyz;
        let prev_clip = temporal.previous_view_projection * vec4<f32>(prior, 1.0);
        let prev_ndc = prev_clip.xyz / max(prev_clip.w, 1e-6);
        let delta = (prev_ndc.xy - ndc) * vec2<f32>(0.5, -0.5) + jitter / size;
        let previous_uv = uv + delta;
        if (prev_clip.w <= 0.0 || prev_ndc.z < 0.0 || prev_ndc.z >= 1.0 ||
            any(previous_uv < vec2<f32>(0.0)) || any(previous_uv >= vec2<f32>(1.0))) {
            return result;
        }
        let speed = length(delta * size);
        if (edge > 0.095 && speed > 0.04) {
            old = resample_edge(previous_uv);
        } else {
            old = textureSampleLevel(history, linear_sampler, previous_uv, 0.0);
        }
        // A pan has a reliable reprojection even if the camera moves
        // several pixels. Preserve thin static geometry between phases.
        moving = smoothstep(0.04, 0.9, speed) * select(0.12, 0.64, surface_moved);
        expected = history_depth(length(prior - temporal.previous_eye.xyz));
    }
    let reject = smoothstep(0.004, 0.012, abs(old.a - expected));
    if (reject > 0.95 && edge <= 0.05) {
        return result;
    }
    // Samples near the display pixel centre carry more information.
    let fit = exp2(-11.0 * dot(offset, offset));
    let responsive = max(moving, temporal.current_eye.w);
    // Lighting on a still surface has no motion vector. Keep subpixel
    // samples at detailed edges, but respond to colour changes on smooth
    // receivers even when their depth has not changed.
    let detail = select(smoothstep(0.05, 0.16, edge), 1.0, surface_moved);
    let slack = detail * mix(0.26, 0.005, responsive) * (1.0 - reject);
    let clipped = clamp(old.rgb, low - slack, high + slack);
    // As the camera or the subject moves, avoid a checkerboard of stale
    // and fresh samples on opposing sides of the same silhouette.
    let blend = mix(0.015 + 0.35 * fit, 0.12 + 0.58 * fit, responsive);
    let sample = mix(spatial, c, fit);
    let fresh = max(blend, reject * max(fit, max(responsive, 0.25)));
    // Allow a quarter of the local contrast for jitter. Fade to the current
    // bilinear estimate over roughly one to six encoded colour levels of mismatch.
    let residual = max_channel(abs(old.rgb - spatial));
    let lighting = (1.0 - detail) * smoothstep(0.004, 0.024, residual - edge * 0.25);
    let color = mix(mix(clipped, sample, fresh), spatial, lighting);
    result.resolved = vec4<f32>(color * color, 1.0);
    result.history = vec4<f32>(color, mix(old.a, depth_now, max(fit, responsive)));
    return result;
}
