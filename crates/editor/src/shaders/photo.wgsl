// Straight alpha storage, premultiplied interpolation in display space.
// The same document mapping drives the preview, selection and tool tip.
struct PhotoView {
    info: vec4<f32>,
    picture: vec4<f32>,
    flags: vec4<f32>,
    cursor: vec4<f32>,
    ink: vec4<f32>,
    ends: vec4<f32>,
    start_color: vec4<f32>,
    end_color: vec4<f32>,
    gradient: vec4<f32>,
    inverse: array<vec4<f32>,3>,
    source_frame: vec4<f32>,
    transform: vec4<f32>,
}
@group(0) @binding(0) var<uniform> view: PhotoView;
@group(0) @binding(1) var pixels: texture_2d<f32>;
@group(0) @binding(2) var mask: texture_2d<f32>;
@group(0) @binding(3) var moving: texture_2d<f32>;
@group(0) @binding(4) var above: texture_2d<f32>;

fn inside(p: vec2<f32>, size: vec2<f32>) -> bool {
    return all(p >= vec2<f32>(0.0)) && all(p < size);
}
fn source(uv:vec2<f32>) -> vec2<f32> {
    let pos=vec3<f32>(uv,1.0);
    let w=dot(view.inverse[2].xyz,pos);
    if abs(w)<0.000001 {return vec2<f32>(-10000.0);}
    return vec2<f32>(dot(view.inverse[0].xyz,pos),dot(view.inverse[1].xyz,pos))/w;
}

fn selected(p: vec2<f32>, size: vec2<f32>) -> bool {
    var at=p;
    if view.transform.x>0.5 {
        at=view.source_frame.xy+source(p/size)*view.source_frame.zw;
    }
    return inside(at,size) && textureLoad(mask,vec2<i32>(at),0).r >= 0.5;
}

fn texel(image:texture_2d<f32>,q:vec2<i32>,border:bool) -> vec4<f32> {
    let limit=vec2<i32>(textureDimensions(image))-vec2<i32>(1);
    let safe=clamp(q,vec2<i32>(0),limit);
    if border && any(safe!=q){return vec4<f32>(0.0);}
    let c=textureLoad(image,safe,0);
    return vec4<f32>(c.rgb*c.a,c.a);
}

fn sample_image(image:texture_2d<f32>,uv:vec2<f32>,zoom:f32,border:bool)->vec4<f32>{
    let p=uv*vec2<f32>(textureDimensions(image));
    if border && view.transform.y>0.5 {return texel(image,vec2<i32>(floor(p)),true);}
    let pos=p-0.5;
    let base=vec2<i32>(floor(pos));
    let weight=clamp((fract(pos)-0.5)*max(1.0,zoom)+0.5,vec2<f32>(0.0),vec2<f32>(1.0));
    return mix(mix(texel(image,base,border),texel(image,base+vec2<i32>(1,0),border),weight.x),
               mix(texel(image,base+vec2<i32>(0,1),border),texel(image,base+vec2<i32>(1,1),border),weight.x),weight.y);
}
fn composite(uv:vec2<f32>)->vec4<f32>{
    let base=sample_image(pixels,uv,view.flags.x,false);
    if view.transform.x<0.5 {return base;}
    let local=source(uv);
    let top=sample_image(above,uv,view.flags.x,false);
    var middle=vec4<f32>(0.0);
    if view.transform.x>1.5 {
        // The render pass already blended this texture into transparent black.
        let at=vec2<i32>(uv*vec2<f32>(textureDimensions(moving)));
        middle=textureLoad(moving,at,0)*view.transform.y;
    } else if inside(local,vec2<f32>(1.0)){
        middle=sample_image(moving,local,1.0,true);
    }
    return top+(middle+base*(1.0-middle.a))*(1.0-top.a);
}
fn brightness(c:vec3<f32>)->f32 { return dot(c,vec3<f32>(0.299,0.587,0.114)); }
fn output(rgb:vec3<f32>)->vec4<f32>{
    var color=rgb;
    if view.info.w>0.5 {
        color=select(rgb/12.92,pow((rgb+0.055)/1.055,vec3<f32>(2.4)),rgb>vec3<f32>(0.04045));
    }
    return vec4<f32>(color,1.0);
}

@fragment
fn fragment(in:Fullscreen) -> @location(0) vec4<f32> {
    let screen=in.uv*view.info.xy;
    let size=select(vec2<f32>(textureDimensions(pixels)),view.transform.zw,view.transform.x>0.5);
    let p=(screen-view.picture.xy)*size/view.picture.zw;
    let step=max(fwidth(p),vec2<f32>(0.00001));
    let checker=(i32(screen.x/16.)+i32(screen.y/16.)) & 1;
    let shade=select(27.,35.,checker!=0);
    var bg=vec3<f32>(shade,shade,shade+2.)/255.;
    let well=vec3<f32>(8.,10.,13.)/255.;
    if view.info.z>0.5 {bg=select(well,vec3<f32>(0.88,0.88,0.89),view.info.z>1.5);}
    if view.flags.w>0.5 {
        let half=view.info.xy*0.5;
        if length(max(abs(screen-half)-half+vec2<f32>(6.),vec2<f32>(0.)))>6. {discard;}
        bg=select(well,bg,inside(p,size));
    }
    var rgb=bg;
    if inside(p,size) {
        let c=composite(p/size);
        rgb=c.rgb+bg*(1.-c.a);
        if view.flags.x>5. && any(fract(p)<step) && c.a>0. {
            let dark=smoothstep(0.35,0.75,brightness(rgb));
            rgb=mix(rgb,vec3<f32>(1.-dark),mix(0.25,0.16,dark)*c.a);
        }
        if view.gradient.x>0.5 && (view.flags.y<0.5 || selected(p,size)){
            let d=view.ends.zw-view.ends.xy;
            let len=max(length(d),0.001);
            let t=select(dot(p-view.ends.xy,d)/(len*len),length(p-view.ends.xy)/len,view.gradient.x>1.5);
            let tint=mix(view.start_color,view.end_color,clamp(t,0.,1.));
            rgb=mix(rgb,tint.rgb,tint.a);
        }
    }
    if view.flags.y>0.5 {
        let on=selected(p,size);
        let dx=vec2<f32>(step.x,0.);
        let dy=vec2<f32>(0.,step.y);
        if selected(p-dx,size)!=on || selected(p+dx,size)!=on || selected(p-dy,size)!=on || selected(p+dy,size)!=on {
            rgb=vec3<f32>(select(0.02,0.98,fract((p.x/step.x+p.y/step.y+view.flags.z)/8.)<0.5));
        }
    }
    if view.cursor.z>0. {
        let delta=p-view.cursor.xy;
        var r=abs(length(delta)-view.cursor.z);
        if view.cursor.w>0.5 {
            let cell=abs(floor(p)+0.5-view.cursor.xy);
            let box=view.cursor.w>1.5;
            let covered=select(length(cell),max(cell.x,cell.y),box)<=view.cursor.z;
            if covered && inside(p,size) && (view.flags.y<0.5||selected(p,size)) {rgb=mix(rgb,view.ink.rgb,view.ink.a);}
            if box {r=abs(max(abs(delta.x),abs(delta.y))-view.cursor.z);}
        }
        let width=max(step.x,step.y);
        if r<1.7*width {
            rgb=mix(rgb,vec3<f32>(select(0.02,0.98,r<0.85*width)),1.-smoothstep(1.1*width,1.7*width,r));
        }
    }
    return output(rgb);
}
