// A voice print splits into two travelling wavefronts. The space between
// them is the same scissor window used for the live node or its last paint.
fn filament(d: f32, w: f32) -> f32 {
    return exp(-square(d / w)) + 0.30 * exp(-abs(d) / (4.0 * w));
}

fn pulse(q: vec2<f32>) -> f32 {
    let r = length(q);
    return 1.6 * exp(-square(r / 2.3)) + 0.48 * exp(-r / 7.4)
         + 0.74 * exp(-abs(q.y) / 0.95 - abs(q.x) / 14.0)
         + 0.44 * exp(-abs(q.x) / 0.85 - abs(q.y) / 7.0);
}

@fragment
fn fragment(in: Fullscreen) -> @location(0) vec4<f32> {
    let t = material.metrics.z;
    let close = material.metrics.w > 0.5;
    let z = material.tint.w;
    let size = material.metrics.xy / z;
    let p = (local_uv(in.uv) - 0.5) * material.target_info.yz / z;
    let extent = 0.5 * size;
    let band = clamp(material.motion.xy / z - extent.y, vec2<f32>(-extent.y), vec2<f32>(extent.y));
    let y = p.y - clamp(p.y, band.x, band.y);
    let upper = p.y < (band.x + band.y) * 0.5;
    let front = select(band.y, band.x, upper);
    let dy = p.y - front;
    let x = p.x / extent.x;
    let ax = abs(x);
    let clock = select(t, 1.0 - t, close);
    let lead = select(material.tint.rgb * vec3<f32>(1.0, 0.77, 0.54), vec3<f32>(1.0, 0.19, 0.095), close);
    let echo = select(vec3<f32>(0.08, 0.66, 1.0), vec3<f32>(0.61, 0.20, 1.0), close);
    let core = select(vec3<f32>(1.0, 0.93, 0.69), vec3<f32>(1.0, 0.66, 0.56), close);
    let main = mix(lead, echo, select(0.04, 0.40, !upper) * smoothstep(0.24, 0.45, t));
    let reach = smoothstep(0.0, 0.246, t);
    let end = abs(p.x) - reach * extent.x;
    let width = clamp(0.92 / z, 0.85, 2.6);
    let reveal = 1.0 - smoothstep(-1.0, 4.0, end);
    let envelope = smoothstep(0.0, 0.067, t) * (1.0 - smoothstep(0.79, 1.0, t));
    let voice = smoothstep(0.02, 0.205, t) * (1.0 - smoothstep(0.31, 0.76, t));

    let edge = rounded_rect_distance(p, size, 12.0);
    let rail = exp(-abs(edge) / 2.3) * exp(-abs(dy) / 76.0);
    var light = main * rail * 0.58 * (1.0 - smoothstep(0.0, 2.0, abs(y))) * smoothstep(0.24, 0.31, t);

    if abs(dy) < 78.0 && end < 28.0 {
        // Two harmonics run through a moving envelope, leaving a quieter
        // afterimage. The taper pins both ends precisely to the side rails.
        let packet = 0.48 * sin(clock * 9.0 - 1.4);
        let swell = exp(-square((x - packet) * 2.85));
        let taper = (1.0 - smoothstep(0.54, 1.0, ax)) * smoothstep(0.0, 32.0, -end);
        let amplitude = voice * taper * (9.0 + 19.0 * swell);
        let phase = 10.3 * x - 16.0 * clock;
        let wave = amplitude * (sin(phase) + 0.26 * sin(2.0 * phase + 0.8));
        let delay = amplitude * 0.73 * sin(phase - 1.04);
        // Measure against both crests as they separate. Clipping each wave at
        // the midpoint would cut the taller peaks in half for several frames.
        let delta = vec2<f32>(p.y) - band;
        let primary = min(abs(delta.x - wave), abs(delta.y - wave));
        let secondary = min(abs(delta.x - delay), abs(delta.y - delay));
        let strand = filament(primary, width * 1.16);
        let back = filament(secondary, width * 0.79);
        let bridge = exp(-square(min(primary, secondary) / (3.0 + abs(wave - delay) * 0.45)));
        let scan = exp(-abs(dy) / 12.0) * (1.0 - smoothstep(-20.0, 16.0, end));
        light += (main + core * 0.41) * strand * reveal + main * 0.20 * scan
               + echo * (back * 0.74 + bridge * 0.16) * voice * taper;

        // Slim equalizer bars in the wake of the signal.
        let pitch = 5.0;
        let bin = round(p.x / pitch);
        let beat = 0.5 + 0.5 * sin(1.72 * bin + 22.0 * clock + sin(bin * 0.44));
        let height = amplitude * (0.3 + 1.28 * beat);
        let bar = exp(-square((p.x - bin * pitch) / width))
                * (1.0 - smoothstep(height, height + 1.5, abs(dy)));
        light += mix(main, echo, beat) * bar * voice * reveal * 0.48;

        // The two emitters follow the front up the sides and fade at the corners.
        let corner = 12.0 * smoothstep(extent.y - 15.0, extent.y + 5.0, abs(front));
        light += core * pulse(vec2<f32>(end + corner, dy));
        let crest = vec2<f32>((x - packet) * extent.x, primary);
        light += core * pulse(crest) * voice * taper;
    }
    light *= envelope * (1.0 - smoothstep(12.0, 28.0, end))
                      * (1.0 - smoothstep(12.0, 28.0, abs(p.y) - extent.y));
    let peak = min(1.0, max(light.x, max(light.y, light.z)));
    let alpha = max(peak, sqrt(peak) * 0.28);
    return output_color(vec4<f32>(light / max(alpha, 0.001), alpha));
}
