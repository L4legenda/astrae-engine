const MAX_LIGHTS: u32 = 16u;
const PI: f32 = 3.141592653589793;

struct Camera {
    view_projection: mat4x4<f32>,
    camera_position: vec4<f32>,
    ambient: vec4<f32>,
    viewport: vec4<f32>,
    clip_plane: vec4<f32>,
    // x = environment intensity, y = environment rotation (radians)
    environment: vec4<f32>,
    inverse_view_projection: mat4x4<f32>,
};

struct Light {
    // xyz = position, w = range (point/spot)
    position_range: vec4<f32>,
    // xyz = emission direction, w = type (0 directional, 1 point, 2 spot, 3 rect, -1 unused)
    direction_kind: vec4<f32>,
    // rgb = colour, w = intensity
    color_intensity: vec4<f32>,
    // x = shadow-map index, y/z = inner/outer cone cosines for a spotlight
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
    // x = alpha cutoff enabled, y = cutoff
    flags: vec4<f32>,
};

@group(0) @binding(0) var<uniform> camera: Camera;
@group(0) @binding(1) var<uniform> lights: Lights;
@group(0) @binding(2) var<storage, read> joint_matrices: array<mat4x4<f32>>;
@group(0) @binding(3) var shadow_maps: texture_depth_2d_array;
@group(0) @binding(4) var reflection_texture: texture_2d<f32>;
@group(0) @binding(5) var reflection_sampler: sampler;
@group(0) @binding(6) var<uniform> directional_shadow: mat4x4<f32>;
@group(0) @binding(7) var environment_map: texture_cube<f32>;
@group(0) @binding(8) var environment_sampler: sampler;

struct SkyVertex {
    @builtin(position) position: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_sky(@builtin(vertex_index) vertex: u32) -> SkyVertex {
    let point = array<vec2<f32>, 3>(vec2<f32>(-1., -1.), vec2<f32>(3., -1.), vec2<f32>(-1., 3.))[vertex];
    return SkyVertex(vec4<f32>(point, 1., 1.), point);
}

@fragment
fn fs_sky(input: SkyVertex) -> @location(0) vec4<f32> {
    let near = camera.inverse_view_projection * vec4<f32>(input.ndc, 0., 1.);
    let far = camera.inverse_view_projection * vec4<f32>(input.ndc, 0.998, 1.);
    let direction = normalize(far.xyz / far.w - near.xyz / near.w);
    let sine = sin(camera.environment.y);
    let cosine = cos(camera.environment.y);
    let rotated = vec3<f32>(direction.x * cosine + direction.z * sine, direction.y, -direction.x * sine + direction.z * cosine);
    let color = textureSampleLevel(environment_map, environment_sampler, rotated, 0.).rgb;
    return vec4<f32>(color * camera.environment.x, 1.);
}

@group(1) @binding(0) var<uniform> material: Material;
@group(1) @binding(1) var material_sampler: sampler;
@group(1) @binding(2) var base_color_texture: texture_2d<f32>;
@group(1) @binding(3) var metallic_roughness_texture: texture_2d<f32>;
@group(1) @binding(4) var emissive_texture: texture_2d<f32>;
@group(1) @binding(5) var normal_texture: texture_2d<f32>;

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) glow: vec4<f32>,
    @location(4) mirror: f32,
    @location(5) opacity: f32,
    @location(6) color: vec4<f32>,
};

struct ShadowOutput {
    @builtin(position) clip_position: vec4<f32>,
};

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

@vertex
fn vs_main(
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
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
    @location(15) opacity: f32,
) -> VertexOutput {
    let model = mat4x4<f32>(model_x, model_y, model_z, model_w);
    var local_position = vec4<f32>(position, 1.0);
    var local_normal = normal;
    if ((flags & 1u) != 0u) {
        let skin = skin_transform(position, normal, joints, weights, joint_base);
        local_position = skin * local_position;
        local_normal = (skin * vec4<f32>(normal, 0.0)).xyz;
    }
    var world = model * local_position;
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
    // Paper/cloth flutter: material.flags.z = amplitude (m), flags.w = Hz.
    // A couple of travelling waves plus corner curl imitate the original
    // clipboard paper folds; the fragment shader derives the deformed normal
    // from screen-space derivatives so the folds catch the light.
    if (material.flags.z > 0.0) {
        let flutter_time = camera.viewport.w * material.flags.w * 6.2831853;
        let wave = sin(flutter_time + uv.y * 8.0 + uv.x * 3.0) * 0.55
            + sin(flutter_time * 1.7 + uv.x * 11.0 - uv.y * 5.0) * 0.30
            + sin(flutter_time * 0.55 + uv.y * 3.0) * 0.15;
        let corner = pow(abs(uv.x - 0.5) * 2.0, 2.0) * (0.35 + 0.65 * uv.y);
        let curl = corner * 0.25 * sin(flutter_time * 1.3 + uv.x * 5.0 + uv.y * 2.0);
        let lift = (wave * (0.35 + 0.65 * uv.y) + curl) * material.flags.z;
        world = vec4<f32>(world.xyz + normalize(world_normal) * lift, world.w);
    }
    var output: VertexOutput;
    output.clip_position = camera.view_projection * world;
    output.world_position = world.xyz;
    output.normal = world_normal;
    output.uv = uv;
    output.glow = glow;
    output.mirror = select(0.0, 1.0, (flags & 2u) != 0u);
    output.opacity = opacity;
    output.color = color;
    return output;
}

// Depth-only shadow pass. The shadow camera view-projection lives in its own
// bind group (group 2) so the main frame bind group stays world-readable.
@group(2) @binding(0) var<uniform> shadow_camera: mat4x4<f32>;

@vertex
fn vs_shadow(
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) joints: vec4<u32>,
    @location(4) weights: vec4<f32>,
    @location(5) _color: vec4<f32>,
    @location(6) model_x: vec4<f32>,
    @location(7) model_y: vec4<f32>,
    @location(8) model_z: vec4<f32>,
    @location(9) model_w: vec4<f32>,
    @location(10) joint_base: u32,
    @location(11) flags: u32,
) -> ShadowOutput {
    let model = mat4x4<f32>(model_x, model_y, model_z, model_w);
    var local_position = vec4<f32>(position, 1.0);
    if ((flags & 1u) != 0u) {
        local_position = skin_transform(position, normal, joints, weights, joint_base) * local_position;
    }
    var output: ShadowOutput;
    output.clip_position = shadow_camera * (model * local_position);
    return output;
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


// Cube-map direction to face UVs. The six face cameras are built with the up
// vectors documented in point_face_matrix() in pbr.rs.
fn point_shadow(
    light_position: vec3<f32>,
    base_layer: f32,
    far: f32,
    world_position: vec3<f32>,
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
    let dims = textureDimensions(shadow_maps);
    let size = vec2<i32>(i32(dims.x), i32(dims.y));
    let center = vec2<i32>(uv * vec2<f32>(size));
    let layer = i32(base_layer) + i32(face);
    var visibility = 0.0;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let p = clamp(center + vec2<i32>(x, y), vec2<i32>(0), size - vec2<i32>(1));
            let stored = textureLoad(shadow_maps, p, layer, 0);
            visibility += select(0.0, 1.0, depth - bias <= stored);
        }
    }
    return visibility / 9.0;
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
    let dims = textureDimensions(shadow_maps);
    let size = vec2<i32>(i32(dims.x), i32(dims.y));
    let center = vec2<i32>(uv * vec2<f32>(size));
    let bias = 0.0025;
    var visibility = 0.0;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let p = clamp(center + vec2<i32>(x, y), vec2<i32>(0), size - vec2<i32>(1));
            let stored = textureLoad(shadow_maps, p, 24, 0);
            visibility += select(0.0, 1.0, ndc.z - bias <= stored);
        }
    }
    return visibility / 9.0;
}

@fragment
fn fs_main(input: VertexOutput, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if (dot(camera.clip_plane.xyz, input.world_position) + camera.clip_plane.w < 0.0) {
        discard;
    }
    if (input.mirror > 0.5) {
        let uv = input.clip_position.xy / camera.viewport.xy;
        let reflected = textureSample(reflection_texture, reflection_sampler, uv).rgb;
        // Reflection target stores linear HDR; the post pass tonemaps it once.
        return vec4<f32>(reflected * vec3<f32>(0.87, 0.92, 0.94), 1.0);
    }
    let base = material.base_color
        * textureSample(base_color_texture, material_sampler, input.uv)
        * input.color;
    if (material.flags.x > 0.5 && base.a < material.flags.y) {
        discard;
    }
    let alpha = select(base.a * input.opacity, 1.0, material.emissive.w > 0.5);
    let mr = textureSample(metallic_roughness_texture, material_sampler, input.uv);
    let emissive_texture_value = textureSample(emissive_texture, material_sampler, input.uv).rgb;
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
    if (material.flags.z > 0.0) {
        // Derive the deformed geometric normal of fluttering paper/cloth.
        let geometric = normalize(cross(dpdx(input.world_position), dpdy(input.world_position)));
        n = select(geometric, -geometric, dot(geometric, v) < 0.0);
    } else if (!front && camera.viewport.z < 0.5) {
        n = -n;
    }
    if (material.metallic_roughness.w > 0.5) {
        let dx = dpdx(input.world_position);
        let dy = dpdy(input.world_position);
        let uvx = dpdx(input.uv);
        let uvy = dpdy(input.uv);
        let tangent = cross(dy, n) * uvx.x + cross(n, dx) * uvy.x;
        let bitangent = cross(dy, n) * uvx.y + cross(n, dx) * uvy.y;
        let length_squared = max(dot(tangent, tangent), dot(bitangent, bitangent));
        let sample = textureSample(normal_texture, material_sampler, input.uv).xyz * 2.0 - 1.0;
        if (length_squared > 1e-12) {
            let mapped = (tangent * sample.x + bitangent * sample.y) * inverseSqrt(length_squared) + n * sample.z;
            n = mapped * inverseSqrt(max(dot(mapped, mapped), 1e-12));
        }
    }
    let metallic = clamp(material.metallic_roughness.x * mr.b, 0.0, 1.0);
    let roughness = clamp(material.metallic_roughness.y * mr.g, 0.04, 1.0);
    let albedo = base.rgb;
    let f0 = mix(vec3<f32>(0.04), albedo, metallic);
    let diffuse_color = albedo * (1.0 - metallic);
    var color = albedo * camera.ambient.rgb * (0.5 + 0.5 * n.y);
    for (var i = 0u; i < MAX_LIGHTS; i = i + 1u) {
        let light = lights.lights[i];
        let kind = light.direction_kind.w;
        if (kind < 0.0) {
            continue;
        }
        let rect = kind > 2.5;
        let sample_count = select(1u, 4u, rect);
        for (var sample_index = 0u; sample_index < sample_count; sample_index += 1u) {
            var l: vec3<f32>;
            var radiance = light.color_intensity.rgb * light.color_intensity.w;
            if (kind < 0.5) {
                l = normalize(-light.direction_kind.xyz);
                radiance *= directional_shadow_visibility(input.world_position, light.shadow.x);
            } else {
                var emitter = light.position_range.xyz;
                if (rect) {
                    // Two-point Gaussian quadrature along each dimension of the emitter.
                    let u = select(-0.5773503, 0.5773503, (sample_index & 1u) != 0u);
                    let v = select(-0.5773503, 0.5773503, (sample_index & 2u) != 0u);
                    emitter += u * light.half_width.xyz + v * light.half_height.xyz;
                }
                let offset = emitter - input.world_position;
                let distance = length(offset);
                let range = light.position_range.w;
                if (distance >= range) {
                    continue;
                }
                l = offset / max(distance, 1e-5);
                let falloff = clamp(1.0 - pow(distance / max(range, 1e-4), 4.0), 0.0, 1.0);
                radiance *= falloff * falloff / (distance * distance + 0.25);
                if (rect) {
                    radiance *= max(dot(-l, light.direction_kind.xyz), 0.0) * 0.25;
                } else {
                    if (kind > 1.5) {
                        let angle = dot(-l, light.direction_kind.xyz);
                        let cone = (angle - light.shadow.z) / max(light.shadow.y - light.shadow.z, 1e-5);
                        radiance *= smoothstep(0.0, 1.0, cone);
                    }
                    radiance *= point_shadow(light.position_range.xyz, light.shadow.x, range, input.world_position);
                }
            }
            let n_dot_l = max(dot(n, l), 0.0);
            if (n_dot_l <= 0.0) {
                continue;
            }
            let h = normalize(v + l);
            let n_dot_v = max(dot(n, v), 1e-4);
            let n_dot_h = max(dot(n, h), 0.0);
            let h_dot_v = max(dot(h, v), 0.0);
            let distribution = distribution_ggx(n_dot_h, roughness);
            let geometry = geometry_smith(n_dot_v, n_dot_l, roughness);
            let fresnel = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - h_dot_v, 5.0);
            let specular = distribution * geometry * fresnel / max(4.0 * n_dot_v * n_dot_l, 1e-4);
            let kd = (vec3<f32>(1.0) - fresnel) * (1.0 - metallic);
            color += (kd * diffuse_color / PI + specular) * radiance * n_dot_l;
        }
    }
    color += emissive;
    // Optional image-based lighting from an installed environment cubemap.
    let env_intensity = camera.environment.x;
    if (env_intensity > 0.001) {
        let env_ndv = max(dot(n, v), 1e-4);
        let yaw = camera.environment.y;
        let yaw_cos = cos(yaw);
        let yaw_sin = sin(yaw);
        let reflection_dir = reflect(-v, n);
        let rotated = vec3<f32>(
            reflection_dir.x * yaw_cos + reflection_dir.z * yaw_sin,
            reflection_dir.y,
            -reflection_dir.x * yaw_sin + reflection_dir.z * yaw_cos,
        );
        let env = textureSampleLevel(environment_map, environment_sampler, rotated, 0.0).rgb;
        let env_fresnel = f0 + (max(vec3<f32>(1.0 - roughness), f0) - f0) * pow(1.0 - env_ndv, 5.0);
        let env_specular = env_fresnel * (1.0 - roughness * 0.75);
        color += env * env_specular * env_intensity;
        let irradiance_dir = vec3<f32>(n.x * yaw_cos + n.z * yaw_sin, n.y, -n.x * yaw_sin + n.z * yaw_cos);
        let irradiance = textureSampleLevel(environment_map, environment_sampler, irradiance_dir, 0.0).rgb;
        color += albedo * (1.0 - metallic) * irradiance * env_intensity * 0.12;
    }
    // Optional per-object mint rim glow, ported from patient_highlight.wesl.
    let glow = input.glow;
    if (glow.a > 0.001) {
        let facing = clamp(abs(dot(n, v)), 0.0, 1.0);
        let rim = (1.0 - facing) * (1.0 - facing);
        let luminance = dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
        let mint = glow.rgb * max(luminance, 0.75);
        let edge = glow.a * (0.05 + 0.65 * rim);
        color = mix(color, mint, edge) + glow.rgb * glow.a * rim * 0.20;
    }
    return vec4<f32>(color, alpha);
}


// ---------------------------------------------------------------------------
// Interaction outline: inverted-hull expansion along screen-space normals,
// ported from the original `interaction_outline.wesl`. Rendered in three
// layers (wide halo, mid, crisp inner line) for highlighted objects.
// ---------------------------------------------------------------------------
override OUTLINE_WIDTH: f32 = 2.4;
override OUTLINE_ALPHA: f32 = 0.9;
override OUTLINE_INTENSITY: f32 = 1.8;

struct OutlineOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) glow: vec4<f32>,
    @location(1) height: f32,
};

@vertex
fn vs_outline(
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(3) joints: vec4<u32>,
    @location(4) weights: vec4<f32>,
    @location(6) model_x: vec4<f32>,
    @location(7) model_y: vec4<f32>,
    @location(8) model_z: vec4<f32>,
    @location(9) model_w: vec4<f32>,
    @location(10) joint_base: u32,
    @location(11) flags: u32,
    @location(12) glow: vec4<f32>,
) -> OutlineOutput {
    let model = mat4x4<f32>(model_x, model_y, model_z, model_w);
    var local_position = vec4<f32>(position, 1.0);
    var local_normal = normal;
    if ((flags & 1u) != 0u) {
        let skin = skin_transform(position, normal, joints, weights, joint_base);
        local_position = skin * local_position;
        local_normal = (skin * vec4<f32>(normal, 0.0)).xyz;
    }
    let world = model * local_position;
    let world_normal = normalize((model * vec4<f32>(local_normal, 0.0)).xyz);
    let clip = camera.view_projection * world;
    let clip_normal = camera.view_projection * vec4<f32>(world_normal, 0.0);
    let pixel_normal = (clip_normal.xy * clip.w - clip.xy * clip_normal.w) * camera.viewport.xy;
    let direction = pixel_normal / max(length(pixel_normal), 0.0001);
    var output: OutlineOutput;
    output.clip_position = clip;
    output.clip_position.x += direction.x * OUTLINE_WIDTH * 2.0 / camera.viewport.x * clip.w;
    output.clip_position.y += direction.y * OUTLINE_WIDTH * 2.0 / camera.viewport.y * clip.w;
    output.glow = glow;
    output.height = world.y - model_w.y;
    return output;
}

@fragment
fn fs_outline(input: OutlineOutput) -> @location(0) vec4<f32> {
    // Original interaction_outline.wesl mixes amber at the base into cyan
    // towards the top of the object; approximate height with world-space Y
    // above the mesh origin.
    let t = smoothstep(0.10, 0.82, clamp(input.height / 1.5, 0.0, 1.0));
    let color = mix(vec3<f32>(1.0, 0.78, 0.33), vec3<f32>(0.18, 0.94, 1.0), t);
    return vec4<f32>(
        color * OUTLINE_INTENSITY,
        clamp(input.glow.a * OUTLINE_ALPHA, 0.0, 1.0),
    );
}
