// Port of Bevy Editor's viewport_background.wesl and viewport_grid.wesl.
struct View {
    world_from_clip: mat4x4<f32>,
    eye_and_grid: vec4<f32>,
    studio: vec4<f32>,
}

@group(0) @binding(0) var<uniform> view: View;

const top_color = vec3<f32>(0.59, 0.63, 0.75);
const bottom_color = vec3<f32>(0.23, 0.31, 0.47);
const violet = vec3<f32>(0.11, 0.14, 0.27);
const gold = vec3<f32>(0.13, 0.09, 0.055);
const parameters = vec4<f32>(0.5, 2.0, 28.0, 72.0);

fn grid_lines(coordinates: vec2<f32>, footprint: vec2<f32>, spacing: f32) -> f32 {
    let position = coordinates / spacing;
    let derivative = max(footprint / spacing, vec2<f32>(0.00001));
    let distance = abs(fract(position - vec2<f32>(0.5)) - vec2<f32>(0.5)) / derivative;
    let coverage = vec2<f32>(1.0) - smoothstep(vec2<f32>(0.25), vec2<f32>(1.05), distance);
    // Fade each direction separately as its divisions become smaller than a
    // few screen pixels, rather than letting dense horizon lines shimmer.
    let resolution_fade = vec2<f32>(1.0)
        - smoothstep(vec2<f32>(0.15), vec2<f32>(0.65), derivative);
    let lines = coverage * resolution_fade;
    return max(lines.x, lines.y);
}

@fragment
fn fragment(in: Fullscreen) -> @location(0) vec4<f32> {
    let uv = in.uv;
    var color = mix(top_color, bottom_color, smoothstep(0.0, 1.0, uv.y));
    let cool_offset = (uv - vec2<f32>(0.69, 0.40)) * vec2<f32>(1.1, 2.0);
    let warm_offset = (uv - vec2<f32>(0.19, 0.74)) * vec2<f32>(1.5, 2.8);
    color = color + violet * exp(-dot(cool_offset, cool_offset) * 3.0) * 0.42;
    color = color + gold * exp(-dot(warm_offset, warm_offset) * 3.0) * 0.25;
    color = mix(color, view.studio.rgb * (1.18 - 0.36 * uv.y), view.studio.w);
    let edge = length((uv - vec2<f32>(0.5)) * vec2<f32>(1.0, 0.75));
    color = color * (1.0 - smoothstep(0.20, 0.72, edge) * 0.22);
    // A barely visible, static grain prevents banding in the dark gradients.
    let noise = fract(sin(dot(in.position.xy, vec2<f32>(12.9898, 78.233))) * 43758.5453);

    color = color + (noise - 0.5) * 0.00012;

    let ndc = uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    let near_h = view.world_from_clip * vec4<f32>(ndc, 0.0, 1.0);
    let far_h = view.world_from_clip * vec4<f32>(ndc, 1.0, 1.0);
    let eye = view.eye_and_grid.xyz;
    let start = near_h.xyz / near_h.w;
    let ray = far_h.xyz / far_h.w - start;
    let near_parallel = abs(ray.y) < 0.00001;
    let divisor = select(ray.y, -0.00001, near_parallel);
    let along = -start.y / divisor;
    let position = start.xz + ray.xz * clamp(along, 0.0, 2.0);
    let footprint = max(fwidth(position), vec2<f32>(0.00001));
    let minor = grid_lines(position, footprint, parameters.x);
    let major = grid_lines(position, footprint, parameters.y);
    let x_axis = 1.0 - smoothstep(0.35, 1.25, abs(position.y) / footprint.y);
    let z_axis = 1.0 - smoothstep(0.35, 1.25, abs(position.x) / footprint.x);

    let minor_alpha = minor * (1.0 - major) * 0.16;
    let major_alpha = major * 0.25;
    let x_alpha = x_axis * 0.42;
    let z_alpha = z_axis * 0.42;
    let total = minor_alpha + major_alpha + x_alpha + z_alpha;
    let minor_color = mix(vec3<f32>(0.16, 0.21, 0.29), vec3<f32>(0.005), view.studio.w);
    let major_color = mix(vec3<f32>(0.31, 0.33, 0.37), vec3<f32>(0.0), view.studio.w);
    let light = minor_color * minor_alpha
        + major_color * major_alpha
        + vec3<f32>(0.46, 0.16, 0.115) * x_alpha
        + vec3<f32>(0.12, 0.245, 0.46) * z_alpha;

    let distance = length(position - eye.xz);
    let distance_fade = 1.0 - smoothstep(parameters.z, parameters.w, distance);
    let show_grid = !near_parallel && along > 0.0 && along <= 1.0 && view.eye_and_grid.w > 0.5;
    let alpha = select(0.0, min(total, 0.72) * distance_fade, show_grid);
    return vec4<f32>(mix(max(color, vec3<f32>(0.0)), light / max(total, 0.00001), alpha), 1.0);
}
