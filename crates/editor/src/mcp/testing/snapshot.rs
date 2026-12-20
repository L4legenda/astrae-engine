//! A saved run reads a stable inventory twice. It never reuses the source project's
//! mutable caches, journal, trash, file handles, or links.
use super::*;
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    time::{Duration, Instant},
};

pub struct Source {
    pub root: PathBuf,
    pub manifest: PathBuf,
    pub document: PathBuf,
    pub skipped: Vec<Value>,
}
pub struct Snapshot {
    pub project: tempfile::TempDir,
    pub details: Value,
}

fn scan(dir: &Path, relative: &Path, entries: &mut Vec<PathBuf>) -> Result<()> {
    ensure!(
        relative.components().count() < 128,
        "Слишком большая глубина каталога"
    );
    for e in fs::read_dir(dir)? {
        let entry = e?;
        let path = relative.join(entry.file_name());
        if astrae_assets::files::is_ignored(&path)
            && path != Path::new(astrae_assets::registry::FILE)
            && path != Path::new(".dialogue-variables.json")
            && path != Path::new(".bevy-editor-asset-moves.json")
        {
            continue;
        }
        let meta = entry.path().symlink_metadata()?;
        ensure!(
            !assets::is_link(&meta),
            "Ссылку нельзя перенести в изолированный проект: {}",
            path.display()
        );
        if meta.is_dir() {
            scan(&entry.path(), &path, entries)?
        } else if meta.is_file() {
            entries.push(path)
        } else {
            anyhow::bail!("Необычный файл в проекте: {}", path.display())
        }
    }
    Ok(())
}

fn fingerprint(
    path: &Path,
    task: &jobs::Task,
    until: Instant,
    dest: Option<&Path>,
) -> Result<String> {
    let mut input = fs::File::open(path)?;
    let mut target = if let Some(dst) = dest {
        fs::create_dir_all(dst.parent().unwrap())?;
        Some(fs::File::create_new(dst)?)
    } else {
        None
    };
    let mut hash = blake3::Hasher::new();
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        if task.cancelled() {
            return Err(reject("cancelled", "Копирование отменено"));
        }
        if Instant::now() >= until {
            return Err(reject("timeout", "Истёк срок копирования проекта"));
        }
        let n = input.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
        if let Some(t) = &mut target {
            t.write_all(&buffer[..n])?;
        }
    }
    Ok(hash.finalize().to_hex().to_string())
}

impl Source {
    fn inventory(&self) -> Result<Vec<PathBuf>> {
        let mut files = vec![];
        scan(&self.root, Path::new(""), &mut files)?;
        files.sort();
        Ok(files)
    }
    fn copy_once(&self, dir: &Path, task: &jobs::Task, until: Instant) -> Result<Snapshot> {
        use crate::project_manifest::{FILE_NAME, Manifest};
        let lock_dir = self.root.join(".astrae-engine");
        ensure!(
            !assets::is_link(&lock_dir.symlink_metadata()?),
            "Недопустимая служебная папка"
        );
        let lock = fs::File::open(lock_dir.join("resource-move.lock"))?;
        lock.try_lock_shared()
            .map_err(|_| reject("busy", "Сейчас выполняется файловая операция"))?;
        if lock_dir.join("resource-move.json").try_exists()? {
            return Err(reject("busy", "Перенос ресурсов ещё не завершён"));
        }
        let source_dir = self.manifest.parent().unwrap();
        ensure!(
            !dir.starts_with(source_dir) && !assets::is_link(&self.manifest.symlink_metadata()?),
            "Копия должна находиться вне проекта"
        );
        let project = tempfile::Builder::new().prefix("copy-").tempdir_in(dir)?;
        let copy = project.path();
        let manifest_hash = fingerprint(&self.manifest, task, until, Some(&copy.join(FILE_NAME)))?;
        let manifest = Manifest::read(&copy.join(FILE_NAME))?;
        let root = source_dir.join(&manifest.asset_root);
        ensure!(
            root.canonicalize()? == self.root && root.starts_with(source_dir),
            "Корень ресурсов изменился"
        );
        let target = copy.join(&manifest.asset_root);
        fs::create_dir_all(&target)?;
        let before = self.inventory()?;
        let mut versions = BTreeMap::new();
        for p in &before {
            let src = self.root.join(p);
            ensure!(
                !assets::is_link(&src.symlink_metadata()?)
                    && src.canonicalize()?.starts_with(&self.root),
                "Путь файла изменился"
            );
            let dst = target.join(p);
            let hash = fingerprint(&src, task, until, Some(&dst))
                .with_context(|| format!("Копирование {}", p.display()))?;
            if fingerprint(&dst, task, until, None)? != hash {
                return Err(reject("copy_mismatch", "Проверка копии не прошла"));
            }
            versions.insert(rel(p), hash);
        }
        task.stage("verifying_files");
        if before != self.inventory()?
            || manifest_hash != fingerprint(&self.manifest, task, until, None)?
            || manifest_hash != fingerprint(&copy.join(FILE_NAME), task, until, None)?
        {
            return Err(reject("conflict", "Изменился состав проекта"));
        }
        for p in &before {
            if fingerprint(&self.root.join(p), task, until, None)? != versions[&rel(p)] {
                return Err(reject(
                    "conflict",
                    format!("Ресурс {} изменился", p.display()),
                ));
            }
        }
        let Some(revision) = versions.get(&rel(&self.document)) else {
            return Err(reject("not_saved", "Нет сохранённого документа"));
        };
        let inventory = dir.join("source.json");
        fs::write(
            &inventory,
            serde_json::to_vec_pretty(&json!({"manifest":manifest_hash,"files":versions}))?,
        )?;
        Ok(Snapshot {
            project,
            details: json!({"source":"saved","path":rel(&self.document),"disk_revision":revision,
            "manifest_revision":manifest_hash,"file_count":versions.len(),"inventory":inventory,
            "snapshot_unix_ms":unix_ms(),"excluded_drafts":self.skipped}),
        })
    }
    pub fn copy(&self, dir: &Path, task: &jobs::Task) -> Result<Snapshot> {
        let until = Instant::now() + Duration::from_secs(120);
        task.stage("copying_files");
        let result = self.copy_once(dir, task, until);
        if result.as_ref().is_err_and(|e| {
            e.downcast_ref::<Rejected>()
                .is_some_and(|e| e.0 == "conflict" || e.0 == "busy")
                || e.downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        }) {
            task.stage("retrying_snapshot");
            self.copy_once(dir, task, until)
        } else {
            result
        }
    }
}
