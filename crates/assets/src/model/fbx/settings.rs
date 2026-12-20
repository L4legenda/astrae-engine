//! Optional directory-scoped FBX import settings. The nearest fbx.import.json
//! wins. Profile and texture paths are relative to the asset root, like palettes.
use super::*;

const SETTINGS: &str = "fbx.import.json";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Settings {
    version: u32,
    pub(super) profiles: Option<PathBuf>,
    #[serde(default)]
    materials: Vec<MaterialRule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MaterialRule {
    name: Option<String>,
    prefix: Option<String>,
    model: Option<String>,
    base_color: Option<[f32; 4]>,
    metallic: Option<f32>,
    roughness: Option<f32>,
    emissive: Option<[f32; 3]>,
    alpha_mode: Option<AlphaMode>,
    double_sided: Option<bool>,
    unlit: Option<bool>,
    base_color_texture: Option<PathBuf>,
    metallic_roughness_texture: Option<PathBuf>,
    emissive_texture: Option<PathBuf>,
    normal_texture: Option<PathBuf>,
}

impl MaterialRule {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.name
                .as_ref()
                .xor(self.prefix.as_ref())
                .is_some_and(|s| !s.is_empty()),
            "Specify exactly one non-empty material name or prefix"
        );
        if let Some(name) = &self.model {
            ensure!(
                !name.is_empty() && !name.contains(['/', '\\', ':']),
                "Expected a model name without a directory"
            );
        }
        for path in [
            &self.base_color_texture,
            &self.metallic_roughness_texture,
            &self.emissive_texture,
            &self.normal_texture,
        ]
        .into_iter()
        .flatten()
        {
            ensure!(
                crate::authoring::relative_asset(path),
                "Invalid texture path: {}",
                path.display()
            );
        }
        ensure!(
            self.metallic
                .into_iter()
                .chain(self.roughness)
                .all(|x| (0.0..=1.0).contains(&x))
                && self
                    .base_color
                    .iter()
                    .flatten()
                    .chain(self.emissive.iter().flatten())
                    .all(|x| x.is_finite()),
            "Invalid material factors"
        );
        Ok(())
    }

    fn matches(&self, path: &Path, name: &str) -> bool {
        if let Some(model) = &self.model
            && path.file_stem().and_then(|s| s.to_str()) != Some(model.as_str())
        {
            return false;
        }
        self.name
            .as_ref()
            .is_some_and(|s| name.eq_ignore_ascii_case(s))
            || self.prefix.as_ref().is_some_and(|s| {
                name.get(..s.len())
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case(s))
            })
    }
}

impl Settings {
    pub(super) fn find(root: &Path, path: &Path, inputs: &mut FileInputs) -> Result<Option<Self>> {
        let Some(file) = nearest(root, path, SETTINGS, inputs)? else {
            return Ok(None);
        };
        let settings: Self = serde_json::from_slice(&std::fs::read(&file)?)
            .with_context(|| format!("Reading {}", file.display()))?;
        ensure!(
            settings.version == 1,
            "Unsupported version in {}",
            file.display()
        );
        if let Some(directory) = &settings.profiles {
            ensure!(
                crate::authoring::relative_asset(directory),
                "Invalid FBX profile directory: {}",
                directory.display()
            );
        }
        for rule in &settings.materials {
            rule.validate()
                .with_context(|| format!("Invalid material override in {}", file.display()))?;
        }
        Ok(Some(settings))
    }
}

impl Assets {
    pub(super) fn apply_rule(
        &mut self,
        settings: &Settings,
        root: &Path,
        path: &Path,
        material: &mut PbrMaterial,
        payload: ModelPayload,
        inputs: &mut FileInputs,
    ) -> Result<()> {
        let Some(rule) = settings
            .materials
            .iter()
            .find(|rule| rule.matches(path, &material.name))
        else {
            return Ok(());
        };
        if let Some(v) = rule.metallic {
            material.metallic = v;
        }
        if let Some(v) = rule.roughness {
            material.roughness = v;
        }
        if let Some(v) = rule.emissive {
            material.emissive = v;
        }
        if let Some(v) = rule.base_color {
            material.base_color = v;
        }
        if let Some(v) = rule.alpha_mode {
            material.alpha_mode = v;
        }
        if let Some(v) = rule.unlit {
            material.unlit = v;
        }
        if let Some(v) = rule.double_sided {
            material.double_sided = v;
        }
        if payload == ModelPayload::Geometry {
            return Ok(());
        }
        for (file, slot, srgb) in [
            (
                &rule.metallic_roughness_texture,
                &mut material.metallic_roughness_texture,
                false,
            ),
            (&rule.emissive_texture, &mut material.emissive_texture, true),
            (
                &rule.base_color_texture,
                &mut material.base_color_texture,
                true,
            ),
            (&rule.normal_texture, &mut material.normal_texture, false),
        ] {
            if let Some(file) = file {
                *slot = Some(self.load_canonical_texture(input(root, file, inputs)?, srgb)?);
            }
        }
        Ok(())
    }
}
