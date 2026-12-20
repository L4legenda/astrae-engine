//! Recoverable publication for pairs of image files. The layer file is
//! replaced first. Until the original has also been published a backup can
//! reverse this single change. The project transfer lock serializes writers.
use super::transfer::Lock;
use anyhow::{Context, Result, ensure};
use astrae_assets::{
    files,
    images::{companion, is_document},
};
use astrae_paint::{Prepared, Version};
use bevy_scene_format::{Revision, atomic_write, content_digest};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

const JOURNAL: &str = ".astrae-engine/image-save.json";
const BACKUP: &str = ".astrae-engine/image-layers.backup";

#[derive(Serialize, Deserialize)]
struct Pair {
    source: PathBuf,
    before: Option<[u8; 32]>,
    layers_before: Option<[u8; 32]>,
    after: [u8; 32],
    layers_after: [u8; 32],
}

fn paths(root: &Path, relative: &Path) -> Result<(PathBuf, PathBuf)> {
    ensure!(
        files::is_image(relative)
            && !is_document(relative)
            && files::portable_asset_path(relative).is_some()
            && !files::is_ignored(relative),
        "Недопустимое имя изображения"
    );
    let source = files::destination(root, relative)?;
    let native = files::destination(root, &companion(relative))?;
    for path in [&source, &native] {
        if let Ok(meta) = path.symlink_metadata() {
            ensure!(meta.is_file(), "Изображение не является обычным файлом");
        }
    }
    Ok((source, native))
}

/// Both halves share a browser name. A standalone document must not
/// silently become the companion of an unrelated image, or vice versa.
pub(crate) fn occupied(path: &Path) -> bool {
    let exists = |p: &Path| p.exists() || p.is_symlink();
    if is_document(path) {
        exists(path)
            || astrae_assets::images::source_of(path)
                .as_deref()
                .is_some_and(exists)
    } else {
        exists(path) || exists(&companion(path))
    }
}

fn revision(hash: Option<[u8; 32]>) -> Revision {
    hash.map_or(Revision::Missing, Revision::Content)
}

pub(super) fn recover(root: &Path) -> Result<()> {
    let journal = root.join(JOURNAL);
    if !journal.try_exists()? {
        return Ok(());
    }
    let pair: Pair = serde_json::from_slice(&bevy_scene_format::read_limited(&journal, 64 << 10)?)?;
    let (source, native) = paths(root, &pair.source)?;
    let now = Revision::read(&native)?;
    if now == Revision::Content(pair.layers_after)
        && Revision::read(&source)? != Revision::Content(pair.after)
    {
        if let Some(before) = pair.layers_before {
            let bytes = fs::read(root.join(BACKUP))?;
            ensure!(
                content_digest(&bytes) == before,
                "Резервная копия слоёв повреждена"
            );
            atomic_write(&native, &bytes, now)?;
        } else {
            fs::remove_file(&native)?;
        }
    } else {
        ensure!(
            now == revision(pair.layers_before) || now == Revision::Content(pair.layers_after),
            "Слои {} изменились во время восстановления",
            pair.source.display()
        );
    }
    fs::remove_file(journal)?;
    let _ = fs::remove_file(root.join(BACKUP));
    Ok(())
}

fn write_pair(root: &Path, pair: Pair, source_data: &[u8], layer_data: &[u8]) -> Result<()> {
    let (source, native) = paths(root, &pair.source)?;
    let old = revision(pair.layers_before);
    ensure!(
        Revision::read(&source)? == revision(pair.before) && Revision::read(&native)? == old,
        "Изображение изменено другим приложением"
    );
    if pair.layers_before.is_some() {
        bevy_scene_format::atomic_replace_with(&root.join(BACKUP), |out| {
            std::io::copy(&mut fs::File::open(&native)?, out)?;
            Ok(())
        })?;
    }
    super::atomic_write(&root.join(JOURNAL), &serde_json::to_vec(&pair)?)?;
    let publish = (|| -> Result<()> {
        atomic_write(&native, layer_data, old)?;
        atomic_write(&source, source_data, revision(pair.before))?;
        Ok(())
    })();
    recover(root).context(
        "Не удалось завершить запись изображения. При открытии проект повторит восстановление",
    )?;
    publish
}

pub fn publish(root: &Path, path: &Path, old: Version, output: Prepared) -> Result<Version> {
    let _lock = Lock::idle(root)?;
    if let Some(bytes) = &output.source {
        let pair = Pair {
            source: path.to_owned(),
            before: old.source,
            layers_before: Some(old.layers),
            after: output.version.source.context("Нет изображения")?,
            layers_after: output.version.layers,
        };
        write_pair(root, pair, bytes, &output.layers)?;
    } else {
        let native = files::destination(root, &companion(path))?;
        ensure!(
            astrae_assets::images::canonical_card(&native) == root.join(path),
            "Рядом с документом появился другой исходник"
        );
        if let Some(hash) = old.source {
            ensure!(
                Revision::read(&files::destination(root, path)?)? == Revision::Content(hash),
                "Изображение изменено другим приложением"
            );
        }
        atomic_write(&native, &output.layers, Revision::Content(old.layers))?;
    }
    Ok(output.version)
}

/// Publish a recovery copy without replacing either half of an existing pair.
pub fn publish_copy(root: &Path, path: &Path, output: Prepared) -> Result<Version> {
    let _lock = Lock::idle(root)?;
    ensure!(!occupied(&root.join(path)), "Имя изображения уже занято");
    let pair = Pair {
        source: path.to_owned(),
        before: None,
        layers_before: None,
        after: output.version.source.context("Нет изображения")?,
        layers_after: output.version.layers,
    };
    write_pair(
        root,
        pair,
        &output.source.context("Нет первого кадра")?,
        &output.layers,
    )?;
    Ok(output.version)
}

/// Called while holding the same project lock as rename, delete and save.
pub fn copy(root: &Path, from: &Path, to: &Path) -> Result<()> {
    let source = fs::read(from)?;
    let native = companion(from);
    let doc = astrae_assets::images::Archive::open(&native)?;
    ensure!(
        !doc.cooked()
            && doc.info().source_hash.as_deref() == Some(blake3::hash(&source).to_hex().as_str()),
        "Слои не соответствуют изображению"
    );
    let layers = fs::read(native)?;
    let pair = Pair {
        source: to.into(),
        before: None,
        layers_before: None,
        after: content_digest(&source),
        layers_after: content_digest(&layers),
    };
    write_pair(root, pair, &source, &layers)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::{operations, transfer, trash};
    use astrae_paint::Book;

    #[test]
    fn a_standalone_document_cannot_become_an_unrelated_companion_on_move_or_restore() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let file = Path::new("a.png");
        let standalone = Path::new("figure.pastrae");
        let original = root.join(file);
        image::RgbaImage::new(16, 16).save(&original).unwrap();
        Book::open(&original).unwrap();
        fs::rename(companion(&original), root.join(standalone)).unwrap();
        let lock = transfer::Lock::idle(&root).unwrap();
        assert!(lock.execute(standalone, &companion(file)).is_err());
        fs::rename(&original, root.join("unrelated.png")).unwrap();
        fs::rename(root.join(standalone), companion(&original)).unwrap();
        let stored = trash::remove(&root, &companion(file)).unwrap();
        fs::rename(root.join("unrelated.png"), &original).unwrap();
        assert!(trash::restore(&root, &stored).is_err());
        assert!(!companion(&original).exists());
        fs::rename(&original, root.join("unrelated.png")).unwrap();
        trash::restore(&root, &stored).unwrap();
        assert!(Book::open(&companion(&original)).is_ok());
    }

    #[test]
    fn a_picture_is_one_recoverable_item_throughout_its_lifetime() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let path = Path::new("pic.png");
        let original = root.join(path);
        image::RgbaImage::new(32, 32).save(&original).unwrap();
        let mut book = Book::open(&original).unwrap();
        let snapshot = book.snapshot().unwrap();
        book.live.add_layer();
        book.live.fill(1, 1, [1., 0., 0., 1.]).unwrap();
        let saved = book.snapshot().unwrap().prepare(&original).unwrap();
        let before = fs::read(companion(&original)).unwrap();
        let pair = Pair {
            source: path.into(),
            before: snapshot.version.source,
            layers_before: Some(snapshot.version.layers),
            after: saved.version.source.unwrap(),
            layers_after: saved.version.layers,
        };
        // Power loss after publishing only the first half.
        super::super::atomic_write(&root.join(BACKUP), &before).unwrap();
        super::super::atomic_write(&root.join(JOURNAL), &serde_json::to_vec(&pair).unwrap())
            .unwrap();
        fs::write(companion(&original), &saved.layers).unwrap();
        drop(transfer::Lock::idle(&root).unwrap());
        assert_eq!(fs::read(companion(&original)).unwrap(), before);
        publish(&root, path, snapshot.version, saved).unwrap();
        assert_eq!(Book::open(&original).unwrap().live.document.layers.len(), 2);
        let copy = operations::duplicate(&root, path).unwrap();
        assert!(companion(&root.join(&copy)).is_file());
        let next = Path::new("other.png");
        let lock = transfer::Lock::acquire(&root).unwrap();
        lock.execute(path, next).unwrap();
        lock.finish().unwrap();
        assert!(!companion(&original).exists());
        assert_eq!(super::super::scan(&root).unwrap().len(), 2);
        let stored = trash::remove(&root, next).unwrap();
        let layers = companion(&root.join(next));
        assert!(!layers.exists());
        fs::write(&layers, b"external").unwrap();
        assert!(trash::restore(&root, &stored).is_err());
        assert!(!root.join(next).exists());
        fs::remove_file(&layers).unwrap();
        trash::restore(&root, &stored).unwrap();
        assert_eq!(
            Book::open(&root.join(next))
                .unwrap()
                .live
                .document
                .layers
                .len(),
            2
        );
    }
}
