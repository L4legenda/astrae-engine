//! FBX mesh import. Authored profiles and material rules are opt-in.
use super::*;
mod animation;
pub(super) mod motion;
mod palette;
mod profile;
mod settings;
mod skin;
#[cfg(test)]
mod tests;

pub(super) fn variant_count(path: &Path) -> Result<usize> {
    let root = asset_root(path);
    let mut inputs = FileInputs::new();
    let settings = settings::Settings::find(&root, path, &mut inputs)?;
    let Some(dir) = settings.and_then(|s| s.profiles) else {
        return Ok(1);
    };
    let sidecar = dir
        .join(path.file_name().context("Missing FBX name")?)
        .with_extension("json");
    let data = std::fs::read(input(&root, &sidecar, &mut inputs)?)?;
    let profiles: Vec<profile::Profile> = serde_json::from_slice(&data)?;
    ensure!(
        !profiles.is_empty(),
        "No FBX profiles for {}",
        path.display()
    );
    Ok(profiles.len())
}

fn read_scene(path: &Path, bytes: &[u8], motion_only: bool) -> Result<ufbx::SceneRoot> {
    ufbx::load_memory(
        bytes,
        ufbx::LoadOpts {
            file_format: ufbx::FileFormat::Fbx,
            geometry_transform_handling: ufbx::GeometryTransformHandling::HelperNodes,
            inherit_mode_handling: ufbx::InheritModeHandling::HelperNodes,
            space_conversion: ufbx::SpaceConversion::AdjustTransforms,
            target_axes: ufbx::axes_right_handed_y_up(),
            target_unit_meters: 1.0,
            generate_missing_normals: true,
            normalize_normals: true,
            ignore_geometry: motion_only,
            ignore_embedded: motion_only,
            load_external_files: false,
            use_blender_pbr_material: true,
            node_depth_limit: 256,
            ..Default::default()
        },
    )
    .map_err(|error| anyhow::anyhow!("reading FBX {}: {}", path.display(), error.description))
}

impl Assets {
    pub(super) fn decode_fbx(
        &mut self,
        path: &Path,
        bytes: &[u8],
        payload: ModelPayload,
        scene_index: usize,
        inputs: &mut FileInputs,
    ) -> Result<Model> {
        let scene = read_scene(path, bytes, false)?;
        let scene: &ufbx::Scene = &scene;
        ensure!(
            !scene.meshes.is_empty(),
            "FBX {} has no polygon meshes",
            path.display()
        );

        let root = asset_root(path);
        let settings = settings::Settings::find(&root, path, inputs)?;
        let profile = profile::Profile::load(
            settings.as_ref().and_then(|s| s.profiles.as_deref()),
            &root,
            path,
            scene_index,
            inputs,
        )?;
        // A palette applies to FBX files in its directory and subdirectories.
        let palette_path = nearest(&root, path, "materials.json", inputs)?;
        let palette = match palette_path {
            Some(file) => self.load_palette(&root, &file, payload, inputs)?,
            None => None,
        };
        let mut material_cache: HashMap<u32, PbrMaterialId> = HashMap::new();
        let mut fallback: Option<PbrMaterialId> = None;
        let mut texture_cache = HashMap::new();
        for material in &scene.materials {
            // A local palette can override just a subset of an FBX's materials.
            // Unlisted materials retain the values and textures embedded in the FBX.
            let name: &str = &material.element.name;
            let id = if let Some(entry) = palette.as_ref().and_then(|p| p.get(name)) {
                inputs.extend(entry.inputs.iter().cloned());
                entry.material
            } else {
                let pbr = &material.pbr;
                let mut texture = |map: &ufbx::MaterialMap, srgb| {
                    if payload == ModelPayload::Geometry || map.feature_disabled {
                        return None;
                    }
                    let file = map.texture.as_deref()?;
                    let file = if file.has_file {
                        file
                    } else {
                        file.file_textures.first()?
                    };
                    let key = (file.element.typed_id, srgb);
                    if let Some(id) = texture_cache.get(&key) {
                        return Some(*id);
                    }
                    let id = self.fbx_texture(path, &root, file, srgb, inputs)?;
                    texture_cache.insert(key, id);
                    Some(id)
                };
                let base_color_texture = texture(&pbr.base_color, true)
                    .or_else(|| texture(&material.fbx.diffuse_color, true));
                let emissive_texture = texture(&pbr.emission_color, true);
                let normal_texture = texture(&pbr.normal_map, false)
                    .or_else(|| texture(&material.fbx.normal_map, false));
                // FBX stores opacity separately from the RGB vector. An
                // emissive colour often has a zero multiplier on ordinary
                // surfaces, even when all three colour channels are white.
                let scalar = |map: &ufbx::MaterialMap, default: f32| {
                    if map.has_value && map.value_vec4.x.is_finite() {
                        map.value_vec4.x as f32
                    } else {
                        default
                    }
                };
                let rgb = |map: &ufbx::MaterialMap, default: f32| {
                    let v = map.value_vec4;
                    if map.has_value && v.x.is_finite() && v.y.is_finite() && v.z.is_finite() {
                        [v.x as f32, v.y as f32, v.z as f32]
                    } else {
                        [default; 3]
                    }
                };
                let factor = scalar(&pbr.base_factor, 1.0);
                let [r, g, b] = rgb(
                    &pbr.base_color,
                    if base_color_texture.is_some() {
                        1.0
                    } else {
                        0.65
                    },
                );
                let opacity = scalar(&pbr.opacity, 1.0).clamp(0.0, 1.0);
                let energy = scalar(&pbr.emission_factor, 1.0).max(0.0);
                let emission = rgb(
                    &pbr.emission_color,
                    if emissive_texture.is_some() { 1.0 } else { 0.0 },
                );
                let translucent = opacity < 0.999
                    || base_color_texture.is_some_and(|id| {
                        self.texture(id)
                            .rgba
                            .chunks_exact(4)
                            .any(|pixel| pixel[3] < 255)
                    });
                let mut surface = PbrMaterial {
                    name: material.element.name.to_string(),
                    base_color: [r * factor, g * factor, b * factor, opacity],
                    alpha_mode: if translucent {
                        AlphaMode::Blend
                    } else {
                        AlphaMode::Opaque
                    },
                    metallic: scalar(&pbr.metalness, 0.0).clamp(0.0, 1.0),
                    roughness: scalar(&pbr.roughness, 0.65).clamp(0.0, 1.0),
                    emissive: emission.map(|v| v * energy),
                    base_color_texture,
                    emissive_texture,
                    normal_texture,
                    double_sided: material.features.double_sided.enabled,
                    unlit: material.features.unlit.enabled,
                    ..Default::default()
                };
                if let Some(settings) = &settings {
                    self.apply_rule(settings, &root, path, &mut surface, payload, inputs)?;
                }
                self.add_pbr_material(surface)
            };
            material_cache.insert(material.element.typed_id, id);
        }

        let mut nodes = Vec::with_capacity(scene.nodes.len());
        let mut skins = Vec::new();
        for node in &scene.nodes {
            let placement = if let Some(profile) = &profile {
                let Some(transform) = profile.placement(node)? else {
                    continue;
                };
                Some(transform)
            } else {
                None
            };
            let mut primitives = Vec::new();
            let mut skin = None;
            if let Some(mesh) = &node.mesh {
                // Profiles select a flattened assembly, without its skeleton.
                let deformer = mesh
                    .skin_deformers
                    .first()
                    .filter(|d| placement.is_none() && !d.clusters.is_empty());
                if let Some(deformer) = deformer {
                    skin = Some(skins.len());
                    skins.push(skin::skeleton(deformer, node)?);
                }
                let material_for = |slot: usize| -> Option<u32> {
                    node.materials
                        .get(slot)
                        .or_else(|| mesh.materials.get(slot))
                        .map(|material| material.element.typed_id)
                };
                for part in &mesh.material_parts {
                    let Some(mut part_mesh) = fbx_mesh_part(mesh, part, deformer.map(|d| &**d))?
                    else {
                        continue;
                    };
                    if placement.is_some_and(|matrix| matrix.determinant() < 0.0) {
                        for triangle in part_mesh.indices.chunks_exact_mut(3) {
                            triangle.swap(1, 2);
                        }
                    }
                    let mesh_id = self.add_model_mesh(part_mesh);
                    let material = material_for(part.index as usize)
                        .and_then(|typed| material_cache.get(&typed).copied())
                        .unwrap_or_else(|| {
                            *fallback.get_or_insert_with(|| {
                                self.add_pbr_material(PbrMaterial::default())
                            })
                        });
                    primitives.push(ModelPrimitive {
                        mesh: mesh_id,
                        material,
                    });
                }
            }
            if let Some(mesh_transform) = placement {
                nodes.push(ModelNode {
                    name: node.element.name.to_string(),
                    parent: None,
                    translation: Vec3::ZERO,
                    rotation: Quat::IDENTITY,
                    scale: Vec3::ONE,
                    mesh_transform,
                    primitives,
                    skin: None,
                    visible: true,
                    weights: Vec::new(),
                });
                continue;
            }
            let mut imported = model_node(node);
            imported.skin = skin;
            imported.primitives = primitives;
            nodes.push(imported);
        }
        ensure!(
            profile.is_none() || nodes.iter().any(|node| !node.primitives.is_empty()),
            "No mesh selected by the import profile of {}",
            path.display()
        );
        Ok(Model {
            name: String::new(),
            nodes,
            skins,
            animations: if profile.is_none() {
                animation::clips(scene)?
            } else {
                Vec::new()
            },
        })
    }

    fn fbx_texture(
        &mut self,
        model: &Path,
        root: &Path,
        file: &ufbx::Texture,
        srgb: bool,
        inputs: &mut FileInputs,
    ) -> Option<TextureId> {
        let bytes = if file.content.is_empty() {
            file.video
                .as_deref()
                .map_or(&[][..], |video| &video.content)
        } else {
            &file.content
        };
        if !bytes.is_empty() {
            let rgba = image::load_from_memory(bytes).ok()?.to_rgba8();
            let (width, height) = rgba.dimensions();
            return Some(self.add_texture(Texture {
                label: file.element.name.to_string(),
                width,
                height,
                rgba: rgba.into_raw(),
                srgb,
            }));
        }
        let parent = model.parent()?;
        let relative = file.relative_filename.replace('\\', "/");
        let candidate = track_file(inputs, &parent.join(relative))?;
        if !candidate.starts_with(root) || !candidate.is_file() {
            return None;
        }
        self.load_canonical_texture(candidate, srgb).ok()
    }
}

// Track missing files too so adding a nearer override invalidates a cached model.
fn nearest(
    root: &Path,
    model: &Path,
    name: &str,
    inputs: &mut FileInputs,
) -> Result<Option<PathBuf>> {
    for folder in model
        .ancestors()
        .skip(1)
        .take_while(|dir| dir.starts_with(root))
    {
        let file = folder.join(name);
        inputs.insert(file.clone());
        if file.try_exists()? {
            return input(root, file.strip_prefix(root)?, inputs).map(Some);
        }
    }
    Ok(None)
}

fn input(root: &Path, relative: &Path, inputs: &mut FileInputs) -> Result<PathBuf> {
    ensure!(
        crate::authoring::relative_asset(relative),
        "Expected a path relative to the asset root"
    );
    let file = track_file(inputs, &root.join(relative))
        .with_context(|| format!("Missing FBX input {}", relative.display()))?;
    ensure!(
        file.starts_with(root) && file.is_file(),
        "Invalid FBX input {}",
        relative.display()
    );
    Ok(file)
}

fn asset_root(path: &Path) -> PathBuf {
    path.ancestors()
        .skip(1)
        .find(|folder| {
            folder
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("assets"))
        })
        .map(Path::to_path_buf)
        .or_else(|| {
            crate::project::scene_project(path, None)
                .ok()
                .flatten()
                .map(|p| p.assets)
        })
        .or_else(|| path.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn model_node(node: &ufbx::Node) -> ModelNode {
    let t = node.local_transform;
    ModelNode {
        name: node.element.name.to_string(),
        parent: node.parent.as_ref().map(|p| p.element.typed_id as usize),
        translation: fbx_vector(t.translation),
        rotation: fbx_rotation(t.rotation),
        scale: fbx_vector(t.scale),
        mesh_transform: Mat4::IDENTITY,
        primitives: Vec::new(),
        skin: None,
        visible: node.visible || node.is_root,
        weights: Vec::new(),
    }
}

fn fbx_rotation(q: ufbx::Quat) -> Quat {
    Quat::from_xyzw(q.x as f32, q.y as f32, q.z as f32, q.w as f32).normalize()
}

fn fbx_matrix(m: ufbx::Matrix) -> Mat4 {
    Mat4::from_cols_array(&[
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
    ])
}

fn fbx_vector(value: ufbx::Vec3) -> Vec3 {
    Vec3::new(value.x as f32, value.y as f32, value.z as f32)
}

fn fbx_mesh_part(
    mesh: &ufbx::Mesh,
    part: &ufbx::MeshPart,
    deformer: Option<&ufbx::SkinDeformer>,
) -> Result<Option<ModelMesh>> {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut triangles = Vec::new();
    let mut lookup: HashMap<[u32; 4], u32> = HashMap::new();
    for &face_index in &part.face_indices {
        let face_index = face_index as usize;
        let Some(&face) = mesh.faces.get(face_index) else {
            bail!("FBX: invalid face index");
        };
        if face.num_indices < 3 || mesh.face_hole.get(face_index) == Some(&true) {
            continue;
        }
        let count = ufbx::triangulate_face_vec(&mut triangles, mesh, face) as usize * 3;
        for &corner in &triangles[..count] {
            let corner = corner as usize;
            let key = [
                mesh.vertex_position
                    .indices
                    .get(corner)
                    .copied()
                    .unwrap_or(u32::MAX),
                mesh.vertex_normal
                    .indices
                    .get(corner)
                    .copied()
                    .unwrap_or(u32::MAX),
                mesh.vertex_uv
                    .indices
                    .get(corner)
                    .copied()
                    .unwrap_or(u32::MAX),
                // Weights belong to a control point, not a face corner.
                mesh.vertex_indices[corner],
            ];
            let index = if let Some(index) = lookup.get(&key) {
                *index
            } else {
                let position = mesh
                    .vertex_position
                    .values
                    .get(key[0] as usize)
                    .map(|&value| fbx_vector(value))
                    .context("FBX: invalid vertex index")?;
                let normal = mesh
                    .vertex_normal
                    .values
                    .get(key[1] as usize)
                    .map(|&value| fbx_vector(value))
                    .and_then(Vec3::try_normalize)
                    .unwrap_or(Vec3::Y);
                if !position.is_finite() || !normal.is_finite() {
                    bail!("FBX: non-finite vertex data");
                }
                let uv = if mesh.vertex_uv.exists {
                    mesh.vertex_uv
                        .values
                        .get(key[2] as usize)
                        .map(|uv| [uv.x as f32, 1.0 - uv.y as f32])
                        .unwrap_or([0.0, 0.0])
                } else {
                    [0.0, 0.0]
                };
                let index = vertices.len() as u32;
                let (joints, weights) = skin::influences(deformer, key[3] as usize);
                vertices.push(ModelVertex {
                    position: position.to_array(),
                    normal: normal.to_array(),
                    uv,
                    joints,
                    weights,
                    color: [1.0, 1.0, 1.0, 1.0],
                });
                lookup.insert(key, index);
                index
            };
            indices.push(index);
        }
    }
    if indices.is_empty() {
        return Ok(None);
    }
    let radius = vertices
        .iter()
        .map(|vertex| Vec3::from_array(vertex.position).length())
        .fold(0.0f32, f32::max);
    Ok(Some(ModelMesh {
        vertices,
        indices,
        radius,
        morph_targets: Vec::new(),
        default_weights: Vec::new(),
    }))
}
