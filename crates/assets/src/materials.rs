//! Editable surface materials. Scene files contain portable parameters and texture
//! references only. Imported meshes, images and material palettes stay immutable.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::model::{AlphaMode, PbrMaterial};

mod project;
mod resolve;
pub use project::{MATERIAL_LIMIT, MaterialFile, MaterialLibrary, ProjectMaterial};
pub use resolve::{PreparedMaterials, SurfaceData, SurfaceSample};

macro_rules! choices {
    ($name:ident { $first:ident $(, $variant:ident)* $(,)? }) => {
        #[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        #[repr(u8)]
        pub enum $name {
            #[default]
            $first, $($variant,)*
        }
    };
}

// The discriminants are also used by the PBR shaders.
choices!(Transparency {
    Opaque,
    Alpha,
    Scissor,
    Hash,
    DepthPrepass
});
choices!(AlphaEdge {
    Off,
    Coverage,
    CoverageToOne
});
choices!(Blend {
    Mix,
    Add,
    Subtract,
    Multiply,
    Premultiplied
});
choices!(Cull {
    Back,
    Front,
    Disabled
});
choices!(DepthDraw {
    Opaque,
    Always,
    Never
});
choices!(DepthTest {
    Normal,
    Disabled,
    Inverted
});
choices!(Shading {
    PerPixel,
    Unshaded,
    PerVertex
});
choices!(Diffuse {
    Burley,
    Lambert,
    Wrap,
    Toon
});
choices!(Specular {
    SchlickGgx,
    Toon,
    Disabled
});
choices!(Filter {
    LinearMipmaps,
    Nearest,
    Linear,
    NearestMipmaps,
    NearestAnisotropic,
    LinearAnisotropic
});
choices!(VertexColor {
    Ignore,
    Linear,
    Srgb
});
choices!(Channel {
    Red,
    Green,
    Blue,
    Alpha,
    Gray
});
choices!(StencilMode {
    Disabled,
    Outline,
    Xray,
    Custom
});
choices!(StencilCompare {
    Always,
    Less,
    Equal,
    LessEqual,
    Greater,
    NotEqual,
    GreaterEqual
});
choices!(Projection {
    Uv,
    Triplanar,
    WorldTriplanar
});
choices!(Billboard {
    Disabled,
    Enabled,
    FixedY,
    Particles
});
choices!(DistanceFade {
    Disabled,
    PixelAlpha,
    PixelDither,
    ObjectDither
});
choices!(EmissionOperator { Add, Multiply });
choices!(DetailBlend {
    Mix,
    Add,
    Subtract,
    Multiply
});
choices!(Map {
    Albedo,
    Metallic,
    Roughness,
    Orm,
    Normal,
    Emission,
    AmbientOcclusion,
    BentNormal,
    Rim,
    Clearcoat,
    Anisotropy,
    Height,
    Subsurface,
    Transmittance,
    Backlight,
    Refraction,
    DetailMask,
    DetailAlbedo,
    DetailNormal,
    BackFace,
    ShaderMask
});

impl Map {
    pub fn srgb(self) -> bool {
        matches!(
            self,
            Self::Albedo
                | Self::Emission
                | Self::DetailAlbedo
                | Self::BackFace
                | Self::Transmittance
                | Self::Backlight
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum TextureSource {
    /// The corresponding texture of each original model surface.
    Model,
    File {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        uid: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UvTransform {
    pub scale: [f32; 3],
    pub offset: [f32; 3],
    pub rotation_degrees: f32,
    pub projection: Projection,
    pub sharpness: f32,
}

impl Default for UvTransform {
    fn default() -> Self {
        Self {
            scale: [1.; 3],
            offset: [0.; 3],
            rotation_degrees: 0.,
            projection: Projection::Uv,
            sharpness: 1.,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MaterialShader {
    pub enabled: bool,
    pub code: String,
    pub parameters: [f32; 4],
    pub tint: [f32; 3],
}

impl Default for MaterialShader {
    fn default() -> Self {
        Self {
            enabled: false,
            code: String::new(),
            parameters: [1.; 4],
            tint: [1.; 3],
        }
    }
}

impl MaterialShader {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
    pub fn animated(&self) -> bool {
        self.enabled
            && self
                .code
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .any(|word| word == "time")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Material3d {
    #[serde(skip_serializing_if = "MaterialShader::is_default")]
    pub shader: MaterialShader,
    pub name: String,
    /// Shared within the owning scene. A local copy has no link.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub maps: BTreeMap<Map, TextureSource>,
    pub albedo: [f32; 3],
    pub opacity: f32,
    pub metallic: f32,
    pub roughness: f32,
    pub reflectance: f32,
    pub orm: bool,
    pub metallic_channel: Channel,
    pub roughness_channel: Channel,
    pub normal_enabled: bool,
    pub normal_scale: f32,
    pub normal_flip_y: bool,
    pub bent_normal_enabled: bool,
    pub ao_enabled: bool,
    pub ao_channel: Channel,
    pub ao_light_affect: f32,
    pub ao_uv2: bool,
    pub emission_enabled: bool,
    pub emission: [f32; 3],
    pub emission_energy: f32,
    pub emission_nits: Option<f32>,
    pub emission_operator: EmissionOperator,
    pub emission_uv2: bool,
    pub rim_enabled: bool,
    pub rim: f32,
    pub rim_tint: f32,
    pub clearcoat_enabled: bool,
    pub clearcoat: f32,
    pub clearcoat_roughness: f32,
    pub anisotropy_enabled: bool,
    pub anisotropy: f32,
    pub height_enabled: bool,
    pub height_scale: f32,
    pub deep_parallax: bool,
    pub min_layers: u32,
    pub max_layers: u32,
    pub flip_height: bool,
    pub flip_tangent: bool,
    pub flip_binormal: bool,
    pub subsurface_enabled: bool,
    pub subsurface: f32,
    pub skin_mode: bool,
    pub transmittance_enabled: bool,
    pub transmittance: [f32; 3],
    pub transmittance_depth: f32,
    pub transmittance_boost: f32,
    pub backlight_enabled: bool,
    pub backlight: [f32; 3],
    pub refraction_enabled: bool,
    pub refraction: f32,
    pub refraction_channel: Channel,
    pub detail_enabled: bool,
    pub detail_blend: DetailBlend,
    pub detail_uv2: bool,
    pub uv1: UvTransform,
    pub uv2: UvTransform,
    pub filter: Filter,
    pub repeat: bool,
    pub vertex_color: VertexColor,
    pub transparency: Transparency,
    pub alpha_scissor: f32,
    pub alpha_hash_scale: f32,
    pub alpha_antialias_edge: f32,
    pub alpha_edge: AlphaEdge,
    pub blend: Blend,
    pub cull: Cull,
    pub depth_draw: DepthDraw,
    pub depth_test: DepthTest,
    pub shading: Shading,
    pub diffuse: Diffuse,
    pub specular: Specular,
    pub receive_shadows: bool,
    pub cast_shadows: bool,
    pub shadow_to_opacity: bool,
    pub ambient_light: bool,
    pub fog: bool,
    pub specular_occlusion: bool,
    pub priority: i8,
    pub stencil: StencilMode,
    pub stencil_color: [f32; 3],
    pub stencil_opacity: f32,
    pub stencil_thickness: f32,
    pub stencil_reference: u8,
    pub stencil_read: bool,
    pub stencil_write: bool,
    pub stencil_depth_fail: bool,
    pub stencil_compare: StencilCompare,
    pub z_clip_scale: Option<f32>,
    pub point_size: Option<f32>,
    pub albedo_srgb: bool,
    pub grow: f32,
    pub billboard: Billboard,
    pub keep_scale: bool,
    pub fixed_size: bool,
    pub fov_override: Option<f32>,
    pub particle_trails: bool,
    pub frames: [u32; 2],
    pub frame: u32,
    pub loop_frames: bool,
    pub frame_rate: f32,
    pub proximity_fade: Option<f32>,
    pub distance_fade: DistanceFade,
    pub fade_min: f32,
    pub fade_max: f32,
    pub msdf_enabled: bool,
    pub msdf_pixel_range: f32,
    pub msdf_outline: f32,
}

impl Default for Material3d {
    fn default() -> Self {
        Self {
            shader: MaterialShader::default(),
            name: String::new(),
            link: None,
            maps: BTreeMap::new(),
            albedo: [1.; 3],
            opacity: 1.,
            metallic: 0.,
            roughness: 0.8,
            reflectance: 0.5,
            orm: false,
            metallic_channel: Channel::Red,
            roughness_channel: Channel::Red,
            normal_enabled: false,
            normal_scale: 1.,
            normal_flip_y: false,
            bent_normal_enabled: false,
            ao_enabled: false,
            ao_channel: Channel::Red,
            ao_light_affect: 0.,
            ao_uv2: false,
            emission_enabled: false,
            emission: [1.; 3],
            emission_energy: 1.,
            emission_nits: None,
            emission_operator: EmissionOperator::Multiply,
            emission_uv2: false,
            rim_enabled: false,
            rim: 1.,
            rim_tint: 0.5,
            clearcoat_enabled: false,
            clearcoat: 1.,
            clearcoat_roughness: 0.2,
            anisotropy_enabled: false,
            anisotropy: 0.5,
            height_enabled: false,
            height_scale: 5.,
            deep_parallax: false,
            min_layers: 8,
            max_layers: 32,
            flip_height: false,
            flip_tangent: false,
            flip_binormal: false,
            subsurface_enabled: false,
            subsurface: 0.5,
            skin_mode: false,
            transmittance_enabled: false,
            transmittance: [1.; 3],
            transmittance_depth: 0.1,
            transmittance_boost: 0.,
            backlight_enabled: false,
            backlight: [1.; 3],
            refraction_enabled: false,
            refraction: 0.05,
            refraction_channel: Channel::Red,
            detail_enabled: false,
            detail_blend: DetailBlend::Mix,
            detail_uv2: true,
            uv1: UvTransform::default(),
            uv2: UvTransform::default(),
            filter: Filter::LinearMipmaps,
            repeat: true,
            vertex_color: VertexColor::Ignore,
            transparency: Transparency::Opaque,
            alpha_scissor: 0.5,
            alpha_hash_scale: 1.,
            alpha_antialias_edge: 0.3,
            alpha_edge: AlphaEdge::Off,
            blend: Blend::Mix,
            cull: Cull::Back,
            depth_draw: DepthDraw::Opaque,
            depth_test: DepthTest::Normal,
            shading: Shading::PerPixel,
            diffuse: Diffuse::Burley,
            specular: Specular::SchlickGgx,
            receive_shadows: true,
            cast_shadows: true,
            shadow_to_opacity: false,
            ambient_light: true,
            fog: true,
            specular_occlusion: true,
            priority: 0,
            grow: 0.,
            stencil: StencilMode::Disabled,
            stencil_color: [0.; 3],
            stencil_opacity: 1.,
            stencil_thickness: 0.01,
            stencil_reference: 1,
            stencil_read: false,
            stencil_write: false,
            stencil_depth_fail: false,
            stencil_compare: StencilCompare::Always,
            z_clip_scale: None,
            point_size: None,
            albedo_srgb: true,
            billboard: Billboard::Disabled,
            keep_scale: true,
            fixed_size: false,
            fov_override: None,
            particle_trails: false,
            frames: [1, 1],
            frame: 0,
            loop_frames: false,
            frame_rate: 0.,
            proximity_fade: None,
            distance_fade: DistanceFade::Disabled,
            fade_min: 0.,
            fade_max: 10.,
            msdf_enabled: false,
            msdf_pixel_range: 4.,
            msdf_outline: 0.,
        }
    }
}

impl Material3d {
    fn is_default(&self) -> bool {
        self == &Self::default()
    }

    /// Reference white is 100 cd/m² in the linear HDR lighting pass.
    pub fn emission_scale(&self) -> f32 {
        self.emission_energy * self.emission_nits.map_or(1., |n| n / 100.)
    }

    pub fn animated(&self) -> bool {
        self.shader.animated()
            || self.billboard == Billboard::Particles
                && self.frame_rate > 0.
                && self.frames != [1, 1]
    }

    /// Begin with the actual factors and embedded maps without writing to the model.
    pub fn from_pbr(source: &PbrMaterial) -> Self {
        let [r, g, b, a] = source.base_color;
        let energy = source.emissive.into_iter().fold(1.0_f32, f32::max);
        let emission_enabled = source.emissive != [0.; 3] || source.emissive_texture.is_some();
        let mut value = Self {
            name: source.name.clone(),
            albedo: [r, g, b].map(|x| x.clamp(0., 1.)),
            opacity: a,
            metallic: source.metallic,
            roughness: source.roughness,
            reflectance: source.reflectance,
            emission: if emission_enabled {
                source.emissive.map(|c| c / energy)
            } else {
                [1.; 3]
            },
            emission_energy: energy,
            emission_enabled,
            emission_operator: EmissionOperator::Multiply,
            orm: source.metallic_roughness_texture.is_some(),
            normal_enabled: source.normal_texture.is_some(),
            transparency: match source.alpha_mode {
                AlphaMode::Mask => Transparency::Scissor,
                AlphaMode::Blend | AlphaMode::Add => Transparency::Alpha,
                AlphaMode::Opaque => Transparency::Opaque,
            },
            blend: if source.alpha_mode == AlphaMode::Add {
                Blend::Add
            } else {
                Blend::Mix
            },
            cull: if source.double_sided {
                Cull::Disabled
            } else {
                Cull::Back
            },
            shading: if source.unlit {
                Shading::Unshaded
            } else {
                Shading::PerPixel
            },
            vertex_color: VertexColor::Linear,
            ..Default::default()
        };
        for (slot, texture) in [
            (Map::Albedo, source.base_color_texture),
            (Map::Orm, source.metallic_roughness_texture),
            (Map::Normal, source.normal_texture),
            (Map::Emission, source.emissive_texture),
            (Map::BackFace, source.back_face_texture),
        ] {
            if texture.is_some() {
                value.maps.insert(slot, TextureSource::Model);
            }
        }
        value
    }

    pub fn validate(&self) -> Result<()> {
        let valid = |x: f32| (0. ..=1.).contains(&x);
        ensure!(
            self.shader.code.len() <= 8192
                && self.shader.parameters.iter().all(|value| value.is_finite())
                && self.shader.tint.into_iter().all(valid),
            "invalid custom shader parameters"
        );
        ensure!(
            self.albedo
                .into_iter()
                .chain(self.emission)
                .chain(self.backlight)
                .chain(self.transmittance)
                .chain(self.stencil_color)
                .chain([
                    self.stencil_opacity,
                    self.opacity,
                    self.metallic,
                    self.roughness,
                    self.reflectance,
                    self.ao_light_affect,
                    self.rim,
                    self.rim_tint,
                    self.clearcoat,
                    self.clearcoat_roughness,
                    self.subsurface,
                    self.alpha_scissor,
                    self.alpha_antialias_edge
                ])
                .all(valid),
            "material factor outside 0..1"
        );
        ensure!(
            (0. ..=240.).contains(&self.frame_rate),
            "invalid material frame rate"
        );
        ensure!(
            (1..=64).contains(&self.min_layers)
                && (self.min_layers..=64).contains(&self.max_layers)
                && self.frames.iter().all(|n| (1..=1024).contains(n)),
            "invalid material layer or frame count"
        );
        ensure!(
            [
                self.normal_scale,
                self.emission_energy,
                self.anisotropy,
                self.height_scale,
                self.transmittance_depth,
                self.transmittance_boost,
                self.refraction,
                self.alpha_hash_scale,
                self.grow,
                self.fade_min,
                self.fade_max,
                self.msdf_pixel_range,
                self.msdf_outline
            ]
            .into_iter()
            .all(f32::is_finite)
                && (0. ..=100.).contains(&self.stencil_thickness)
                && self.point_size.is_none_or(|v| (0.1..=256.).contains(&v))
                && self.z_clip_scale.is_none_or(|v| (0.0001..=1.).contains(&v))
                && (-1. ..=1.).contains(&self.anisotropy)
                && self.fov_override.is_none_or(|v| (1. ..=179.).contains(&v))
                && self.proximity_fade.is_none_or(|v| v.is_finite() && v > 0.)
                && self.emission_energy >= 0.
                && self
                    .emission_nits
                    .is_none_or(|v| (0. ..=1_000_000.).contains(&v))
                && self.emission_scale().is_finite()
                && self.alpha_hash_scale > 0.
                && self.transmittance_depth > 0.
                && self.msdf_pixel_range > 0.
                && self.fade_min >= 0.
                && self.fade_max >= 0.,
            "invalid material parameters"
        );
        for uv in [self.uv1, self.uv2] {
            ensure!(
                uv.scale
                    .into_iter()
                    .chain(uv.offset)
                    .chain([uv.rotation_degrees, uv.sharpness])
                    .all(f32::is_finite)
                    && (0. ..=150.).contains(&uv.sharpness),
                "invalid UV transform"
            );
        }
        for source in self.maps.values() {
            if let TextureSource::File { path, .. } = source {
                ensure!(
                    crate::files::is_portable_asset_path(path),
                    "invalid material texture path: {path}"
                );
            }
        }
        Ok(())
    }
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MaterialStack {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<MaterialFile>,
    #[serde(skip_serializing_if = "Material3d::is_default")]
    pub base: Material3d,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub passes: Vec<Material3d>,
}

impl MaterialStack {
    pub fn validate(&self) -> Result<()> {
        if let Some(file) = &self.file {
            file.validate()?;
            ensure!(
                !self.follows_file() || self.base.is_default() && self.passes.is_empty(),
                "У связанного файла не должно быть локальных параметров"
            );
        }
        ensure!(self.passes.len() <= 8, "too many material passes");
        for material in self.iter() {
            material.validate()?;
        }
        Ok(())
    }
    pub fn references(&self) -> impl Iterator<Item = (&str, Option<&str>)> {
        self.file
            .iter()
            .map(|f| (f.path.as_str(), f.uid.as_deref()))
            .chain(
                self.iter()
                    .flat_map(|m| m.maps.values())
                    .filter_map(|source| match source {
                        TextureSource::File { path, uid } => Some((path.as_str(), uid.as_deref())),
                        TextureSource::Model => None,
                    }),
            )
    }

    fn edit_references(&mut self, mut edit: impl FnMut(&mut String, &mut Option<String>)) {
        if let Some(file) = &mut self.file {
            edit(&mut file.path, &mut file.uid);
        }
        for source in self.iter_mut().flat_map(|m| m.maps.values_mut()) {
            if let TextureSource::File { path, uid } = source {
                edit(path, uid);
            }
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &Material3d> {
        std::iter::once(&self.base).chain(&self.passes)
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Material3d> {
        std::iter::once(&mut self.base).chain(&mut self.passes)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MaterialSlots {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub all: Option<MaterialStack>,
    /// Stable surface order in the model, independent of material names and runtime IDs.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub surfaces: BTreeMap<u32, MaterialStack>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overlay: Option<MaterialStack>,
}

impl MaterialSlots {
    fn stacks(&self) -> impl Iterator<Item = &MaterialStack> {
        self.all
            .iter()
            .chain(self.surfaces.values())
            .chain(&self.overlay)
    }

    fn stacks_mut(&mut self) -> impl Iterator<Item = &mut MaterialStack> {
        self.all
            .iter_mut()
            .chain(self.surfaces.values_mut())
            .chain(&mut self.overlay)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Material3d> {
        self.stacks().flat_map(MaterialStack::iter)
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Material3d> {
        self.stacks_mut().flat_map(MaterialStack::iter_mut)
    }

    pub fn references(&self) -> impl Iterator<Item = (&str, Option<&str>)> {
        self.stacks().flat_map(MaterialStack::references)
    }

    pub fn edit_references(&mut self, mut edit: impl FnMut(&mut String, &mut Option<String>)) {
        for stack in self.stacks_mut() {
            stack.edit_references(&mut edit);
        }
    }

    pub fn validate(&self) -> Result<()> {
        for stack in self.stacks() {
            stack.validate()?;
        }
        Ok(())
    }
}
