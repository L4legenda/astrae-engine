//! Fullscreen post-processing for the PBR renderer: HDR tonemap (ACES / AgX),
//! color grading, bloom and screen-space ambient occlusion.

struct PostUniform {
    // exposure, tonemap (0 = ACES, 1 = AgX, 2 = linear), saturation, contrast
    exposure_tonemap: vec4<f32>,
    // gamma, bloom_intensity, bloom_threshold, bloom_softness
    grading: vec4<f32>,
    // rgb tint multiplier, unused
    tint: vec4<f32>,
    // ao_strength, ao_radius, ao_bias, time
    effects: vec4<f32>,
    // camera position xyz, unused
    camera: vec4<f32>,
    // width, height, 1/width, 1/height
    size: vec4<f32>,
    view_projection: mat4x4<f32>,
    inv_view_projection: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> post: PostUniform;
@group(0) @binding(1) var scene_tex: texture_2d<f32>;
@group(0) @binding(2) var bloom_tex: texture_2d<f32>;
@group(0) @binding(3) var depth_tex: texture_depth_2d;
@group(0) @binding(4) var ao_tex: texture_2d<f32>;
@group(0) @binding(5) var linear_sampler: sampler;

@vertex
fn vs_fullscreen(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    return vec4<f32>(positions[index], 0.0, 1.0);
}

fn aces(value: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp(
        (value * (a * value + b)) / (value * (c * value + d) + e),
        vec3<f32>(0.0),
        vec3<f32>(1.0),
    );
}

fn agx_default_contrast_approx(x: vec3<f32>) -> vec3<f32> {
    let x2 = x * x;
    let x4 = x2 * x2;
    return 15.5 * x4 * x2
        - 40.14 * x4 * x
        + 31.96 * x4
        - 6.868 * x2 * x
        + 0.4298 * x2
        + 0.1191 * x
        - 0.00232;
}

// Minimal AgX (Troy Sobotka / Benjamin Wrensch, ported via three.js).
// Input and output are linear sRGB.
fn agx(value: vec3<f32>) -> vec3<f32> {
    let srgb_to_rec2020 = mat3x3<f32>(
        vec3<f32>(0.6274, 0.0691, 0.0164),
        vec3<f32>(0.3293, 0.9195, 0.0880),
        vec3<f32>(0.0433, 0.0113, 0.8956),
    );
    let rec2020_to_srgb = mat3x3<f32>(
        vec3<f32>(1.6605, -0.1246, -0.0182),
        vec3<f32>(-0.5876, 1.1329, -0.1006),
        vec3<f32>(-0.0728, -0.0083, 1.1187),
    );
    let inset = mat3x3<f32>(
        vec3<f32>(0.856627153315983, 0.137318972929847, 0.11189821299995),
        vec3<f32>(0.0951212405381588, 0.761241990602591, 0.0767994186031903),
        vec3<f32>(0.0482516061458583, 0.101439036467562, 0.811302368396859),
    );
    let outset = mat3x3<f32>(
        vec3<f32>(1.1271005818144368, -0.1413297634984383, -0.14132976349843826),
        vec3<f32>(-0.11060664309660323, 1.157823702216272, -0.11060664309660294),
        vec3<f32>(-0.016493938717834573, -0.016493938717834257, 1.2519364065950405),
    );
    let min_ev = -12.47393;
    let max_ev = 4.026069;
    var color = value;
    color = srgb_to_rec2020 * color;
    color = inset * color;
    color = max(color, vec3<f32>(1e-10));
    color = log2(color);
    color = clamp(
        (color - vec3<f32>(min_ev)) / (max_ev - min_ev),
        vec3<f32>(0.0),
        vec3<f32>(1.0),
    );
    color = agx_default_contrast_approx(color);
    color = outset * color;
    color = pow(max(color, vec3<f32>(0.0)), vec3<f32>(2.2));
    color = rec2020_to_srgb * color;
    return clamp(color, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn hash12(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

// Bright-pass downsample at half resolution.
@fragment
fn fs_extract(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let half_size = max(post.size.xy * 0.5, vec2<f32>(1.0));
    let uv = position.xy / half_size;
    let texel = post.size.zw;
    var color = textureSample(scene_tex, linear_sampler, uv + vec2<f32>(-0.5, -0.5) * texel).rgb * 0.25;
    color += textureSample(scene_tex, linear_sampler, uv + vec2<f32>(0.5, -0.5) * texel).rgb * 0.25;
    color += textureSample(scene_tex, linear_sampler, uv + vec2<f32>(-0.5, 0.5) * texel).rgb * 0.25;
    color += textureSample(scene_tex, linear_sampler, uv + vec2<f32>(0.5, 0.5) * texel).rgb * 0.25;
    let brightness = max(color.r, max(color.g, color.b));
    let threshold = post.grading.z;
    let softness = max(post.grading.w, 1e-4);
    let soft = clamp((brightness - threshold + softness) / (2.0 * softness), 0.0, 1.0);
    // Cap the excess so very bright fixtures do not smear across the frame.
    let excess = clamp(brightness - threshold, 0.0, 4.0);
    let contribution = excess * soft * soft / max(brightness, 1e-4);
    return vec4<f32>(color * contribution, 1.0);
}

fn load_depth(uv: vec2<f32>) -> f32 {
    let limit = post.size.xy - vec2<f32>(1.0);
    let coords = vec2<i32>(clamp(uv * post.size.xy, vec2<f32>(0.0), limit));
    return textureLoad(depth_tex, coords, 0);
}

fn world_from_uv(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let homogeneous = post.inv_view_projection * vec4<f32>(ndc, depth, 1.0);
    return homogeneous.xyz / max(homogeneous.w, 1e-6);
}

// Half-resolution SSAO. Reconstructs view/world positions from depth, builds a
// tangent frame around the geometric normal and samples a hemisphere.
@fragment
fn fs_ssao(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let half_size = max(post.size.xy * 0.5, vec2<f32>(1.0));
    let uv = position.xy / half_size;
    let depth = load_depth(uv);
    if (depth >= 0.9999) {
        return vec4<f32>(1.0, 1.0, 1.0, 1.0);
    }
    let center = world_from_uv(uv, depth);
    let right = world_from_uv(uv + vec2<f32>(post.size.z, 0.0), load_depth(uv + vec2<f32>(post.size.z, 0.0)));
    let up = world_from_uv(uv + vec2<f32>(0.0, post.size.w), load_depth(uv + vec2<f32>(0.0, post.size.w)));
    var normal = cross(right - center, up - center);
    let normal_length = length(normal);
    if (normal_length < 1e-8) {
        return vec4<f32>(1.0, 1.0, 1.0, 1.0);
    }
    normal = normal / normal_length;
    let view = post.camera.xyz - center;
    if (dot(normal, view) < 0.0) {
        normal = -normal;
    }
    let radius = max(post.effects.y, 1e-4);
    let bias = post.effects.z;
    // Rotate the kernel per pixel to hide the sampling pattern.
    let angle = hash12(position.xy + vec2<f32>(post.effects.w * 13.7, post.effects.w * 7.3)) * 6.2831853;
    let random = vec3<f32>(cos(angle), sin(angle), 0.0);
    var tangent = random - normal * dot(random, normal);
    let tangent_length = length(tangent);
    if (tangent_length < 1e-5) {
        tangent = cross(normal, vec3<f32>(0.0, 1.0, 0.0));
    }
    tangent = normalize(tangent);
    let bitangent = cross(normal, tangent);
    var occlusion = 0.0;
    for (var i = 0; i < 16; i = i + 1) {
        let index = f32(i);
        let fraction = (index + 0.5) / 16.0;
        let theta = index * 2.3999632;
        let z = sqrt(max(1.0 - fraction * fraction, 0.0));
        let direction = tangent * (cos(theta) * fraction)
            + bitangent * (sin(theta) * fraction)
            + normal * z;
        let sample_world = center + direction * radius * (0.25 + 0.75 * fraction);
        let clip = post.view_projection * vec4<f32>(sample_world, 1.0);
        if (clip.w <= 1e-5) {
            continue;
        }
        let sample_uv = vec2<f32>(clip.x / clip.w * 0.5 + 0.5, 0.5 - clip.y / clip.w * 0.5);
        if (sample_uv.x < 0.0 || sample_uv.x > 1.0 || sample_uv.y < 0.0 || sample_uv.y > 1.0) {
            continue;
        }
        let sample_depth = load_depth(sample_uv);
        if (sample_depth >= 0.9999) {
            continue;
        }
        let occluder = world_from_uv(sample_uv, sample_depth);
        let sample_distance = length(sample_world - post.camera.xyz);
        let occluder_distance = length(occluder - post.camera.xyz);
        let range = smoothstep(0.0, 1.0, radius / max(abs(sample_distance - occluder_distance), 1e-4));
        let occluded = select(0.0, 1.0, occluder_distance < sample_distance - bias);
        occlusion += occluded * range;
    }
    let ao = clamp(1.0 - occlusion / 16.0, 0.0, 1.0);
    return vec4<f32>(ao, ao, ao, 1.0);
}

fn fxaa_luma(color: vec3<f32>) -> f32 {
    // Perceptual-ish luma for HDR input: compress before weighting.
    let compressed = sqrt(max(color, vec3<f32>(0.0)));
    return dot(compressed, vec3<f32>(0.299, 0.587, 0.114));
}

// Compact FXAA 3.11-style edge-directed blur on the HDR scene colour.
fn fxaa_color(uv: vec2<f32>, texel: vec2<f32>) -> vec3<f32> {
    let rgb_m = textureSample(scene_tex, linear_sampler, uv).rgb;
    let rgb_nw = textureSample(scene_tex, linear_sampler, uv + vec2<f32>(-1.0, -1.0) * texel).rgb;
    let rgb_ne = textureSample(scene_tex, linear_sampler, uv + vec2<f32>(1.0, -1.0) * texel).rgb;
    let rgb_sw = textureSample(scene_tex, linear_sampler, uv + vec2<f32>(-1.0, 1.0) * texel).rgb;
    let rgb_se = textureSample(scene_tex, linear_sampler, uv + vec2<f32>(1.0, 1.0) * texel).rgb;
    let luma_m = fxaa_luma(rgb_m);
    let luma_nw = fxaa_luma(rgb_nw);
    let luma_ne = fxaa_luma(rgb_ne);
    let luma_sw = fxaa_luma(rgb_sw);
    let luma_se = fxaa_luma(rgb_se);
    let luma_min = min(luma_m, min(min(luma_nw, luma_ne), min(luma_sw, luma_se)));
    let luma_max = max(luma_m, max(max(luma_nw, luma_ne), max(luma_sw, luma_se)));
    let range = luma_max - luma_min;
    if (range < max(0.018, luma_max * 0.10)) {
        return rgb_m;
    }
    var dir = vec2<f32>(
        -((luma_nw + luma_ne) - (luma_sw + luma_se)),
        (luma_nw + luma_sw) - (luma_ne + luma_se),
    );
    let dir_reduce = max((luma_nw + luma_ne + luma_sw + luma_se) * 0.25 * 0.25, 1.0 / 128.0);
    let rcp_dir_min = 1.0 / (min(abs(dir.x), abs(dir.y)) + dir_reduce);
    dir = clamp(dir * rcp_dir_min, vec2<f32>(-8.0), vec2<f32>(8.0)) * texel;
    let rgb_a = 0.5 * (
        textureSample(scene_tex, linear_sampler, uv + dir * (1.0 / 3.0 - 0.5)).rgb
        + textureSample(scene_tex, linear_sampler, uv + dir * (2.0 / 3.0 - 0.5)).rgb
    );
    let rgb_b = rgb_a * 0.5 + 0.25 * (
        textureSample(scene_tex, linear_sampler, uv + dir * -0.5).rgb
        + textureSample(scene_tex, linear_sampler, uv + dir * 0.5).rgb
    );
    let luma_b = fxaa_luma(rgb_b);
    if (luma_b < luma_min || luma_b > luma_max) {
        return rgb_a;
    }
    return rgb_b;
}

@fragment
fn fs_composite(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = position.xy * post.size.zw;
    let texel = post.size.zw;
    let transparent = post.tint.w > 0.5;
    var coverage = 1.0;
    var color = textureSample(scene_tex, linear_sampler, uv).rgb;
    if (transparent) {
        coverage = clamp(textureSample(scene_tex, linear_sampler, uv).a, 0.0, 1.0);
        if (coverage > 0.001) {
            color = color / coverage;
        } else {
            color = vec3<f32>(0.0);
        }
    } else if (post.camera.w > 0.5) {
        color = fxaa_color(uv, texel);
    }

    let ao_strength = post.effects.x;
    if (ao_strength > 0.001) {
        var ao = 0.0;
        var total = 0.0;
        for (var y = -1; y <= 1; y = y + 1) {
            for (var x = -1; x <= 1; x = x + 1) {
                let weight = f32(2 - abs(x)) * f32(2 - abs(y));
                let offset = vec2<f32>(f32(x), f32(y)) * texel * 1.5;
                ao += textureSample(ao_tex, linear_sampler, uv + offset).r * weight;
                total += weight;
            }
        }
        color *= mix(1.0, ao / total, ao_strength);
    }

    let bloom_intensity = post.grading.y;
    if (bloom_intensity > 0.001) {
        var bloom = vec3<f32>(0.0);
        var total = 0.0;
        for (var y = -2; y <= 2; y = y + 1) {
            for (var x = -2; x <= 2; x = x + 1) {
                let weight = exp(-0.5 * f32(x * x + y * y) / 1.6);
                let offset = vec2<f32>(f32(x), f32(y)) * texel * 2.0;
                bloom += textureSample(bloom_tex, linear_sampler, uv + offset).rgb * weight;
                total += weight;
            }
        }
        color += bloom / max(total, 1e-4) * bloom_intensity;
    }

    color *= post.exposure_tonemap.x;
    let kind = post.exposure_tonemap.y;
    if (kind < 0.5) {
        color = aces(color);
    } else if (kind < 1.5) {
        color = agx(color);
    } else {
        color = clamp(color, vec3<f32>(0.0), vec3<f32>(1.0));
    }

    let gamma = post.grading.x;
    if (abs(gamma - 1.0) > 1e-4) {
        color = pow(max(color, vec3<f32>(0.0)), vec3<f32>(gamma));
    }
    let contrast = max(post.exposure_tonemap.w, 1e-4);
    if (abs(contrast - 1.0) > 1e-4) {
        color = clamp((color - vec3<f32>(0.5)) * contrast + vec3<f32>(0.5), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    let saturation = max(post.exposure_tonemap.z, 0.0);
    let luminance = dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
    color = mix(vec3<f32>(luminance), color, saturation);
    color *= post.tint.rgb;
    return vec4<f32>(clamp(color, vec3<f32>(0.0), vec3<f32>(1.0)), coverage);
}
