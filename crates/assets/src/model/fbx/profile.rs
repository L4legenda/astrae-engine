//! Select FBX nodes and apply optional transforms for one assembly.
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
        profiles: Option<&Path>,
        root: &Path,
        path: &Path,
        scene: usize,
        inputs: &mut FileInputs,
    ) -> Result<Option<Self>> {
        let Some(directory) = profiles else {
            ensure!(scene == 0, "No Scene{scene} in {}", path.display());
            return Ok(None);
        };
        let sidecar = directory
            .join(path.file_name().context("Missing model name")?)
            .with_extension("json");
        let file = input(root, &sidecar, inputs)?;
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
