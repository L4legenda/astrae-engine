//! Binary glTF geometry, materials, textures and animation clips.
use super::*;
struct GlbTextures<'a> {
    blob: &'a [u8],
    base: &'a Path,
    ids: HashMap<(usize, bool), TextureId>,
    inputs: &'a mut FileInputs,
}

impl Assets {
    pub(super) fn decode_glb(
        &mut self,
        path: &Path,
        bytes: &[u8],
        payload: ModelPayload,
        scene: Option<usize>,
        inputs: &mut FileInputs,
    ) -> Result<Model> {
        let sanitized = sanitize_glb(bytes);
        let document =
            gltf::Gltf::from_slice(sanitized.as_deref().unwrap_or(bytes)).context("parsing GLB")?;
        let blob = document
            .blob
            .as_deref()
            .context("expected a GLB binary chunk")?;
        ensure!(
            document.buffers().all(
                |buffer| matches!(buffer.source(), gltf::buffer::Source::Bin)
                    && buffer.length() <= blob.len()
            ),
            "expected embedded GLB geometry buffers"
        );
        let mut textures = GlbTextures {
            blob,
            base: path.parent().unwrap_or(Path::new(".")),
            ids: HashMap::new(),
            inputs,
        };
        let mut material_cache: HashMap<usize, PbrMaterialId> = HashMap::new();
        let default_material = self.add_pbr_material(PbrMaterial::default());
        for material in document.materials() {
            let index = material.index().unwrap_or(0);
            let id = self.glb_material(&material, &mut textures, payload);
            material_cache.insert(index, id);
        }

        let mut parents: Vec<Option<usize>> = vec![None; document.nodes().count()];
        for node in document.nodes() {
            for child in node.children() {
                ensure!(
                    parents[child.index()].replace(node.index()).is_none(),
                    "GLB node has multiple parents"
                );
            }
        }
        let reachable = |mut pending: Vec<gltf::Node<'_>>| {
            let mut visited = vec![false; parents.len()];
            while let Some(node) = pending.pop() {
                if !std::mem::replace(&mut visited[node.index()], true) {
                    pending.extend(node.children());
                }
            }
            visited
        };
        let roots = document
            .nodes()
            .filter(|node| parents[node.index()].is_none())
            .collect();
        ensure!(
            reachable(roots).iter().all(|visited| *visited),
            "GLB node hierarchy contains a cycle"
        );
        // Exporters may leave orphaned mesh nodes outside the default scene.
        // Preserve node numbers for animation channels but never display those props.
        let scene = if let Some(index) = scene {
            Some(
                document
                    .scenes()
                    .nth(index)
                    .with_context(|| format!("No Scene{index} in {}", path.display()))?,
            )
        } else {
            document
                .default_scene()
                .or_else(|| document.scenes().next())
        };
        let visible = scene.map(|scene| reachable(scene.nodes().collect()));

        let mut nodes = Vec::with_capacity(document.nodes().len());
        for node in document.nodes() {
            let (translation, rotation, scale) = node.transform().decomposed();
            let mut primitives = Vec::new();
            let mut mesh_weights: Vec<f32> = Vec::new();
            if let Some(mesh) = node.mesh() {
                if let Some(weights) = mesh.weights() {
                    mesh_weights = weights.to_vec();
                }
                for primitive in mesh.primitives() {
                    ensure!(
                        primitive.mode() == gltf::mesh::Mode::Triangles,
                        "GLB {}: unsupported primitive mode",
                        path.display()
                    );
                    let reader = primitive.reader(|_| Some(blob));
                    let Some(positions) = reader.read_positions() else {
                        continue;
                    };
                    let positions: Vec<[f32; 3]> = positions.collect();
                    let normals: Option<Vec<[f32; 3]>> =
                        reader.read_normals().map(|normals| normals.collect());
                    let uvs: Option<Vec<[f32; 2]>> = reader
                        .read_tex_coords(0)
                        .map(|uvs| uvs.into_f32().collect());
                    let uv2: Option<Vec<[f32; 2]>> =
                        reader.read_tex_coords(1).map(|v| v.into_f32().collect());
                    let colors: Option<Vec<[f32; 4]>> =
                        reader.read_colors(0).map(|v| v.into_rgba_f32().collect());
                    let joints: Option<Vec<[u16; 4]>> = reader
                        .read_joints(0)
                        .map(|joints| joints.into_u16().collect());
                    let weights: Option<Vec<[f32; 4]>> = reader
                        .read_weights(0)
                        .map(|weights| weights.into_f32().collect());
                    let indices: Vec<u32> = reader
                        .read_indices()
                        .map(|indices| indices.into_u32().collect())
                        .unwrap_or_else(|| (0..positions.len() as u32).collect());
                    ensure!(
                        !positions.is_empty()
                            && positions.iter().all(|p| Vec3::from_array(*p).is_finite())
                            && !indices.is_empty()
                            && indices.len().is_multiple_of(3)
                            && indices
                                .iter()
                                .all(|&index| (index as usize) < positions.len()),
                        "GLB {}: invalid triangle geometry",
                        path.display()
                    );
                    let mut vertices = Vec::with_capacity(positions.len());
                    for (index, position) in positions.iter().enumerate() {
                        let normal = normals
                            .as_ref()
                            .and_then(|normals| normals.get(index))
                            .map(|normal| Vec3::from_array(*normal).normalize_or_zero())
                            .filter(|normal| normal.length_squared() > 0.5)
                            .unwrap_or(Vec3::Y);
                        let uv = uvs
                            .as_ref()
                            .and_then(|uvs| uvs.get(index))
                            .copied()
                            .unwrap_or([0.0, 0.0]);
                        let mut joint = joints
                            .as_ref()
                            .and_then(|joints| joints.get(index))
                            .copied()
                            .unwrap_or([0; 4]);
                        let mut weight = weights
                            .as_ref()
                            .and_then(|weights| weights.get(index))
                            .copied()
                            .unwrap_or([1.0, 0.0, 0.0, 0.0]);
                        let sum: f32 = weight.iter().sum();
                        if sum > 1e-6 {
                            for value in &mut weight {
                                *value /= sum;
                            }
                        } else {
                            weight = [1.0, 0.0, 0.0, 0.0];
                            joint = [0; 4];
                        }
                        vertices.push(ModelVertex {
                            position: *position,
                            normal: normal.to_array(),
                            uv,
                            joints: joint,
                            weights: weight,
                            color: colors
                                .as_ref()
                                .and_then(|v| v.get(index))
                                .copied()
                                .unwrap_or([1.; 4]),
                        });
                    }
                    if normals.is_none() {
                        compute_normals(&mut vertices, &indices);
                    }
                    let morph_targets: Vec<MorphTarget> = primitive
                        .reader(|_| Some(blob))
                        .read_morph_targets()
                        .map(|(positions, normals, _tangents)| {
                            let positions: Vec<[f32; 3]> =
                                positions.map(|values| values.collect()).unwrap_or_default();
                            let normals: Vec<[f32; 3]> =
                                normals.map(|values| values.collect()).unwrap_or_default();
                            let normals = if normals.len() == positions.len() {
                                normals
                            } else {
                                vec![[0.0; 3]; positions.len()]
                            };
                            MorphTarget { positions, normals }
                        })
                        .collect();
                    let radius = vertices
                        .iter()
                        .map(|vertex| Vec3::from_array(vertex.position).length())
                        .fold(0.0f32, f32::max);
                    let default_weights = if mesh_weights.len() == morph_targets.len() {
                        mesh_weights.clone()
                    } else {
                        vec![0.0; morph_targets.len()]
                    };
                    let mesh = self.add_model_mesh(ModelMesh {
                        vertices,
                        indices,
                        radius,
                        morph_targets,
                        default_weights,
                    });
                    if let Some(uv2) = uv2 {
                        self.set_secondary_uvs(mesh, uv2);
                    }
                    let material = primitive
                        .material()
                        .index()
                        .and_then(|index| material_cache.get(&index).copied())
                        .unwrap_or(default_material);
                    primitives.push(ModelPrimitive { mesh, material });
                }
            }
            let target_count = primitives
                .iter()
                .map(|primitive| self.model_mesh(primitive.mesh).morph_targets.len())
                .max()
                .unwrap_or(0);
            let mut weights = if node
                .weights()
                .is_some_and(|node_weights| node_weights.len() == target_count && target_count > 0)
            {
                node.weights()
                    .map(|values| values.to_vec())
                    .unwrap_or_default()
            } else if mesh_weights.len() == target_count {
                mesh_weights.clone()
            } else {
                vec![0.0; target_count]
            };
            if weights.len() != target_count {
                weights.resize(target_count, 0.0);
            }
            nodes.push(ModelNode {
                name: node.name().unwrap_or_default().to_owned(),
                parent: parents.get(node.index()).copied().flatten(),
                translation: Vec3::from_array(translation),
                rotation: Quat::from_array(rotation).normalize(),
                scale: Vec3::from_array(scale),
                mesh_transform: Mat4::IDENTITY,
                primitives,
                skin: node.skin().map(|skin| skin.index()),
                visible: visible.as_ref().is_none_or(|nodes| nodes[node.index()]),
                weights,
            });
        }

        let mut skins = Vec::new();
        for skin in document.skins() {
            let joints: Vec<usize> = skin.joints().map(|node| node.index()).collect();
            let reader = skin.reader(|_| Some(blob));
            let inverse_bind: Vec<Mat4> = reader
                .read_inverse_bind_matrices()
                .map(|matrices| {
                    matrices
                        .map(|matrix| Mat4::from_cols_array_2d(&matrix))
                        .collect()
                })
                .unwrap_or_else(|| vec![Mat4::IDENTITY; joints.len()]);
            skins.push(ModelSkin {
                joints,
                inverse_bind,
            });
        }

        let mut animations = Vec::new();
        for animation in document.animations() {
            let mut channels = Vec::new();
            for channel in animation.channels() {
                let node = channel.target().node().index();
                let reader = channel.reader(|_| Some(blob));
                let Some(times) = reader.read_inputs() else {
                    continue;
                };
                let times: Vec<f32> = times.collect();
                let interpolation = match channel.sampler().interpolation() {
                    gltf::animation::Interpolation::Linear => AnimationInterpolation::Linear,
                    gltf::animation::Interpolation::Step => AnimationInterpolation::Step,
                    gltf::animation::Interpolation::CubicSpline => AnimationInterpolation::Linear,
                };
                let cubic = channel.sampler().interpolation()
                    == gltf::animation::Interpolation::CubicSpline;

                let Some(outputs) = reader.read_outputs() else {
                    continue;
                };
                let values = match outputs {
                    gltf::animation::util::ReadOutputs::Translations(values) => {
                        AnimationValues::Translations(pick(
                            values.map(Vec3::from_array).collect(),
                            cubic,
                        ))
                    }
                    gltf::animation::util::ReadOutputs::Rotations(rotations) => {
                        AnimationValues::Rotations(pick(
                            rotations
                                .into_f32()
                                .map(|rotation| Quat::from_array(rotation).normalize())
                                .collect(),
                            cubic,
                        ))
                    }
                    gltf::animation::util::ReadOutputs::Scales(values) => {
                        AnimationValues::Scales(pick(values.map(Vec3::from_array).collect(), cubic))
                    }
                    gltf::animation::util::ReadOutputs::MorphTargetWeights(weights) => {
                        let target_count =
                            nodes.get(node).map(|node| node.weights.len()).unwrap_or(0);
                        if target_count == 0 {
                            continue;
                        }
                        let flat: Vec<f32> = weights.into_f32().collect();
                        let values: Vec<Vec<f32>> = flat
                            .chunks(target_count)
                            .map(|chunk| chunk.to_vec())
                            .collect();
                        AnimationValues::Weights(pick(values, cubic))
                    }
                };
                channels.push(AnimationChannel {
                    node,
                    times,
                    values,
                    interpolation,
                });
            }
            animations.push(ModelAnimation {
                name: animation.name().unwrap_or_default().to_owned(),
                channels,
            });
        }

        Ok(Model {
            name: String::new(),
            nodes,
            skins,
            animations,
        })
    }

    fn glb_material(
        &mut self,
        material: &gltf::Material<'_>,
        textures: &mut GlbTextures<'_>,
        payload: ModelPayload,
    ) -> PbrMaterialId {
        let pbr = material.pbr_metallic_roughness();
        let base_factor = pbr.base_color_factor();
        let mut base_color_texture = None;
        let mut metallic_roughness_texture = None;
        let mut emissive_texture = None;
        let mut normal_texture = None;
        if payload != ModelPayload::Geometry {
            if let Some(info) = pbr.base_color_texture() {
                base_color_texture = self.glb_texture(&info.texture(), true, textures);
            }
            if let Some(info) = pbr.metallic_roughness_texture() {
                metallic_roughness_texture = self.glb_texture(&info.texture(), false, textures);
            }
            if let Some(info) = material.emissive_texture() {
                emissive_texture = self.glb_texture(&info.texture(), true, textures);
            }
            if let Some(info) = material.normal_texture() {
                normal_texture = self.glb_texture(&info.texture(), false, textures);
            }
        }
        let alpha_mode = match material.alpha_mode() {
            gltf::material::AlphaMode::Opaque => AlphaMode::Opaque,
            gltf::material::AlphaMode::Mask => AlphaMode::Mask,
            gltf::material::AlphaMode::Blend => AlphaMode::Blend,
        };
        let emissive_factor = material.emissive_factor();
        let emissive_strength = material.emissive_strength().unwrap_or(1.0);
        self.add_pbr_material(PbrMaterial {
            name: material.name().unwrap_or_default().to_owned(),
            base_color: base_factor,
            metallic: pbr.metallic_factor(),
            roughness: pbr.roughness_factor().clamp(0.04, 1.0),
            reflectance: 0.5,
            emissive: Vec3::from_array(emissive_factor)
                .to_array()
                .map(|v| v * emissive_strength),
            base_color_texture,
            back_face_texture: None,
            metallic_roughness_texture,
            emissive_texture,
            normal_texture,
            alpha_mode,
            double_sided: material.double_sided(),
            unlit: material.unlit(),
            tile_grid: None,
            print_filter: false,
            hover_border_width: 0.0,
            woven_pattern: false,
            cloth_threads: 0.0,
            diffuse_fill: None,
        })
    }

    fn glb_texture(
        &mut self,
        texture: &gltf::Texture<'_>,
        srgb: bool,
        textures: &mut GlbTextures<'_>,
    ) -> Option<TextureId> {
        let index = texture.index();
        if let Some(id) = textures.ids.get(&(index, srgb)) {
            return Some(*id);
        }
        let image = texture.source();
        let label = image
            .name()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("texture {index}"));
        let id = match image.source() {
            gltf::image::Source::View { view, .. } => {
                let buffer = view.buffer();
                if !matches!(buffer.source(), gltf::buffer::Source::Bin) {
                    return None;
                }
                let start = view.offset();
                let end = start + view.length();
                let bytes = textures.blob.get(start..end)?;
                let rgba = image::load_from_memory(bytes).ok()?.to_rgba8();
                let (width, height) = rgba.dimensions();
                self.add_texture(Texture {
                    label,
                    width,
                    height,
                    rgba: rgba.into_raw(),
                    srgb,
                })
            }
            gltf::image::Source::Uri { uri, .. } => {
                let relative = uri.replace("%20", " ");
                let path = track_file(textures.inputs, &textures.base.join(relative))?;
                self.load_canonical_texture(path, srgb).ok()?
            }
        };
        textures.ids.insert((index, srgb), id);
        Some(id)
    }
}
/// Remove vendor-specific vertex attributes (for example Godot's
/// `_CLOTH_CLEARANCE`) that strict glTF readers reject. Standard attributes are
/// kept untouched; `None` means the file did not need rewriting.
pub(super) fn sanitize_glb(bytes: &[u8]) -> Option<Vec<u8>> {
    fn scrub(attributes: &mut serde_json::Map<String, serde_json::Value>, changed: &mut bool) {
        attributes.retain(|key, _| {
            let keep = matches!(key.as_str(), "POSITION" | "NORMAL" | "TANGENT")
                || key.starts_with("TEXCOORD_")
                || key.starts_with("COLOR_")
                || key.starts_with("JOINTS_")
                || key.starts_with("WEIGHTS_");
            if !keep {
                *changed = true;
            }
            keep
        });
    }
    if bytes.len() < 20 || &bytes[0..4] != b"glTF" {
        return None;
    }
    let json_length = u32::from_le_bytes(bytes[12..16].try_into().ok()?) as usize;
    let json_type = u32::from_le_bytes(bytes[16..20].try_into().ok()?);
    if json_type != 0x4E4F_534A || 20 + json_length > bytes.len() {
        return None;
    }
    let mut value: serde_json::Value = serde_json::from_slice(&bytes[20..20 + json_length]).ok()?;
    let mut changed = false;
    for mesh in value.get_mut("meshes")?.as_array_mut()? {
        let Some(primitives) = mesh.get_mut("primitives").and_then(|p| p.as_array_mut()) else {
            continue;
        };
        for primitive in primitives {
            if let Some(attributes) = primitive
                .get_mut("attributes")
                .and_then(|a| a.as_object_mut())
            {
                scrub(attributes, &mut changed);
            }
            if let Some(targets) = primitive.get_mut("targets").and_then(|t| t.as_array_mut()) {
                for target in targets {
                    if let Some(attributes) = target.as_object_mut() {
                        scrub(attributes, &mut changed);
                    }
                }
            }
        }
    }
    if !changed {
        return None;
    }
    let mut json = serde_json::to_vec(&value).ok()?;
    let padding = (4 - json.len() % 4) % 4;
    json.extend(std::iter::repeat_n(b' ', padding));
    let rest = &bytes[20 + json_length..];
    let total = 12 + 8 + json.len() + rest.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&bytes[0..4]);
    out.extend_from_slice(&bytes[4..8]);
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(rest);
    Some(out)
}

fn compute_normals(vertices: &mut [ModelVertex], indices: &[u32]) {
    let mut normals = vec![Vec3::ZERO; vertices.len()];
    for triangle in indices.chunks_exact(3) {
        let [a, b, c] = [
            triangle[0] as usize,
            triangle[1] as usize,
            triangle[2] as usize,
        ];
        if a >= vertices.len() || b >= vertices.len() || c >= vertices.len() {
            continue;
        }
        let pa = Vec3::from_array(vertices[a].position);
        let pb = Vec3::from_array(vertices[b].position);
        let pc = Vec3::from_array(vertices[c].position);
        let normal = (pb - pa).cross(pc - pa);
        normals[a] += normal;
        normals[b] += normal;
        normals[c] += normal;
    }
    for (vertex, normal) in vertices.iter_mut().zip(normals) {
        let normal = normal.try_normalize().unwrap_or(Vec3::Y);
        vertex.normal = normal.to_array();
    }
}
