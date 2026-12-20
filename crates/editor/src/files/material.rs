//! A project preset is a portable copy of one surface and its passes.
//! Scene links are deliberately local. Embedded maps bind to the receiving mesh.
use std::{
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
pub(super) use astrae_assets::materials::MATERIAL_LIMIT as LIMIT;
use astrae_assets::{
    files as project_files,
    materials::{MaterialFile, MaterialStack, ProjectMaterial, TextureSource},
};

pub fn read(root: &Path, relative: &Path) -> Result<MaterialStack> {
    Ok(ProjectMaterial::read(root, &MaterialFile::new(relative)?)?.material)
}

/// An explicit user action, independent of saving the surrounding scene.
/// The compare-and-replace protects edits in other tabs or editor windows.
pub(crate) fn publish(root: &Path, material: &MaterialStack) -> Result<MaterialStack> {
    crate::mcp::inspect::allow_write()?;
    let _lock = super::transfer::Lock::idle(root)?;
    let file = material
        .file
        .as_ref()
        .context("Материал не связан с файлом")?;
    let revision = file.edited_from.context("Локальных изменений нет")?;
    let target = file.resolve(root)?;
    let current = ProjectMaterial::read(root, file)?;
    ensure!(
        current.revision == revision,
        "Файл изменился. Сохраните копию или загрузите актуальную версию."
    );
    let bytes = ProjectMaterial::encode_for_project(root, material.clone())?;
    bevy_scene_format::atomic_write(
        &target,
        &bytes,
        bevy_scene_format::Revision::Content(revision),
    )
    .context("Не удалось обновить общий файл материала")?;
    Ok(MaterialStack::follow(file.clone()))
}

pub(crate) fn save(root: &Path, folder: &Path, material: MaterialStack) -> Result<PathBuf> {
    let name: String = material
        .base
        .name
        .chars()
        .take(40)
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let name = if name.trim().is_empty() || name == "default" {
        "Материал"
    } else {
        name.trim()
    };
    let relative = folder.join(format!("{name}.material3d"));
    let target = project_files::destination(root, &relative)?;
    let mut temporary =
        tempfile::NamedTempFile::new_in(target.parent().context("Нет папки назначения")?)?;
    temporary.write_all(&ProjectMaterial::encode_for_project(root, material)?)?;
    temporary.as_file().sync_all()?;
    super::operations::persist_copy(root, &relative, Some(temporary), 0)
}

pub(super) fn rewrite(data: &[u8], old: &Path, new: &Path) -> Result<Option<Vec<u8>>> {
    let mut preset = ProjectMaterial::decode(data)?;
    let mut changed = false;
    for source in preset.material.iter_mut().flat_map(|s| s.maps.values_mut()) {
        if let TextureSource::File { path, .. } = source
            && Path::new(path).starts_with(old)
        {
            *path = project_files::portable_asset_path(&super::mapped(Path::new(path), old, new))
                .context("Недопустимый путь к текстуре")?;
            changed = true;
        }
    }
    changed
        .then(|| ProjectMaterial::encode(preset.material))
        .transpose()
}
