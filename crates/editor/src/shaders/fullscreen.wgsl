struct Fullscreen {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> Fullscreen {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return Fullscreen(vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0), uv);
}

fn rounded_rect_distance(point: vec2<f32>, size: vec2<f32>, corner: f32) -> f32 {
    let radius = clamp(corner, 0.0, min(size.x, size.y) * 0.5);
    let box = abs(point) - (size * 0.5 - vec2<f32>(radius));
    return length(max(box, vec2<f32>(0.0))) + min(max(box.x, box.y), 0.0) - radius;
}


