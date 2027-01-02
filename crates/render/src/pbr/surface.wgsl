// Extra entry points for authored materials. Ordinary model draws still use
// vs_main and fs_opaque / fs_main with their own early-depth optimisations.
@group(0) @binding(13) var opaque_scene: texture_2d<f32>;
@group(1) @binding(8) var surface_maps: texture_2d_array<f32>;

struct SurfaceVertex {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec4<f32>,
    @location(3) color: vec4<f32>,
    @location(4) local: vec3<f32>,
    @location(5) local_normal: vec3<f32>,
    @location(6) light: vec3<f32>,
    @location(7) glow: vec4<f32>,
    @location(8) assembly: vec4<f32>,
    @location(9) @interpolate(flat) info: vec3<f32>,
};

fn surface_unit(v: vec3<f32>) -> vec3<f32> {
    return v * inverseSqrt(max(dot(v, v), 1e-16));
}

fn surface_linear(v: vec3<f32>) -> vec3<f32> {
    return select(pow(max((v + 0.055) / 1.055, vec3<f32>(0.0)), vec3<f32>(2.4)),
        v / 12.92, v <= vec3<f32>(0.04045));
}

struct Incident {
    direction: vec3<f32>,
    radiance: vec3<f32>,
    distance: f32,
};

fn surface_incident(light: Light, world: vec3<f32>, index: u32) -> Incident {
    let kind = light.direction_kind.w;
    var power = light.color_intensity.rgb * light.color_intensity.w;
    if (kind < 0.5) {
        return Incident(surface_unit(-light.direction_kind.xyz), power, 1e6);
    }
    var emitter = light.position_range.xyz;
    if (kind > 2.5) {
        let x = select(-0.57735, 0.57735, (index & 1u) != 0u);
        let y = select(-0.57735, 0.57735, (index & 2u) != 0u);
        emitter += x * light.half_width.xyz + y * light.half_height.xyz;
        power *= 0.25;
    }
    let delta = emitter - world;
    let d = max(length(delta), 1e-5);
    let l = delta / d;
    let ratio = min(1.0, d / max(light.position_range.w, 1e-5));
    let attenuation = 1.0 - ratio * ratio * ratio * ratio;
    power *= attenuation * attenuation / (d*d + 0.25);
    if (kind > 2.5) {
        power *= max(dot(-l, light.direction_kind.xyz), 0.0);
    } else if (kind > 1.5) {
        let cone = (dot(-l, light.direction_kind.xyz) - light.shadow.z) / max(light.shadow.y - light.shadow.z, 1e-5);
        power *= smoothstep(0.0, 1.0, cone);
    }
    return Incident(l, power, d);
}

fn surface_geometry(input: PbrVertex, instance: u32) -> SurfaceVertex {
    let s = material.surface;
    let model = pbr_vertex(input);
    var world = model.world_position;
    var n = surface_unit(model.normal);
    let center = input.model_w.xyz;
    let axes = transpose(camera.view_projection);
    let right = surface_unit(axes[0].xyz);
    let up = surface_unit(axes[1].xyz);
    let towards_eye = surface_unit(cross(right, up));
    var uv = input.uv;
    if (s.geometry.y > 0.5) {
        var x = right;
        var y = up;
        var z = towards_eye;
        if (s.geometry.y == 2.0) {
            y = vec3<f32>(0.0, 1.0, 0.0);
            x = surface_unit(cross(y, z));
            z = cross(x, y);
        }
        let facing = mat3x3<f32>(x,y,z);
        let scale = vec3<f32>(length(input.model_x.xyz),length(input.model_y.xyz),length(input.model_z.xyz));
        // A ribbon or tube already has its world-space path in the joint
        // palette. Replacing that path with one facing quad collapses the trail.
        let skinned_trail = s.geometry.y == 3. && s.options.w > 0. && (input.flags & 1u) != 0u;
        if (!skinned_trail) {
            world = center + facing * (input.position * select(vec3<f32>(1.0), scale, s.geometry.z > 0.5));
            n = surface_unit(facing * input.normal);
        }
        if (s.geometry.y == 3.0) {
            let count = s.sprite.x * s.sprite.y;
            let step = s.sprite.z + floor(max(camera.viewport.w,0.) * s.geometry_options.z);
            let index = select(min(step,count-1.),step % count,s.geometry_options.w > 0.);
            let frame = vec2<f32>(index % s.sprite.x, floor(index / s.sprite.x));
            uv = vec4<f32>((uv.xy + frame) / s.sprite.xy, uv.zw);
        }
    }
    world += n * s.geometry.x;
    let anchor = camera.view_projection * vec4<f32>(center, 1.0);
    if (s.geometry.w > 0.5) {
        world = center + (world - center) * abs(anchor.w) / max(length(axes[1].xyz), 1e-5);
    }
    var clip = camera.view_projection * vec4<f32>(world, 1.0);
    if (s.sprite.w > 0.0) {
        let factor = 1.0 / (tan(s.sprite.w * PI / 360.0) * max(length(axes[1].xyz), 1e-5));
        clip = vec4<f32>(anchor.xy + (clip.xy - anchor.xy) * factor, clip.zw);
    }
    clip.z *= s.geometry_options.y;
    var color = vec4<f32>(1.0);
    if (s.shading.w > 0.5) {
        color = input.color;
        if (s.shading.w > 1.5) { color = vec4<f32>(surface_linear(color.rgb),color.a); }
    }
    let focused = instance >= camera.focus.x && instance < camera.focus.y;
    let info = vec3<f32>(model.opacity, select(1.0, 0.0, focused), distance(camera.camera_position.xyz,center));
    return SurfaceVertex(clip,world,n,uv,color,input.position,input.normal,vec3<f32>(0.),model.glow,model.assembly,info);
}

fn point_quad(p: SurfaceVertex, corner: u32, viewport: vec2<f32>)->SurfaceVertex{
    var out=p;
    let diameter = material.surface.options.y;
    if (diameter > 0.) {
        let corners = array<vec2f,6>(vec2f(-1.,-1.),vec2f(1.,-1.),vec2f(1.,1.),vec2f(-1.,-1.),vec2f(1.,1.),vec2f(-1.,1.));
        let c = corners[corner % 6u];
        out.clip=vec4f(p.clip.xy + c * diameter * p.clip.w / viewport,p.clip.zw);
        out.uv=vec4f(c*vec2f(0.5,-0.5)+0.5,p.uv.zw);
    }
    return out;
}

@vertex
fn vs_surface(input: PbrVertex, @builtin(instance_index) instance: u32, @builtin(vertex_index) vertex:u32) -> SurfaceVertex {
    var p = surface_geometry(input,instance);
    let s = material.surface;
    let n = p.normal;
    let world = p.world;
    var vertex_light = vec3<f32>(0.0);
    if (s.shading.x == 2.0) {
        for (var i = 0u; i < MAX_LIGHTS; i++) {
            let light = lights.lights[i];
            if (light.direction_kind.w < 0.0) { break; }
            let count = select(1u, 4u, light.direction_kind.w > 2.5);
            for (var j = 0u; j < count; j++) {
                let incident = surface_incident(light, world, j);
                vertex_light += max(dot(n,incident.direction),0.0) * incident.radiance / PI;
            }
        }
    }
    p.light = vertex_light;
    return point_quad(p,vertex,camera.viewport.xy);
}

@vertex
fn vs_surface_effect(input: PbrVertex, @builtin(instance_index) instance: u32,@builtin(vertex_index) vertex:u32) -> SurfaceVertex {
    var p = surface_geometry(input,instance);
    let thickness = material.surface.geometry_options.x;
    if (thickness > 0.) {
        let offset = camera.view_projection * vec4<f32>(p.normal * thickness,0.);
        p.clip = vec4<f32>(p.clip.xy + offset.xy,p.clip.zw);
    }
    return point_quad(p,vertex,camera.viewport.xy);
}

@vertex
fn vs_surface_contact(input: PbrVertex, @builtin(instance_index) instance: u32, @builtin(vertex_index) vertex: u32) -> SurfaceVertex {
    return point_quad(surface_geometry(input,instance),vertex,camera.viewport.xy);
}

override shadow_map_size: f32 = 512.;

@vertex
fn vs_surface_shadow(input: PbrVertex, @builtin(instance_index) instance: u32, @builtin(vertex_index) vertex: u32) -> SurfaceVertex {
    var p = surface_geometry(input,instance);
    p.clip = shadow_camera * vec4<f32>(p.world,1.);
    return point_quad(p,vertex,vec2f(shadow_map_size));
}

struct Coords {
    uv: vec2<f32>,
    sides: vec4<f32>,
    weights: vec3<f32>,
};

fn rotate_surface_uv(uv: vec2<f32>, t: vec4<f32>) -> vec2<f32> {
    return mat2x2<f32>(t.y,t.x,-t.x,t.y) * (uv - 0.5) + 0.5;
}

fn surface_coords(p: SurfaceVertex, second: bool) -> Coords {
    let s = material.surface;
    let scale = select(s.uv1[0],s.uv2[0],second);
    let offset = select(s.uv1[1],s.uv2[1],second);
    let rotation = select(s.uv1[2],s.uv2[2],second);
    if (scale.w < 0.5) {
        let uv = select(p.uv.xy,p.uv.zw,second);
        return Coords(rotate_surface_uv(uv,rotation) * scale.xy + offset.xy,vec4<f32>(0.0),vec3<f32>(0.,0.,1.));
    }
    let world = scale.w > 1.5;
    let normal = surface_unit(select(p.local_normal,p.normal,world));
    let pos = select(p.local,p.world,world) * scale.xyz + offset.xyz;
    let strength = abs(normal);
    let peak = max(max(strength.x,strength.y),max(0.00001,strength.z));
    let weight = pow(max(strength / peak,vec3<f32>(0.00001)),vec3<f32>(offset.w));
    let sides = vec4<f32>(rotate_surface_uv(pos.zy,rotation),rotate_surface_uv(pos.xz,rotation));
    return Coords(rotate_surface_uv(pos.xy,rotation),sides,weight / max(dot(weight,vec3<f32>(1.)),1e-5));
}

fn surface_image(image: texture_2d<f32>, p: Coords) -> vec4<f32> {
    let z = textureSample(image, material_sampler, p.uv);
    let dx = dpdx(p.sides);
    let dy = dpdy(p.sides);
    if (p.weights.z >= 1.0) { return z; }
    return z * p.weights.z
        + textureSampleGrad(image, material_sampler, p.sides.xy, dx.xy, dy.xy) * p.weights.x
        + textureSampleGrad(image, material_sampler, p.sides.zw, dx.zw, dy.zw) * p.weights.y;
}

fn extra_map(layer: f32, p: Coords) -> vec4<f32> {
    if (layer < 0.) { return vec4<f32>(1.); }
    let z = textureSample(surface_maps, material_sampler, p.uv, i32(layer));
    let dx = dpdx(p.sides);
    let dy = dpdy(p.sides);
    if (p.weights.z >= 1.0) { return z; }
    return z * p.weights.z
        + textureSampleGrad(surface_maps, material_sampler, p.sides.xy, i32(layer), dx.xy, dy.xy) * p.weights.x
        + textureSampleGrad(surface_maps, material_sampler, p.sides.zw, i32(layer), dx.zw, dy.zw) * p.weights.y;
}

fn surface_channel(texel: vec4<f32>, channel: f32) -> f32 {
    if (channel > 3.5) { return dot(texel.rgb,vec3<f32>(0.33333333)); }
    return texel[u32(channel)];
}

fn tangent_frame(p: SurfaceVertex, n: vec3<f32>, tex: Coords) -> mat3x3<f32> {
    let uv = tex.uv * tex.weights.z + tex.sides.xy * tex.weights.x + tex.sides.zw * tex.weights.y;
    let dx = dpdx(p.world);
    let dy = dpdy(p.world);
    let uvx = dpdx(uv);
    let uvy = dpdy(uv);
    let x = cross(dy,n);
    let y = cross(n,dx);
    var tangent = x * uvx.x + y * uvy.x;
    var bitangent = x * uvx.y + y * uvy.y;
    if (min(dot(tangent,tangent),dot(bitangent,bitangent)) < 1e-16) {
        let axis = select(vec3<f32>(0.,1.,0.),vec3<f32>(1.,0.,0.),abs(n.y) > 0.98);
        tangent = cross(axis,n);
        bitangent = cross(n,tangent);
    }
    return mat3x3<f32>(surface_unit(tangent),surface_unit(bitangent),n);
}

fn surface_normal(frame: mat3x3<f32>, rgb: vec3<f32>, strength: f32) -> vec3<f32> {
    let xy = (rgb.xy * 2.0 - 1.0) * vec2<f32>(1.,material.surface.normal.y);
    let z = sqrt(max(0.00001,1.0 - dot(xy,xy)));
    return surface_unit(frame * vec3<f32>(xy * strength,z));
}

fn parallax(p: Coords, view: vec3<f32>) -> Coords {
    let s = material.surface;
    let layer = i32(s.maps[1].w);
    if (s.depth.x == 0. || layer < 0 || s.uv1[0].w != 0.) { return p; }
    let delta = view.xy * s.depth.x * s.height.xy / max(abs(view.z),0.08);
    let samples = mix(s.depth.z,s.depth.y,abs(view.z));
    let count = select(1.,ceil(samples),s.depth.y > 0.);
    let step_uv = delta / count;
    let first = textureSampleLevel(surface_maps,material_sampler,p.uv,layer,0.).r;
    var height = select(1. - first,first,s.depth.w > 0.);
    var result = p;
    if (count <= 1.) {
        result.uv -= delta * height;
        return result;
    }
    var depth = 0.;
    for (var i = 0; i < 64 && depth < height; i++) {
        let before = height - depth;
        result.uv -= step_uv;
        depth += 1. / count;
        let value = textureSampleLevel(surface_maps,material_sampler,result.uv,layer,0.).r;
        height = select(1. - value,value,s.depth.w > 0.);
        if (depth >= height) {
            result.uv += step_uv * (depth - height) / max(before + depth - height,1e-5);
            break;
        }
    }
    return result;
}

fn surface_noise(p: vec2<f32>) -> f32 {
    return fract(52.982 * fract(dot(floor(p),vec2<f32>(0.06711056,0.00583715))));
}

fn surface_coverage(p: SurfaceVertex, base: vec4<f32>, tex: Coords) -> f32 {
    let s = material.surface;
    let kind = s.transparency.x;
    var alpha = base.a;
    if (s.msdf.x > 0.5) {
        let rgb = surface_image(base_color_texture,tex).rgb;
        let value = max(min(rgb.r,rgb.g),min(max(rgb.r,rgb.g),rgb.b));
        let pixels = vec2<f32>(textureDimensions(base_color_texture)) * max(fwidth(tex.uv),vec2<f32>(1e-6));
        let range = max(0.5 * dot(vec2<f32>(s.msdf.y) / max(pixels,vec2<f32>(0.001)),vec2<f32>(1.)),1.);
        alpha = clamp((value - 0.5) * range + 0.5 + s.msdf.z,0.,1.) * material.base_color.a * p.color.a;
    }
    if (kind == 2. || kind == 3. || (s.msdf.x > 0.5 && kind == 0.)) {
        let hash = surface_noise(p.clip.xy / max(s.transparency.z,0.001));
        let edge = select(s.transparency.y,hash,kind == 3.);
        if (s.options.z > 0.) {
            // Single-sample fallback for alpha-to-coverage. The mask is fixed
            // in screen space to avoid shimmer on stationary geometry.
            let aa = max(s.transparency.w, 0.5 * fwidth(alpha));
            let coverage = smoothstep(edge - max(aa,0.0001),edge + max(aa,0.0001),alpha);
            if (alpha <= 0. || coverage <= surface_noise(p.clip.yx + vec2f(7.,13.))) { discard; }
            alpha = select(coverage,1.,s.options.z > 1.5);
        } else {
            if (alpha < edge) { discard; }
            alpha = 1.;
        }
    }
    if (s.fade.x > 0.) {
        let distance_to_eye = select(distance(p.world,camera.camera_position.xyz),p.info.z,s.fade.x == 3.);
        let width = s.fade.z - s.fade.y;
        let amount = smoothstep(min(s.fade.y,s.fade.z),max(s.fade.y,s.fade.z)+1e-5,distance_to_eye);
        let fade = select(1. - amount,amount,width >= 0.);
        if (s.fade.x > 1.5) {
            if (fade <= surface_noise(p.clip.xy)) { discard; }
        } else { alpha *= fade; }
    }
    return alpha;
}

fn surface_alpha(p: SurfaceVertex, base: vec4<f32>, tex: Coords) -> f32 {
    let s = material.surface;
    var alpha = surface_coverage(p,base,tex);
    if (s.fade.w > 0.) {
        let size = vec2<f32>(textureDimensions(contact_depth));
        let uv = p.clip.xy / camera.viewport.xy;
        let z = textureLoad(contact_depth,vec2<i32>(uv*size),0);
        if (z < 1.) {
            let behind = camera.inverse_view_projection * vec4<f32>(uv * vec2<f32>(2.,-2.) + vec2<f32>(-1.,1.),z,1.);
            alpha *= smoothstep(0.,s.fade.w,distance(behind.xyz / max(abs(behind.w),1e-6),p.world));
        }
    }
    let keep_coverage = s.options.z == 1. && (s.transparency.x == 2. || s.transparency.x == 3.);
    let solid = select(p.info.y,p.info.y * alpha,keep_coverage);
    return select(alpha,solid,material.emissive.w > 0.5) * p.info.x;
}

struct Paint {
    color: vec3<f32>,
    normal: vec3<f32>,
    bent: vec3<f32>,
    sheen: vec3<f32>,
    emission: vec3<f32>,
    metallic: f32,
    roughness: f32,
    occlusion: f32,
    coat: vec2<f32>,
    rim: vec2<f32>,
    scatter: f32,
    back: vec3<f32>,
    transmission: vec3<f32>,
    refraction: f32,
};

fn material_paint(p: SurfaceVertex, t: Coords, t2: Coords, frame: mat3x3<f32>, base: vec3<f32>) -> Paint {
    let s = material.surface;
    var data: Paint;
    data.color = base;
    data.normal = frame[2];
    if (material.metallic_roughness.w > 0.5) {
        data.normal = surface_normal(frame,surface_image(normal_texture,t).xyz,s.normal.x);
    }
    if (s.detail.x > 0.) {
        var d = t;
        if (s.detail.z > 0.) { d = t2; }
        let detail = extra_map(s.maps[3].y,d);
        let rgb = surface_linear(detail.rgb);
        var result = rgb;
        if (s.detail.y == 1.) { result = base + rgb; }
        if (s.detail.y == 2.) { result = max(base - rgb,vec3<f32>(0.)); }
        if (s.detail.y == 3.) { result = base * rgb; }
        let mask = extra_map(s.maps[3].x,t).r * detail.a;
        if (s.maps[3].y >= 0.) { data.color = mix(base,result,mask); }
        if (s.maps[3].z >= 0.) {
            let detail_n = surface_normal(tangent_frame(p,frame[2],d),extra_map(s.maps[3].z,d).rgb,1.);
            data.normal = surface_unit(data.normal + mask * (detail_n - frame[2]));
        }
    }
    data.bent = data.normal;
    if (s.normal.z > 0. && s.maps[0].w >= 0.) {
        data.bent = surface_normal(frame,extra_map(s.maps[0].w,t).xyz,1.);
    }
    var ao_uv = t;
    if (s.lighting.w > 0.) { ao_uv = t2; }
    var orm = vec3<f32>(1.);
    if (s.lighting.x > 0.) {
        orm = surface_image(metallic_roughness_texture,t).rgb;
        if (s.lighting.w > 0.) {orm.r = surface_image(metallic_roughness_texture,ao_uv).r;}
    } else {
        orm.b = surface_channel(extra_map(s.maps[0].x,t),s.channels.x);
        orm.g = surface_channel(extra_map(s.maps[0].y,t),s.channels.y);
        orm.r = surface_channel(extra_map(s.maps[0].z,ao_uv),s.channels.z);
    }
    data.occlusion = select(1.,orm.r,s.lighting.y > 0.);
    data.metallic = clamp(orm.b * material.metallic_roughness.x,0.,1.);
    data.roughness = clamp(orm.g * material.metallic_roughness.y,0.04,1.);
    if (s.emission.x > 0.) {
        var emission_uv = t;
        if (s.emission.z > 0.) { emission_uv = t2; }
        let e = surface_image(emissive_texture,emission_uv).rgb;
        data.emission = select(material.emissive.rgb + e * s.emission.w,material.emissive.rgb * e,s.emission.y > 0.);
    }
    let rim = extra_map(s.maps[1].x,t).rg;
    data.rim = s.rim_coat.xy * rim;
    let coat = s.rim_coat.zw * extra_map(s.maps[1].y,t).rg;
    data.coat = vec2<f32>(coat.x,max(coat.y,0.06));
    var flow = vec3<f32>(1.,0.,1.);
    if (s.maps[1].z >= 0.) {
        let map = extra_map(s.maps[1].z,t);
        flow = vec3<f32>(map.rg * 2. - 1.,map.b);
    }
    let comb = select(flow.xy,vec2<f32>(-flow.y,flow.x),s.normal.w < 0.);
    data.sheen = surface_unit(frame[0] * comb.x + frame[1] * comb.y) * abs(s.normal.w) * flow.z;
    data.scatter = s.scatter.x * extra_map(s.maps[2].x,t).r;
    data.back = s.backlight.rgb * s.backlight.w * surface_linear(extra_map(s.maps[2].z,t).rgb);
    data.transmission = s.transmission.rgb * s.scatter.w * surface_linear(extra_map(s.maps[2].y,t).rgb);
    data.refraction = s.height.z * surface_channel(extra_map(s.maps[2].w,t),s.channels.w);
    return data;
}

fn surface_distribution(nh: f32, h: vec3<f32>, d: Paint) -> f32 {
    let amount = length(d.sheen);
    if (amount < 0.0001) { return distribution_ggx(nh,d.roughness); }
    let direction = d.sheen / amount;
    let aspect = sqrt(max(1. - amount * 0.9, 0.1));
    let a = d.roughness*d.roughness;
    let t = dot(h,direction) * aspect / a;
    let b = dot(h,cross(d.normal,direction)) / (a*aspect);
    let denom = nh*nh+t*t+b*b;
    return 1. / max(PI * a*a * denom*denom,1e-6);
}

fn surface_direct(d: Paint, v: vec3<f32>, l: vec3<f32>, f0: vec3<f32>) -> vec3<f32> {
    let s = material.surface;
    let n = d.normal;
    let side = dot(n,l);
    let nl = max(side,0.);
    let nv = max(dot(n,v),0.0001);
    let h = surface_unit(v+l);
    let nh = clamp(dot(n,h),0.,1.);
    let hv = clamp(dot(h,v),0.,1.);
    let schlick = pow(1.-hv,5.);
    let fresnel = mix(f0,vec3<f32>(1.),schlick);
    let geometry = geometry_smith(nv,nl,d.roughness);
    var specular = surface_distribution(nh,h,d) * geometry * fresnel / max(4.*nv*nl,1e-4);
    if (s.shading.z == 1.) {specular = fresnel * smoothstep(0.93,0.96,nh-d.roughness*0.1) * 4.;}
    if (s.shading.z == 2.) {specular = vec3<f32>(0.);}
    var diffuse = nl;
    if (s.shading.y == 0.) {
        let fd = 2. * d.roughness * hv * hv - 0.5;
        diffuse *= (1. + fd * pow(1.-nl,5.)) * (1. + fd * pow(1.-min(nv,1.),5.));
    }
    if (s.shading.y == 2.) {diffuse = max(0.,(side+d.roughness) / pow(1.+d.roughness,2.));}
    if (s.shading.y == 3.) {diffuse = smoothstep(0.28,0.32,nl);}
    let scatter = max((side + 0.65) / 1.65,0.);
    let skin = mix(vec3<f32>(scatter),vec3<f32>(scatter,0.65*scatter+0.35*nl,0.45*scatter+0.55*nl),s.scatter.y);
    let lobe = mix(vec3<f32>(diffuse),skin,d.scatter);
    let kd = (vec3<f32>(1.)-fresnel) * (1.-d.metallic);
    var direct = kd * d.color * lobe / PI + specular * nl;
    if (d.coat.x > 0.) {
        let sheen = d.coat.x * (0.04 + 0.96 * schlick);
        let coat = distribution_ggx(nh,d.coat.y) * geometry_smith(nv,nl,d.coat.y) / max(4.*nv,1e-4);
        direct = direct * (1.-sheen) + vec3<f32>(sheen * coat);
    }
    let through = exp(-0.1 / max(s.transmission.w,0.001)) * max(-side+s.scatter.z,0.);
    return direct + (d.back * max(-side,0.) + d.transmission * through) * d.color / PI;
}

fn surface_lighting(p: SurfaceVertex, d: Paint, v: vec3<f32>) -> vec4<f32> {
    let s = material.surface;
    let n = d.normal;
    let f0 = mix(vec3<f32>(0.16 * material.surface_options.z * material.surface_options.z),d.color,d.metallic);
    let diffuse = d.color * (1.-d.metallic);
    var result = diffuse * camera.ambient.rgb * (0.5+0.5*d.bent.y) * d.occlusion * s.shadows.y;
    var shadow = 0.;
    var direct = p.light * diffuse;
    if (s.shading.x == 0.) {
        for (var i = 0u; i < MAX_LIGHTS; i++) {
            let light = lights.lights[i];
            let kind = light.direction_kind.w;
            if (kind < 0.) {break;}
            let count = select(1u,4u,kind > 2.5);
            for (var j = 0u; j < count; j++) {
                let ray = surface_incident(light,p.world,j);
                if (all(ray.radiance <= vec3<f32>(0.))) {continue;}
                var visibility = 1.;
                if (s.shadows.x > 0.) {
                    if (kind < 0.5) {
                        visibility = directional_shadow_visibility(p.world,light.shadow.x);
                    } else if (kind < 2.5 && light.shadow.x >= 0.) {
                        visibility = point_shadow(light.position_range.xyz,light.shadow.x,light.position_range.w,p.world,camera.camera_position.w * p.clip.w);
                    }
                    if (camera.contact_shadows.z > 0. && light.shadow.w > 0.5 && visibility > 0.) {
                        visibility *= contact_shadow(p.world,p.clip.xy,n,ray.direction,min(camera.contact_shadows.x,ray.distance));
                    }
                }
                shadow = max(shadow,1.-visibility);
                direct += surface_direct(d,v,ray.direction,f0) * ray.radiance * visibility;
            }
        }
    }
    result += direct * mix(1.,d.occlusion,s.lighting.z);
    let nv = clamp(dot(n,v),0.,1.);
    let light = camera.environment.x * s.shadows.y;
    if (light > 0.001) {
        let irradiance = textureSampleLevel(environment_diffuse,environment_sampler,environment_direction(d.bent),0.).rgb;
        result += diffuse * irradiance * d.occlusion * light * select(0.12,1.,camera.environment.z>0.5);
        let reflected = surface_unit(reflect(-v,n) + d.sheen * d.roughness * 0.35);
        let direction = environment_direction(reflected);
        let last = f32(textureNumLevels(environment_map) - 1u);
        let env = textureSampleLevel(environment_map,environment_sampler,direction,last*d.roughness).rgb;
        let fresnel = mix(f0,max(vec3<f32>(1.-d.roughness),f0),pow(1.-nv,5.));
        let occlusion = mix(1.,d.occlusion,s.shadows.z);
        if (s.shading.z != 2.) {result += env * fresnel * (1.-d.roughness*0.75) * light * occlusion;}
        if (d.coat.x > 0.) {
            let coat = textureSampleLevel(environment_map,environment_sampler,direction,last*d.coat.y).rgb;
            result += coat * light * occlusion * d.coat.x * (0.04 + 0.96*pow(1.-nv,5.));
        }
    }
    let edge = pow(1.-nv, max(0.2,4.*(1.-d.roughness)));
    result += d.rim.x * edge * mix(vec3<f32>(1.),d.color,d.rim.y);
    result += p.glow.rgb * p.glow.a * (0.05+0.8*edge);
    return vec4<f32>(result,shadow);
}

@fragment
fn fs_surface_effect(p: SurfaceVertex) -> @location(0) vec4<f32> {
    if (dot(camera.clip_plane.xyz,p.world)+camera.clip_plane.w < 0. || unassembled(p.assembly)) {discard;}
    let uv = surface_coords(p,false);
    let sample = surface_image(base_color_texture,uv) * material.base_color * p.color;
    let opacity = surface_alpha(p,sample,uv);
    let color = material.surface.stencil_color;
    return vec4<f32>(color.rgb,color.a * opacity);
}

@fragment
fn fs_surface_cast(p: SurfaceVertex) {
    if (unassembled(p.assembly)) {discard;}
    let t = surface_coords(p,false);
    let sampled = surface_image(base_color_texture,t) * p.color * material.base_color;
    let alpha = surface_coverage(p,sampled,t);
    if (material.surface.transparency.x == 4. && alpha < material.surface.transparency.y) {discard;}
}

@fragment
fn fs_surface_depth(p: SurfaceVertex) -> @location(0) vec4<f32> {
    if (dot(camera.clip_plane.xyz,p.world)+camera.clip_plane.w < 0. || unassembled(p.assembly)) {discard;}
    let alpha = surface_image(base_color_texture,surface_coords(p,false)).a * p.color.a * material.base_color.a * p.info.x;
    if (alpha < material.surface.transparency.y) {discard;}
    return vec4<f32>(0.);
}

// MATERIAL_FUNCTION
@fragment
fn fs_surface(p: SurfaceVertex, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if (dot(camera.clip_plane.xyz,p.world)+camera.clip_plane.w < 0. || unassembled(p.assembly)) {discard;}
    let s = material.surface;
    let face = front != (camera.viewport.z > 0.5);
    let v = surface_unit(camera.camera_position.xyz-p.world);
    let n = surface_unit(select(-p.normal,p.normal,face));
    let uv = surface_coords(p,false);
    let frame = tangent_frame(p,n,uv);
    let t = parallax(uv,transpose(frame) * v);
    let t2 = surface_coords(p,true);
    var image = surface_image(base_color_texture,t);
    if (s.msdf.x > 0.) {image = vec4<f32>(1.);}
    if (material.surface_options.y > 0.) {
        let back = textureSample(back_face_texture,material_sampler,vec2<f32>(1.-t.uv.x,t.uv.y));
        image = select(back,image,face);
    }
    let sampled = material.base_color * image * p.color;
    var alpha = surface_alpha(p,sampled,t);
    var d = material_paint(p,t,t2,frame,sampled.rgb);
    // MATERIAL_APPLY
    if (camera.ambient.w > 0.5) {return vec4<f32>(d.color,alpha);}
    var rgb = d.color;
    if (s.shading.x != 1.) {
        let lit = surface_lighting(p,d,v);
        rgb = lit.rgb;
        if (s.shadows.w > 0.) {alpha *= lit.a;}
    }
    if (s.height.w > 0.) {
        let ray = refract(-v,d.normal,1./1.45);
        var through = textureSampleLevel(environment_skybox,environment_sampler,environment_direction(ray),0.).rgb;
        if (camera.environment.w > 0.5) {
            let offset = (camera.view_projection * vec4<f32>(ray + v,0.)).xy * vec2<f32>(1.,-1.);
            let screen = p.clip.xy / camera.viewport.xy + offset * d.refraction;
            through = textureSampleLevel(opaque_scene,reflection_sampler,clamp(screen,vec2<f32>(0.),vec2<f32>(1.)),0.).rgb;
        }
        let fresnel = 0.04 + 0.96 * pow(1.-clamp(dot(d.normal,v),0.,1.),5.);
        rgb = mix(through * d.color, rgb, mix(fresnel,1.,clamp(alpha,0.,1.)));
        alpha = p.info.x;
    }
    rgb += d.emission;
    if (s.options.x > 0.) { rgb = distance_fog(vec4f(rgb,alpha),p.world).rgb; }
    if (s.detail.w == 4. || s.detail.w == 3.) {rgb *= alpha;}
    return vec4<f32>(max(rgb,vec3<f32>(0.)),clamp(alpha,0.,1.));
}
