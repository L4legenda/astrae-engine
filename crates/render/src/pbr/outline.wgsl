struct Params {
    rect: vec4<f32>,
    // Mask pixels per scene pixel, then reciprocal allocation size.
    resolution: vec4<f32>,
};

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var silhouette: texture_depth_2d;
@group(0) @binding(2) var style: texture_2d<f32>;
@group(0) @binding(3) var scene: texture_depth_2d;
@group(0) @binding(4) var nearest: sampler;

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(vec2<f32>(f32(i >> 1u), f32(i & 1u)) * 4.0 - 1.0, 0.0, 1.0);
}

// Offsets in textureGather order relative to the corner between four texels.
const DX = vec4<f32>(-0.5, 0.5, 0.5, -0.5);
const DY = vec4<f32>(0.5, 0.5, -0.5, -0.5);

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let p = (position.xy - params.rect.xy) * params.resolution.xy;
    let base = floor(p + 0.5);
    let uv = params.resolution.zw;

    // Subtract the entire silhouette, including parts behind other objects.
    // A drawer, an overlapping mesh or a foreground prop cannot cut a new rim.
    let center = textureGather(silhouette, nearest, base * uv);
    let delta = p - base;
    let weights = (0.5 + 2.0 * delta.x * DX) * (0.5 + 2.0 * delta.y * DY);
    let outside = dot(weights, select(vec4<f32>(0.0), vec4<f32>(1.0), center == vec4<f32>(1.0)));
    if (outside <= 0.001) { discard; }

    // Search four subpixels at once for the nearest visible point. Depth is
    // tested at the destination so the line stops at foreground geometry.
    let limit = min(textureLoad(scene, vec2<i32>(position.xy), 0) + 0.000001, 0.99999994);
    var best = 25.0;
    var source = vec2<f32>(0.0);
    for (var y = -4; y <= 4; y += 2) {
        for (var x = -4; x <= 4; x += 2) {
            let corner = base + vec2<f32>(f32(x), f32(y));
            let depth = textureGather(silhouette, nearest, corner * uv);
            if (all(depth > vec4<f32>(limit))) { continue; }
            let dx = DX + (corner.x - p.x);
            let dy = DY + (corner.y - p.y);
            let d2 = select(vec4<f32>(25.0), dx * dx + dy * dy, depth <= vec4<f32>(limit));
            let d = min(min(d2.x, d2.y), min(d2.z, d2.w));
            if (d < best) {
                best = d;
                let bottom = min(d2.x, d2.y) <= min(d2.z, d2.w);
                let right = select(d2.z < d2.w, d2.y < d2.x, bottom);
                source = corner + select(vec2<f32>(-0.5), vec2<f32>(0.5), vec2<bool>(right, bottom));
            }
        }
    }
    if (best >= 25.0) { discard; }
    let address = clamp(vec2<i32>(source), vec2<i32>(0), vec2<i32>(textureDimensions(style)) - 1);
    // A fully hidden part must not cast a line past the edge of its occluder.
    // Compare the whole source pixel footprint. A single subpixel can be far
    // behind the pixel center on a surface seen at a grazing angle.
    let pixel = floor((vec2<f32>(address) + 0.5) / params.resolution.xy);
    let front = textureLoad(scene, vec2<i32>(params.rect.xy + pixel), 0);
    let samples = textureGather(silhouette, nearest, (pixel + 0.5) * params.resolution.xy * uv);
    if (all(samples > vec4<f32>(front + 0.000001))) { discard; }
    let edge = textureLoad(style, address, 0).rg;
    let distance = sqrt(best);
    let line = 1.0 - smoothstep(2.1, 3.6, distance);
    let halo = 1.0 - smoothstep(2.1, 5.0, distance);
    let tint = mix(vec3<f32>(1.0, 0.61, 0.16), vec3<f32>(0.055, 1.0, 0.83),
                   smoothstep(0.0, 0.96, edge.r));
    return vec4<f32>(tint * 1.35, outside * edge.g * (0.70 * line + 0.26 * halo));
}
