// Adapted from Bevy Editor narrative_picker.wesl.
fn rounded(p: vec2<f32>, half_size: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - half_size + vec2<f32>(r);
    return length(max(q,vec2<f32>(0.0))) + min(max(q.x,q.y),0.0) - r;
}

// Mirror the five rays onto one edge, keeping its direction for the gold facets.
fn selection_star(p: vec2<f32>, aa: f32, phase: f32, hover: f32, background: f32) -> vec4<f32> {
    let q = vec2<f32>(abs(p.x), p.y);
    let top = vec2<f32>(0.0, -1.0);
    let right = vec2<f32>(0.951057, -0.309017);
    let bottom = vec2<f32>(0.587785, 0.809017);
    let upper = select(top, right, dot(q, right) > dot(q, top));
    let axis = select(upper, bottom, dot(q, bottom) > dot(q, upper));
    let tangent = vec2<f32>(-axis.y, axis.x);
    let side = dot(q, tangent);
    let local = vec2<f32>(abs(side), dot(q, axis) - 10.5);
    let edge = vec2<f32>(3.06, -6.29);
    let along = clamp(dot(local, edge) / dot(edge, edge), 0.0, 1.0);
    let normal = normalize(vec2<f32>(-edge.y, edge.x));
    let dist = length(local - edge * along) * sign(dot(local, normal)) - 0.65;
    let mask = 1.0 - smoothstep(-aa, aa, dist);

    let face = axis * normal.y + tangent * normal.x * sign(side);
    let light = dot(face, vec2<f32>(-0.48 * sign(p.x), -0.88));
    let lit = clamp(0.52 + light * 0.30 - p.y * 0.027 - p.x * 0.012, 0.0, 1.0);
    let gold = mix(vec3<f32>(0.60, 0.23, 0.035), material.tint.rgb, smoothstep(0.0, 0.62, lit));
    let glint = exp(-square((p.x + p.y * 0.4 + 16.0 - 32.0 * phase) / 2.6)) * hover;
    let shine = 0.78 * smoothstep(0.52, 1.0, lit) + 0.23 * exp(-abs(dist) * 1.7) + glint;
    let color = mix(gold, vec3<f32>(1.0, 0.95, 0.73), min(shine, 1.0));

    let halo = (0.13 + 0.06 * hover) * exp(-max(dist, 0.0) * 0.46);
    let alpha = mix(background + halo, 1.0, mask);
    return vec4<f32>(mix(material.tint.rgb, color, mask / max(alpha, 0.001)), alpha * material.metrics.z);
}

@fragment
fn fragment(in: Fullscreen) -> @location(0) vec4<f32> {
    let size = max(material.metrics.xy,vec2<f32>(1.0));
    let p = (story_uv(in.uv) - 0.5) * size;
    let phase = clamp(material.motion.x,0.0,1.0);
    let hover = material.metrics.w;
    let aa = 0.62 * fwidth(p.x);
    let centered = p - vec2<f32>(0.0, 0.85);
    // The main portrait uses the same facets and glint without the picker's row tint.
    if material.motion.z > 2.5 {
        return output_color(selection_star(centered, aa, phase, hover, 0.0));
    }
    let radius = select(7.0,12.0,material.motion.z < 0.5);
    let d = rounded(p,max(size*0.5-vec2<f32>(0.8),vec2<f32>(1.0)),min(radius,min(size.x,size.y)*0.4));
    let inside = 1.0-smoothstep(-0.7,0.7,d);
    let rim = exp(-abs(d+0.7)*1.35);
    if material.motion.z > 1.5 {
        let pulse = square(sin(phase*3.14159265));
        let sweep = exp(-square((story_uv(in.uv).x-phase)/0.24));
        return output_color(vec4<f32>(material.tint.rgb,(rim*0.65+sweep*inside*0.045)*pulse));
    }
    if material.motion.z < 0.5 {
        let haze = exp(-length((story_uv(in.uv)-vec2<f32>(0.12,0.02))*vec2<f32>(2.5,4.2)));
        let blue = exp(-length((story_uv(in.uv)-vec2<f32>(0.95,0.95))*vec2<f32>(3.5,3.0)));
        let color = mix(material.tint.rgb,vec3<f32>(0.18,0.36,0.63),blue);
        let sweep = exp(-square((story_uv(in.uv).x+story_uv(in.uv).y*0.3-phase*1.6+0.3)/0.2))*(1.0-phase);
        let pixel = floor(story_uv(in.uv)*size);
        let noise = (fract(sin(dot(pixel,vec2<f32>(12.9898,78.233)))*43758.5453)-0.5)*0.0015;
        let veil = max(haze*0.006+blue*0.006+noise,0.0);
        return output_color(vec4<f32>(color,(inside*veil+rim*(0.06+sweep*0.18))*material.metrics.z));
    }
    let selected = material.motion.y;
    let sweep = exp(-square((story_uv(in.uv).x-phase*1.4+0.2)/0.14))*sin(phase*3.14159265)*hover;
    let row = inside*(selected*0.018+hover*0.030+sweep*0.020)+rim*(selected*0.36+hover*0.22);
    let star = centered - vec2<f32>(size.x * 0.5 - material.motion.w, 0.0);
    if selected > 0.5 && dot(star, star) < 441.0 {
        return output_color(selection_star(star, aa, phase, hover, row));
    }
    return output_color(vec4<f32>(material.tint.rgb, row * material.metrics.z));
}
