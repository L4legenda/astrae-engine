//! Conversion of external mesh and paint files into project resources.
use super::*;
use crate::files::{operations, paths, transfer};
use anyhow::Context;
use astrae_assets::files as kinds;
use bevy_scene_format::read_limited;
use glam::{Mat4, Vec4};
use std::{
    collections::{BTreeSet, HashMap},
    fs,
    io::Cursor,
};

pub(super) mod paint;

fn extension(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}

pub fn convertible(path: &Path, editable: bool) -> bool {
    match extension(path).as_str() {
        "obj" | "spp" | "mpp" => true,
        "fbx" => editable,
        _ => false,
    }
}

pub fn run(
    root: &Path,
    folder: &Path,
    source: &Path,
    editable: bool,
) -> Result<(PathBuf, Vec<String>)> {
    ensure!(
        source.symlink_metadata()?.is_file(),
        "Перетащите обычный файл"
    );
    let source = source.canonicalize()?;
    let relative = folder.join(source.file_name().context("Отсутствует имя файла")?);
    paths::checked(root, &relative.to_string_lossy())?;
    let ext = extension(&source);
    if convertible(&source, editable) {
        let model = match ext.as_str() {
            "spp" => paint::spp(&source)?,
            "mpp" => paint::mpp(&source)?,
            _ => mesh(&source, ext == "obj")?,
        };
        let (game, edit) = model.encode()?;
        let _lock = transfer::Lock::idle(root)?;
        let path = pair::publish(root, &relative.with_extension("glb"), &game, &edit, Some(0))?;
        return Ok((path, model.warnings));
    }
    let textures = (ext == "fbx").then(|| fbx_textures(&source));
    let _lock = transfer::Lock::idle(root)?;
    let path = operations::import_file(root, folder, &source)?;
    let mut notes = vec![];
    if let Some(textures) = textures {
        match textures {
            Ok(paths) => {
                for name in paths {
                    if let Err(e) =
                        copy_texture(root, folder, source.parent().unwrap(), Path::new(&name))
                    {
                        notes.push(format!("Текстура {name} · {e:#}"));
                    }
                }
            }
            Err(e) => notes.push(format!("Не удалось проверить текстуры · {e:#}")),
        }
    }
    Ok((path, notes))
}

fn options<'a>(format: ufbx::FileFormat) -> ufbx::LoadOpts<'a> {
    ufbx::LoadOpts {
        file_format: format,
        temp_allocator: ufbx::AllocatorOpts {
            memory_limit: pair::LIMIT,
            ..Default::default()
        },
        result_allocator: ufbx::AllocatorOpts {
            memory_limit: pair::LIMIT,
            ..Default::default()
        },
        node_depth_limit: 256,
        ignore_animation: true,
        load_external_files: false,
        generate_missing_normals: true,
        normalize_normals: true,
        use_blender_pbr_material: true,
        geometry_transform_handling: ufbx::GeometryTransformHandling::HelperNodes,
        inherit_mode_handling: ufbx::InheritModeHandling::HelperNodes,
        space_conversion: ufbx::SpaceConversion::AdjustTransforms,
        target_axes: ufbx::axes_right_handed_y_up(),
        target_unit_meters: 1.,
        ..Default::default()
    }
}

fn fbx_textures(path: &Path) -> Result<BTreeSet<String>> {
    let data = read_limited(path, pair::LIMIT)?;
    let root = ufbx::load_memory(
        &data,
        ufbx::LoadOpts {
            ignore_geometry: true,
            ..options(ufbx::FileFormat::Fbx)
        },
    )
    .map_err(|e| anyhow::anyhow!("FBX · {}", e.description))?;
    let scene: &ufbx::Scene = &root;
    Ok(scene
        .textures
        .iter()
        .filter(|t| t.content.is_empty() && t.video.as_deref().is_none_or(|v| v.content.is_empty()))
        .map(|t| t.relative_filename.replace('\\', "/"))
        .filter(|p| !p.is_empty())
        .collect())
}

fn safe_texture(parent: &Path, path: &Path) -> Result<PathBuf> {
    let normalized: PathBuf = path
        .components()
        .filter(|c| !matches!(c, std::path::Component::CurDir))
        .collect();
    ensure!(
        kinds::portable_asset_path(&normalized).is_some()
            && kinds::relevant(&normalized)
            && (kinds::is_image(&normalized)
                || matches!(
                    extension(path).as_str(),
                    "tif" | "tiff" | "dds" | "exr" | "hdr"
                )),
        "Не поддерживается путь к текстуре"
    );
    let source = parent.join(&normalized).canonicalize()?;
    ensure!(
        source.starts_with(parent) && source.is_file(),
        "Текстура вне папки модели"
    );
    Ok(source)
}

fn copy_texture(root: &Path, folder: &Path, parent: &Path, name: &Path) -> Result<()> {
    let source = safe_texture(parent, name)?;
    let mut dest = folder.to_owned();
    for component in name.parent().unwrap_or(Path::new("")).components() {
        if matches!(component, std::path::Component::CurDir) {
            continue;
        }
        dest.push(component);
        paths::checked(root, &dest.to_string_lossy())?;
        let dir = root.join(&dest);
        if !dir.exists() {
            fs::create_dir(&dir)?;
        }
        ensure!(dir.symlink_metadata()?.is_dir(), "Ожидалась папка текстур");
    }
    dest.push(name.file_name().context("Текстура без имени")?);
    paths::checked(root, &dest.to_string_lossy())?;
    let target = kinds::destination(root, &dest)?;
    if target == source {
        return Ok(());
    }
    let bytes = read_limited(&source, 128 << 20)?;
    if target.exists() {
        ensure!(
            read_limited(&target, 128 << 20)? == bytes,
            "Существующая текстура отличается, файл пропущен"
        );
    } else {
        crate::files::atomic_create(&target, &bytes)?;
    }
    Ok(())
}

fn mesh(path: &Path, obj: bool) -> Result<Model> {
    let data = read_limited(path, pair::LIMIT)?;
    let folder = path.parent().context("Нет папки модели")?;
    let mut mtl_dir = folder.to_owned();
    let mut skipped = vec![];
    let mut open_mtl = |name: &str, info: &ufbx::OpenFileInfo| {
        if info.type_ != ufbx::OpenFileType::ObjMtl {
            return None;
        }
        let p = folder
            .join(name.replace('\\', "/"))
            .canonicalize()
            .ok()
            .filter(|p| {
                p.starts_with(folder)
                    && extension(p) == "mtl"
                    && p.is_file()
                    && p.metadata().is_ok_and(|m| m.len() <= 16 << 20)
            });
        let Some(p) = p else {
            skipped.push(format!("Не удалось загрузить материал {name}"));
            return None;
        };
        mtl_dir = p.parent()?.to_owned();
        Some(ufbx::Stream::File(fs::File::open(p).ok()?))
    };
    let scene = ufbx::load_memory(
        &data,
        ufbx::LoadOpts {
            filename: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .as_ref()
                .into(),
            load_external_files: obj,
            ignore_missing_external_files: true,
            open_file_cb: ufbx::OpenFileCb::Mut(&mut open_mtl),
            ..options(if obj {
                ufbx::FileFormat::Obj
            } else {
                ufbx::FileFormat::Fbx
            })
        },
    )
    .map_err(|e| anyhow::anyhow!("Ошибка чтения модели · {}", e.description))?;
    let scene: &ufbx::Scene = &scene;
    let mut model = Model {
        warnings: skipped,
        ..Default::default()
    };
    let mut total = 0usize;
    let mut parts = HashMap::new();
    let mut triangles = vec![];
    let mut images = HashMap::new();
    for node in &scene.nodes {
        let Some(mesh) = &node.mesh else { continue };
        let m = node.geometry_to_world;
        let matrix = Mat4::from_cols(
            Vec4::new(m.m00 as f32, m.m10 as f32, m.m20 as f32, 0.),
            Vec4::new(m.m01 as f32, m.m11 as f32, m.m21 as f32, 0.),
            Vec4::new(m.m02 as f32, m.m12 as f32, m.m22 as f32, 0.),
            Vec4::new(m.m03 as f32, m.m13 as f32, m.m23 as f32, 1.),
        );
        let normal_matrix = matrix.inverse().transpose();
        ensure!(
            normal_matrix.is_finite(),
            "Вырожденное преобразование модели"
        );
        parts.clear();
        let mut missing = false;
        for (index, face) in mesh.faces.iter().copied().enumerate() {
            if face.num_indices < 3 || mesh.face_hole.get(index) == Some(&true) {
                continue;
            }
            ensure!(face.num_indices <= 4096, "В грани более 4096 углов");
            let slot = mesh.face_material.get(index).copied().unwrap_or_default() as usize;
            ensure!(
                model.parts.len() < 65536,
                "Слишком много отдельных частей модели"
            );
            let id = *parts.entry(slot).or_insert_with(|| {
                let mut part = Part::new(&node.element.name);
                if part.name.is_empty() {
                    part.name = path.file_stem().unwrap().to_string_lossy().into_owned();
                }
                if let Some(mat) = node
                    .materials
                    .get(slot)
                    .or_else(|| mesh.materials.get(slot))
                {
                    material(&mut model, &mut part, mat, &mut images, &mtl_dir, folder);
                }
                model.parts.push(part);
                model.parts.len() - 1
            });
            let part = &mut model.parts[id];
            let count = ufbx::triangulate_face_vec(&mut triangles, mesh, face) as usize * 3;
            total += count;
            ensure!(total <= 2_000_000, "В модели больше 2 млн углов");
            for tri in triangles[..count].chunks_exact(3) {
                let mut vertices = [Vertex {
                    point: Vec3::ZERO,
                    normal: Vec3::ZERO,
                    uv: Vec2::ZERO,
                }; 3];
                let mut has_uv = true;
                for (v, &corner) in vertices.iter_mut().zip(tri) {
                    let corner = corner as usize;
                    let p = mesh.vertex_position[corner];
                    v.point =
                        matrix.transform_point3(Vec3::new(p.x as f32, p.y as f32, p.z as f32));
                    if mesh.vertex_normal.exists {
                        let n = mesh.vertex_normal[corner];
                        v.normal = normal_matrix
                            .transform_vector3(Vec3::new(n.x as f32, n.y as f32, n.z as f32))
                            .normalize_or_zero();
                    }
                    if let Some(uv) = mesh
                        .vertex_uv
                        .indices
                        .get(corner)
                        .and_then(|&i| mesh.vertex_uv.values.get(i as usize))
                    {
                        v.uv = Vec2::new(uv.x as f32, 1. - uv.y as f32);
                    } else {
                        has_uv = false;
                    }
                }
                let [a, b, c] = vertices;
                let Some(normal) = (b.point - a.point).cross(c.point - a.point).try_normalize()
                else {
                    continue;
                };
                let first = part.vertices.len() as u32;
                if !has_uv || (b.uv - a.uv).perp_dot(c.uv - a.uv).abs() < 1e-12 {
                    missing = true;
                    let axis = normal.abs().max_position();
                    for v in &mut vertices {
                        v.uv = Vec2::new(v.point[(axis + 1) % 3], -v.point[(axis + 2) % 3]);
                    }
                }
                for mut v in vertices {
                    if v.normal == Vec3::ZERO {
                        v.normal = normal;
                    }
                    part.vertices.push(v);
                }
                part.face(first, first + 1, first + 2);
            }
        }
        if missing {
            model.warnings.push(format!(
                "{} · для граней без UV применена плоская проекция",
                node.element.name
            ));
        }
    }
    model.parts.retain(|p| !p.indices.is_empty());
    ensure!(!model.parts.is_empty(), "В модели нет видимой геометрии");
    Ok(model)
}

fn decode_image(bytes: Vec<u8>) -> Result<image::DynamicImage> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(256 << 20);
    reader.limits(limits);
    Ok(reader.decode()?)
}

fn material(
    model: &mut Model,
    part: &mut Part,
    mat: &ufbx::Material,
    cache: &mut HashMap<u32, usize>,
    mtl: &Path,
    folder: &Path,
) {
    let pbr = &mat.pbr;
    let base = if pbr.base_color.has_value {
        &pbr.base_color
    } else {
        &mat.fbx.diffuse_color
    };
    if base.has_value {
        let v = base.value_vec4;
        part.color = [v.x as f32, v.y as f32, v.z as f32, 1.].map(|n| n.clamp(0., 1.));
    }
    if pbr.roughness.has_value {
        part.rough = (pbr.roughness.value_vec4.x as f32).clamp(0., 1.);
    }
    if pbr.metalness.has_value {
        part.metal = (pbr.metalness.value_vec4.x as f32).clamp(0., 1.);
    }
    let Some(tex) = pbr
        .base_color
        .texture
        .as_deref()
        .or(mat.fbx.diffuse_color.texture.as_deref())
    else {
        return;
    };
    let id = tex.element.typed_id;
    if let Some(&index) = cache.get(&id) {
        part.texture = Some(index);
        return;
    }
    let from = tex.relative_filename.replace('\\', "/");
    let read = || -> Result<Vec<u8>> {
        let used: usize = model.images.iter().map(Vec::len).sum();
        ensure!(
            used < pair::LIMIT && tex.content.len() <= 128 << 20,
            "Слишком много данных текстур"
        );
        let bytes = if tex.content.is_empty() {
            let source = safe_texture(mtl, Path::new(&from))
                .or_else(|_| safe_texture(folder, Path::new(&from)))?;
            read_limited(&source, 128 << 20)?
        } else {
            tex.content.to_vec()
        };
        let mut result = Cursor::new(Vec::new());
        decode_image(bytes)?.write_to(&mut result, image::ImageFormat::Png)?;
        ensure!(
            result.position() <= (pair::LIMIT - used) as u64,
            "Текстуры модели превышают 512 МБ"
        );
        Ok(result.into_inner())
    };
    match read() {
        Ok(bytes) => {
            part.texture = Some(model.images.len());
            if !base.has_value {
                part.color = [1.; 4];
            }
            cache.insert(id, model.images.len());
            model.images.push(bytes);
        }
        Err(error) => model.warnings.push(format!("Текстура {from} · {error:#}")),
    }
}
