// Adapted from Bevy Editor narrative_picker.wesl.
fn rounded(p: vec2<f32>, half_size: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - half_size + vec2<f32>(r);
    return length(max(q,vec2<f32>(0.0))) + min(max(q.x,q.y),0.0) - r;
}
@fragment
fn fragment(in: Fullscreen) -> @location(0) vec4<f32> {
    let size = max(material.metrics.xy,vec2<f32>(1.0));
    let p = (local_uv(in.uv) - 0.5) * size;
    let radius = select(7.0,12.0,material.motion.z < 0.5);
    let d = rounded(p,max(size*0.5-vec2<f32>(0.8),vec2<f32>(1.0)),min(radius,min(size.x,size.y)*0.4));
    let inside = 1.0-smoothstep(-0.7,0.7,d);
    let rim = exp(-abs(d+0.7)*1.35);
    let phase = clamp(material.motion.x,0.0,1.0);
    if material.motion.z > 1.5 {
        let pulse = square(sin(phase*3.14159265));
        let sweep = exp(-square((local_uv(in.uv).x-phase)/0.24));
        return output_color(vec4<f32>(material.tint.rgb,(rim*0.65+sweep*inside*0.045)*pulse));
    }
    if material.motion.z < 0.5 {
        let haze = exp(-length((local_uv(in.uv)-vec2<f32>(0.12,0.02))*vec2<f32>(2.5,4.2)));
        let blue = exp(-length((local_uv(in.uv)-vec2<f32>(0.95,0.95))*vec2<f32>(3.5,3.0)));
        let color = mix(material.tint.rgb,vec3<f32>(0.18,0.36,0.63),blue);
        let sweep = exp(-square((local_uv(in.uv).x+local_uv(in.uv).y*0.3-phase*1.6+0.3)/0.2))*(1.0-phase);
        let pixel = floor(local_uv(in.uv)*size);
        let noise = (fract(sin(dot(pixel,vec2<f32>(12.9898,78.233)))*43758.5453)-0.5)*0.0015;
        let veil = max(haze*0.006+blue*0.006+noise,0.0);
        return output_color(vec4<f32>(color,(inside*veil+rim*(0.06+sweep*0.18))*material.metrics.z));
    }
    let selected = material.motion.y;
    let hover = material.metrics.w;
    let sweep = exp(-square((local_uv(in.uv).x-phase*1.4+0.2)/0.14))*sin(phase*3.14159265)*hover;
    return output_color(vec4<f32>(material.tint.rgb,(inside*(selected*0.018+hover*0.030+sweep*0.020)+rim*(selected*0.36+hover*0.22))*material.metrics.z));
}
