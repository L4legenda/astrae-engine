//! Journal for the two phases of a resource move. Before FilesMoved we can
//! restore the old paths and scene bytes. After it we finish publishing the
//! registry and project file, which are safe to reapply.
use std::{
    fs::{self, File, OpenOptions},
    io::ErrorKind,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use astrae_assets::files::{is_ignored, portable_asset_path};
use astrae_assets::images::{companion, is_document};
use bevy_scene_format::{Revision, content_digest};
use serde::{Deserialize, Serialize};

use super::{PendingWrite, atomic_write, reference_writes, validate_move};

const JOURNAL: &str = "resource-move.json";
const BACKUPS: &str = "resource-move-backups";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Paths {
    pub old: PathBuf,
    pub new: PathBuf,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Record {
    path: PathBuf,
    before: [u8; 32],
    after: [u8; 32],
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
enum Phase {
    Prepared,
    FilesMoved,
}

#[derive(Serialize, Deserialize)]
struct Journal {
    version: u32,
    paths: Paths,
    #[serde(default)]
    paired: bool,
    phase: Phase,
    records: Vec<Record>,
    #[serde(default)]
    image_pair: bool,
}

/// The expensive parsing is read-only. Publishing still goes through the
/// transfer lock, the normal journal and content-checked atomic writes.
pub(crate) struct PreparedMove {
    root: PathBuf,
    old: PathBuf,
    new: PathBuf,
    writes: Vec<PendingWrite>,
}

impl PreparedMove {
    pub fn read(root: &Path, old: &Path, new: &Path) -> Result<Self> {
        validate_move(&root.join(old), &root.join(new), old, new)?;
        let writes = reference_writes(root, old, new)?;
        Ok(Self {
            root: root.to_owned(),
            old: old.to_owned(),
            new: new.to_owned(),
            writes,
        })
    }
    pub fn rewritten(&self) -> impl Iterator<Item = &Path> {
        self.writes
            .iter()
            .filter_map(|w| w.path.strip_prefix(&self.root).ok())
    }
}

pub struct Lock {
    root: PathBuf,
    state: PathBuf,
    _file: File,
}

impl Lock {
    pub fn acquire(root: &Path) -> Result<Self> {
        let root = root.canonicalize()?;
        let state = root.join(".astrae-engine");
        fs::create_dir_all(&state)?;
        let metadata = fs::symlink_metadata(&state)?;
        ensure!(
            metadata.is_dir() && !super::paths::is_link(&metadata),
            "Некорректная служебная папка проекта"
        );
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(state.join("resource-move.lock"))?;
        file.try_lock()
            .context("Другой редактор выполняет операцию с файлами проекта")?;
        super::images::recover(&root)?;
        super::trash::recover(&root)?;
        Ok(Self {
            root,
            state,
            _file: file,
        })
    }

    /// Serialize ordinary file mutations with transfer and recovery.
    pub fn idle(root: &Path) -> Result<Self> {
        let lock = Self::acquire(root)?;
        lock.require_idle()?;
        Ok(lock)
    }

    fn require_idle(&self) -> Result<()> {
        ensure!(
            !super::pair::pending(&self.root) && self.read()?.is_none(),
            "Сначала обновите ресурсы или откройте проект заново, чтобы восстановить перенос"
        );
        Ok(())
    }

    pub fn recover(&self) -> Result<Option<Paths>> {
        super::pair::recover(&self.root)?;
        let Some(journal) = self.read()? else {
            return Ok(None);
        };
        match journal.phase {
            Phase::Prepared => {
                self.rollback(&journal)?;
                Ok(None)
            }
            Phase::FilesMoved => {
                let (old, new) = self.locations(&journal.paths)?;
                ensure!(
                    missing(&old)? && !missing(&new)?,
                    "Пути изменились после прерванного переноса"
                );
                if journal.paired {
                    ensure!(
                        super::pair::read(&new)?.is_some(),
                        "После переноса не найден файл правок"
                    );
                }
                if journal.image_pair {
                    let (from, to) = self.pair_locations(&journal.paths)?;
                    ensure!(
                        missing(&from)? && to.is_file(),
                        "Путь слоёв изменился после переноса"
                    );
                }
                Ok(Some(journal.paths))
            }
        }
    }

    pub fn execute(&self, old: &Path, new: &Path) -> Result<()> {
        self.execute_plan(old, new, None)
    }

    pub(crate) fn execute_plan(
        &self,
        old: &Path,
        new: &Path,
        plan: Option<PreparedMove>,
    ) -> Result<()> {
        self.execute_using(old, new, plan, |path, bytes, before| {
            bevy_scene_format::atomic_write(path, bytes, before)?;
            Ok(())
        })
    }

    pub(super) fn execute_using(
        &self,
        old: &Path,
        new: &Path,
        plan: Option<PreparedMove>,
        write: impl Fn(&Path, &[u8], Revision) -> Result<()>,
    ) -> Result<()> {
        self.require_idle()?;
        let (journal, writes) = self.prepare(old, new, plan)?;
        let result = (|| {
            self.rename_and_write(&journal, &writes, write)?;
            self.mark_moved(journal)
        })();
        if let Err(error) = result {
            // An atomic journal replacement may already have succeeded even if
            // the final directory sync reported an error.
            if let Some(journal) = self.read()?
                && journal.phase == Phase::Prepared
            {
                self.rollback(&journal)
                    .with_context(|| format!("Ошибка переноса: {error:#}. Восстановление можно повторить при открытии проекта"))?;
            }
            return Err(error).context("Перенос ресурса");
        }
        Ok(())
    }

    fn prepare(
        &self,
        old: &Path,
        new: &Path,
        plan: Option<PreparedMove>,
    ) -> Result<(Journal, Vec<PendingWrite>)> {
        let paths = Paths {
            old: old.to_owned(),
            new: new.to_owned(),
        };
        let (source, target) = self.locations(&paths)?;
        ensure!(!missing(&source)?, "Исходный ресурс отсутствует");
        validate_move(&source, &target, old, new)?;
        let paired = source.is_file() && super::pair::read(&source)?.is_some();
        let image_pair =
            if source.is_file() && astrae_assets::files::is_image(old) && !is_document(old) {
                let (from, to) = self.pair_locations(&paths)?;
                ensure!(missing(&to)?, "В папке назначения уже есть файл слоёв");
                ensure!(missing(&from)? || from.is_file(), "Некорректный файл слоёв");
                from.is_file()
            } else {
                false
            };
        let writes = if let Some(plan) = plan {
            ensure!(
                plan.root == self.root && plan.old == old && plan.new == new,
                "Изменилось назначение переноса"
            );
            plan.writes
        } else {
            reference_writes(&self.root, old, new)?
        };
        let backups = self.state.join(BACKUPS);
        if !missing(&backups)? {
            fs::remove_dir_all(&backups)?;
        }
        fs::create_dir(&backups)?;
        let mut records = Vec::with_capacity(writes.len());
        for (index, write) in writes.iter().enumerate() {
            let path = write.path.strip_prefix(&self.root)?.to_owned();
            safe_relative(&path)?;
            bevy_scene_format::atomic_create(&backups.join(index.to_string()), &write.previous)?;
            records.push(Record {
                path,
                before: content_digest(&write.previous),
                after: content_digest(&write.bytes),
            });
        }
        sync_dir(&backups)?;
        sync_dir(&self.root)?;
        let journal = Journal {
            version: 1,
            paths,
            paired,
            phase: Phase::Prepared,
            records,
            image_pair,
        };
        self.write(&journal)?;
        Ok((journal, writes))
    }

    fn rename_and_write(
        &self,
        journal: &Journal,
        writes: &[PendingWrite],
        write: impl Fn(&Path, &[u8], Revision) -> Result<()>,
    ) -> Result<()> {
        let (source, target) = self.locations(&journal.paths)?;
        ensure!(missing(&target)?, "Назначение уже существует");
        rename(&source, &target)?;
        if journal.paired {
            let side = target.with_extension("editdata");
            ensure!(missing(&side)?, "Имя файла правок уже занято");
            rename(&source.with_extension("editdata"), &side)?;
            super::pair::read_files(&target, &side)?;
        }
        if journal.image_pair {
            let (from, to) = self.pair_locations(&journal.paths)?;
            ensure!(missing(&to)?, "Новый файл слоёв уже существует");
            rename(&from, &to)?;
        }
        for (record, pending) in journal.records.iter().zip(writes) {
            write(
                &pending.path,
                &pending.bytes,
                Revision::Content(record.before),
            )?;
        }
        Ok(())
    }

    fn mark_moved(&self, mut journal: Journal) -> Result<()> {
        journal.phase = Phase::FilesMoved;
        self.write(&journal)
    }

    fn rollback(&self, journal: &Journal) -> Result<()> {
        let (old, new) = self.locations(&journal.paths)?;
        match (missing(&old)?, missing(&new)?) {
            (false, true) => {} // Rename never happened, or rollback already finished.
            (true, false) => {
                for (index, record) in journal.records.iter().enumerate().rev() {
                    let path = self.location(&record.path)?;
                    let current = Revision::read(&path)?;
                    if current == Revision::Content(record.before) {
                        continue;
                    }
                    ensure!(
                        current == Revision::Content(record.after),
                        "Файл {} изменён после начала переноса. Сохраните копию и разрешите конфликт перед восстановлением",
                        path.display()
                    );
                    let bytes = fs::read(self.state.join(BACKUPS).join(index.to_string()))?;
                    ensure!(
                        content_digest(&bytes) == record.before,
                        "Повреждена резервная копия {}",
                        path.display()
                    );
                    bevy_scene_format::atomic_write(&path, &bytes, current)?;
                }
                if journal.paired {
                    let before = old.with_extension("editdata");
                    let after = new.with_extension("editdata");
                    if missing(&before)? {
                        ensure!(
                            super::pair::read(&new)?.is_some(),
                            "Не найден файл правок для отката"
                        );
                        rename(&after, &before)?;
                    } else {
                        // The main rename may have completed just before an
                        // interruption. Do not join it to a replacement file.
                        super::pair::read_files(&new, &before)?;
                    }
                }
                if journal.image_pair {
                    let (from, to) = self.pair_locations(&journal.paths)?;
                    match (missing(&from)?, missing(&to)?) {
                        (false, true) => {}
                        (true, false) => rename(&to, &from)?,
                        _ => anyhow::bail!("Конфликт путей файла слоёв"),
                    }
                }
                rename(&new, &old)?;
            }
            _ => anyhow::bail!("Исходный и конечный пути конфликтуют. Журнал переноса сохранён"),
        }
        self.finish()
    }

    /// Clear the journal only after both metadata files were published.
    pub fn finish(&self) -> Result<()> {
        fs::remove_file(self.state.join(JOURNAL))?;
        sync_dir(&self.state)?;
        // Stale backups can be removed on the next transfer.
        let _ = fs::remove_dir_all(self.state.join(BACKUPS));
        Ok(())
    }

    fn read(&self) -> Result<Option<Journal>> {
        let path = self.state.join(JOURNAL);
        let bytes = match bevy_scene_format::read_limited(&path, 64 << 20) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error).with_context(|| format!("Чтение {}", path.display())),
        };
        let journal: Journal = serde_json::from_slice(&bytes).context("Разбор журнала переноса")?;
        ensure!(
            journal.version == 1,
            "Неподдерживаемая версия журнала переноса"
        );
        safe_relative(&journal.paths.old)?;
        safe_relative(&journal.paths.new)?;
        if journal.paired {
            ensure!(
                astrae_assets::files::is_glb(&journal.paths.old)
                    && astrae_assets::files::is_glb(&journal.paths.new),
                "Повреждён журнал пары"
            );
        }
        for record in &journal.records {
            safe_relative(&record.path)?;
        }
        Ok(Some(journal))
    }

    fn write(&self, journal: &Journal) -> Result<()> {
        atomic_write(&self.state.join(JOURNAL), &serde_json::to_vec(journal)?)
    }

    fn pair_locations(&self, paths: &Paths) -> Result<(PathBuf, PathBuf)> {
        ensure!(
            astrae_assets::files::is_image(&paths.old)
                && !is_document(&paths.old)
                && !is_document(&paths.new),
            "Некорректная пара файлов"
        );
        Ok((
            self.location(&companion(&paths.old))?,
            self.location(&companion(&paths.new))?,
        ))
    }

    fn locations(&self, paths: &Paths) -> Result<(PathBuf, PathBuf)> {
        Ok((self.location(&paths.old)?, self.location(&paths.new)?))
    }

    fn location(&self, relative: &Path) -> Result<PathBuf> {
        safe_relative(relative)?;
        let path = self.root.join(relative);
        let parent = path.parent().context("Путь без родительской папки")?;
        ensure!(
            parent.canonicalize()?.starts_with(&self.root),
            "Путь выходит из папки ресурсов"
        );
        match fs::symlink_metadata(&path) {
            Ok(metadata) => ensure!(
                !super::paths::is_link(&metadata),
                "Символическая ссылка в пути переноса"
            ),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        Ok(path)
    }
}

fn safe_relative(path: &Path) -> Result<()> {
    ensure!(
        portable_asset_path(path).is_some() && !is_ignored(path),
        "Недопустимый путь переноса {}",
        path.display()
    );
    Ok(())
}

fn missing(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(true),
        Err(error) => Err(error.into()),
    }
}

fn rename(source: &Path, target: &Path) -> Result<()> {
    fs::rename(source, target).context("Переименование ресурса")?;
    let source_parent = source.parent().context("Исходный путь без папки")?;
    let target_parent = target.parent().context("Конечный путь без папки")?;
    sync_dir(source_parent)?;
    if source_parent != target_parent {
        sync_dir(target_parent)?;
    }
    Ok(())
}

fn sync_dir(path: &Path) -> Result<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        editor::Editor,
        project_manager::Project,
        project_manifest::{CatalogItem, Manifest},
    };
    use astrae_assets::{
        authoring::{Document, Node},
        registry::{self, Scanner},
    };

    const MODEL: &str = "models/one.fbx";
    const SECOND_MODEL: &str = "models/two.fbx";

    fn project() -> (tempfile::TempDir, Project, Vec<u8>) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("assets");
        fs::create_dir_all(root.join("models")).unwrap();
        let fbx = include_bytes!("../../../assets/tests/fixtures/triangle.fbx");
        for path in [MODEL, SECOND_MODEL] {
            fs::write(root.join(path), fbx).unwrap();
        }
        let mut scene = Document::new("Room".into());
        scene
            .nodes
            .push(Node::new(1, "Mesh".into(), Some(MODEL.into())));
        let bytes = scene.bytes().unwrap();
        for path in ["A.astrae.scene", "models/B.astrae.scene"] {
            fs::write(root.join(path), &bytes).unwrap();
        }
        let project = Project::open(temp.path()).unwrap();
        let mut manifest = project.manifest.clone();
        manifest.catalog.push(CatalogItem {
            asset: MODEL.into(),
            uid: None,
            label: "Model".into(),
            category: String::new(),
        });
        atomic_write(&project.manifest_path, &manifest.bytes().unwrap()).unwrap();
        Editor::for_project(&project, None).unwrap();
        (temp, project, bytes)
    }

    #[test]
    fn an_interrupted_image_rename_recovers_both_halves_on_either_side_of_commit() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let old = Path::new("map.png");
        let new = Path::new("new.png");
        let source = root.join(old);
        let dest = root.join(new);
        image::RgbaImage::new(32, 16).save(&source).unwrap();
        astrae_paint::Book::open(&source).unwrap();
        let before = fs::read(companion(&source)).unwrap();
        for steps in 1..=3 {
            let lock = Lock::acquire(&root).unwrap();
            let (journal, _) = lock.prepare(old, new, None).unwrap();
            assert!(journal.image_pair);
            rename(&source, &dest).unwrap();
            if steps >= 2 {
                rename(&companion(&source), &companion(&dest)).unwrap();
            }
            if steps == 3 {
                lock.mark_moved(journal).unwrap();
            }
            drop(lock);
            let reopened = Lock::acquire(&root).unwrap();
            let moved = reopened.recover().unwrap().is_some();
            assert_eq!(moved, steps == 3);
            let (kept, gone) = if moved {
                (&dest, &source)
            } else {
                (&source, &dest)
            };
            assert_eq!(before, fs::read(companion(kept)).unwrap());
            assert!(astrae_paint::Book::open(kept).is_ok());
            assert!(!gone.exists() && !companion(gone).exists());
            if moved {
                reopened.finish().unwrap();
            }
        }
    }

    #[test]
    fn reopening_rolls_back_an_interrupted_scene_rewrite() {
        let (_temp, project, original) = project();
        let root = &project.asset_root;
        let lock = Lock::acquire(root).unwrap();
        let (journal, writes) = lock
            .prepare(Path::new("models"), Path::new("moved"), None)
            .unwrap();
        let result = lock.rename_and_write(&journal, &writes, |path, data, revision| {
            if path.ends_with("B.astrae.scene") {
                anyhow::bail!("interrupted before writing the second scene");
            }
            bevy_scene_format::atomic_write(path, data, revision)?;
            Ok(())
        });
        assert!(result.is_err());
        assert_ne!(fs::read(root.join("A.astrae.scene")).unwrap(), original);
        assert!(root.join("moved/one.fbx").is_file());
        drop(lock);

        Editor::for_project(&project, None).unwrap();
        for path in ["A.astrae.scene", "models/B.astrae.scene"] {
            assert_eq!(fs::read(root.join(path)).unwrap(), original);
        }
        assert!(root.join(MODEL).is_file());
        assert!(!root.join("moved").exists());
        assert!(!root.join(".astrae-engine").join(JOURNAL).exists());
    }

    #[test]
    fn recovery_keeps_external_scene_edits_and_can_retry() {
        let (_temp, project, original) = project();
        let root = &project.asset_root;
        let lock = Lock::acquire(root).unwrap();
        let (journal, writes) = lock
            .prepare(Path::new("models"), Path::new("moved"), None)
            .unwrap();
        lock.rename_and_write(&journal, &writes, |path, bytes, revision| {
            bevy_scene_format::atomic_write(path, bytes, revision)?;
            Ok(())
        })
        .unwrap();
        drop(lock);

        let scene = root.join("moved/B.astrae.scene");
        let moved = fs::read(&scene).unwrap();
        fs::write(&scene, b"external edit").unwrap();
        assert!(Editor::for_project(&project, None).is_err());
        assert_eq!(fs::read(&scene).unwrap(), b"external edit");
        assert!(root.join(".astrae-engine").join(JOURNAL).exists());

        fs::write(&scene, moved).unwrap();
        Editor::for_project(&project, None).unwrap();
        assert_eq!(
            fs::read(root.join("models/B.astrae.scene")).unwrap(),
            original
        );
        assert!(!root.join(".astrae-engine").join(JOURNAL).exists());
    }

    #[test]
    fn reopening_finishes_registry_and_manifest_updates_after_a_folder_move() {
        for registry_published in [false, true] {
            let (_temp, project, _) = project();
            let root = &project.asset_root;
            let before = registry::index(root).unwrap();
            assert_ne!(
                before.uid(MODEL).unwrap(),
                before.uid(SECOND_MODEL).unwrap()
            );
            fs::remove_file(root.join(registry::CACHE)).unwrap();
            let lock = Lock::acquire(root).unwrap();
            lock.execute(Path::new("models"), Path::new("moved"))
                .unwrap();
            if registry_published {
                Scanner::new(root)
                    .unwrap()
                    .events(None, &[("models".into(), "moved".into())])
                    .unwrap();
            }
            drop(lock);

            Editor::for_project(&project, None).unwrap();
            let after = registry::index(root).unwrap();
            assert_eq!(after.uid("moved/one.fbx"), before.uid(MODEL));
            assert_eq!(after.uid("moved/two.fbx"), before.uid(SECOND_MODEL));
            assert_eq!(
                after.uid("moved/B.astrae.scene"),
                before.uid("models/B.astrae.scene")
            );
            assert_eq!(after.resolve(MODEL, None), "moved/one.fbx");
            let manifest = Manifest::read(&project.manifest_path).unwrap();
            assert_eq!(manifest.catalog[0].asset, Path::new("moved/one.fbx"));
            assert_eq!(manifest.catalog[0].uid.as_deref(), before.uid(MODEL));
            for path in ["A.astrae.scene", "moved/B.astrae.scene"] {
                let scene = Document::read(&root.join(path)).unwrap();
                assert_eq!(
                    scene.nodes[0].mesh.as_deref(),
                    Some(Path::new("moved/one.fbx"))
                );
            }
            assert!(!root.join("models").exists());
            assert!(!root.join(".astrae-engine").join(JOURNAL).exists());
        }
    }
}
