//! An embedded clip edit is a revision-checked operation on the model, never
//! a scene edit. Use the original container so unknown exporter data survives.
mod fbx;

use super::{paths, transfer};
use anyhow::{Context, Result, ensure};
use astrae_assets::files::ModelFormat;
use bevy_scene_format::{Revision, atomic_write};
use serde_json::value::RawValue;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

pub struct Removal {
    pub path: PathBuf,
    pub before: Revision,
    pub index: usize,
    pub name: String,
    pub count: usize,
}

pub struct Saved {
    pub removal: Removal,
    pub after: Revision,
    pub size: u64,
}

impl Removal {
    pub fn save(self, root: &Path) -> Result<(Saved, transfer::Lock)> {
        let root = root.canonicalize()?;
        let relative = self
            .path
            .strip_prefix(&root)
            .context("Модель находится вне проекта")?;
        let checked = paths::checked(
            &root,
            relative.to_str().context("Некорректный путь модели")?,
        )?;
        ensure!(root.join(checked) == self.path, "Путь модели изменился");
        let bytes = fs::read(&self.path)?;
        ensure!(
            Revision::of(&bytes) == self.before,
            "Модель изменилась на диске. Обновите ресурсы и выберите клип заново"
        );
        let format = ModelFormat::of_path(&self.path).context("Неизвестный формат модели")?;
        let edited = match format {
            ModelFormat::Glb => glb(&bytes, &self)?,
            ModelFormat::Fbx => fbx::remove(&bytes, &self)?,
        };
        let lock = transfer::Lock::idle(&root)?;
        paths::checked(&root, &relative.to_string_lossy())?;
        if format == ModelFormat::Glb {
            ensure!(
                !self.path.with_extension("editdata").try_exists()?,
                "Модель связана с .editdata. Удаление нарушит связь файлов"
            );
        }
        let after = atomic_write(&self.path, &edited, self.before)
            .context("Не удалось сохранить модель. Обновите ресурсы")?;
        Ok((
            Saved {
                removal: self,
                after,
                size: edited.len() as u64,
            },
            lock,
        ))
    }
}

fn glb(input: &[u8], removal: &Removal) -> Result<Vec<u8>> {
    let word = |i: usize| -> Result<usize> {
        Ok(u32::from_le_bytes(input.get(i..i + 4).context("Неполный GLB")?.try_into()?) as usize)
    };
    ensure!(
        input.starts_with(b"glTF")
            && word(4)? == 2
            && word(8)? == input.len()
            && input.get(16..20) == Some(b"JSON"),
        "Некорректный заголовок GLB"
    );
    let end = 20usize
        .checked_add(word(12)?)
        .context("Слишком большой GLB")?;
    let json = input.get(20..end).context("Повреждён JSON модели")?;
    // Keep accessors and views: keys may also be used by another clip or a
    // vendor extension. Keep the exact numeric values and all following chunks.
    let mut document: BTreeMap<String, &RawValue> = serde_json::from_slice(json)?;
    let animations = document
        .remove("animations")
        .context("Нет анимаций в GLB")?;
    let mut clips: Vec<&RawValue> = serde_json::from_str(animations.get())?;
    ensure!(
        clips.len() == removal.count && removal.index < clips.len(),
        "Список анимаций изменился"
    );
    clips.remove(removal.index);
    let remaining = serde_json::value::to_raw_value(&clips)?;
    if !clips.is_empty() {
        document.insert("animations".into(), &remaining);
    }
    let mut out = input[..20].to_vec();
    serde_json::to_writer(&mut out, &document)?;
    out.resize(out.len().next_multiple_of(4), b' ');
    let size = u32::try_from(out.len() - 20)?;
    out[12..16].copy_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&input[end..]);
    let total = u32::try_from(out.len())?;
    out[8..12].copy_from_slice(&total.to_le_bytes());
    Ok(out)
}

#[cfg(test)]
#[path = "../../../../ai-tests/editor/checks/animation_files.rs"]
mod tests;
