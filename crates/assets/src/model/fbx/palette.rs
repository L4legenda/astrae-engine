//! Exact material names from the nearest materials.json override the FBX defaults.
use super::*;

impl Assets {
    pub(super) fn load_palette(
        &mut self,
        root: &Path,
        path: &Path,
        payload: ModelPayload,
        inputs: &mut FileInputs,
    ) -> Result<Option<MaterialPalette>> {
        let Some(path) = track_file(inputs, path) else {
            return Ok(None);
        };
        ensure!(
            path.starts_with(root),
            "Material palette is outside the asset directory"
        );
        let key = (path.clone(), payload);
        if let Some(palette) = self.palettes.get(&key) {
            return Ok(Some(palette.clone()));
        }
        let bytes = std::fs::read(&path)
            .with_context(|| format!("reading material palette {}", path.display()))?;
        let entries: HashMap<String, PaletteMaterial> = serde_json::from_slice(&bytes)
            .with_context(|| format!("parsing material palette {}", path.display()))?;
        let mut palette = HashMap::with_capacity(entries.len());
        for (name, entry) in entries {
            let mut inputs = FileInputs::new();
            let mut texture = |name: Option<&str>, srgb: bool| -> Option<TextureId> {
                let name = name.filter(|_| payload != ModelPayload::Geometry)?;
                if !crate::authoring::relative_asset(Path::new(name)) {
                    return None;
                }
                let path = track_file(&mut inputs, &root.join(name))?;
                if !path.starts_with(root) {
                    return None;
                }
                self.load_canonical_texture(path, srgb).ok()
            };
            let base_color_texture = texture(entry.base_color_texture.as_deref(), true);
            let metallic_roughness_texture =
                texture(entry.metallic_roughness_texture.as_deref(), false);
            let emissive_texture = texture(entry.emissive_texture.as_deref(), true);
            let normal_texture = texture(entry.normal_texture.as_deref(), false);
            let material = self.add_pbr_material(PbrMaterial {
                name: name.clone(),
                base_color: entry.base_color,
                metallic: entry.metallic,
                roughness: entry.roughness.clamp(0.04, 1.0),
                reflectance: 0.5,
                emissive: entry.emissive,
                base_color_texture,
                back_face_texture: None,
                metallic_roughness_texture,
                emissive_texture,
                normal_texture,
                alpha_mode: if entry.blend {
                    AlphaMode::Blend
                } else {
                    AlphaMode::Opaque
                },
                double_sided: entry.double_sided,
                unlit: entry.unlit,
                tile_grid: None,
                print_filter: false,
                hover_border_width: 0.0,
                woven_pattern: false,
                cloth_threads: 0.0,
                diffuse_fill: None,
            });
            palette.insert(name, PaletteEntry { material, inputs });
        }
        self.palettes.insert(key, palette.clone());
        Ok(Some(palette))
    }
}

#[derive(Deserialize)]
struct PaletteMaterial {
    base_color: [f32; 4],
    #[serde(default)]
    metallic: f32,
    #[serde(default = "one")]
    roughness: f32,
    #[serde(default)]
    emissive: [f32; 3],
    #[serde(default)]
    unlit: bool,
    #[serde(default)]
    blend: bool,
    #[serde(default)]
    double_sided: bool,
    #[serde(default)]
    base_color_texture: Option<String>,
    #[serde(default)]
    metallic_roughness_texture: Option<String>,
    #[serde(default)]
    emissive_texture: Option<String>,
    #[serde(default)]
    normal_texture: Option<String>,
}

fn one() -> f32 {
    1.0
}
