use super::*;
use crate::{
    Assets, Material, MaterialId, MeshId,
    authoring::{Node, resolve_asset_ref},
    model::{ModelId, PbrMaterialId, TextureId},
};
use std::{collections::HashMap, path::Path};

impl Map {
    fn embedded(self, model: &PbrMaterial) -> Option<TextureId> {
        match self {
            Self::Albedo => model.base_color_texture,
            Self::Orm => model.metallic_roughness_texture,
            Self::Normal => model.normal_texture,
            Self::Emission => model.emissive_texture,
            Self::BackFace => model.back_face_texture,
            _ => None,
        }
    }

    fn file_srgb(self, params: &Material3d) -> bool {
        self.srgb() && (self != Self::Albedo || params.albedo_srgb && !params.msdf_enabled)
    }
}

/// Additional surface data, independent of the public model import API.
#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceData {
    pub params: Material3d,
    pub textures: BTreeMap<Map, TextureId>,
    pub version: u64,
}

#[derive(Default)]
pub struct PreparedMaterials {
    surfaces: Vec<Vec<PbrMaterialId>>,
    // Stable private handles across edits, including repeated slider updates.
    owned: Vec<PbrMaterialId>,
    linked_maps: Vec<(String, Option<String>)>,
}

impl PreparedMaterials {
    pub fn surface(&self, index: usize) -> &[PbrMaterialId] {
        self.surfaces.get(index).map_or(&[], Vec::as_slice)
    }

    pub fn linked_maps(&self) -> impl Iterator<Item = (&str, Option<&str>)> {
        self.linked_maps
            .iter()
            .map(|(p, uid)| (p.as_str(), uid.as_deref()))
    }

    pub(crate) fn offset(&mut self, offset: usize) {
        for id in self.surfaces.iter_mut().flatten().chain(&mut self.owned) {
            id.0 += offset;
        }
    }
}

impl SurfaceData {
    fn pbr(&self) -> PbrMaterial {
        let m = &self.params;
        let [r, g, b] = m.albedo;
        let map = |slot| self.textures.get(&slot).copied();
        let alpha_mode = if m.blend == Blend::Add {
            AlphaMode::Add
        } else if m.blend != Blend::Mix
            || m.refraction_enabled
            || m.proximity_fade.is_some()
            || m.distance_fade == DistanceFade::PixelAlpha
            || m.shadow_to_opacity
            || matches!(
                m.transparency,
                Transparency::Alpha | Transparency::DepthPrepass
            )
        {
            AlphaMode::Blend
        } else if m.transparency != Transparency::Opaque
            || m.distance_fade != DistanceFade::Disabled
            || m.msdf_enabled
        {
            AlphaMode::Mask
        } else {
            AlphaMode::Opaque
        };
        PbrMaterial {
            name: m.name.clone(),
            base_color: [r, g, b, m.opacity],
            metallic: m.metallic,
            roughness: m.roughness,
            reflectance: m.reflectance,
            emissive: if m.emission_enabled {
                m.emission.map(|c| c * m.emission_scale())
            } else {
                [0.; 3]
            },
            base_color_texture: map(Map::Albedo),
            back_face_texture: map(Map::BackFace),
            normal_texture: map(Map::Normal).filter(|_| m.normal_enabled),
            emissive_texture: map(Map::Emission).filter(|_| m.emission_enabled),
            metallic_roughness_texture: map(Map::Orm).filter(|_| m.orm),
            unlit: m.shading == Shading::Unshaded,
            double_sided: m.cull == Cull::Disabled,
            alpha_mode,
            ..Default::default()
        }
    }
}

impl Assets {
    pub fn surface_data(&self, id: PbrMaterialId) -> Option<&SurfaceData> {
        self.surface_data.get(&id)
    }

    pub fn prepared_materials(&self, id: MaterialId) -> Option<&PreparedMaterials> {
        self.prepared_materials.get(&id)
    }

    /// Keep plain scenes on the fast static path. Overrides need the original
    /// UVs and primitive boundaries even if all materials were defaults.
    pub fn surface_model(&self, mesh: MeshId) -> Option<ModelId> {
        self.scene_model(mesh)
            .or_else(|| self.scene_geometry.get(&mesh).copied())
    }

    pub fn surface_sources(&self, model: ModelId) -> impl Iterator<Item = PbrMaterialId> + '_ {
        self.model(model)
            .nodes
            .iter()
            .enumerate()
            .filter(move |(i, n)| n.visible || self.hidden_garment(model, *i))
            .flat_map(|(_, n)| n.primitives.iter().map(|p| p.material))
    }

    /// Called in the editor and the player. Reuse only a private handle
    /// previously created for this same instance in this asset store.
    pub fn node_material(
        &mut self,
        root: &Path,
        node: &Node,
        mesh: MeshId,
        reuse: Option<MaterialId>,
    ) -> Result<MaterialId> {
        let Some(slots) = node.material.as_deref() else {
            return Ok(self.scene_material(node.color));
        };
        let model = self.surface_model(mesh);
        // Adding only an overlay or a single surface must preserve the flat
        // node colour of every other primitive of a plain mesh.
        let color_fallback;
        let slots = if self.scene_model(mesh).is_none() && slots.all.is_none() {
            color_fallback = MaterialSlots {
                all: Some(MaterialStack {
                    file: None,
                    base: Material3d {
                        albedo: node.color,
                        ..Default::default()
                    },
                    passes: Vec::new(),
                }),
                ..slots.clone()
            };
            &color_fallback
        } else {
            slots
        };
        let previous = reuse.filter(|id| self.prepared_materials.contains_key(id));
        let mut prepared = previous
            .and_then(|id| self.prepared_materials.remove(&id))
            .unwrap_or_default();
        if let Err(error) = self.prepare_surfaces(root, slots, model, &mut prepared) {
            if let Some(id) = previous {
                self.prepared_materials.insert(id, prepared);
            }
            return Err(error);
        }
        let id = previous.unwrap_or_else(|| {
            self.add_material(Material {
                version: 1,
                base_color: node.color,
            })
        });
        self.materials[id.0].base_color = node.color;
        self.prepared_materials.insert(id, prepared);
        Ok(id)
    }

    pub fn prepare_surfaces(
        &mut self,
        root: &Path,
        slots: &MaterialSlots,
        model: Option<ModelId>,
        prepared: &mut PreparedMaterials,
    ) -> Result<()> {
        slots.validate()?;
        let slots = self.material_library.resolve(root, slots)?;
        let sources = match model {
            Some(id) => self.surface_sources(id).map(Some).collect::<Vec<_>>(),
            None => vec![None],
        };
        let mut unique = HashMap::new();
        let mut pending = Vec::new();
        let mut surfaces = Vec::with_capacity(sources.len());
        for (index, source) in sources.into_iter().enumerate() {
            let mut passes = Vec::new();
            let stack = slots.surfaces.get(&(index as u32)).or(slots.all.as_ref());
            if stack.is_none()
                && let Some(original) = source
            {
                passes.push(Ok(original));
            }
            for mat in stack
                .into_iter()
                .chain(&slots.overlay)
                .flat_map(MaterialStack::iter)
            {
                // Share one GPU material across surfaces unless a map is inherited.
                let imported =
                    source.filter(|_| mat.maps.values().any(|s| *s == TextureSource::Model));
                let key = (std::ptr::from_ref(mat), imported);
                let slot = match unique.get(&key) {
                    Some(&slot) => slot,
                    None => {
                        let slot = pending.len();
                        pending.push(self.resolve_surface(root, mat, imported)?);
                        unique.insert(key, slot);
                        slot
                    }
                };
                passes.push(Err(slot));
            }
            surfaces.push(passes);
        }

        // Resolve all files before changing live instances. A missing map cannot
        // leave an earlier surface of the same object half-updated.
        for (index, mut data) in pending.into_iter().enumerate() {
            let id = if let Some(&id) = prepared.owned.get(index) {
                if let Some(old) = self.surface_data.get(&id) {
                    data.version = old.version;
                    if *old == data {
                        continue;
                    }
                }
                self.pbr_materials[id.0] = data.pbr();
                self.pbr_revision = self.pbr_revision.wrapping_add(1);
                id
            } else {
                let id = self.add_pbr_material(data.pbr());
                prepared.owned.push(id);
                id
            };
            data.version = self.pbr_revision;
            self.surface_data.insert(id, data);
        }
        prepared.linked_maps.clear();
        if matches!(slots, std::borrow::Cow::Owned(_)) {
            prepared.linked_maps.extend(
                slots
                    .references()
                    .map(|(p, uid)| (p.to_owned(), uid.map(str::to_owned))),
            );
        }
        prepared.surfaces = surfaces
            .into_iter()
            .map(|passes| {
                passes
                    .into_iter()
                    .map(|id| id.unwrap_or_else(|idx| prepared.owned[idx]))
                    .collect()
            })
            .collect();
        Ok(())
    }

    fn resolve_surface(
        &mut self,
        root: &Path,
        params: &Material3d,
        source: Option<PbrMaterialId>,
    ) -> Result<SurfaceData> {
        let mut textures = BTreeMap::new();
        for (&slot, texture) in &params.maps {
            let id = match texture {
                TextureSource::Model => source.and_then(|id| slot.embedded(self.pbr_material(id))),
                TextureSource::File { path, uid } => {
                    let absolute = resolve_asset_ref(root, Path::new(path), uid.as_deref())?;
                    Some(self.load_texture_file(&absolute, slot.file_srgb(params))?)
                }
            };
            if let Some(id) = id {
                if !matches!(params.filter, Filter::Nearest | Filter::Linear) {
                    self.enable_texture_mipmaps(id);
                }
                textures.insert(slot, id);
            }
        }
        Ok(SurfaceData {
            params: params.clone(),
            textures,
            version: 0,
        })
    }
}

#[derive(PartialEq)]
enum SampleMap {
    Live(TextureId, u64),
    // An override may hide the selected assignment on every rendered surface.
    Project(std::path::PathBuf, bool),
}

impl SampleMap {
    fn texture(&self, source: &Assets) -> Option<crate::model::Texture> {
        use crate::model::Texture;
        let id = match self {
            Self::Live(id, _) => *id,
            Self::Project(path, srgb) => {
                let image = crate::images::load(path).ok()?;
                let image = if image.width().max(image.height()) > 512 {
                    image.thumbnail(512, 512)
                } else {
                    image
                };
                return Some(Texture {
                    label: path.display().to_string(),
                    width: image.width(),
                    height: image.height(),
                    srgb: *srgb,
                    rgba: image.into_rgba8().into_raw(),
                });
            }
        };
        let image = source.texture(id);
        if image.width.max(image.height) <= 512 {
            return Some(image.clone());
        }
        let raw = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(
            image.width,
            image.height,
            image.rgba.as_slice(),
        )?;
        let scale = 512. / image.width.max(image.height) as f32;
        let width = ((image.width as f32 * scale) as u32).max(1);
        let height = ((image.height as f32 * scale) as u32).max(1);
        Some(Texture {
            label: image.label.clone(),
            width,
            height,
            srgb: image.srgb,
            rgba: image::imageops::thumbnail(&raw, width, height).into_raw(),
        })
    }
}

/// An isolated one-material store for preview meshes. Only the textures in the
/// current sample are copied, never the rest of a scene or its animated models.
#[derive(Default)]
pub struct SurfaceSample {
    pub assets: Assets,
    inputs: Vec<(Map, SampleMap)>,
    store: u64,
    maps: BTreeMap<Map, TextureId>,
    handle: Option<PbrMaterialId>,
}

impl SurfaceSample {
    pub fn sync(
        &mut self,
        source: &Assets,
        root: &Path,
        params: &Material3d,
        original: Option<PbrMaterialId>,
        active: &[PbrMaterialId],
    ) -> PbrMaterialId {
        let authored = active
            .iter()
            .filter_map(|&id| source.surface_data(id))
            .find(|d| d.params == *params);
        let live = |id| SampleMap::Live(id, source.texture_version(id));
        let inputs: Vec<_> = params
            .maps
            .iter()
            .filter_map(|(&map, assignment)| {
                let input = if let Some(&id) = authored.and_then(|d| d.textures.get(&map)) {
                    live(id)
                } else {
                    match assignment {
                        TextureSource::Model => live(map.embedded(source.pbr_material(original?))?),
                        TextureSource::File { path, uid } => {
                            let asset =
                                resolve_asset_ref(root, Path::new(path), uid.as_deref()).ok()?;
                            let srgb = map.file_srgb(params);
                            if let Some(&id) = source.texture_paths.get(&(asset.clone(), srgb)) {
                                live(id)
                            } else {
                                SampleMap::Project(asset, srgb)
                            }
                        }
                    }
                };
                Some((map, input))
            })
            .collect();
        if self.store != source.pbr_id() || inputs != self.inputs {
            self.assets = Assets::default();
            self.handle = None;
            self.store = source.pbr_id();
            self.maps.clear();
            for (slot, input) in &inputs {
                let Some(texture) = input.texture(source) else {
                    continue;
                };
                let local = self.assets.add_texture(texture);
                self.assets.enable_texture_mipmaps(local);
                self.maps.insert(*slot, local);
            }
            self.inputs = inputs;
        }
        let mut data = SurfaceData {
            params: params.clone(),
            textures: self.maps.clone(),
            version: 0,
        };
        let id = if let Some(id) = self.handle {
            if self.assets.surface_data[&id].params == *params {
                return id;
            }
            self.assets.pbr_materials[id.0] = data.pbr();
            self.assets.pbr_revision = self.assets.pbr_revision.wrapping_add(1);
            id
        } else {
            self.assets.add_pbr_material(data.pbr())
        };
        data.version = self.assets.pbr_revision;
        self.assets.surface_data.insert(id, data);
        self.handle = Some(id);
        id
    }
}
