// Screen-space preview of the skin affected by a selection of joints.
// Red holds visible coverage. Green holds the optional through-surface view.
@group(0) @binding(0) var depth: texture_depth_2d;
@group(0) @binding(1) var mask: texture_2d<f32>;

struct Vertex {
    @builtin(position) clip: vec4f,
    @location(0) weight: vec2f,
}

@vertex
fn vertex(@location(0) p: vec4f, @location(1) w: vec2f) -> Vertex {
    return Vertex(p, w);
}

@fragment
fn coverage(input: Vertex) -> @location(0) vec2f {
    let surface = textureLoad(depth, vec2i(input.clip.xy), 0);
    // The main pass can use 24-bit depth. Allow for roundoff between the
    // CPU and GPU matrix products, not an offset proportional to distance.
    let visible = input.clip.z <= surface + 0.000001;
    return vec2f(select(0., input.weight.x, visible), input.weight.y);
}

@vertex
fn screen(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(vec2f(f32(i >> 1u), f32(i & 1u)) * 4. - 1., 0., 1.);
}

fn read_mask(p: vec2i) -> vec2f {
    let last = vec2i(textureDimensions(mask)) - 1;
    return textureLoad(mask, clamp(p, vec2i(0), last), 0).rg;
}

@fragment
fn tint(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let i = vec2i(p.xy);
    let center = read_mask(i);
    let around = (read_mask(i + vec2i(1,0)) + read_mask(i - vec2i(1,0))
        + read_mask(i + vec2i(0,1)) + read_mask(i - vec2i(0,1))) * 0.25;
    // Keep the line inside the selected surface. A foreground arm or eye
    // should remain untouched in the regular view.
    let edge = clamp((center - around) * 4., vec2f(0.), vec2f(1.));
    let hidden = max(center.y - center.x, 0.);
    let hatch = smoothstep(0.60, 0.88, cos((p.x + p.y) * 0.72));
    let behind = hidden * (0.13 + 0.28 * hatch + 0.48 * edge.y);
    let front = center.x * (0.52 + 0.43 * edge.x);
    let color = mix(vec3f(0.006, 0.83, 0.94), vec3f(0.40, 1., 1.), edge.x);
    return vec4f(color, max(front, behind));
}
