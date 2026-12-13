struct Camera {
    view_projection: mat4x4<f32>,
    light_direction: vec4<f32>,
    light_color: vec4<f32>,
}

@group(0) @binding(0) var<uniform> camera: Camera;
@group(1) @binding(0) var<uniform> base_color: vec4<f32>;

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) normal: vec3<f32>,
}

@vertex
fn vs_main(
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) column_x: vec4<f32>,
    @location(3) column_y: vec4<f32>,
    @location(4) column_z: vec4<f32>,
    @location(5) column_w: vec4<f32>,
) -> VertexOutput {
    let model = mat4x4<f32>(column_x, column_y, column_z, column_w);
    var output: VertexOutput;
    output.clip_position = camera.view_projection * (model * vec4<f32>(position, 1.0));
    // Scene transforms use a positive uniform scale, removed by fragment normalization.
    output.normal = (model * vec4<f32>(normal, 0.0)).xyz;
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let diffuse = max(dot(normalize(input.normal), -camera.light_direction.xyz), 0.0);
    let lighting = vec3<f32>(0.19) + camera.light_color.xyz * (0.81 * diffuse);
    return vec4<f32>(base_color.rgb * lighting, 1.0);
}
