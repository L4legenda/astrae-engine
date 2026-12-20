// Adapted from bevy-editor image_color_drop_fx.wesl for Astrae UI.
// Kind, seconds, reveal/hold progress, destination validity.
// Linear colour and DPI.

fn ring(distance: f32, radius: f32, width: f32) -> f32 {
    return 1.0-smoothstep(width, width+0.85, abs(distance-radius));
}

fn shade(in: UiQuad) -> vec4<f32> {
    let density = max(material.tint.w, 0.5);
    let p = (in.uv-vec2<f32>(0.5))*in.size/density;
    // Keep the overlay quad stable. Only the lifted colour stretches along
    // its motion, so the target ring remains centred on the exact pixel.
    var r = length(p);
    if material.metrics.x == 1.0 {
        let m = material.motion;
        let local = vec2<f32>(dot(p, m.xy), dot(p, vec2<f32>(-m.y, m.x)));
        r = length(local * m.zw);
    }
    let color = material.tint.rgb;
    let accent = mix(vec3<f32>(0.48,0.28,0.10), vec3<f32>(0.80,0.59,0.30), material.metrics.w);
    if material.metrics.x < 0.5 {
        // The clockwise ring makes the long-press threshold discoverable.
        let angle = fract((atan2(p.y,p.x)+1.5707963)/6.2831853+1.0);
        let track = ring(r,19.5,0.65)*0.18;
        let progress = ring(r,19.5,1.25)*(1.0-smoothstep(material.metrics.z-0.018,material.metrics.z+0.012,angle));
        let glow = exp(-square((r-19.5)/4.0))*material.metrics.z*0.12;
        return vec4<f32>(mix(accent,vec3<f32>(1.0),progress*0.25),track+progress*0.9+glow);
    }
    if material.metrics.x > 2.5 {
        // Two spreading waves and eight tiny moving glints dissipate in half a second.
        let t = clamp(material.metrics.y/0.52,0.0,1.0);
        let radius = 5.0+70.0*(1.0-pow(1.0-t,2.0));
        let wave = ring(r,radius,1.1)*pow(1.0-t,1.7);
        let echo = ring(r,radius*0.65,0.6)*pow(1.0-t,2.4)*0.42;
        let angle = atan2(p.y,p.x);
        let sparks = pow(max(0.0,cos(angle*8.0+0.3)),28.0)
            *exp(-square((r-radius*0.83)/2.2))*pow(1.0-t,2.0)*0.7;
        let flash = exp(-r*r/100.0)*pow(1.0-t,5.0)*0.3;
        let alpha = clamp(wave+echo+sparks+flash,0.0,1.0);
        // A bright outer rim stays visible even when carrying pure black.
        return vec4<f32>(mix(color,vec3<f32>(0.92,0.84,0.69),0.65),alpha);
    }
    if material.metrics.x > 1.5 {
        let outline = ring(r,5.0,0.7);
        let shadow = ring(r,6.2,0.6)*0.75;
        let dot = 1.0-smoothstep(0.8,1.6,r);
        let alpha = clamp(outline+shadow+dot*0.8,0.0,1.0);
        return vec4<f32>(mix(vec3<f32>(0.015),vec3<f32>(0.95),
            (outline+dot)/max(alpha,0.001)),alpha);
    }
    // A solid colour swatch with a light rim, dark outline and soft halo.
    let body = 1.0-smoothstep(16.0,16.9,r);
    let rim = ring(r,16.1,0.65);
    let outer = ring(r,17.5,0.8);
    let halo = exp(-square((r-17.5)/6.5))*0.12;
    let weights = body+rim*0.72+outer*0.85+halo;
    let rgb = (color*body+vec3<f32>(0.95)*rim*0.72
        +vec3<f32>(0.008)*outer*0.85+mix(color,accent,0.45)*halo)/max(weights,0.001);
    return vec4<f32>(rgb,clamp(weights,0.0,1.0)*material.metrics.z);
}

@fragment
fn fragment(in: Fullscreen) -> @location(0) vec4<f32> {
    return output_color(shade(quad(in.uv)));
}
