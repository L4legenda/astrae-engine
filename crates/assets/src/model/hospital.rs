//! Sidecars for the hospital kit. An FBX contains the modelling layout, while
//! a profile selects a fitted assembly and optionally repositions moving parts.

use super::*;

#[derive(Deserialize)]
struct Transform {
    translation: [f32; 3],
    rotation: [f32; 4],
    scale: [f32; 3],
}

impl Transform {
    fn matrix(&self) -> Result<Mat4> {
        let rotation = Quat::from_array(self.rotation);
        let scale = Vec3::from(self.scale);
        let translation = Vec3::from(self.translation);
        ensure!(
            translation.is_finite()
                && rotation.is_finite()
                && rotation.length_squared() > 1e-10
                && scale.is_finite()
                && scale.abs().min_element() > 1e-9,
            "Invalid FBX profile transform"
        );
        Ok(Mat4::from_scale_rotation_translation(
            scale,
            rotation.normalize(),
            translation,
        ))
    }
}

#[derive(Deserialize)]
pub(super) struct Profile {
    #[serde(flatten)]
    transform: Transform,
    nodes: HashSet<u32>,
    #[serde(default)]
    adjustments: HashMap<u32, Transform>,
}

impl Profile {
    pub(super) fn load(
        root: &Path,
        path: &Path,
        scene: usize,
        inputs: &mut FileInputs,
    ) -> Result<Option<Self>> {
        if !path.starts_with(root.join("models/hospital/Meshes")) {
            ensure!(scene == 0, "No Scene{scene} in {}", path.display());
            return Ok(None);
        }
        let sidecar = root
            .join("models/hospital/fbx-profiles")
            .join(path.file_name().context("Missing model name")?)
            .with_extension("json");
        let file = track_file(inputs, &sidecar)
            .with_context(|| format!("Missing {}", sidecar.display()))?;
        let profiles: Vec<Self> = serde_json::from_slice(&std::fs::read(&file)?)
            .with_context(|| format!("Reading {}", file.display()))?;
        let profile = profiles
            .into_iter()
            .nth(scene)
            .with_context(|| format!("No Scene{scene} in {}", file.display()))?;
        ensure!(
            !profile.nodes.is_empty(),
            "Empty profile for {}",
            path.display()
        );
        Ok(Some(profile))
    }

    pub(super) fn placement(&self, node: &ufbx::Node) -> Result<Option<Mat4>> {
        let id = node.element.typed_id;
        if !self.nodes.contains(&id) {
            return Ok(None);
        }
        let m = node.geometry_to_world;
        let world = Mat4::from_cols_array(&[
            m.m00 as f32,
            m.m10 as f32,
            m.m20 as f32,
            0.0,
            m.m01 as f32,
            m.m11 as f32,
            m.m21 as f32,
            0.0,
            m.m02 as f32,
            m.m12 as f32,
            m.m22 as f32,
            0.0,
            m.m03 as f32,
            m.m13 as f32,
            m.m23 as f32,
            1.0,
        ]);
        let local = self
            .adjustments
            .get(&id)
            .map(Transform::matrix)
            .transpose()?
            .unwrap_or(Mat4::IDENTITY);
        Ok(Some(self.transform.matrix()? * local * world))
    }
}

impl Assets {
    pub(super) fn hospital_material(
        &mut self,
        root: &Path,
        path: &Path,
        material: &mut PbrMaterial,
        payload: ModelPayload,
        inputs: &mut FileInputs,
    ) -> Result<()> {
        let name = material.name.to_ascii_lowercase();
        let mut texture = |name: &str, srgb| -> Result<Option<TextureId>> {
            if payload == ModelPayload::Geometry {
                return Ok(None);
            }
            let file = root.join("textures/hospital").join(name);
            let file =
                track_file(inputs, &file).with_context(|| format!("Missing {}", file.display()))?;
            self.load_canonical_texture(file, srgb).map(Some)
        };
        let albedo = if name.starts_with("atlas") {
            material.metallic_roughness_texture =
                texture("pbr/atlas_metallic_roughness.png", false)?;
            material.metallic = 1.0;
            material.roughness = 1.0;
            "Shaders/Textures/Atlas_01_Color.png"
        } else if matches!(name.as_str(), "ceiling_tile" | "ceiling_lamp") {
            if name == "ceiling_lamp" {
                material.emissive_texture =
                    texture("Shaders/Textures/Ceiling_Tile_Emission.png", true)?;
                material.emissive = [1.8, 1.75, 1.65];
            }
            "Shaders/Textures/Ceiling_Tile_Color.png"
        } else if name == "painting" || name.starts_with("painting_") {
            match path.file_stem().and_then(|stem| stem.to_str()) {
                Some("Painting_2") => "Shaders/Textures/Painting_2.png",
                Some("Wall_Painting") => "Shaders/Textures/Wall_Painting.png",
                _ => "Shaders/Textures/Painting_1.png",
            }
        } else {
            if name.starts_with("lightbeam") {
                material.base_color = [0.828, 0.869, 1.0, 0.045];
                material.alpha_mode = AlphaMode::Add;
                material.double_sided = true;
                material.unlit = true;
            } else if name == "light" || name.starts_with("lamp") {
                material.emissive = [1.8, 1.65, 1.35];
            }
            return Ok(());
        };
        material.base_color = [1.0; 4];
        material.base_color_texture = texture(albedo, true)?;
        material.alpha_mode = AlphaMode::Opaque;
        Ok(())
    }
}
