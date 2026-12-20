struct Lens {
    card: vec4<f32>,  // center in the captured region, size in pixels
    state: vec4<f32>, // phase, pixels per point, region size
}

@group(0) @binding(0) var<uniform> lens: Lens;
@group(0) @binding(1) var scene: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;

@fragment
fn fragment(in: Fullscreen) -> @location(0) vec4<f32> {
    let t = lens.state.x;
    let scale = lens.state.y;
    let dims = lens.state.zw;
    let px = in.uv * dims;
    let unit = min(lens.card.z, lens.card.w);
    // Track the eclipse as its center descends to the middle of the card.
    let lift = 13.0 * scale * (1.0 - smoothstep(0.29, 0.94, t));
    let p = (px - lens.card.xy + vec2<f32>(0.0, lift)) / unit;
    let r = length(p);
    let dir = p / max(0.001, r);

    // Differential rotation stretches the two ends of the portrait into
    // opposing spiral arms. Release the core before the wave reaches the rim.
    let turn = smoothstep(0.22, 0.50, t) * (1.0 - smoothstep(0.53, 0.86, t));
    let reach = 1.0 - smoothstep(0.32, 0.56, r);
    let a = 2.65 * turn * exp(-6.4 * r * r) * reach;
    let v = cos(a) * p + sin(a) * vec2<f32>(-p.y, p.x);
    let stretch = turn * reach * (1.0 - smoothstep(0.55, 0.71, t));
    let twist = v * vec2<f32>(1.0 - 0.31 * stretch, 1.0 + 0.48 * stretch) - p;

    // An outgoing gravitational ripple refracts the actual surrounding UI.
    let front = 0.12 + 0.77 * smoothstep(0.37, 1.0, t);
    let d = (r - front) / 0.105;
    let pulse = smoothstep(0.20, 0.44, t) * (1.0 - smoothstep(0.76, 1.0, t));
    let wave = dir * (0.074 * d * exp(-d * d) * pulse);
    let offset = (twist + wave) * unit;
    // The scroll area can clip the card on any side. Fade back to the exact
    // source pixels before either the sample or the output hits that edge.
    let margin = min(px + min(offset, vec2<f32>(0.0)), dims - px - max(offset, vec2<f32>(0.0)));
    let fade = smoothstep(0.0, 14.0 * scale, min(margin.x, margin.y));
    return textureSampleLevel(scene, linear_sampler, (px + offset * fade) / dims, 0.0);
}
