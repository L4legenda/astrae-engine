// Bevy UI materials run in linear light. egui also supports plain UNORM
// surfaces, where the shader has to perform the final sRGB transfer itself.
struct UiMaterial {
    crop: vec4<f32>,
    target_info: vec4<f32>,
    metrics: vec4<f32>,
    tint: vec4<f32>,
    motion: vec4<f32>,
    ends: vec4<f32>,
    controls: vec4<f32>,
}

@group(0) @binding(0) var<uniform> material: UiMaterial;

fn local_uv(uv: vec2<f32>) -> vec2<f32> {
    return material.crop.xy + uv * material.crop.zw;
}

fn output_color(rgba: vec4<f32>) -> vec4<f32> {
    if material.target_info.x > 0.5 {
        return rgba;
    }
    let rgb = max(rgba.rgb, vec3<f32>(0.0));
    let high = 1.055 * pow(rgb, vec3<f32>(1.0 / 2.4)) - 0.055;
    return vec4<f32>(select(rgb * 12.92, high, rgb > vec3<f32>(0.0031308)), rgba.a);
}

// WGSL pow is undefined for a negative base, even for integral exponents.
fn square(v: f32) -> f32 {
    return v * v;
}

// UI shaders use physical pixels for edge antialiasing.
struct UiQuad {
    uv: vec2<f32>,
    size: vec2<f32>,
    radius: f32,
}
fn quad(uv: vec2<f32>) -> UiQuad {
    let density = material.target_info.w;
    return UiQuad(local_uv(uv), material.target_info.yz * density, material.controls.x * density);
}
fn inset_box(p: vec2<f32>, size: vec2<f32>, radius: f32, inset: f32) -> f32 {
    return rounded_rect_distance(p, size, radius) + inset;
}
