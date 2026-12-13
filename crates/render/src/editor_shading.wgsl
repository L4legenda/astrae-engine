
// Astrae bindings for the Bevy scene editor's wireframe, solid, and material views.
@fragment
fn fs_wire(_input: VertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(1.0, 0.63, 0.16, 1.0);
}

@fragment
fn fs_solid(input: VertexOutput) -> @location(0) vec4<f32> {
    let light = dot(normalize(input.normal), normalize(vec3<f32>(0.36, 0.76, 0.54)));
    return vec4<f32>(vec3<f32>(0.345, 0.36, 0.4) * (0.34 + 0.66 * max(light, 0.0)), 1.0);
}

@fragment
fn fs_material(_input: VertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(base_color.rgb, 1.0);
}
