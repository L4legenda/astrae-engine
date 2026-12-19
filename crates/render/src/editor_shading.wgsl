
// Astrae bindings for the Bevy scene editor's wireframe, solid, and material views.
@fragment
fn fs_wire(_input: VertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(0.64, 0.68, 0.74, 1.0);
}

// The workbench light follows the viewport in both perspective and orthographic views.
fn studio_light(normal: vec3<f32>, color: vec3<f32>) -> vec3<f32> {
    let rows = transpose(camera.view_projection);
    let right = normalize(rows[0].xyz);
    let up = normalize(rows[1].xyz);
    let n = normalize(normal) * mat3x3<f32>(right, up, cross(right, up));
    let key = normalize(vec3<f32>(-0.52, 0.72, 0.46));
    let diffuse = 0.22 + 0.64 * max(dot(n, key), 0.0)
        + 0.21 * max(dot(n, normalize(vec3<f32>(0.9, 0.25, 0.35))), 0.0);
    let half_vector = normalize(key + vec3<f32>(0.0, 0.0, 1.0));
    let sheen = 0.11 * pow(max(dot(n, half_vector), 0.0), 24.0);
    return color * diffuse + vec3<f32>(sheen);
}

@fragment
fn fs_solid(input: VertexOutput, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let normal = select(-input.normal, input.normal, front);
    return vec4<f32>(studio_light(normal, vec3<f32>(0.56, 0.57, 0.59)), 1.0);
}

@fragment
fn fs_material(input: VertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(studio_light(input.normal, base_color.rgb), 1.0);
}
