//! The image boundary shared by the asset builder, editor and runtime.
//! Only the editor understands the contents of layer manifests.
use crate::files;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};
pub mod archive;
pub use archive::Archive;

pub fn is_document(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pastrae"))
}

/// Preserve the original extension so a.jpg and a.png never share layers.
pub fn companion(source: &Path) -> PathBuf {
    if is_document(source) {
        return source.to_owned();
    }
    let mut path = source.as_os_str().to_owned();
    path.push(".pastrae");
    path.into()
}

pub fn source_of(path: &Path) -> Option<PathBuf> {
    if !is_document(path) {
        return None;
    }
    let source = path.with_extension("");
    (files::is_image(&source) && !is_document(&source)).then_some(source)
}

/// A linked document belongs to the source image's card and UID. A document
/// copied to the project by itself is a first-class, independently movable asset.
pub fn is_companion(root: &Path, relative: &Path) -> bool {
    source_of(relative).is_some_and(|source| astrae_io::is_file(root.join(source)))
}

pub fn canonical_card(path: &Path) -> PathBuf {
    source_of(path)
        .filter(|p| astrae_io::is_file(p))
        .unwrap_or_else(|| path.to_owned())
}

pub fn load(path: &Path) -> Result<image::DynamicImage> {
    if let Some(animation) = playback(path)? {
        return Ok(animation.frame(0)?.into());
    }
    // Use the extension as a fallback for formats without a signature (TGA).
    let mut reader = image::ImageReader::new(std::io::BufReader::new(astrae_io::File::open(path)?))
        .with_guessed_format()?;
    if reader.format().is_none() {
        reader.set_format(image::ImageFormat::from_path(path)?);
    }
    Ok(reader.decode()?)
}

/// Resolve a logical image path to a ready-to-play animation, if any.
/// A game can also ship a .pastraeb directly without its authoring file.
pub fn playback(path: &Path) -> Result<Option<Archive>> {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pastraeb"))
    {
        let archive = Archive::open(path)?;
        ensure!(archive.cooked(), "Ожидался игровой ресурс Astrae");
        return Ok(Some(archive));
    }
    let doc = companion(path);
    #[cfg(target_arch = "wasm32")]
    if astrae_io::is_file(&doc) {
        let archive = Archive::open(&doc)?;
        ensure!(archive.cooked(), "Ожидался игровой ресурс Astrae");
        return Ok(Some(archive));
    }
    if !doc.is_file() {
        return Ok(None);
    }
    for root in doc.ancestors().skip(1) {
        let dir = root.join(CACHE);
        if !dir.is_dir() {
            continue;
        }
        let output = output_path(&dir, doc.strip_prefix(root)?)?;
        if output.is_file() && current(&doc, &output)? {
            let archive = Archive::open(&output)?;
            ensure!(archive.cooked(), "Некорректный игровой ресурс");
            return Ok(Some(archive));
        }
        break;
    }
    ensure!(
        !is_document(path),
        "Сначала соберите ресурсы для {}",
        path.display()
    );
    Ok(None)
}

#[derive(Default, Debug)]
pub struct CookReport {
    pub built: usize,
    pub reused: usize,
    pub removed: usize,
}

const CACHE: &str = ".astrae-engine/cooked";
const COOK_VERSION: u32 = 1;

#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct Stamp {
    size: u64,
    modified_ns: u128,
    // Atomic replacement or a copy can preserve both size and mtime.
    #[cfg(unix)]
    change: (u64, i64, i64),
    #[cfg(windows)]
    created: u64,
}

fn stamp(path: &Path) -> Result<Stamp> {
    let meta = path.symlink_metadata()?;
    ensure!(meta.is_file(), "Ожидался обычный файл {}", path.display());
    Ok(Stamp {
        size: meta.len(),
        modified_ns: meta.modified()?.duration_since(UNIX_EPOCH)?.as_nanos(),
        #[cfg(unix)]
        change: {
            use std::os::unix::fs::MetadataExt;
            (meta.ino(), meta.ctime(), meta.ctime_nsec())
        },
        #[cfg(windows)]
        created: std::os::windows::fs::MetadataExt::creation_time(&meta),
    })
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct Inputs {
    version: u32,
    document: Stamp,
    source: Option<Stamp>,
}

impl Inputs {
    fn read(doc: &Path) -> Result<Self> {
        let source = source_of(doc).filter(|p| p.is_file());
        Ok(Self {
            version: COOK_VERSION,
            document: stamp(doc)?,
            source: source.as_deref().map(stamp).transpose()?,
        })
    }
}

#[derive(Serialize, Deserialize)]
struct Build {
    input: Inputs,
    output: Stamp,
}

fn current(doc: &Path, output: &Path) -> Result<bool> {
    let build = bevy_scene_format::read_limited(&output.with_extension("stamp"), 4096)
        .ok()
        .and_then(|s| serde_json::from_slice::<Build>(&s).ok());
    let Some(build) = build else { return Ok(false) };
    Ok(output.is_file() && build.output == stamp(output)? && build.input == Inputs::read(doc)?)
}

fn output_path(dir: &Path, relative: &Path) -> Result<PathBuf> {
    let name = files::portable_asset_path(relative).context("Некорректное имя изображения")?;
    Ok(dir.join(format!(
        "{}.pastraeb",
        blake3::hash(name.as_bytes()).to_hex()
    )))
}

/// Build the image portion of a project, honoring non-default nested asset roots.
pub fn cook_project(manifest: &Path) -> Result<CookReport> {
    #[derive(Deserialize)]
    struct Project {
        asset_root: PathBuf,
        version: u32,
    }
    let manifest = manifest.canonicalize()?;
    let project: Project =
        serde_json::from_slice(&bevy_scene_format::read_limited(&manifest, 32 << 20)?)?;
    let base = manifest.parent().context("Нет папки проекта")?;
    let root = base.join(&project.asset_root).canonicalize()?;
    ensure!(
        project.version == 1
            && crate::authoring::relative_asset(&project.asset_root)
            && root.starts_with(base)
            && root.is_dir(),
        "Недопустимый проект"
    );
    cook_assets(&root)
}

pub fn cook_assets(root: &Path) -> Result<CookReport> {
    let root = root.canonicalize()?;
    let dir = root.join(CACHE);
    for folder in [root.join(".astrae-engine"), dir.clone()] {
        if !folder.exists() {
            fs::create_dir(&folder)?;
        }
        ensure!(
            folder.symlink_metadata()?.is_dir(),
            "Некорректная папка кэша"
        );
    }
    let _guard = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(".build.lock"))?;
    _guard.try_lock().context("Сборка ресурсов уже запущена")?;
    let mut report = CookReport::default();
    let mut used = std::collections::HashSet::new();
    files::visit_project_entries(&root, usize::MAX, |path, _, ty| {
        if !ty.is_file() || !is_document(path) {
            return Ok(());
        }
        let doc = root.join(path);
        let output = output_path(&dir, path)?;
        used.insert(output.clone());
        if current(&doc, &output)? {
            report.reused += 1;
            return Ok(());
        }
        cook_one(&doc, &output)
            .with_context(|| format!("Не удалось собрать {}", path.display()))?;
        report.built += 1;
        Ok(())
    })?;
    for entry in fs::read_dir(&dir)? {
        let output = entry?.path();
        if output.extension().is_some_and(|e| e == "pastraeb")
            && output
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| blake3::Hash::from_hex(s).is_ok())
            && !used.contains(&output)
            && output.symlink_metadata()?.is_file()
        {
            fs::remove_file(&output)?;
            let _ = fs::remove_file(output.with_extension("stamp"));
            report.removed += 1;
        }
    }
    Ok(report)
}

fn cook_one(doc: &Path, output: &Path) -> Result<()> {
    let input = Inputs::read(doc)?;
    let archive = Archive::open(doc)?;
    // A document carries every frame and can be imported on its own.
    // Check a linked raster only when both halves are present.
    if let Some(source) = source_of(doc).filter(|_| input.source.is_some()) {
        let hash = archive
            .info()
            .source_hash
            .as_deref()
            .context("У отдельного документа нет связи с соседней картинкой")?;
        let mut hasher = blake3::Hasher::new();
        hasher.update_reader(fs::File::open(source)?)?;
        ensure!(
            hasher.finalize().to_hex().as_str() == hash,
            "Исходная картинка изменена вне редактора"
        );
    }
    bevy_scene_format::atomic_replace_with(output, |file| {
        archive.cook(file).map_err(std::io::Error::other)?;
        if input != Inputs::read(doc).map_err(std::io::Error::other)? {
            return Err(std::io::Error::other(
                "Изображение изменилось в процессе сборки",
            ));
        }
        Ok(())
    })?;
    let bytes = serde_json::to_vec(&Build {
        input,
        output: stamp(output)?,
    })?;
    bevy_scene_format::atomic_replace(&output.with_extension("stamp"), &bytes)?;
    Ok(())
}
