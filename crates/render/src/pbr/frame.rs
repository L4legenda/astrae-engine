//! Public frame inputs and per-view options.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LightKind {
    Directional,
    Point,
    Spot { inner_cos: f32, outer_cos: f32 },
    Rect { half_width: Vec3, half_height: Vec3 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    pub kind: LightKind,
    pub position: Vec3,
    /// The direction the light travels for directional, spot and rectangular lights.
    pub direction: Vec3,
    pub color: Vec3,
    pub intensity: f32,
    /// Local light cutoff distance.
    pub range: f32,
    /// Point and spot lights with this flag get a cube shadow map.
    pub shadows: bool,
    /// The light can cast short screen-space shadows when the camera enables them.
    pub contact_shadows: bool,
}

impl Light {
    pub fn directional(direction: Vec3, color: Vec3, intensity: f32) -> Self {
        Self {
            kind: LightKind::Directional,
            position: Vec3::ZERO,
            direction: direction.normalize_or_zero(),
            color,
            intensity,
            range: 0.0,
            shadows: false,
            contact_shadows: false,
        }
    }

    pub fn point(position: Vec3, color: Vec3, intensity: f32, range: f32) -> Self {
        Self {
            kind: LightKind::Point,
            position,
            direction: Vec3::ZERO,
            color,
            intensity,
            range,
            shadows: false,
            contact_shadows: false,
        }
    }

    pub fn spot(
        position: Vec3,
        direction: Vec3,
        color: Vec3,
        intensity: f32,
        range: f32,
        angles: [f32; 2],
    ) -> Self {
        let [inner_cos, outer_cos] = angles.map(|angle| angle.to_radians().cos());
        Self {
            kind: LightKind::Spot {
                inner_cos,
                outer_cos,
            },
            direction: direction.normalize_or_zero(),
            ..Self::point(position, color, intensity, range)
        }
    }

    pub fn rect(
        position: Vec3,
        direction: Vec3,
        color: Vec3,
        intensity: f32,
        range: f32,
        axes: [Vec3; 2],
    ) -> Self {
        let [half_width, half_height] = axes;
        Self {
            kind: LightKind::Rect {
                half_width,
                half_height,
            },
            direction: direction.normalize_or_zero(),
            ..Self::point(position, color, intensity, range)
        }
    }

    pub fn with_shadows(mut self) -> Self {
        self.shadows = true;
        self
    }
}

/// Approximate skin indentation: world-space contact point/normal, influence
/// radius and depth. Applied after skinning in the vertex shader.
#[derive(Clone, Copy, Debug)]
pub struct Indent {
    pub point: Vec3,
    pub normal: Vec3,
    pub radius: f32,
    pub depth: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tonemap {
    Aces,
    AgX,
    Linear,
}

#[derive(Clone, Copy, Debug)]
pub struct ContactShadows {
    /// Maximum ray length in metres.
    pub length: f32,
    /// Assumed world-space depth thickness of the visible blockers.
    pub thickness: f32,
    /// Upper bound on the number of depth samples along a ray.
    pub steps: u32,
}

impl ContactShadows {
    pub(super) fn uniform(self) -> [f32; 4] {
        [
            self.length,
            self.thickness,
            self.steps.clamp(1, 32) as f32,
            0.0,
        ]
    }

    fn active(self) -> bool {
        self.length > 0.0 && self.thickness > 0.0 && self.steps > 0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AntiAliasing {
    #[default]
    Off,
    Fxaa,
    Smaa,
    /// Temporal AA at native size. For opaque output to a larger texture,
    /// reconstruct at display resolution from the smaller scene viewport.
    Taa,
}

/// A spherical reveal measured in world units. The half-open object range
/// stays visible from the start, using the same coverage mask as native detail.
#[derive(Clone, Copy, Debug)]
pub struct RadialReveal {
    pub origin: Vec3,
    pub extent: f32,
    /// Normalized time, including the brief hold before the wave starts.
    pub progress: f32,
    pub subject: [u32; 2],
}

/// Post-processing settings for the PBR renderer. The defaults reproduce the
/// previous in-shader ACES output (no bloom, no SSAO, neutral grading).
#[derive(Clone, Copy, Debug)]
pub struct PostProcess {
    pub tonemap: Tonemap,
    /// Linear exposure multiplier applied before tonemapping.
    pub exposure: f32,
    pub saturation: f32,
    pub contrast: f32,
    /// Display-space gamma applied after tonemapping (1 = neutral).
    pub gamma: f32,
    /// RGB tint multiplier applied after tonemapping/grading.
    pub tint: [f32; 3],
    pub bloom_intensity: f32,
    /// Luminance threshold in HDR space; values above it bloom.
    pub bloom_threshold: f32,
    pub bloom_softness: f32,
    /// Screen-space ambient occlusion strength (0 disables the pass).
    pub ao_strength: f32,
    pub ao_radius: f32,
    pub ao_bias: f32,
    pub anti_aliasing: AntiAliasing,
    /// Change when a temporal camera cuts to a different view.
    pub temporal_view: u32,
    /// Draw the installed HDRI behind the geometry.
    pub skybox: bool,
    pub fog: astrae_assets::lighting::DistanceFog,
    /// Apply a one-code-value dither before 8-bit sRGB output.
    pub deband_dither: bool,
    pub contact_shadows: Option<ContactShadows>,
    /// Blend the composite over the target using premultiplied scene coverage.
    pub transparent_background: bool,
    /// Only opaque output has a spare alpha channel for the subject mask.
    pub reveal: Option<RadialReveal>,
}

impl Default for PostProcess {
    fn default() -> Self {
        Self {
            tonemap: Tonemap::Aces,
            exposure: 1.0,
            saturation: 1.0,
            contrast: 1.0,
            gamma: 1.0,
            tint: [1.0, 1.0, 1.0],
            bloom_intensity: 0.0,
            bloom_threshold: 1.0,
            bloom_softness: 0.5,
            ao_strength: 0.0,
            ao_radius: 0.25,
            ao_bias: 0.02,
            anti_aliasing: AntiAliasing::Off,
            temporal_view: 0,
            skybox: false,
            fog: Default::default(),
            deband_dither: false,
            contact_shadows: None,
            transparent_background: false,
            reveal: None,
        }
    }
}

/// Procedural flutter for a 210 × 297 mm sheet in local XZ space. Scale the
/// model transform to use other sheet sizes without changing vertex uploads.
#[derive(Clone, Copy)]
pub struct PaperMotion {
    pub elapsed_seconds: f32,
    pub strength: f32,
}

#[derive(Clone, Copy)]
pub struct PbrObject<'a> {
    pub mesh: ModelMeshId,
    pub material: PbrMaterialId,
    /// Model matrix including the node's world transform.
    pub transform: Mat4,
    /// Joint palette for skinned meshes, in skin order.
    pub joints: Option<&'a [Mat4]>,
    /// Optional rim highlight: linear rgb colour and amount (0 = off).
    pub glow: [f32; 4],
    /// Include this object in the interaction silhouette. Glow alpha sets the strength.
    pub outline: bool,
    /// Draw a dedicated welded mesh in the outline pass only.
    pub outline_only: bool,
    /// Render as a planar mirror sampling the reflection pass.
    pub mirror: bool,
    /// Unlit particles. Each vertex stores its quad center in the unused
    /// normal attribute. Use center = position for fixed, non-rotating geometry.
    pub billboards: bool,
    /// Leave self-lit covers and diffusers out of the light depth pass.
    pub casts_shadows: bool,
    /// Optional skin indentation applied after skinning.
    pub indent: Option<Indent>,
    /// Alpha multiplier applied to the material's base alpha (1 = opaque).
    pub opacity: f32,
    pub paper_motion: Option<PaperMotion>,
    /// Materialization from scattered grains (0) to a solid surface (1).
    /// Give the same progress to a mesh and its billboard particles. Particle
    /// centres are sampled in bind space and can share the mesh's skin palette.
    pub assembly_progress: Option<f32>,
    pub motion_id: Option<MotionId>,
}

impl<'a> PbrObject<'a> {
    pub fn new(mesh: ModelMeshId, material: PbrMaterialId, transform: Mat4) -> Self {
        Self {
            mesh,
            material,
            transform,
            joints: None,
            glow: [0.0; 4],
            outline: false,
            outline_only: false,
            mirror: false,
            billboards: false,
            casts_shadows: true,
            indent: None,
            opacity: 1.0,
            paper_motion: None,
            assembly_progress: None,
            motion_id: None,
        }
    }

    pub fn track_motion(mut self, id: MotionId) -> Self {
        self.motion_id = Some(id);
        self
    }

    pub fn skinned(mut self, joints: &'a [Mat4]) -> Self {
        self.joints = Some(joints);
        self
    }

    /// Apply a rim highlight (linear rgb + amount) to this object only.
    pub fn with_glow(mut self, glow: [f32; 4]) -> Self {
        self.glow = glow;
        self
    }

    /// Draw an outline using the same geometry as the visible object.
    pub fn with_outline(mut self) -> Self {
        self.outline = true;
        self
    }

    /// Use this mesh as a dedicated outline with baked vertex heights.
    pub fn as_outline(mut self) -> Self {
        self.outline = true;
        self.outline_only = true;
        self
    }

    /// Draw this object as planar mirror glass (screen-space reflection).
    pub fn mirror(mut self) -> Self {
        self.mirror = true;
        self
    }

    /// Dent the surface around a world-space contact point.
    pub fn with_indent(mut self, indent: Indent) -> Self {
        self.indent = Some(indent);
        self
    }

    /// Multiply the material's alpha.
    pub fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }
}

#[derive(Clone, Copy)]
pub struct PbrFrame<'a> {
    pub view_projection: Mat4,
    pub camera_position: Vec3,
    pub ambient: [f32; 3],
    pub clear: wgpu::Color,
    pub lights: &'a [Light],
    pub objects: &'a [PbrObject<'a>],
    /// Scene resolution in pixels, including screen-space mirror sampling.
    /// With temporal upscaling this can be smaller than the output texture.
    pub viewport: [f32; 2],
    /// World-space clip plane (normal xyz, d): fragments with dot(n, p) + d < 0
    /// are discarded. Use [0, 0, 0, 1] to disable clipping.
    pub clip_plane: [f32; 4],
    /// Seconds since the scene started; drives material flutter.
    pub time: f32,
    /// HDR tonemap, grading, bloom and SSAO settings.
    pub post: PostProcess,
    /// Optional environment cubemap contribution: `[intensity, rotation_rad]`.
    /// The cubemap itself is installed with
    /// [`PbrRenderer::set_environment_cubemap`].
    pub environment: [f32; 2],
}

impl PbrFrame<'_> {
    pub(crate) fn uses_temporal_aa(&self) -> bool {
        self.post.anti_aliasing == AntiAliasing::Taa && !self.post.transparent_background
    }

    pub(crate) fn reveal(&self) -> Option<RadialReveal> {
        self.post.reveal.filter(|wave| {
            !self.post.transparent_background
                && wave.origin.is_finite()
                && wave.extent.is_finite()
                && wave.extent > 0.0
                && (0.0..1.0).contains(&wave.progress)
                && wave.subject[0] < wave.subject[1]
                && wave.subject[1] as usize <= self.objects.len()
        })
    }

    pub(super) fn point_spot_only(&self) -> bool {
        self.lights
            .iter()
            .take(MAX_LIGHTS)
            .all(|light| matches!(light.kind, LightKind::Point | LightKind::Spot { .. }))
    }

    pub(super) fn active_contacts(&self, lit: bool) -> Option<ContactShadows> {
        self.post.contact_shadows.filter(|settings| {
            lit && settings.active()
                && self
                    .lights
                    .iter()
                    .take(MAX_LIGHTS)
                    .any(|light| light.contact_shadows)
        })
    }
}
