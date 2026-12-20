//! Bevy Editor stores the editable document next to the runtime GLB.
//! Never associate a sidecar by name alone. Keep unknown JSON fields byte-for-byte.
use std::{
    fs, io,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use astrae_assets::files::{destination, is_glb, portable_asset_path, relevant};
use base64::{Engine, engine::general_purpose::STANDARD};
use bevy_scene_format::{content_digest, read_limited};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const LIMIT: usize = 512 << 20;

#[derive(Serialize, Deserialize)]
struct Span {
    editable_offset: usize,
    game_offset: usize,
    len: usize,
}

#[derive(Serialize, Deserialize)]
struct EditData {
    version: u32,
    game_digest: [u8; 32],
    document: Value,
    editor_buffer: String,
    shared: Vec<Span>,
}

pub fn sidecar(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("editdata"))
}

pub fn encode(game: &[u8], document: Value, bin_len: usize, extra: &[u8]) -> Result<Vec<u8>> {
    let bytes = serde_json::to_vec(&EditData {
        version: 1,
        game_digest: content_digest(game),
        document,
        editor_buffer: STANDARD.encode(extra),
        shared: vec![Span {
            editable_offset: 0,
            game_offset: 0,
            len: bin_len,
        }],
    })?;
    ensure!(bytes.len() <= LIMIT, "Файл правок превышает 512 МБ");
    Ok(bytes)
}

fn validate(game: &[u8], edit: &[u8]) -> Result<()> {
    let data: EditData = serde_json::from_slice(edit).context("Повреждён .editdata")?;
    ensure!(
        data.version == 1 && data.game_digest == content_digest(game),
        "Версия или содержимое .editdata не соответствует модели"
    );
    let word = |p: usize| -> Result<usize> {
        Ok(u32::from_le_bytes(game.get(p..p + 4).context("Неполный GLB")?.try_into()?) as usize)
    };
    ensure!(
        game.starts_with(b"glTF") && word(4)? == 2 && word(8)? == game.len(),
        "Повреждён GLB"
    );
    let mut at = 12;
    let mut bin_len = 0;
    while at < game.len() {
        let size = word(at)?;
        if word(at + 4)? == 0x004e4942 {
            bin_len = size;
        }
        at = at
            .checked_add(8 + size)
            .context("Некорректный размер GLB")?;
        ensure!(at <= game.len(), "Неполный GLB");
    }
    ensure!(
        data.document["asset"]["version"] == "2.0",
        "Нет документа glTF в .editdata"
    );
    let mut end = 0;
    let mut available = STANDARD
        .decode(data.editor_buffer)
        .context("Повреждён буфер .editdata")?
        .len();
    for span in data.shared {
        ensure!(
            span.game_offset
                .checked_add(span.len)
                .is_some_and(|n| n <= bin_len)
                && (end..=end + available).contains(&span.editable_offset),
            "Повреждена ссылка на буфер модели"
        );
        available -= span.editable_offset - end;
        end = span.editable_offset + span.len;
        ensure!(end <= LIMIT, "Слишком большой буфер модели");
    }
    let length = data.document["buffers"][0]["byteLength"]
        .as_u64()
        .context("Не указана длина буфера .editdata")?;
    ensure!(
        end + available <= LIMIT && length <= (end + available) as u64,
        "Неверная длина буфера .editdata"
    );
    if let Some(views) = data.document.get("bufferViews") {
        for view in views
            .as_array()
            .context("Некорректный список буферов .editdata")?
        {
            let offset = view.get("byteOffset").map_or(Some(0), Value::as_u64);
            let size = view["byteLength"].as_u64();
            ensure!(
                view["buffer"] == 0
                    && offset
                        .zip(size)
                        .and_then(|(start, size)| start.checked_add(size))
                        .is_some_and(|end| end <= length),
                "Диапазон данных выходит за границы буфера .editdata"
            );
        }
    }
    Ok(())
}

/// Returns the original bytes, including any Bevy extensions we don't interpret.
pub fn read(model: &Path) -> Result<Option<(Vec<u8>, Vec<u8>)>> {
    if !is_glb(model) {
        return Ok(None);
    }
    let path = model.with_extension("editdata");
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => ensure!(other?.is_file(), "Ожидался обычный файл {}", path.display()),
    }
    Ok(Some(read_files(model, &path)?))
}

/// The two names may temporarily have different stems during rollback.
pub(super) fn read_files(model: &Path, path: &Path) -> Result<(Vec<u8>, Vec<u8>)> {
    for name in [model, path] {
        let meta = name.symlink_metadata()?;
        ensure!(
            meta.is_file() && !super::paths::is_link(&meta),
            "Ожидался обычный файл · {}",
            name.display()
        );
    }
    let game = read_limited(model, LIMIT)?;
    let edit = read_limited(path, LIMIT)?;
    validate(&game, &edit).with_context(|| format!("Проверьте {}", path.display()))?;
    Ok((game, edit))
}

pub fn free(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e.into()),
    }
}

// While either project link is being changed we retain both payloads in a
// private, same-volume slot. Recovery only ever creates missing files.
const MARKER: &str = ".astrae-engine/pending-model.json";

#[derive(Serialize, Deserialize)]
struct Pending {
    relative: PathBuf,
    slot: String,
}

impl Pending {
    fn files(&self, root: &Path) -> Result<[(PathBuf, PathBuf); 2]> {
        ensure!(
            relevant(&self.relative)
                && portable_asset_path(&self.relative).is_some()
                && is_glb(&self.relative),
            "Повреждён путь в журнале модели"
        );
        let id = uuid::Uuid::parse_str(&self.slot)?;
        let dir = root.join(".astrae-engine").join(format!("pair-{id}"));
        ensure!(
            dir.symlink_metadata()?.is_dir()
                && dir.canonicalize()?.parent()
                    == Some(root.canonicalize()?.join(".astrae-engine").as_path()),
            "Повреждена папка журнала модели"
        );
        super::paths::checked(root, &self.relative.to_string_lossy())?;
        let game = destination(root, &self.relative)?;
        let edit = game.with_extension("editdata");
        Ok([
            (dir.join("model.glb"), game),
            (dir.join("model.editdata"), edit),
        ])
    }
}

pub fn pending(root: &Path) -> bool {
    root.join(MARKER).symlink_metadata().is_ok()
}

pub fn recover(root: &Path) -> Result<()> {
    if !pending(root) {
        return Ok(());
    }
    let marker = root.join(MARKER);
    let meta = marker.symlink_metadata()?;
    ensure!(
        meta.is_file() && !super::paths::is_link(&meta),
        "Неверный журнал модели"
    );
    let record: Pending = serde_json::from_slice(&read_limited(&marker, 64 << 10)?)?;
    let files = record.files(root)?;
    let (game, edit) = read(&files[0].0)?.context("Неполная пара в журнале")?;
    for ((_, target), data) in files.iter().zip([game, edit]) {
        if !free(target)? {
            ensure!(
                target.symlink_metadata()?.is_file() && read_limited(target, LIMIT)? == data,
                "Конфликт при восстановлении модели · {}",
                target.display()
            );
        }
    }
    for (backup, target) in &files {
        if free(target)? {
            fs::hard_link(backup, target)?;
        }
    }
    clear(root, &files)
}

fn clear(root: &Path, files: &[(PathBuf, PathBuf); 2]) -> Result<()> {
    fs::remove_file(root.join(MARKER))?;
    for (backup, _) in files {
        let _ = fs::remove_file(backup);
    }
    let _ = fs::remove_dir(files[0].0.parent().unwrap());
    Ok(())
}

// The project lock cannot prevent changes made through Explorer.
fn unlink_if_unchanged(backup: &Path, target: &Path) -> io::Result<()> {
    if super::paths::is_link(&target.symlink_metadata()?)
        || !same_file::is_same_file(backup, target)?
    {
        return Err(io::Error::other(format!(
            "Файл был заменён · {}",
            target.display()
        )));
    }
    fs::remove_file(target)
}

/// All callers hold the project transfer lock. Hard links provide atomic
/// no-clobber publication and let a failed restore be retried from the trash.
pub fn commit(root: &Path, relative: &Path, payload: &Path, remove: bool) -> Result<()> {
    ensure!(
        !pending(root),
        "Сначала восстановите прерванную операцию с моделью"
    );
    let record = Pending {
        relative: relative.to_owned(),
        slot: uuid::Uuid::new_v4().to_string(),
    };
    let dir = root
        .join(".astrae-engine")
        .join(format!("pair-{}", record.slot));
    fs::create_dir(&dir)?;
    let files = record.files(root).inspect_err(|_| {
        let _ = fs::remove_dir(&dir);
    })?;
    let stage = (|| -> Result<()> {
        for ((backup, target), src) in files
            .iter()
            .zip([payload.to_path_buf(), payload.with_extension("editdata")])
        {
            ensure!(
                free(target)? == !remove,
                "Путь занят или изменился · {}",
                target.display()
            );
            ensure!(
                src.symlink_metadata()?.is_file(),
                "Нет файла модели · {}",
                src.display()
            );
            fs::hard_link(src, backup)?;
        }
        bevy_scene_format::atomic_create(&root.join(MARKER), &serde_json::to_vec(&record)?)?;
        Ok(())
    })();
    if let Err(error) = stage {
        // Publishing a journal can succeed even when syncing its parent
        // subsequently fails. Keep the files needed by recovery in that case.
        if !pending(root) {
            for (backup, _) in &files {
                let _ = fs::remove_file(backup);
            }
            let _ = fs::remove_dir(dir);
        }
        return Err(error);
    }
    for (i, (backup, target)) in files.iter().enumerate() {
        let change = if remove {
            unlink_if_unchanged(backup, target)
        } else {
            fs::hard_link(backup, target)
        };
        if let Err(error) = change {
            if i == 1 {
                let (first, path) = &files[0];
                if remove {
                    fs::hard_link(first, path)?;
                } else {
                    unlink_if_unchanged(first, path)?;
                }
            }
            clear(root, &files)?;
            return Err(error.into());
        }
    }
    clear(root, &files)
}

/// Publish both files under one free stem. The caller chooses whether to
/// append "— копия" on collision (import/duplicate) or require an exact name.
pub fn publish(
    root: &Path,
    relative: &Path,
    game: &[u8],
    edit: &[u8],
    first: Option<usize>,
) -> Result<PathBuf> {
    validate(game, edit)?;
    let staging = tempfile::tempdir_in(root.join(".astrae-engine"))?;
    let model = staging.path().join("model.glb");
    super::atomic_create(&model, game)?;
    super::atomic_create(&model.with_extension("editdata"), edit)?;
    for number in first.unwrap_or(0)..10_000 {
        let candidate = super::operations::copy_name(relative, number)?;
        let target = destination(root, &candidate)?;
        if free(&target)? && free(&target.with_extension("editdata"))? {
            commit(root, &candidate, &model, false)?;
            return Ok(candidate);
        }
        ensure!(first.is_some(), "Имя модели или файла правок уже занято");
    }
    anyhow::bail!("Не удалось подобрать имя для модели")
}
