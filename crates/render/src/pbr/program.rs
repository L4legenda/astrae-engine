//! Material expressions run in a single WGSL function with value arguments.
//! Validate it in isolation before adding the function to the forward shader.
//! This keeps the binding layout, geometry, other passes and loop bounds private.
use anyhow::{Result, anyhow, ensure};
use wgpu::naga::{
    front::wgsl,
    valid::{Capabilities, ValidationFlags, Validator},
};

pub(super) const SOURCE: &str = concat!(
    include_str!("surface_uniform.wgsl"),
    "\n",
    include_str!("../pbr.wgsl"),
    "\n",
    include_str!("surface.wgsl")
);
const PREFIX: &str = "struct CustomSurface {
    color:vec3f, normal:vec3f, emission:vec3f, metallic:f32,
    roughness:f32, occlusion:f32, alpha:f32,
}
fn user_material(base:CustomSurface,uv:vec2f,uv2:vec2f,position:vec3f,world:vec3f,view:vec3f,time:f32,k:vec4f,tint:vec3f,mask:vec4f,vertex_color:vec4f)->CustomSurface{
    var m=base;
";
const SUFFIX: &str = "\nreturn m;\n}\n";
const APPLY: &str = "
    let base=CustomSurface(d.color,d.normal,d.emission,d.metallic,d.roughness,d.occlusion,alpha);
    let custom=user_material(base,t.uv,t2.uv,p.local,p.world,v,camera.viewport.w,s.k,s.tint.rgb,extra_map(s.maps[3].w,t),p.color);
    d.color=max(custom.color,vec3f(0.));
    d.emission=max(custom.emission,vec3f(0.));
    d.normal=surface_unit(custom.normal);
    d.metallic=clamp(custom.metallic,0.,1.);
    d.roughness=clamp(custom.roughness,0.04,1.);
    d.occlusion=clamp(custom.occlusion,0.,1.);
    alpha=clamp(custom.alpha,0.,1.);
";

pub fn validate_material_shader(code: &str) -> Result<()> {
    source(code).map(|_| ())
}

fn validate(src: &str, skip: u32) -> Result<()> {
    let module = wgsl::parse_str(src).map_err(|err| {
        let line = err
            .location(src)
            .map_or(1, |p| p.line_number.saturating_sub(skip).max(1));
        anyhow!("Строка {line} · {}", err.message())
    })?;
    Validator::new(ValidationFlags::all(), Capabilities::empty())
        .validate(&module)
        .map_err(|err| anyhow!("{}", err.emit_to_string(src)))?;
    Ok(())
}

pub(super) fn source(code: &str) -> Result<String> {
    ensure!(code.len() <= 8192, "Код материала превышает 8 КБ");
    let mut depth = 0usize;
    for line in code.lines() {
        let line = line.split_once("//").map_or(line, |p| p.0);
        ensure!(
            !line.contains("/*") && !line.contains("*/") && !line.contains('@'),
            "Используйте комментарии // без атрибутов"
        );
        for token in line.split(|c: char| !c.is_alphanumeric() && c != '_') {
            ensure!(
                !matches!(
                    token,
                    "loop"
                        | "for"
                        | "while"
                        | "fn"
                        | "array"
                        | "ptr"
                        | "alias"
                        | "struct"
                        | "const_assert"
                        | "diagnostic"
                        | "continuing"
                ),
                "Недоступная конструкция WGSL «{token}»"
            );
        }
        for ch in line.chars() {
            match ch {
                '{' => {
                    depth += 1;
                    ensure!(depth <= 16, "Слишком большая вложенность");
                }
                '}' => {
                    depth = depth
                        .checked_sub(1)
                        .ok_or_else(|| anyhow!("Лишняя закрывающая скобка"))?
                }
                _ => {}
            }
        }
    }
    ensure!(depth == 0, "Закройте блок кода");
    let function = [PREFIX, code, SUFFIX].concat();
    validate(&function, PREFIX.lines().count() as u32)?;
    let combined = SOURCE
        .replace("// MATERIAL_FUNCTION", &function)
        .replace("// MATERIAL_APPLY", APPLY);
    validate(&combined, 0)?;
    Ok(combined)
}

#[cfg(test)]
mod tests {
    use super::validate_material_shader as validate;

    #[test]
    fn material_shader_checks_types_scopes_and_bounds() {
        validate("m.color = mix(m.color, tint, k.x); m.roughness = sin(time) * 0.5 + 0.5;")
            .unwrap();
        for invalid in [
            "m.color = 1.;",
            "m.color = camera.ambient.xyz;",
            "} fn extra(){",
            "while true { }",
            "var p:array<u32,80000>;",
            "var bad = ;",
        ] {
            assert!(validate(invalid).is_err(), "{invalid}");
        }
    }
}
