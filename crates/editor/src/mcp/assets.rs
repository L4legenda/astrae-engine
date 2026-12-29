use super::*;
use crate::documents::Content;
use crate::files::{self, operations, transfer};
use astrae_assets::{
    asset_paths::Redirects,
    authoring::{Document, native},
    files as kinds, registry,
};
use astrae_dialogue::{Character, Dialogue};
use bevy_scene_format::Revision;
use std::{collections::HashMap, fs, io::Read};
mod scan;
pub(super) use scan::{Scan, inventory};

pub use crate::files::paths::{checked, is_link};
pub fn existing(root: &Path, raw: &str) -> Result<PathBuf> {
    let path = checked(root, raw)?;
    let absolute = root
        .join(&path)
        .canonicalize()
        .map_err(|_| reject("not_found", format!("Нет ресурса {raw}")))?;
    let root = root.canonicalize()?;
    Ok(absolute.strip_prefix(root)?.to_owned())
}

pub fn vacant(root: &Path, path: &Path) -> Result<()> {
    let aliases = Redirects::read(root)?;
    let free = |p: &Path| -> Result<bool> {
        Ok(!root.join(p).try_exists()?
            && aliases.resolve(p)? == p
            && (!kinds::is_glb(p) || files::pair::free(&root.join(p).with_extension("editdata"))?))
    };
    if free(path)? {
        return Ok(());
    }
    let stem = path
        .file_stem()
        .context("Имя файла отсутствует")?
        .to_string_lossy();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let mut suggestion = None;
    for i in 2..1000 {
        let candidate = path.with_file_name(format!("{stem} ({i}){ext}"));
        if free(&candidate)? {
            suggestion = Some(rel(&candidate));
            break;
        }
    }
    Err(Rejected(
        "name_conflict",
        "Имя занято файлом или перенаправлением".into(),
        json!({"path":rel(path),"suggestion":suggestion}),
    )
    .into())
}

pub fn version(revision: Revision) -> String {
    match revision {
        Revision::Missing => "missing".into(),
        Revision::Content(hash) => blake3::Hash::from_bytes(hash).to_hex().to_string(),
    }
}
fn companion(root: &Path, path: &Path) -> Result<Option<PathBuf>> {
    if !kinds::is_glb(path) || !root.join(path).is_file() {
        return Ok(None);
    }
    let side = path.with_extension("editdata");
    let absolute = root.join(&side);
    if files::pair::free(&absolute)? {
        return Ok(None);
    }
    let meta = absolute.symlink_metadata()?;
    ensure!(
        !is_link(&meta) && meta.is_file(),
        "Файл правок заменён ссылкой или каталогом"
    );
    Ok(Some(side))
}

fn fingerprint(
    root: &Path,
    path: &Path,
    cache: &mut HashMap<PathBuf, blake3::Hash>,
    task: &jobs::Task,
) -> Result<String> {
    let mut hash = blake3::Hasher::new();
    let mut include = |abs: PathBuf| -> Result<blake3::Hash> {
        task.check()?;
        if let Some(digest) = cache.get(&abs) {
            return Ok(*digest);
        }
        let mut input = fs::File::open(&abs)?;
        let mut part = blake3::Hasher::new();
        let mut buffer = [0u8; 65536];
        loop {
            task.check()?;
            let n = input.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            part.update(&buffer[..n]);
        }
        let digest = part.finalize();
        cache.insert(abs, digest);
        Ok(digest)
    };
    hash.update(rel(path).as_bytes()).update(&[0]);
    let full = root.join(path);
    if full.is_dir() {
        hash.update(b"folder");
        for e in files::scan(&full)? {
            hash.update(&[u8::from(e.directory)]);
            hash.update(rel(&e.path).as_bytes()).update(&[0]);
            if !e.directory {
                hash.update(include(full.join(&e.path))?.as_bytes());
            }
        }
    } else {
        hash.update(b"file").update(include(full)?.as_bytes());
        if let Some(edit) = companion(root, path)? {
            hash.update(b"editdata")
                .update(include(root.join(edit))?.as_bytes());
        }
    }
    Ok(hash.finalize().to_hex().to_string())
}
fn kind(path: &Path, dir: bool) -> &'static str {
    if dir {
        "folder"
    } else if kinds::is_native_scene(path) {
        "scene"
    } else if kinds::is_data_document(path) {
        if kinds::is_dialogue(path) {
            "dialogue"
        } else if kinds::is_dataset(path) {
            "dataset"
        } else {
            "character"
        }
    } else if kinds::is_model(path) {
        "model"
    } else if kinds::is_image(path) {
        "image"
    } else {
        "file"
    }
}
pub fn list(root: &Path, a: &api::AssetList, task: &jobs::Task) -> Result<Reply> {
    let folder = a
        .folder
        .as_deref()
        .filter(|f| !f.is_empty())
        .map(|f| existing(root, f))
        .transpose()?;
    if let Some(f) = &folder {
        ensure!(root.join(f).is_dir(), "Выберите папку")
    }
    task.stage("listing_assets");
    let query = a.query.as_deref().unwrap_or("").to_lowercase();
    let mut digest = blake3::Hasher::new();
    digest.update(&serde_json::to_vec(&(&folder, &a.kind, &query))?);
    let mut entries = vec![];
    for e in files::scan(root)? {
        task.check()?;
        if (!e.directory && files::pair::sidecar(&e.path))
            || folder.as_ref().is_some_and(|f| e.path.parent() != Some(f))
            || a.kind
                .as_ref()
                .is_some_and(|k| k != kind(&e.path, e.directory))
            || !rel(&e.path).to_lowercase().contains(&query)
        {
            continue;
        }
        digest
            .update(rel(&e.path).as_bytes())
            .update(&e.bytes.to_le_bytes());
        let modified = root
            .join(&e.path)
            .metadata()?
            .modified()?
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        digest.update(&modified.as_nanos().to_le_bytes());
        if let Some(side) = companion(root, &e.path)? {
            let meta = root.join(side).symlink_metadata()?;
            digest
                .update(b"editdata")
                .update(&meta.len().to_le_bytes())
                .update(
                    &meta
                        .modified()?
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_nanos()
                        .to_le_bytes(),
                );
        }
        entries.push(e);
    }
    let version = digest.finalize().to_hex().to_string();
    let (items, next) = page(&entries, &version, a.cursor.as_deref(), a.limit)?;
    let mut cache = HashMap::new();
    let mut assets = vec![];
    for e in items {
        assets.push(json!({"path":rel(&e.path),"kind":kind(&e.path,e.directory),"size":e.bytes,"revision":fingerprint(root,&e.path,&mut cache,task)?}));
    }
    Ok(Reply::ok(
        json!({"assets":assets,"revision":version,"next_cursor":next,"total":entries.len()}),
    ))
}
pub fn index_status(ed: &Editor, mut reply: Reply) -> Reply {
    if let Some(issue) = &ed.index_issue {
        reply.status = Status::Partial;
        reply.error = Some(api::Problem {
            code: "partial".into(),
            message: issue.clone(),
        });
        reply.effects["index"] = json!("needs_refresh");
    } else {
        reply.effects["index"] = json!("updated");
    }
    reply
}

fn create(ed: &mut Editor, a: &api::AssetCreate) -> Result<Reply> {
    let _guard = transfer::Lock::idle(&ed.root)?;
    let path = checked(&ed.root, &a.path)?;
    vacant(&ed.root, &path)?;
    let absolute = kinds::destination(&ed.root, &path)?;
    let default = path
        .file_stem()
        .context("Нет имени файла")?
        .to_string_lossy();
    let title = checked_label(a.title.as_deref().unwrap_or(&default))?;
    match a.kind {
        api::AssetKind::Folder => fs::create_dir(&absolute)?,
        api::AssetKind::Scene => {
            ensure!(
                native::is_source(&path),
                "Новая сцена требует расширение .scene"
            );
            files::save_scene(
                &ed.root,
                &absolute,
                &Document::new(title),
                None,
                files::SaveMode::New,
                Revision::Missing,
            )?;
        }
        api::AssetKind::Character | api::AssetKind::Dialogue | api::AssetKind::Dataset => {
            let doc = if a.kind == api::AssetKind::Character {
                ensure!(kinds::is_character(&path), "Нужно расширение .dcharacter");
                Content::Character(Character {
                    version: astrae_dialogue::VERSION,
                    name: title,
                    description: String::new(),
                    portraits: vec![],
                })
            } else if a.kind == api::AssetKind::Dataset {
                ensure!(kinds::is_dataset(&path), "Нужно расширение .dataset");
                Content::Dataset(astrae_assets::dataset::Dataset::new(title))
            } else {
                ensure!(kinds::is_dialogue(&path), "Нужно расширение .dialog");
                Content::Dialogue(Dialogue::new(title))
            };
            files::atomic_create(
                &absolute,
                &doc.bytes(&ed.root, &path).map_err(anyhow::Error::msg)?,
            )?;
        }
    }
    ed.refresh_after_change("Ресурс создан");
    ed.browser.selected = Some(path.clone());
    let mut reply = Reply::ok(json!({"path":rel(&path)}));
    reply.effects = json!({"written_files":[rel(&path)]});
    if a.kind != api::AssetKind::Folder {
        match ed.open(path.clone()) {
            Ok(()) => {
                if let Some(id) = tabs::active(ed) {
                    reply.data = tabs::summary(ed, id)?;
                }
            }
            Err(e) => {
                reply.status = Status::Partial;
                reply.error = Some(api::Problem {
                    code: "partial".into(),
                    message: format!("Файл создан, но не открыт: {e:#}"),
                });
            }
        }
    }
    Ok(index_status(ed, reply))
}
fn blocked(refs: Vec<Value>) -> anyhow::Error {
    Rejected(
        "in_use",
        "Ресурс используется".into(),
        json!({"references":refs}),
    )
    .into()
}
pub fn run(ed: &mut Editor, cmd: &Command) -> Result<Reply> {
    match cmd {
        Command::AssetCreate(a) => create(ed, a),
        Command::AssetRestore(a) => {
            if !ed.trash_ready() {
                return Err(reject("busy", "Корзина занята"));
            }
            let _guard = transfer::Lock::idle(&ed.root)?;
            let last = ed.deletion.history.last().context("Корзина пуста")?;
            if last.id != a.deletion_id {
                return Err(reject(
                    "conflict",
                    "Можно восстановить только последний удалённый файл",
                ));
            }
            let p = checked(&ed.root, &rel(&last.file.original))?;
            // The registry points a deleted UID at its missing-file placeholder.
            // This is precisely the entry being restored, not an occupied alias.
            let resolved = Redirects::read(&ed.root)?.resolve(&p)?;
            if ed.root.join(&p).try_exists()?
                || (kinds::is_glb(&p)
                    && !files::pair::free(&ed.root.join(&p).with_extension("editdata"))?)
                || resolved != p
                    && !registry::index(&ed.root)?
                        .missing()
                        .any(|(_, last)| Path::new(last) == p)
            {
                return Err(reject("name_conflict", "Исходное имя уже занято"));
            }
            let restored = ed.restore_trash_entry()?;
            ed.refresh_restored(&restored);
            ed.browser.selected = Some(p.clone());
            let mut reply = Reply::ok(json!({"path":rel(&p)}));
            reply.effects = json!({"written_files":restored.file.paths().iter().map(|p|rel(p)).collect::<Vec<_>>()});
            Ok(index_status(ed, reply))
        }
        _ => unreachable!(),
    }
}
