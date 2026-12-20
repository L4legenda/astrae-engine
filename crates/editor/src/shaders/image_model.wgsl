// Orthographic, transparent reference preview. The convention, neutral light
// and display-space gamma follow model_preview::transparent (the saved raster).
struct Draw {
    model: mat4x4<f32>,
    normal: mat4x4<f32>,
    albedo: vec4<f32>,
    emission_unlit: vec4<f32>,
    projection: vec4<f32>,
    options: vec4<f32>,
}
@group(0) @binding(0) var<uniform> draw: Draw;
@group(0) @binding(1) var<storage,read> joints: array<mat4x4<f32>>;
@group(0) @binding(2) var base: texture_2d<f32>;
@group(0) @binding(3) var filtering: sampler;

struct Output {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) shade: f32,
    @location(2) tint: vec3<f32>,
}

@vertex
fn vertex(@location(0) position: vec3<f32>, @location(1) normal: vec3<f32>,
          @location(2) uv:vec2<f32>, @location(3) indices: vec4<u32>,
          @location(4) weights:vec4<f32>, @location(5) tint:vec4<f32>)->Output {
    var world = draw.model * vec4<f32>(position,1.);
    var n = (draw.normal * vec4<f32>(normal,0.)).xyz;
    if draw.projection.w>0. {
        var skin=mat4x4<f32>();
        var sum=0.;
        for(var i=0u; i<4u; i++){
            if indices[i]<u32(draw.projection.w) && weights[i]>0. {
                skin+=joints[indices[i]]*weights[i];
                sum+=weights[i];
            }
        }
        if sum>0. {
            world=skin*vec4<f32>(position,1.);
            n=(skin*vec4<f32>(normal,0.)).xyz;
        }
    }
    let key=normalize(vec3<f32>(-0.45,0.74,0.59));
    let shade=0.32+0.68*max(0.,dot(n*inverseSqrt(max(1e-20,dot(n,n))),key));
    let p=world.xyz*draw.projection.xyz+vec3<f32>(-1.,1.,0.5);
    return Output(vec4<f32>(p,1.),uv,shade,tint.rgb);
}

@fragment
fn fragment(in:Output)->@location(0) vec4<f32>{
    let sample_color=textureSample(base,filtering,in.uv);
    let coverage=draw.albedo.a*sample_color.a;
    if coverage<0.08 {discard;}
    var tex=sample_color.rgb;
    if draw.options.x>0.5 {
        tex=select(tex/12.92,pow((tex+0.055)/1.055,vec3<f32>(2.4)),tex>vec3<f32>(0.04045));
    }
    let light=select(in.shade,1.0,draw.emission_unlit.a>0.5);
    let linear=draw.albedo.rgb*tex*in.tint*light+draw.emission_unlit.rgb*0.35;
    let srgb=pow(clamp(linear,vec3<f32>(0.),vec3<f32>(1.)),vec3<f32>(1./2.2));
    return vec4<f32>(srgb,select(1.,coverage,draw.options.y>0.5));
}
