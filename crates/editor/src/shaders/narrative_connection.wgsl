// Adapted from Bevy Editor narrative_connection.wesl.
// progress, time, mode (rest / arrival / break / drag), hover intensity

fn curve(t: f32) -> vec2<f32> {
    let u = 1.0 - t;
    return material.ends.xy * u * u * u + material.controls.xy * (3.0 * u * u * t)
        + material.controls.zw * (3.0 * u * t * t) + material.ends.zw * t * t * t;
}

@fragment
fn fragment(in: Fullscreen) -> @location(0) vec4<f32> {
    let p = story_uv(in.uv) * material.metrics.xy;
    var previous = material.ends.xy;
    var distance_squared = 1e20;
    var closest_t = 0.0;
    // Distance to the whole curve is shaded once, avoiding overlap seams.
    for (var i = 1u; i <= 48u; i += 1u) {
        let next = curve(f32(i) / 48.0);
        let segment = next - previous;
        let along = clamp(dot(p - previous, segment) / max(dot(segment, segment), 0.00001), 0.0, 1.0);
        let delta = p - previous - segment * along;
        let candidate = dot(delta, delta);
        if candidate < distance_squared {
            distance_squared = candidate;
            closest_t = (f32(i)-1.0+along)/48.0;
        }
        previous = next;
    }
    let distance = sqrt(distance_squared);
    let aa = max(fwidth(distance), 0.35);
    let radius = material.metrics.z * 0.5;
    let coverage = 1.0 - smoothstep(radius - aa * 0.5, radius + aa * 0.5, distance);
    var reveal = 1.0;
    var pulse = 0.0;
    var glow = material.motion.w * 0.10;
    var ink = material.tint.rgb;
    if material.motion.z > 0.5 && material.motion.z < 1.5 {
        let tip = 1.0-pow(1.0-material.motion.x,3.0);
        reveal = 1.0-smoothstep(tip-0.018,tip+0.018,closest_t);
        pulse = exp(-square((closest_t-tip)/0.06))*(1.0-material.motion.x);
        glow = pulse*0.30;
    } else if material.motion.z > 1.5 && material.motion.z < 2.5 {
        let gap = material.motion.x*0.65;
        let edge = abs(closest_t-0.5);
        reveal = smoothstep(gap-0.02,gap+0.02,edge)*pow(1.0-material.motion.x,1.3);
        pulse = exp(-square((edge-gap)/0.045))*(1.0-material.motion.x);
        glow = pulse*0.20;
        ink = mix(ink,vec3<f32>(0.52,0.36,0.62),material.motion.x*0.32);
    } else if material.motion.z > 2.5 {
        let head = fract(material.motion.y*0.8);
        pulse = exp(-square((closest_t-head)/0.08))*0.30;
        glow = pulse*0.12;
    }
    let aura = exp(-distance*distance/22.0)*glow;
    let alpha = material.tint.a*(coverage*reveal+aura);
    return output_color(vec4<f32>(ink*(1.0+pulse*0.3),clamp(alpha,0.0,1.0)));
}
