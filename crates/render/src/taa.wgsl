struct TemporalUniform {
    inverse_current_view_projection: mat4x4<f32>,
    previous_view_projection: mat4x4<f32>,
    current_eye: vec4<f32>,
    // w: camera unchanged (excluding raster jitter).
    previous_eye: vec4<f32>,
    // xy: viewport pixels, z: history available, w: accumulated frames.
    viewport: vec4<f32>,
    // xy: output texel, zw: jitter in input pixels (y down).
    reconstruction: vec4<f32>,
};

@group(0) @binding(0) var<uniform> temporal: TemporalUniform;
@group(0) @binding(1) var current: texture_2d<f32>;
@group(0) @binding(2) var depth: texture_depth_2d;
@group(0) @binding(3) var history: texture_2d<f32>;
@group(0) @binding(4) var linear_sampler: sampler;
@group(0) @binding(5) var object_motion: texture_2d<f32>;

@vertex
fn fullscreen(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32(index >> 1u), f32(index & 1u)) * 2.0;
    return vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
}

struct TemporalOutput {
    @location(0) resolved: vec4<f32>,
    @location(1) history: vec4<f32>,
}

fn max_channel(c: vec3<f32>) -> f32 {
    return max(c.x, max(c.y, c.z));
}

// Compress highlights for stable history blending, then restore HDR for post-processing.
fn compress(c: vec3<f32>) -> vec3<f32> {
    let rgb = max(c, vec3<f32>(0.0));
    return rgb / (1.0 + max_channel(rgb));
}

fn decorrelate(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(dot(c, vec3<f32>(0.25, 0.5, 0.25)), 0.5 * (c.r - c.b),
        dot(c, vec3<f32>(-0.25, 0.5, -0.25)));
}

fn correlate(c: vec3<f32>) -> vec3<f32> {
    return clamp(vec3<f32>(c.x + c.y - c.z, c.x + c.z, c.x - c.y - c.z),
        vec3<f32>(0.0), vec3<f32>(0.999));
}

fn constrain_history(color: vec3<f32>, pixel: vec2<i32>, extent: vec2<i32>) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    var squares = vec3<f32>(0.0);
    for (var y = -1; y <= 1; y += 1) {
        for (var x = -1; x <= 1; x += 1) {
            let tap = clamp(pixel + vec2<i32>(x, y), vec2<i32>(0), extent - vec2<i32>(1));
            let c = decorrelate(compress(textureLoad(current, tap, 0).rgb));
            sum += c;
            squares += c * c;
        }
    }
    let mean = sum / 9.0;
    let sigma = sqrt(max(squares / 9.0 - mean * mean, vec3<f32>(1e-6)));
    let difference = decorrelate(color) - mean;
    let outside = max_channel(abs(difference) / sigma);
    return correlate(mean + difference / max(1.0, outside));
}

@fragment
fn resolve(@builtin(position) position: vec4<f32>) -> TemporalOutput {
    let pixel = vec2<i32>(position.xy);
    let uv = position.xy / temporal.viewport.xy;
    let z = textureLoad(depth, pixel, 0);
    let color = textureLoad(current, pixel, 0);
    var out: TemporalOutput;
    let sample = compress(color.rgb);
    out.resolved = color;
    out.history = vec4<f32>(sample, 0.0);
    // During a reveal alpha is a focus mask, not surface transparency.
    if (z >= 1.0 || (temporal.current_eye.w == 0.0 && color.a < 0.99)) {
        return out;
    }

    let clip = vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), z, 1.0);
    let homogeneous = temporal.inverse_current_view_projection * clip;
    let world = homogeneous.xyz / homogeneous.w;
    out.history.a = length(world - temporal.current_eye.xyz);
    if (temporal.viewport.z < 0.5) {
        return out;
    }

    let object = textureLoad(object_motion, pixel, 0);
    if (object.w < 0.0) {
        return out;
    }
    let previous_world = select(world, world + object.xyz, object.w > 0.5);
    let previous = temporal.previous_view_projection * vec4<f32>(previous_world, 1.0);
    if (previous.w <= 0.0) {
        return out;
    }
    let previous_ndc = previous.xyz / previous.w;
    let previous_uv = previous_ndc.xy * vec2<f32>(0.5, -0.5) + 0.5;
    let extent = vec2<i32>(temporal.viewport.xy);
    if (previous_ndc.z <= 0.0 || previous_ndc.z >= 1.0
        || any(previous_uv < vec2<f32>(0.0)) || any(previous_uv >= vec2<f32>(1.0))) {
        return out;
    }

    // Reject disocclusions in linear world-space units, before sampling color.
    let previous_pixel = vec2<i32>(previous_uv * temporal.viewport.xy);
    let previous_depth = textureLoad(history, previous_pixel, 0).a;
    let expected = length(previous_world - temporal.previous_eye.xyz);
    if (previous_depth <= 0.0 || abs(previous_depth - expected) > max(0.025, expected * 0.004)) {
        return out;
    }
    let history_color = textureSampleLevel(history, linear_sampler, previous_uv, 0.0).rgb;
    let constrained = constrain_history(history_color, pixel, extent);
    let motion = length((previous_uv - uv) * temporal.viewport.xy);
    let blend = max(1.0 / (temporal.viewport.w + 1.0), mix(0.10, 0.25, smoothstep(1.0, 10.0, motion)));
    let filtered = mix(constrained, sample, blend);
    out.history = vec4<f32>(filtered, out.history.a);
    out.resolved = vec4<f32>(filtered / max(1.0 - max_channel(filtered), 0.001), color.a);
    return out;
}
