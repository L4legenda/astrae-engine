//! Native FBX import is performed at export time. Browser files contain
//! scene-local handles, including only the primitives used by each profile.
use super::*;
use serde::Serialize;

const VERSION: &[u8; 8] = b"ASFBX\x01\0\0";

#[derive(Serialize, Deserialize)]
enum Image {
    External(String, bool),
    Embedded(Texture),
}

#[derive(Serialize, Deserialize)]
struct Variant {
    model: Model,
    meshes: Vec<ModelMesh>,
    materials: Vec<PbrMaterial>,
    images: Vec<Image>,
}

fn maps(m: &mut PbrMaterial) -> [&mut Option<TextureId>; 5] {
    [
        &mut m.base_color_texture,
        &mut m.back_face_texture,
        &mut m.metallic_roughness_texture,
        &mut m.emissive_texture,
        &mut m.normal_texture,
    ]
}

#[cfg(not(target_arch = "wasm32"))]
impl Assets {
    /// Reuse the same store across files to share decoded palettes and textures.
    pub fn pack_fbx(&mut self, root: &Path, path: &Path) -> Result<Vec<u8>> {
        let bytes = std::fs::read(path)?;
        let mut output = VERSION.to_vec();
        for index in 0..fbx::variant_count(path)? {
            let start = self.model_meshes.len();
            let mut model = self.decode_fbx(
                path,
                &bytes,
                ModelPayload::Textures,
                index,
                &mut FileInputs::new(),
            )?;
            let mut materials = Vec::new();
            let mut ids = HashMap::new();
            for primitive in model.nodes.iter_mut().flat_map(|n| &mut n.primitives) {
                primitive.mesh.0 = primitive
                    .mesh
                    .0
                    .checked_sub(start)
                    .context("Unexpected FBX mesh")?;
                primitive.material = *ids.entry(primitive.material).or_insert_with(|| {
                    let id = PbrMaterialId(materials.len());
                    materials.push(self.pbr_material(primitive.material).clone());
                    id
                });
            }
            let meshes = self
                .model_meshes
                .drain(start..)
                .map(|stored| stored.mesh)
                .collect();
            let mut images = Vec::new();
            let mut image_ids = HashMap::new();
            for m in &mut materials {
                for id in maps(m).into_iter().flatten() {
                    if let Some(local) = image_ids.get(id) {
                        *id = *local;
                        continue;
                    }
                    let local = TextureId(images.len());
                    let texture = self.texture(*id);
                    let image = match self
                        .texture_paths
                        .iter()
                        .find(|(_, handle)| **handle == *id)
                    {
                        Some(((p, _), _)) => Image::External(
                            p.strip_prefix(root)?
                                .to_str()
                                .context("Non-UTF8 texture path")?
                                .replace('\\', "/"),
                            texture.srgb,
                        ),
                        None => Image::Embedded(texture.clone()),
                    };
                    images.push(image);
                    image_ids.insert(*id, local);
                    *id = local;
                }
            }
            let variant = Variant {
                model,
                meshes,
                materials,
                images,
            };
            let length = bincode::serialized_size(&variant)?;
            output.extend_from_slice(&length.to_le_bytes());
            bincode::serialize_into(&mut output, &variant)?;
        }
        Ok(output)
    }
}

#[cfg(any(target_arch = "wasm32", test))]
impl Assets {
    fn unpack_fbx(
        &mut self,
        root: &Path,
        bytes: &[u8],
        payload: ModelPayload,
        index: usize,
    ) -> Result<Model> {
        use bincode::Options;
        let mut rest = bytes
            .strip_prefix(VERSION)
            .context("Expected a cooked FBX")?;
        for i in 0..=index {
            let (size, tail) = rest.split_at_checked(8).context("Missing FBX profile")?;
            let len = usize::try_from(u64::from_le_bytes(size.try_into()?))?;
            let (data, tail) = tail.split_at_checked(len).context("Truncated FBX")?;
            rest = tail;
            if i != index {
                continue;
            }
            let Variant {
                mut model,
                meshes,
                mut materials,
                images,
            } = bincode::DefaultOptions::new()
                .with_fixint_encoding()
                .with_limit(len as u64)
                .deserialize(data)?;
            let mut textures = Vec::new();
            if payload != ModelPayload::Geometry {
                for image in images {
                    textures.push(match image {
                        Image::Embedded(t) => self.add_texture(t),
                        Image::External(path, srgb) => {
                            ensure!(
                                crate::authoring::relative_asset(Path::new(&path)),
                                "Invalid FBX image path"
                            );
                            self.load_texture_file(&root.join(path), srgb)?
                        }
                    });
                }
            }
            for m in &mut materials {
                for slot in maps(m) {
                    if let Some(id) = slot {
                        *slot = if payload == ModelPayload::Geometry {
                            None
                        } else {
                            Some(*textures.get(id.0).context("Invalid FBX texture")?)
                        };
                    }
                }
            }
            for node in &mut model.nodes {
                for p in &mut node.primitives {
                    ensure!(
                        p.mesh.0 < meshes.len() && p.material.0 < materials.len(),
                        "Invalid FBX primitive"
                    );
                    p.mesh.0 += self.model_meshes.len();
                    p.material.0 += self.pbr_materials.len();
                }
            }
            for m in meshes {
                self.add_model_mesh(m);
            }
            for m in materials {
                self.add_pbr_material(m);
            }
            return Ok(model);
        }
        anyhow::bail!("Missing FBX profile")
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn decode_fbx(
        &mut self,
        _: &Path,
        bytes: &[u8],
        payload: ModelPayload,
        index: usize,
        _: &mut FileInputs,
    ) -> Result<Model> {
        self.unpack_fbx(Path::new("/assets"), bytes, payload, index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packed_mesh_remaps_on_append_and_rejects_missing_profiles() {
        let mut a = Assets::default();
        let mesh = ModelMesh {
            vertices: vec![ModelVertex::default(); 3],
            indices: vec![0, 1, 2],
            radius: 1.,
            morph_targets: vec![],
            default_weights: vec![],
        };
        a.add_model_mesh(mesh.clone());
        a.add_pbr_material(Default::default());
        let mut model = Model::default();
        model.nodes.push(ModelNode {
            name: "test".into(),
            parent: None,
            translation: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            mesh_transform: Mat4::IDENTITY,
            primitives: vec![ModelPrimitive {
                mesh: ModelMeshId(0),
                material: PbrMaterialId(0),
            }],
            skin: None,
            visible: true,
            weights: vec![],
        });
        let v = Variant {
            model,
            meshes: vec![mesh],
            materials: vec![PbrMaterial::default()],
            images: vec![],
        };
        let mut bytes = VERSION.to_vec();
        bytes.extend(bincode::serialized_size(&v).unwrap().to_le_bytes());
        bincode::serialize_into(&mut bytes, &v).unwrap();
        let out = a
            .unpack_fbx(Path::new("."), &bytes, ModelPayload::Textures, 0)
            .unwrap();
        assert_eq!(out.nodes[0].primitives[0].mesh.0, 1);
        assert_eq!(out.nodes[0].primitives[0].material.0, 1);
        assert!(
            a.unpack_fbx(Path::new("."), &bytes, ModelPayload::Textures, 1)
                .is_err()
        );
        bytes.pop();
        assert!(
            a.unpack_fbx(Path::new("."), &bytes, ModelPayload::Textures, 0)
                .is_err()
        );
    }
}
