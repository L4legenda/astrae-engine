const MAX_LIGHTS: u32 = 128u;
const PI: f32 = 3.141592653589793;

struct Camera {
    view_projection: mat4x4<f32>,
    // w = vertical focal length in pixels divided by shadow-map width.
    camera_position: vec4<f32>,
    // rgb = ambient light, w = base-color-only preview
    ambient: vec4<f32>,
    viewport: vec4<f32>,
    clip_plane: vec4<f32>,
    // x = intensity, y = yaw radians, z = prefiltered authored HDRI
    environment: vec4<f32>,
    inverse_view_projection: mat4x4<f32>,
    // x = ray length, y = blocker thickness, z = step limit (0 disables)
    contact_shadows: vec4<f32>,
    screen_uv: vec4<f32>,
    // Half-open instance range of the detail or reveal subject, empty for normal views.
    focus: vec4<u32>,
    fog: vec4<f32>,
    fog_start: f32,
    mip_bias: f32,
    point_spot_only: u32,
};

struct Light {
    // xyz = position, w = range (point/spot)
    position_range: vec4<f32>,
    // xyz = emission direction, w = type (0 directional, 1 point, 2 spot, 3 rect, -1 unused)
    direction_kind: vec4<f32>,
    // rgb = colour, w = intensity
    color_intensity: vec4<f32>,
    // x = shadow-map index, y/z = inner/outer cone cosines for a spotlight, w = contacts enabled
    shadow: vec4<f32>,
    half_width: vec4<f32>,
    half_height: vec4<f32>,
};

struct Lights {
    lights: array<Light, MAX_LIGHTS>,
};

struct Material {
    base_color: vec4<f32>,
    emissive: vec4<f32>,
    // x = metallic, y = roughness, z = unlit (1.0)
    metallic_roughness: vec4<f32>,
    // x = alpha cutoff enabled, y = cutoff, z = woven fabric pattern, w = cloth threads per UV
    flags: vec4<f32>,
    grout_color: vec4<f32>,
    // x = grid period, y = half-width of grout, z = grout roughness
    tile_grid: vec4<f32>,
    // x = strength, yz = optional mesh-space fade from low to high
    diffuse_fill: vec4<f32>,
    // x = print area filter, y = back face texture, z = dielectric reflectance, w = hover border width
    surface_options: vec4<f32>,
    surface: Surface,
};

@group(0) @binding(0) var<uniform> camera: Camera;
@group(0) @binding(1) var<uniform> lights: Lights;
@group(0) @binding(2) var<storage, read> joint_matrices: array<mat4x4<f32>>;
@group(0) @binding(3) var shadow_maps: texture_depth_2d_array;
@group(0) @binding(12) var shadow_sampler: sampler_comparison;
override fast_shadow_filter: bool = false;
@group(0) @binding(4) var reflection_texture: texture_2d<f32>;
@group(0) @binding(5) var reflection_sampler: sampler;
@group(0) @binding(6) var<uniform> directional_shadow: mat4x4<f32>;
@group(0) @binding(7) var environment_map: texture_cube<f32>;
@group(0) @binding(8) var environment_sampler: sampler;
@group(0) @binding(9) var contact_depth: texture_depth_2d;
@group(0) @binding(10) var environment_diffuse: texture_cube<f32>;
@group(0) @binding(11) var environment_skybox: texture_cube<f32>;

@group(1) @binding(0) var<uniform> material: Material;
@group(1) @binding(1) var material_sampler: sampler;
@group(1) @binding(2) var base_color_texture: texture_2d<f32>;
@group(1) @binding(3) var metallic_roughness_texture: texture_2d<f32>;
@group(1) @binding(4) var emissive_texture: texture_2d<f32>;
@group(1) @binding(5) var normal_texture: texture_2d<f32>;
@group(1) @binding(6) var back_face_texture: texture_2d<f32>;

struct VertexOutput {
    @invariant @builtin(position) clip_position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) glow: vec4<f32>,
    @location(4) mirror: f32,
    @location(5) opacity: f32,
    @location(6) color: vec4<f32>,
    @location(7) @interpolate(flat) focused: u32,
    @location(8) assembly: vec4<f32>,
    @location(9) @interpolate(flat) outside_lights: u32,
};

struct ShadowOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) assembly: vec4<f32>,
};

fn environment_direction(direction: vec3<f32>) -> vec3<f32> {
    let yaw_cos = cos(camera.environment.y);
    let yaw_sin = sin(camera.environment.y);
    return vec3<f32>(
        direction.x * yaw_cos + direction.z * yaw_sin,
        direction.y,
        -direction.x * yaw_sin + direction.z * yaw_cos,
    );
}

@vertex
fn vs_skybox(@builtin(vertex_index) vertex: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32(vertex >> 1u), f32(vertex & 1u)) * 2.0;
    return vec4<f32>(corner * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 1.0, 1.0);
}

@fragment
fn fs_skybox(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let ndc = position.xy / camera.viewport.xy * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    let near = camera.inverse_view_projection * vec4<f32>(ndc, 0.0, 1.0);
    let far = camera.inverse_view_projection * vec4<f32>(ndc, 0.999, 1.0);
    let direction = normalize(far.xyz / far.w - near.xyz / near.w);
    let sky = textureSampleLevel(environment_skybox, environment_sampler, environment_direction(direction), 0.0);
    return vec4<f32>(sky.rgb * camera.environment.x, 1.0);
}

fn skin_transform(
    position: vec3<f32>,
    normal: vec3<f32>,
    joints: vec4<u32>,
    weights: vec4<f32>,
    joint_base: u32,
) -> mat4x4<f32> {
    return joint_matrices[joint_base + joints.x] * weights.x
        + joint_matrices[joint_base + joints.y] * weights.y
        + joint_matrices[joint_base + joints.z] * weights.z
        + joint_matrices[joint_base + joints.w] * weights.w;
}

// Lift the sheet in local Y. The strip under the clamp stays flat.
fn paper_lift(position: vec3<f32>, time: f32, strength: f32) -> f32 {
    let v = clamp(position.z / 0.297 + 0.5, 0.0, 1.0);
    let x = position.x / 0.105;
    let free = smoothstep(0.08, 1.0, v);
    let wave = 0.023
        + 0.009 * sin(time * 45.0 - v * 8.0 + x * 1.5)
        + 0.004 * sin(time * 73.0 - v * 15.0 - x * 2.0)
        + 0.004 * x * sin(time * 31.0 - v * 4.0);
    return strength * free * free * wave;
}

struct PbrVertex {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec4<f32>,
    @location(3) joints: vec4<u32>,
    @location(4) weights: vec4<f32>,
    @location(5) color: vec4<f32>,
    @location(6) model_x: vec4<f32>,
    @location(7) model_y: vec4<f32>,
    @location(8) model_z: vec4<f32>,
    @location(9) model_w: vec4<f32>,
    @location(10) joint_base: u32,
    @location(11) flags: u32,
    @location(12) glow: vec4<f32>,
    @location(13) indent: vec4<f32>,
    @location(14) indent_normal: vec4<f32>,
    @location(15) effects: vec4<f32>,
};

@vertex
fn vs_main(input: PbrVertex, @builtin(instance_index) instance: u32) -> VertexOutput {
    var vertex = pbr_vertex(input);
    vertex.focused = u32(instance >= camera.focus.x && instance < camera.focus.y);
    return vertex;
}

fn pbr_vertex(input: PbrVertex) -> VertexOutput {
    let position = input.position;
    let normal = input.normal;
    let uv = input.uv.xy;
    let joints = input.joints;
    let weights = input.weights;
    var color = input.color;
    let model_x = input.model_x;
    let model_y = input.model_y;
    let model_z = input.model_z;
    let model_w = input.model_w;
    let joint_base = input.joint_base;
    let flags = input.flags;
    let glow = input.glow;
    let indent = input.indent;
    let indent_normal = input.indent_normal;
    let effects = input.effects;
    let model = mat4x4<f32>(model_x, model_y, model_z, model_w);
    let billboard = (flags & 8u) != 0u;
    // Skin only the centre. The camera-facing corners are added afterwards.
    var local_position = vec4<f32>(select(position, normal, billboard), 1.0);
    var local_normal = normal;
    if ((flags & 1u) != 0u) {
        let skin = skin_transform(position, normal, joints, weights, joint_base);
        local_position = skin * local_position;
        local_normal = (skin * vec4<f32>(normal, 0.0)).xyz;
    }
    let paper_time = effects.y;
    let paper_strength = effects.z;
    if (paper_strength > 0.0) {
        let epsilon = 0.0005;
        let sx = vec3<f32>(epsilon, 0.0, 0.0);
        let sz = vec3<f32>(0.0, 0.0, epsilon);
        local_position.y += paper_lift(position, paper_time, paper_strength);
        let dx = (paper_lift(position + sx, paper_time, paper_strength)
            - paper_lift(position - sx, paper_time, paper_strength)) / (2.0 * epsilon);
        let dz = (paper_lift(position + sz, paper_time, paper_strength)
            - paper_lift(position - sz, paper_time, paper_strength)) / (2.0 * epsilon);
        local_normal = vec3<f32>(
            local_normal.x - dx * local_normal.y, local_normal.y, local_normal.z - dz * local_normal.y,
        );
    }
    var world = model * local_position;
    if (billboard) {
        // Unlit particle vertices use the normal slot as their local quad center.
        // Normalized projection rows also work for the reflected view.
        let center = normal;
        var offset = position - center;
        let axes = transpose(camera.view_projection);
        let right = normalize(axes[0].xyz) * length(model_x.xyz);
        let up = normalize(axes[1].xyz) * length(model_y.xyz);
        if (effects.w >= 0.0) {
            let seed = grain_hash(center * 831.71);
            let t = effects.w;
            let land = grain_time(center);
            let start = 0.24 * seed.z;
            let u = smoothstep(start, land, t);
            // A shallow curved path contracts towards the animated surface.
            let spread = (seed - 0.5) * vec3<f32>(0.74, 0.60, 0.62);
            let bend = vec3<f32>(-spread.y, spread.x, spread.z) * 1.10;
            let drift = (spread + bend * u) * (1.0 - u);
            world += vec4<f32>(drift * length(model_x.xyz), 0.0);
            // Shorten the motion blur as the grain comes to rest.
            let tangent = spread + bend * (2.0 * u - 1.0);
            let axis = vec2<f32>(dot(tangent, right), dot(tangent, up));
            let speed = length(axis);
            let direction = axis / max(speed, 0.0001);
            let stretch = min(speed * 2.7, 1.8) * 4.0 * u * (1.0 - u);
            offset += vec3<f32>(direction * dot(direction, offset.xy) * stretch, 0.0);
            let fade = smoothstep(start, start + 0.12, t)
                * (1.0 - smoothstep(land - 0.04, land + 0.065, t));
            color.a *= fade / (1.0 + 0.32 * stretch);
            offset *= 0.77 + 0.23 * u;
        }
        world += vec4<f32>(right * offset.x + up * offset.y, 0.0);
        local_normal = vec3<f32>(0.0, 1.0, 0.0);
    }
    let a = model[0].xyz;
    let b = model[1].xyz;
    let c = model[2].xyz;
    let cofactor = mat3x3<f32>(cross(b, c), cross(c, a), cross(a, b));
    let orientation = select(1.0, -1.0, dot(a, cofactor[0]) < 0.0);
    var world_normal = normalize(cofactor * local_normal * orientation);
    if (indent.w > 0.0 && indent_normal.w > 0.0) {
        // Exact per-vertex skin indentation ported from the original
        // `skin_indent.rs`: radial x axial falloff plus the displacement
        // gradient for the deformed normal (replaces the earlier tilt hack).
        let radius = indent.w;
        let depth = indent_normal.w;
        let contact_normal = normalize(indent_normal.xyz);
        let offset = world.xyz - indent.xyz;
        let signed_depth = dot(offset, contact_normal);
        let radius_squared = radius * radius;
        let thickness_squared = radius_squared * 0.25;
        let radial = 1.0 - dot(offset, offset) / radius_squared;
        let axial = 1.0 - signed_depth * signed_depth / thickness_squared;
        let n = normalize(world_normal);
        if (radial > 0.0 && axial > 0.0 && dot(n, contact_normal) > 0.0) {
            let radial2 = radial * radial;
            let radial3 = radial2 * radial;
            let axial2 = axial * axial;
            let axial3 = axial2 * axial;
            let falloff = radial3 * axial3;
            let gradient = -6.0 * (
                offset * (radial2 * axial3 / radius_squared)
                + contact_normal * (signed_depth * axial2 * radial3 / thickness_squared)
            );
            let denominator = 1.0 - depth * dot(gradient, contact_normal);
            if (denominator > 1e-6) {
                world = vec4<f32>(world.xyz - contact_normal * (depth * falloff), world.w);
                world_normal = n + gradient * (depth * dot(contact_normal, n) / denominator);
            }
        }
    }
    var output: VertexOutput;
    output.clip_position = camera.view_projection * world;
    output.world_position = world.xyz;
    output.normal = world_normal;
    output.uv = uv;
    output.glow = glow;
    output.mirror = select(0.0, 1.0, (flags & 2u) != 0u);
    output.opacity = effects.x;
    output.assembly = vec4<f32>(position, select(effects.w, -1.0, billboard));
    output.color = color;
    output.outside_lights = flags >> 4u;
    return output;
}

// Depth-only shadow pass. The shadow camera view-projection lives in its own
// bind group (group 2) so the main frame bind group stays world-readable.
@group(2) @binding(0) var<uniform> shadow_camera: mat4x4<f32>;

@vertex
fn vs_shadow(
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec4<f32>,
    @location(3) joints: vec4<u32>,
    @location(4) weights: vec4<f32>,
    @location(5) _color: vec4<f32>,
    @location(6) model_x: vec4<f32>,
    @location(7) model_y: vec4<f32>,
    @location(8) model_z: vec4<f32>,
    @location(9) model_w: vec4<f32>,
    @location(10) joint_base: u32,
    @location(11) flags: u32,
    @location(15) effects: vec4<f32>,
) -> ShadowOutput {
    let model = mat4x4<f32>(model_x, model_y, model_z, model_w);
    var local_position = vec4<f32>(position, 1.0);
    if ((flags & 1u) != 0u) {
        local_position = skin_transform(position, normal, joints, weights, joint_base) * local_position;
    }
    if (effects.z > 0.0) {
        local_position.y += paper_lift(position, effects.y, effects.z);
    }
    var output: ShadowOutput;
    let world = model * local_position;
    output.clip_position = shadow_camera * world;
    output.assembly = vec4<f32>(position, effects.w);
    return output;
}

// A stable grain field in bind space, shared by the particle and its
// destination on the surface, including in shadow and velocity passes.
fn grain_hash(p: vec3<f32>) -> vec3<f32> {
    var v = fract(p * vec3<f32>(0.1031, 0.1030, 0.0973));
    v += vec3<f32>(dot(v, v.yxz + 33.33));
    return fract((v.xxy + v.yxx) * v.zyx);
}

fn grain_time(p: vec3<f32>) -> f32 {
    let cluster = grain_hash(floor(p * 14.0)).x;
    let grain = grain_hash(floor(p * 100.0)).y;
    return 0.34 + 0.18 * cluster + 0.37 * grain;
}

fn unassembled(sample: vec4<f32>) -> bool {
    if (sample.w < 0.0 || sample.w >= 0.90) {
        return false;
    }
    return sample.w < grain_time(sample.xyz);
}

@fragment
fn fs_reveal_shadow(input: ShadowOutput) {
    if (unassembled(input.assembly)) {
        discard;
    }
}

fn distribution_ggx(n_dot_h: f32, roughness: f32) -> f32 {
    let a = roughness * roughness;
    let a2 = a * a;
    let denominator = n_dot_h * n_dot_h * (a2 - 1.0) + 1.0;
    return a2 / max(PI * denominator * denominator, 1e-6);
}

fn geometry_schlick_ggx(n_dot_v: f32, roughness: f32) -> f32 {
    let r = roughness + 1.0;
    let k = (r * r) / 8.0;
    return n_dot_v / (n_dot_v * (1.0 - k) + k);
}

fn geometry_smith(n_dot_v: f32, n_dot_l: f32, roughness: f32) -> f32 {
    return geometry_schlick_ggx(n_dot_v, roughness) * geometry_schlick_ggx(n_dot_l, roughness);
}


// A shadow texel subtending multiple camera pixels needs a wider filter.
// Linear depth comparisons let four taps integrate a translated 3x3 tent.
fn shadow_visibility(uv: vec2<f32>, layer: i32, depth: f32, magnified: bool) -> f32 {
    if fast_shadow_filter && !magnified {
        return textureSampleCompareLevel(shadow_maps, shadow_sampler, uv, layer, depth);
    }
    let size = vec2<f32>(textureDimensions(shadow_maps));
    let p = uv * size - 0.5;
    let f = fract(p);
    let a = 3.0 - 2.0 * f;
    let b = 1.0 + 2.0 * f;
    let origin = floor(p) + 0.5;
    let lo = (origin - (1.0 - f) / a) / size;
    let hi = (origin + 1.0 + f / b) / size;
    return (1.0 / 16.0) * (
        textureSampleCompareLevel(shadow_maps, shadow_sampler, lo, layer, depth) * a.x * a.y +
        textureSampleCompareLevel(shadow_maps, shadow_sampler, hi, layer, depth) * b.x * b.y +
        textureSampleCompareLevel(shadow_maps, shadow_sampler, vec2<f32>(hi.x, lo.y), layer, depth) * b.x * a.y +
        textureSampleCompareLevel(shadow_maps, shadow_sampler, vec2<f32>(lo.x, hi.y), layer, depth) * a.x * b.y
    );
}

// Cube-map direction to face UVs. The six face cameras are built with the up
// vectors documented in point_face_matrix() in pbr.rs.
fn point_shadow(
    light_position: vec3<f32>,
    base_layer: f32,
    far: f32,
    world_position: vec3<f32>,
    texel_scale: f32,
) -> f32 {
    if (base_layer < 0.0) {
        return 1.0;
    }
    let d = world_position - light_position;
    let a = abs(d);
    var coord = vec2<f32>(0.0);
    var w = 1.0;
    var face = 0u;
    if (a.x >= a.y && a.x >= a.z) {
        w = a.x;
        if (d.x > 0.0) {
            face = 0u;
            coord = vec2<f32>(-d.z, d.y) / w;
        } else {
            face = 1u;
            coord = vec2<f32>(d.z, d.y) / w;
        }
    } else if (a.y >= a.z) {
        w = a.y;
        if (d.y > 0.0) {
            face = 2u;
            coord = vec2<f32>(d.x, -d.z) / w;
        } else {
            face = 3u;
            coord = vec2<f32>(d.x, d.z) / w;
        }
    } else {
        w = a.z;
        if (d.z > 0.0) {
            face = 4u;
            coord = vec2<f32>(d.x, d.y) / w;
        } else {
            face = 5u;
            coord = vec2<f32>(-d.x, d.y) / w;
        }
    }
    let uv = coord * 0.5 + vec2<f32>(0.5);
    let near = 0.05;
    let depth = far / (far - near) - (far * near) / ((far - near) * max(w, 1e-4));
    let bias = 0.0025;
    let magnified = w * texel_scale > 2.75;
    return shadow_visibility(uv, i32(base_layer) + i32(face), depth - bias, magnified);
}

// Orthographic shadow map for the single shadowed directional light.
// `marker` is Light.shadow.x: -1 means no shadow, -2 means directional.
fn directional_shadow_visibility(world_position: vec3<f32>, marker: f32) -> f32 {
    if (marker > -1.5) {
        return 1.0;
    }
    let clip = directional_shadow * vec4<f32>(world_position, 1.0);
    if (clip.w <= 0.0) {
        return 1.0;
    }
    let ndc = clip.xyz / clip.w;
    if (ndc.z < 0.0 || ndc.z > 1.0) {
        return 1.0;
    }
    let uv = ndc.xy * vec2<f32>(0.5) + vec2<f32>(0.5);
    if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0) {
        return 1.0;
    }
    return shadow_visibility(uv, 24, ndc.z - 0.0025, false);
}

@fragment
fn fs_contact_depth(input: VertexOutput) {
    if (unassembled(input.assembly)) {
        discard;
    }
    if (material.flags.x > 0.5) {
        let alpha = material.base_color.a * input.color.a
            * textureSampleBias(base_color_texture, material_sampler, input.uv, camera.mip_bias).a;
        if (alpha < material.flags.y) {
            discard;
        }
    }
}

// A segment safely inside the clip volume cannot cross a screen edge.
// Stay on the ordered path near a boundary, including the near plane.
fn contact_inside(p: vec4<f32>, margin: f32) -> bool {
    return all(abs(p.xy) < vec2<f32>(p.w - margin)) & (p.z > margin) & (p.z < p.w - margin);
}

fn contact_candidate(start: vec4<f32>, ray: vec4<f32>, t: f32) -> bool {
    let clip = start + t * ray;
    let ndc = clip.xyz / clip.w;
    let uv = ndc.xy * vec2<f32>(0.5, -0.5) + 0.5;
    let tap = vec2<i32>(uv * camera.viewport.xy);
    return textureLoad(contact_depth, tap, 0) < ndc.z;
}

fn contact_shadow(
    position: vec3<f32>,
    pixel: vec2<f32>,
    normal: vec3<f32>,
    direction: vec3<f32>,
    ray_length: f32,
) -> f32 {
    let origin = position + normal * 0.0015;
    let start = camera.view_projection * vec4<f32>(origin, 1.0);
    let ray = camera.view_projection * vec4<f32>(direction * ray_length, 0.0);
    let end = start + ray;
    if (start.w <= 0.0 || end.w <= 0.0) {
        return 1.0;
    }
    let extent = abs((end.xy / end.w - start.xy / start.w) * camera.viewport.xy * 0.5);
    let steps = u32(clamp(ceil(max(extent.x, extent.y)), 1.0, camera.contact_shadows.z));
    // Keep noise fixed in screen space when the crop moves by a pixel.
    let offset = camera.screen_uv.zw * camera.viewport.xy / camera.screen_uv.xy;
    let noise = fract(52.9829189 * fract(dot(floor(pixel + offset), vec2<f32>(0.06711056, 0.00583715))));
    let receiver = vec2<i32>(pixel);
    let jitter = max(noise, 0.1);
    var i = 0u;
    let margin = max(start.w, end.w) * 1e-5;
    // Read independent depths together until a possible hit. Only skip
    // complete groups with no closer sample. The first uncertain group
    // and the tail still use the ordered receiver and thickness tests.
    if (contact_inside(start, margin) && contact_inside(end, margin)) {
        for (; i + 3u <= steps; i += 3u) {
            if (contact_candidate(start, ray, (f32(i) + jitter) / f32(steps))
                | contact_candidate(start, ray, (f32(i + 1u) + jitter) / f32(steps))
                | contact_candidate(start, ray, (f32(i + 2u) + jitter) / f32(steps))) {
                break;
            }
        }
    }
    for (; i < steps; i += 1u) {
        let t = (f32(i) + jitter) / f32(steps);
        let clip = start + t * ray;
        let ndc = clip.xyz / clip.w;
        let uv = ndc.xy * vec2<f32>(0.5, -0.5) + 0.5;
        if (any(uv < vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0))
            || ndc.z < 0.0 || ndc.z >= 1.0) {
            break;
        }
        let tap = vec2<i32>(uv * camera.viewport.xy);
        let depth = textureLoad(contact_depth, tap, 0);
        if (depth >= ndc.z || all(tap == receiver)) {
            continue;
        }
        let blocker = camera.inverse_view_projection * vec4<f32>(ndc.xy, depth, 1.0);
        let distance = length(origin + direction * (ray_length * t) - blocker.xyz / blocker.w);
        if (distance > 0.001 && distance < camera.contact_shadows.y) {
            return smoothstep(0.5, 1.0, distance / camera.contact_shadows.y);
        }
    }
    return 1.0;
}

fn sample_base_color(uv: vec2<f32>) -> vec4<f32> {
    let base = textureSampleBias(base_color_texture, material_sampler, uv, camera.mip_bias);
    if (material.surface_options.x < 0.5) {
        return base;
    }
    let dx = dpdx(uv);
    let dy = dpdy(uv);
    let size = vec2<f32>(textureDimensions(base_color_texture));
    if (max(length(dx * size), length(dy * size)) <= 1.0) {
        return base;
    }
    // Average printed ink in perceptual space. A linear radiance average
    // washes out thin strokes on distant surfaces.
    var ink = vec4<f32>(0.0);
    for (var y = 0u; y < 4u; y += 1u) {
        for (var x = 0u; x < 4u; x += 1u) {
            let offset = (vec2<f32>(f32(x), f32(y)) + 0.5) * 0.25 - 0.5;
            let tap = textureSampleLevel(
                base_color_texture, material_sampler, uv + dx * offset.x + dy * offset.y, 0.0,
            );
            ink += vec4<f32>(sqrt(tap.rgb), tap.a);
        }
    }
    ink *= 0.0625;
    return vec4<f32>(ink.rgb * ink.rgb, ink.a);
}

fn interaction_gradient(height: f32) -> vec3<f32> {
    let t = smoothstep(0.10, 0.82, height);
    return mix(material.base_color.rgb, material.emissive.rgb, t);
}

fn hover_border(uv: vec2<f32>, height: f32, width: f32, amount: f32) -> vec4<f32> {
    let uv_per_pixel = max(fwidth(uv), vec2<f32>(0.000001));
    let edge = min(uv, vec2<f32>(1.0) - uv) / uv_per_pixel;
    let distance = min(edge.x, edge.y);
    let line = 1.0 - smoothstep(width - 0.75, width + 0.75, distance);
    let falloff = max(distance - width, 0.0);
    let halo = exp(-0.25 * falloff * falloff);
    let opacity = min(0.96, line * 0.93 + halo * 0.26);
    return vec4<f32>(interaction_gradient(height), amount * opacity);
}

fn distance_fog(color: vec4<f32>,world:vec3<f32>) -> vec4<f32> {
    if (camera.fog.a <= 0. || camera.ambient.w > 0.5) { return color; }
    let depth = max(0.,distance(world,camera.camera_position.xyz) - camera.fog_start);
    return vec4<f32>(mix(camera.fog.rgb,color.rgb,exp(-depth * camera.fog.a)),color.a);
}

@fragment
fn fs_main(input: VertexOutput, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if (dot(camera.clip_plane.xyz, input.world_position) + camera.clip_plane.w < 0.0) {
        discard;
    }
    if (material.flags.x > 0.5 && material.base_color.a * sample_base_color(input.uv).a * input.color.a < material.flags.y) {
        discard;
    }
    if (unassembled(input.assembly)) {
        discard;
    }
    return distance_fog(shade(input, front),input.world_position);
}

// Uses the same invariant vs_main position and raster state as fs_opaque.
// Colour writes are disabled while populating the main depth attachment.
@fragment
fn fs_opaque_depth() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0);
}

@fragment
fn fs_opaque(input: VertexOutput, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    return distance_fog(shade(input, front),input.world_position);
}

// Keep the yarn attached to the skinned mesh. Fade each axis before it
// reaches the pixel grid so the weave cannot shimmer on distant folds.
fn cloth_weave(uv: vec2<f32>, threads: f32, uv_width: vec2<f32>) -> f32 {
    let p = uv * threads;
    let footprint = uv_width * threads;
    let fade = vec2<f32>(1.0) - smoothstep(vec2<f32>(0.18), vec2<f32>(0.5), footprint);
    let twill = 1.0 - smoothstep(0.60, 1.55, footprint.x + footprint.y);
    if (twill <= 0.0 && all(fade == vec2<f32>(0.0))) {
        return 1.0;
    }
    // Vary the tension along each yarn to break up the regular grid.
    let tension = sin(p.yx * vec2<f32>(0.37, 0.28) + p * 1.71);
    let yarn = cos(p * 6.2831853 + tension * 0.65) * fade;
    let rib = cos((p.x - p.y) * 1.5707963 + tension.x * 0.45) * twill;
    return 1.0 + 0.075 * yarn.x + 0.05 * yarn.y + 0.075 * rib;
}

struct Brdf {
    normal: vec3<f32>,
    view: vec3<f32>,
    n_dot_v: f32,
    roughness: f32,
    metallic: f32,
    f0: vec3<f32>,
    fresnel_range: vec3<f32>,
    diffuse_color: vec3<f32>,
};

// The two call sites use literal flags so a room with only point and spot
// lights can omit the area-light sample loop and directional shadow path.
fn direct_lighting(input: VertexOutput, brdf: Brdf, ambient: vec3<f32>, point_spot_only: bool) -> vec3<f32> {
    let n = brdf.normal;
    let v = brdf.view;
    let texel_scale = camera.camera_position.w * input.clip_position.w;
    var color = ambient;
    // One loop keeps ordinary lights on a single iteration. Sample every
    // corner of a rectangular emitter before advancing to the next light.
    var i = 0u;
    var corner = 0u;
    var outside = input.outside_lights;
    while i < MAX_LIGHTS {
        // The mask covers at most 28 lights, so its complement always
        // contains a set bit. Consume the current light only once per panel.
        if (!point_spot_only && corner == 0u) {
            let skip = firstTrailingBit(~outside);
            i += skip;
            outside >>= skip + 1u;
        }
        let light = lights.lights[i];
        let kind = light.direction_kind.w;
        if (kind < 0.0) {
            break;
        }
        let rect = !point_spot_only && kind > 2.5;
        let sample_index = corner;
        if (rect) {
            corner = (corner + 1u) & 3u;
        }
        if (corner == 0u) {
            i += 1u;
        }
        var l: vec3<f32>;
        var contact_length = camera.contact_shadows.x;
        var radiance = light.color_intensity.rgb * light.color_intensity.w;
        if (!point_spot_only && kind < 0.5) {
            l = normalize(-light.direction_kind.xyz);
        } else {
            var emitter = light.position_range.xyz;
            if (rect) {
                // Two-point Gaussian quadrature along each dimension of the emitter.
                let u = select(-0.5773503, 0.5773503, (sample_index & 1u) != 0u);
                let v = select(-0.5773503, 0.5773503, (sample_index & 2u) != 0u);
                emitter += u * light.half_width.xyz + v * light.half_height.xyz;
            }
            let offset = emitter - input.world_position;
            let distance2 = dot(offset, offset);
            let range = light.position_range.w;
            if ((range <= 0.0) | (distance2 >= range * range) | (dot(n, offset) <= 0.0)) {
                continue;
            }
            l = offset * inverseSqrt(max(distance2, 1e-10));
            contact_length = min(contact_length, sqrt(distance2));
            let ratio2 = distance2 / max(range * range, 1e-8);
            let falloff = 1.0 - ratio2 * ratio2;
            radiance *= falloff * falloff / (distance2 + 0.25);
            if (rect) {
                radiance *= max(dot(-l, light.direction_kind.xyz), 0.0) * 0.25;
            } else if (kind > 1.5) {
                // Outside the cone the BRDF and shadow filter cannot contribute.
                let angle = dot(-l, light.direction_kind.xyz);
                if (angle <= light.shadow.z) {
                    continue;
                }
                let cone = (angle - light.shadow.z) / max(light.shadow.y - light.shadow.z, 1e-5);
                radiance *= smoothstep(0.0, 1.0, cone);
            }
        }
        let n_dot_l = max(dot(n, l), 0.0);
        if (n_dot_l <= 0.0) {
            continue;
        }
        if (!point_spot_only && kind < 0.5) {
            radiance *= directional_shadow_visibility(input.world_position, light.shadow.x);
        } else if (!rect && light.shadow.x >= 0.0) {
            radiance *= point_shadow(light.position_range.xyz, light.shadow.x, light.position_range.w, input.world_position, texel_scale);
        }
        if (camera.contact_shadows.z > 0.0 && light.shadow.w > 0.5
            && contact_length > 0.002 && any(radiance > vec3<f32>(0.0))) {
            radiance *= contact_shadow(input.world_position, input.clip_position.xy, n, l, contact_length);
        }
        let h = normalize(v + l);
        let n_dot_h = max(dot(n, h), 0.0);
        let h_dot_v = max(dot(h, v), 0.0);
        let distribution = distribution_ggx(n_dot_h, brdf.roughness);
        let geometry = geometry_smith(brdf.n_dot_v, n_dot_l, brdf.roughness);
        let grazing = 1.0 - h_dot_v;
        let grazing2 = grazing * grazing;
        let fresnel = brdf.f0 + brdf.fresnel_range * (grazing2 * grazing2 * grazing);
        let specular = distribution * geometry * fresnel / max(4.0 * brdf.n_dot_v * n_dot_l, 1e-4);
        let kd = (vec3<f32>(1.0) - fresnel) * (1.0 - brdf.metallic);
        color += (kd * brdf.diffuse_color / PI + specular) * radiance * n_dot_l;
    }
    return color;
}

fn shade(input: VertexOutput, front: bool) -> vec4<f32> {
    if (material.surface_options.w > 0.0) {
        return hover_border(input.uv, input.color.r, material.surface_options.w, input.opacity);
    }
    // A mirror flag varies by instance. Compute screen derivatives before
    // any fragment in the quad can take the reflection-only path.
    let sampled = material.base_color * sample_base_color(input.uv);
    let dx = dpdx(input.world_position);
    let dy = dpdy(input.world_position);
    let uvx = dpdx(input.uv);
    let uvy = dpdy(input.uv);
    if (input.mirror > 0.5) {
        let uv = input.clip_position.xy / camera.viewport.xy * camera.screen_uv.xy + camera.screen_uv.zw;
        let reflected = textureSampleLevel(reflection_texture, reflection_sampler, uv, 0.0).rgb;
        // Reflection target stores linear HDR; the post pass tonemaps it once.
        return vec4<f32>(reflected * vec3<f32>(0.87, 0.92, 0.94) + vec3<f32>(0.025, 0.029, 0.031), 1.0);
    }
    let front_face = front != (camera.viewport.z > 0.5);
    var base = sampled * input.color;
    if (material.surface_options.y > 0.5 && !front_face) {
        let mirrored_uv = vec2<f32>(-input.uv.x, input.uv.y);
        let back = textureSampleLevel(back_face_texture, material_sampler, mirrored_uv, 0.0);
        base = vec4<f32>(back.rgb, 1.0);
    }
    var tile_interior = 1.0;
    if (material.tile_grid.x > 0.0) {
        let grid = input.world_position.xz / material.tile_grid.x;
        let distance = (vec2<f32>(0.5) - abs(fract(grid) - vec2<f32>(0.5))) * material.tile_grid.x;
        let pixel_size = max(abs(dx.xz) + abs(dy.xz), vec2<f32>(0.0001));
        let joint = vec2<f32>(material.tile_grid.y);
        let coverage = smoothstep(joint, joint + pixel_size, distance);
        tile_interior = coverage.x * coverage.y;
        let variation = fract(sin(dot(floor(grid), vec2<f32>(127.1, 311.7))) * 43758.5453);
        let tile = material.base_color.rgb * (0.98 + variation * 0.04);
        base = vec4<f32>(mix(material.grout_color.rgb, tile, tile_interior), base.a);
    }
    if (material.flags.z > 0.5) {
        let uv = input.uv;
        let weave = sin(uv.x * 600.0) * sin(uv.y * 600.0) * 0.025;
        let checker = fract((floor(uv.x * 16.0) + floor(uv.y * 16.0)) * 0.5) * 2.0;
        let border = step(uv.x, 0.025) + step(0.975, uv.x) + step(0.975, uv.y);
        let fabric = sampled.rgb * (0.88 + checker * 0.12 + weave);
        base = vec4<f32>(mix(fabric, input.color.rgb, min(border, 1.0)), 1.0);
    }
    // In the detail and reveal targets, zero alpha marks the visible subject.
    // An occluder writes one, and translucent foreground fades the mask.
    let opaque_alpha = select(1.0, 0.0, input.focused != 0u);
    let alpha = select(base.a, opaque_alpha, material.emissive.w > 0.5) * input.opacity;
    if (camera.ambient.w > 0.5) {
        return vec4<f32>(base.rgb, alpha);
    }
    let mr = textureSampleGrad(metallic_roughness_texture, material_sampler, input.uv, uvx, uvy);
    let emissive_texture_value = textureSampleGrad(emissive_texture, material_sampler, input.uv, uvx, uvy).rgb;
    let emissive = material.emissive.rgb * emissive_texture_value;
    if (material.metallic_roughness.z > 0.5) {
        // Unlit materials (hologram markers, etc.) may carry baked vertex
        // colors; keep additive/blend inputs non-negative and alpha clamped.
        return vec4<f32>(
            max(base.rgb + emissive, vec3<f32>(0.0)),
            clamp(alpha, 0.0, 1.0),
        );
    }
    let v = normalize(camera.camera_position.xyz - input.world_position);
    var n = normalize(input.normal);
    if (material.surface_options.y > 0.5) {
        n = select(-n, n, front_face);
    } else if (!front && camera.viewport.z < 0.5) {
        n = -n;
    }
    if (material.metallic_roughness.w > 0.5) {
        let tangent = cross(dy, n) * uvx.x + cross(n, dx) * uvy.x;
        let bitangent = cross(dy, n) * uvx.y + cross(n, dx) * uvy.y;
        let length_squared = max(dot(tangent, tangent), dot(bitangent, bitangent));
        let sample = textureSampleGrad(normal_texture, material_sampler, input.uv, uvx, uvy).xyz * 2.0 - 1.0;
        if (length_squared > 1e-12) {
            let mapped = (tangent * sample.x + bitangent * sample.y) * inverseSqrt(length_squared) + n * sample.z;
            n = mapped * inverseSqrt(max(dot(mapped, mapped), 1e-12));
        }
    }
    let metallic = clamp(material.metallic_roughness.x * mr.b, 0.0, 1.0);
    let roughness = clamp(
        mix(material.tile_grid.z, material.metallic_roughness.y * mr.g, tile_interior),
        0.04,
        1.0,
    );
    let n_dot_v = max(dot(n, v), 1e-4);
    let cloth = material.flags.w > 0.0;
    var albedo = base.rgb;
    if (cloth) {
        // Broad, dye-coloured scattering at grazing angles, without a white rim.
        let grazing = 1.0 - n_dot_v;
        albedo *= cloth_weave(input.uv, material.flags.w, abs(uvx) + abs(uvy)) * (1.0 + 0.25 * grazing * grazing);
    }
    let reflectance = material.surface_options.z;
    let dielectric_f0 = 0.16 * reflectance * reflectance;
    let f0 = mix(vec3<f32>(dielectric_f0), albedo, metallic);
    // Cloth uses the tinted fibre response above instead of a glossy edge.
    let fresnel_range = select(vec3<f32>(1.0) - f0, vec3<f32>(0.0), cloth);
    let diffuse_color = albedo * (1.0 - metallic);
    let ambient = select(0.5 + 0.5 * n.y, 0.86 + 0.14 * n.y, cloth);
    var color = albedo * camera.ambient.rgb * ambient;
    let brdf = Brdf(n, v, n_dot_v, roughness, metallic, f0, fresnel_range, diffuse_color);
    if (camera.point_spot_only != 0u) {
        color = direct_lighting(input, brdf, color, true);
    } else {
        color = direct_lighting(input, brdf, color, false);
    }
    color += emissive;
    // Optional image-based lighting from an installed environment cubemap.
    let env_intensity = camera.environment.x;
    // The default probe has no diffuse convolution. Sampling it directly
    // prints sharp room features onto cloth, even at maximum roughness.
    if (env_intensity > 0.001 && (!cloth || camera.environment.z > 0.5)) {
        let env_ndv = max(dot(n, v), 1e-4);
        let reflection_direction = environment_direction(reflect(-v, n));
        let authored = camera.environment.z > 0.5;
        let lod = select(0.0, f32(textureNumLevels(environment_map) - 1u) * roughness, authored);
        let env = textureSampleLevel(environment_map, environment_sampler, reflection_direction, lod).rgb;
        let env_fresnel = f0 + (max(vec3<f32>(1.0 - roughness), f0) - f0) * pow(1.0 - env_ndv, 5.0);
        let env_specular = env_fresnel * (1.0 - roughness * 0.75);
        color += env * env_specular * env_intensity;
        let irradiance_direction = environment_direction(n);
        let irradiance = textureSampleLevel(environment_diffuse, environment_sampler, irradiance_direction, 0.0).rgb;
        color += albedo * (1.0 - metallic) * irradiance * env_intensity * select(0.12, 1.0, authored);
    }
    // Wide, diffuse bounce for painted features. Use room light so the
    // material darkens with its surroundings and never glows in the dark.
    let fill = material.diffuse_fill;
    if (fill.x > 0.0) {
        // assembly.xyz carries the vertex position before skinning.
        var strength = fill.x;
        if (fill.z > fill.y) {
            strength *= smoothstep(fill.y, fill.z, input.assembly.y);
        }
        let room = camera.ambient.rgb;
        let luminance = dot(room, vec3<f32>(0.2126, 0.7152, 0.0722));
        let bounce = room + vec3<f32>(luminance / (1.0 + 4.0 * luminance));
        // Keep a broad sky-to-ground gradient, including under the chin.
        let wrapped = bounce * (0.95 + 0.26 * n.y);
        let amount = strength * (1.0 - metallic) * smoothstep(0.0, 0.08, luminance);
        color = mix(color, diffuse_color * wrapped + emissive, amount);
    }
    // Optional per-object rim glow.
    let glow = input.glow;
    if (glow.a > 0.001) {
        let facing = clamp(abs(dot(n, v)), 0.0, 1.0);
        let rim = (1.0 - facing) * (1.0 - facing);
        let luminance = dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
        let rim_color = glow.rgb * max(luminance, 0.75);
        let edge = glow.a * (0.05 + 0.65 * rim);
        color = mix(color, rim_color, edge) + glow.rgb * glow.a * rim * 0.20;
    }
    return vec4<f32>(color, alpha);
}

// Rasterize all selected parts at their actual positions in one cropped mask.
// xy is the origin in scene pixels, zw is the size of the crop.
@group(1) @binding(7) var<uniform> outline_rect: vec4<f32>;

struct OutlineVertex {
    @builtin(position) position: vec4<f32>,
    @location(0) style: vec2<f32>,
    @location(1) assembly: vec4<f32>,
};

@vertex
fn vs_outline(input: PbrVertex) -> OutlineVertex {
    let vertex = pbr_vertex(input);
    let clip = vertex.clip_position;
    let offset = (camera.viewport.xy - 2.0 * outline_rect.xy - outline_rect.zw) * vec2<f32>(1.0, -1.0);
    let xy = (clip.xy * camera.viewport.xy + clip.w * offset) / outline_rect.zw;
    let height = select(clamp((vertex.world_position.y - input.model_w.y) / 1.5, 0.0, 1.0),
                        input.color.r, (input.flags & 4u) != 0u);
    return OutlineVertex(vec4<f32>(xy, clip.zw), vec2<f32>(height, input.glow.a * vertex.opacity),
                         vertex.assembly);
}

@fragment
fn fs_outline_mask(input: OutlineVertex) -> @location(0) vec2<f32> {
    if (unassembled(input.assembly)) {
        discard;
    }
    return input.style;
}

struct PreviousInstance {
    transform: mat4x4<f32>,
    // 0 = no correspondence, 1 = rigid, 2 = skinned.
    kind: u32,
    joint_base: u32,
    padding: vec2<u32>,
};

@group(2) @binding(0) var<storage, read> previous_instances: array<PreviousInstance>;
@group(2) @binding(1) var<storage, read> previous_joints: array<mat4x4<f32>>;

struct MotionVertex {
    @invariant @builtin(position) clip_position: vec4<f32>,
    @location(0) displacement: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) alpha: f32,
    @interpolate(flat) @location(3) kind: u32,
    @location(4) world: vec3<f32>,
    @location(5) assembly: vec4<f32>,
};

@vertex
fn vs_motion(input: PbrVertex, @builtin(instance_index) index: u32) -> MotionVertex {
    let current = pbr_vertex(input);
    let previous = previous_instances[index];
    var pos = vec4<f32>(input.position, 1.0);
    if (previous.kind == 2u) {
        let base = previous.joint_base;
        let skin = previous_joints[base + input.joints.x] * input.weights.x
            + previous_joints[base + input.joints.y] * input.weights.y
            + previous_joints[base + input.joints.z] * input.weights.z
            + previous_joints[base + input.joints.w] * input.weights.w;
        pos = skin * pos;
    }
    var out: MotionVertex;
    out.clip_position = current.clip_position;
    out.displacement = (previous.transform * pos).xyz - current.world_position;
    out.uv = current.uv;
    out.alpha = current.color.a;
    out.kind = previous.kind;
    out.world = current.world_position;
    out.assembly = current.assembly;
    return out;
}

@fragment
fn fs_motion(input: MotionVertex) -> @location(0) vec4<f32> {
    if (unassembled(input.assembly)) {
        discard;
    }
    if (dot(camera.clip_plane.xyz, input.world) + camera.clip_plane.w < 0.0) {
        discard;
    }
    if (material.flags.x > 0.5) {
        let alpha = material.base_color.a * input.alpha
            * textureSampleBias(base_color_texture, material_sampler, input.uv, camera.mip_bias).a;
        if (alpha < material.flags.y) {
            discard;
        }
    }
    let valid = select(-1.0, 1.0, input.kind != 0u);
    // Store the displacement, not an absolute position in half precision.
    // At a few metres from the origin the latter jitters by whole display pixels.
    return vec4<f32>(input.displacement, valid);
}
