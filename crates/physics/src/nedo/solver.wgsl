// Astrae FP32 NeDO inference. One workgroup per graph vertex, one lane per
// hidden channel. Separate dispatches synchronize adjacent vertices.
struct Row { start: u32, neighbors_end: u32, end: u32, pin: u32 }
struct Spring { other: u32, rest: f32, stiffness: f32 }
struct Node {
    previous: vec4f,
    velocity: vec4f,
    predicted: vec4f,
    gradient: vec4f,
    last_gradient: vec4f,
    update: vec4f,
    direction: vec4f,
}
struct Features { hidden: array<f32,96>, message: array<f32,96> }
struct Capsule { a: vec4f, b: vec4f }
struct Frame {
    acceleration_dt: vec4f,
    count: u32, free: u32, capsule_count: u32, iterations: u32,
    floor_y: f32, margin: f32, friction: f32, max_scale: f32,
    capsules: array<Capsule, 16>,
}
struct Statistics { scale: vec3f, rms: f32 }

@group(0) @binding(0) var<storage, read> weights: array<f32>;
@group(0) @binding(1) var<storage, read> rows: array<Row>;
@group(0) @binding(2) var<storage, read> springs: array<Spring>;
@group(0) @binding(3) var<storage, read> anchors: array<vec4f>;
@group(0) @binding(4) var<storage, read_write> nodes: array<Node>;
@group(0) @binding(5) var<storage, read_write> features: array<Features>;
@group(0) @binding(6) var<storage, read_write> stats: Statistics;
@group(0) @binding(7) var<storage, read_write> points: array<vec4f>;
@group(0) @binding(8) var<uniform> frame: Frame;

const FREE = 0xffffffffu;

fn project(p: vec3f) -> vec3f {
    var x = p;
    for (var j = 0u; j < frame.capsule_count; j++) {
        let c = frame.capsules[j];
        let axis = c.b.xyz - c.a.xyz;
        let u = clamp(dot(x - c.a.xyz, axis) / max(dot(axis,axis), 1e-20), 0.0, 1.0);
        let center = c.a.xyz + u * axis;
        let d = x - center;
        let l = length(d);
        let radius = c.a.w + frame.margin;
        if (l < radius) {
            var n = vec3f(0,1,0);
            if (l > 1e-9) { n = d / l; }
            else if (dot(axis,axis) > 1e-12) {
                let t = select(vec3f(0,1,0),vec3f(1,0,0),abs(axis.y) > length(axis)*0.9);
                n = normalize(cross(axis,t));
            }
            x = center + radius * n;
        }
    }
    x.y = max(x.y, frame.floor_y + frame.margin);
    return x;
}

@compute @workgroup_size(64)
fn predict(@builtin(global_invocation_id) gid: vec3u) {
    let i = gid.x;
    if (i >= frame.count) { return; }
    if (i == 0u) { stats.scale = vec3f(0.0001); }
    let x = points[i];
    let dt = frame.acceleration_dt.w;
    var p = x.xyz + dt * (exp(-1.5*dt)*nodes[i].velocity.xyz + dt*frame.acceleration_dt.xyz);
    if (rows[i].pin != FREE) { p = anchors[rows[i].pin].xyz; }
    nodes[i].previous = x;
    nodes[i].predicted = vec4f(p,x.w);
    nodes[i].last_gradient = vec4f(0);
    nodes[i].update = vec4f(0);
    if (rows[i].pin == FREE) { p = project(p); }
    points[i] = vec4f(p,x.w);
}

// The gradient of the incremental potential: inertia + edge/stretch and
// opposite-vertex bending springs. The graph itself uses structural edges only.
@compute @workgroup_size(64)
fn gradient(@builtin(global_invocation_id) gid: vec3u) {
    let i = gid.x;
    if (i >= frame.count) { return; }
    let row = rows[i];
    let x = points[i];
    let dt = frame.acceleration_dt.w;
    var g = vec3f(0);
    if (row.pin == FREE) {
        g = (x.xyz - nodes[i].predicted.xyz) * (x.w / (dt * dt));
        for (var j = row.start; j < row.end; j++) {
            let edge = springs[j];
            let d = x.xyz - points[edge.other].xyz;
            let distance = length(d);
            let extension = distance - edge.rest;
            // A GPU length and the CPU rest length can differ by a few FP32
            // rounding units. RMS normalization would amplify that noise to
            // a full network input even when the whole sheet is at rest.
            if (abs(extension) > 4.7683716e-7 * edge.rest) {
                g += edge.stiffness * (extension / max(distance,1e-9)) * d;
            }
        }
    }
    nodes[i].gradient = vec4f(g,0);
}

var<workgroup> scratch: array<f32,384>;
var<workgroup> sums: array<f32,64>;

@compute @workgroup_size(64)
fn rms(@builtin(local_invocation_index) lane: u32) {
    var value = 0.0;
    for (var i = lane; i < frame.count; i += 64u) {
        let g = nodes[i].gradient.xyz;
        value += dot(g,g);
    }
    sums[lane] = value;
    for (var k = 32u; k > 0u; k >>= 1u) {
        workgroupBarrier();
        if (lane < k) { sums[lane] += sums[lane+k]; }
    }
    if (lane == 0u) { stats.rms = sqrt(sums[0] / f32(3u * frame.free)); }
}

// Offsets are FP32 indices into the transposed tensors produced by pack.py.
fn linear(base: u32, inputs: u32, outputs: u32, channel: u32) -> f32 {
    var value = weights[base + inputs*outputs + channel];
    for (var j = 0u; j < inputs; j++) {
        value += scratch[j] * weights[base + j*outputs + channel];
    }
    return value;
}
// A single writer per vector: component stores can become read-modify-write
// operations when translated to Metal.
fn head(base: u32) -> vec3f {
    return vec3f(linear(base,96u,3u,0u),linear(base,96u,3u,1u),linear(base,96u,3u,2u));
}
fn silu(x: f32) -> f32 { return x / (1.0 + exp(-x)); }
fn gelu(x: f32) -> f32 {
    // erf approximation on |x| / sqrt(2).
    let z = abs(x) * 0.70710678;
    let t = 1.0 / (1.0 + 0.3275911*z);
    let poly = ((((1.061405429*t-1.453152027)*t+1.421413741)*t-0.284496736)*t+0.254829592)*t;
    return 0.5*x*(1.0 + sign(x)*(1.0-poly*exp(-z*z)));
}

fn share(lane: u32, x: f32) {
    workgroupBarrier();
    scratch[lane] = x;
    workgroupBarrier();
}

fn norm(lane: u32, x: f32, base: u32) -> f32 {
    share(lane,x);
    var mean = 0.0;
    for (var j=0u; j<96u; j++) { mean += scratch[j]; }
    mean /= 96.0;
    var variance = 0.0;
    for (var j=0u; j<96u; j++) {
        let d = scratch[j]-mean;
        variance += d*d;
    }
    return weights[base+lane] * (x-mean) * inverseSqrt(variance/96.0 + 1e-5)
          + weights[base+96u+lane];
}

@compute @workgroup_size(96)
fn encode(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_index) lane: u32) {
    let i = group.x;
    if (lane < 9u) {
        var v = 0.0;
        let c = lane % 3u;
        if (rows[i].pin == FREE) {
            if (lane < 3u) { v = nodes[i].gradient[c] / max(stats.rms,1e-20); }
            else if (lane < 6u) { v = nodes[i].last_gradient[c] / max(stats.rms,1e-20); }
            else { v = nodes[i].update[c] / stats.scale[c]; }
        }
        scratch[lane] = 10.0 * tanh(v*0.1);
    }
    workgroupBarrier();
    share(lane, silu(linear(0u,9u,96u,lane)));
    let h = linear(960u,96u,96u,lane);
    features[i].hidden[lane] = h;
    features[i].message[lane] = norm(lane,h,10272u);
}

@compute @workgroup_size(96)
fn graph(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_index) lane: u32) {
    let i = group.x;
    let row = rows[i];
    var mean = features[i].message[lane];
    for (var j=row.start; j<row.neighbors_end; j++) {
        mean += features[springs[j].other].message[lane];
    }
    share(lane,mean / f32(row.neighbors_end-row.start+1u));
    let h = features[i].hidden[lane] + linear(10464u,96u,96u,lane);
    share(lane,norm(lane,h,19776u));
    var hidden: vec4f;
    for (var j=0u; j<4u; j++) {
        hidden[j] = gelu(linear(19968u,96u,384u,lane+j*96u));
    }
    workgroupBarrier();
    for (var j=0u; j<4u; j++) { scratch[lane+j*96u] = hidden[j]; }
    workgroupBarrier();
    let result = norm(lane,h + linear(57216u,384u,96u,lane),94176u);
    features[i].hidden[lane] = result;
    share(lane,result);
    share(lane,silu(linear(94368u,96u,96u,lane)));
    if (lane == 0u) { nodes[i].direction = vec4f(tanh(head(103680u)),0.0); }
}

@compute @workgroup_size(96)
fn controller(@builtin(local_invocation_index) lane: u32) {
    var sum = 0.0;
    for (var i=0u; i<frame.count; i++) { sum += features[i].hidden[lane]; }
    share(lane,sum / f32(frame.count));
    share(lane,silu(linear(103971u,96u,96u,lane)));
    if (lane == 0u) {
        let log_delta = 2.0*tanh(0.5*head(113283u))-vec3f(1.0);
        stats.scale = clamp(stats.scale*exp(log_delta),vec3f(exp(-20.0)),vec3f(frame.max_scale));
    }
}

@compute @workgroup_size(64)
fn apply_update(@builtin(global_invocation_id) gid: vec3u) {
    let i = gid.x;
    if (i >= frame.count || rows[i].pin != FREE || stats.rms < 1e-9) { return; }
    let x = points[i];
    let next = project(x.xyz + stats.scale*nodes[i].direction.xyz);
    nodes[i].last_gradient = nodes[i].gradient;
    nodes[i].update = vec4f(next-x.xyz,0);
    points[i] = vec4f(next,x.w);
}

@compute @workgroup_size(64)
fn finish(@builtin(global_invocation_id) gid: vec3u) {
    let i = gid.x;
    if (i >= frame.count) { return; }
    let x = points[i].xyz;
    var v = (x-nodes[i].previous.xyz)/frame.acceleration_dt.w;
    if (rows[i].pin == FREE && x.y <= frame.floor_y + frame.margin + 1e-6) {
        v *= vec3f(1.0,0.0,1.0) * max(0.0,1.0-frame.friction);
    }
    nodes[i].velocity = vec4f(v,0.0);
}
