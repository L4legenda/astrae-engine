use astrae_assets::{
    Assets,
    model::{ModelMesh, ModelMeshId, ModelVertex, PbrMaterial, PbrMaterialId},
};
use astrae_render::PbrObject;
use glam::{Mat4, Vec3};

pub type Draw = PbrObject<'static>;
pub type Paint = PbrMaterialId;

pub struct Shapes {
    pub block: ModelMeshId,
    pub round: ModelMeshId,
    pub ball: ModelMeshId,
    pub ink: Paint,
    pub slate: Paint,
    pub ivory: Paint,
    pub brass: Paint,
    pub mint: Paint,
    pub coral: Paint,
    pub gold: Paint,
    pub light: Paint,
}

impl Shapes {
    pub fn new(assets: &mut Assets) -> Self {
        let mut material = |color: [f32; 3], metallic, roughness, cloth| {
            assets.add_pbr_material(PbrMaterial {
                base_color: [color[0], color[1], color[2], 1.0],
                metallic,
                roughness,
                double_sided: cloth,
                ..Default::default()
            })
        };
        Self {
            ink: material([0.018, 0.029, 0.055], 0.25, 0.35, false),
            slate: material([0.068, 0.098, 0.155], 0.15, 0.6, false),
            ivory: material([0.84, 0.82, 0.73], 0.15, 0.31, false),
            brass: material([0.82, 0.4, 0.09], 0.62, 0.27, false),
            mint: material([0.03, 0.58, 0.48], 0.08, 0.34, false),
            coral: material([0.92, 0.046, 0.048], 0.0, 0.71, true),
            gold: material([1.0, 0.44, 0.035], 0.0, 0.63, true),
            light: assets.add_pbr_material(PbrMaterial {
                emissive: [0.06, 1.8, 1.6],
                ..Default::default()
            }),
            block: assets.add_model_mesh(rounded_box(0.06, 10)),
            round: assets.add_model_mesh(rounded_box(0.55, 10)),
            ball: assets.add_model_mesh(rounded_box(1.0, 18)),
        }
    }
}

pub fn draw(mesh: ModelMeshId, paint: Paint, base: Mat4, offset: Vec3, extent: Vec3) -> Draw {
    Draw::new(
        mesh,
        paint,
        base * Mat4::from_translation(offset) * Mat4::from_scale(extent),
    )
}

// Six patches of a unit bevelled box. With radius 1 the inner box collapses to a sphere.
fn rounded_box(radius: f32, n: u32) -> ModelMesh {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for (normal, u) in [(Vec3::X, Vec3::Y), (Vec3::Y, Vec3::Z), (Vec3::Z, Vec3::X)] {
        for axis in [normal, -normal] {
            let v = axis.cross(u);
            for j in 0..=n {
                for i in 0..=n {
                    let coord = |a: u32| {
                        let t = 2.0 * a as f32 / n as f32 - 1.0;
                        if t == 0.0 || radius == 1.0 {
                            t
                        } else {
                            let round = (t.abs() * n as f32 - 2.0) / (n - 2) as f32;
                            t.signum() * (1.0 - radius + round * radius)
                        }
                    };
                    let point = axis + u * coord(i) + v * coord(j);
                    let half = Vec3::splat(1.0 - radius);
                    let closest = point.clamp(-half, half);
                    let dir = (point - closest).normalize();
                    let k = vertices.len() as u32;
                    vertices.push(ModelVertex {
                        position: (closest + radius * dir).to_array(),
                        normal: dir.to_array(),
                        color: [1.0; 4],
                        ..Default::default()
                    });
                    if i > 0 && j > 0 {
                        let a = k - n - 2;
                        indices.extend([a, a + 1, k, a, k, k - 1]);
                    }
                }
            }
        }
    }
    ModelMesh {
        vertices,
        indices,
        radius: 3.0_f32.sqrt(),
        morph_targets: vec![],
        default_weights: vec![],
    }
}
