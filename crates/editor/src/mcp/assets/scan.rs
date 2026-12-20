//! The UI snapshots open documents. A worker parses the project and computes
//! candidate writes. Only the UI can publish them, after checking disk and tab
//! generations again under the existing project transaction lock.
use super::*;
use std::collections::HashMap;

fn generations(ed: &Editor) -> Vec<(u64, u64)> {
    ed.tabs
        .iter()
        .map(|s| (s.id, s.draft_revision()))
        .chain(ed.stories.tabs.iter().map(|s| (s.id, s.draft_revision)))
        .collect()
}

pub(in crate::mcp) fn inventory(root: &Path) -> Result<blake3::Hash> {
    let mut h = blake3::Hasher::new();
    for item in files::scan(root)? {
        let m = root.join(&item.path).symlink_metadata()?;
        ensure!(!is_link(&m), "Ресурс заменён ссылкой");
        h.update(rel(&item.path).as_bytes())
            .update(&[0, u8::from(m.is_dir())]);
        if m.is_file() {
            h.update(&m.len().to_le_bytes()).update(
                &m.modified()?
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
                    .to_le_bytes(),
            );
        }
    }
    h.update(version(Revision::read(&root.join(registry::FILE))?).as_bytes());
    Ok(h.finalize())
}

pub(crate) struct Scan {
    root: PathBuf,
    path: PathBuf,
    to: Option<PathBuf>,
    expected: Option<String>,
    revisions: Vec<(u64, u64)>,
    scenes: Vec<(u64, Option<PathBuf>, Document)>,
    stories: Vec<(u64, PathBuf, Content)>,
}

pub(crate) struct Prepared {
    path: PathBuf,
    to: Option<PathBuf>,
    revisions: Vec<(u64, u64)>,
    files: blake3::Hash,
    revision: String,
    refs: Vec<Value>,
    plan: Option<transfer::PreparedMove>,
}

impl Scan {
    pub fn from_editor(ed: &Editor, cmd: &Command) -> Result<Option<Self>> {
        let root = &ed.root;
        let (path, to, expected) = match cmd {
            Command::AssetRefs(a) => (existing(root, &a.path)?, None, None),
            Command::AssetMove(a) => (
                existing(root, &a.from)?,
                Some(checked(root, &a.to)?),
                Some(a.expected_asset_revision.clone()),
            ),
            Command::AssetTrash(a) => (
                existing(root, &a.path)?,
                None,
                Some(a.expected_asset_revision.clone()),
            ),
            Command::TabSave(a) if ed.stories.get(a.tab_id).is_some() => {
                check(tabs::revision(ed, a.tab_id)?, a.expected_revision)?;
                ensure!(
                    a.path.is_none(),
                    "Имя диалога и персонажа задаётся его заголовком"
                );
                let Some((from, to)) = ed.story_destination(a.tab_id)? else {
                    return Ok(None);
                };
                (
                    existing(root, &rel(&from))?,
                    Some(checked(root, &rel(&to))?),
                    None,
                )
            }
            _ => return Ok(None),
        };
        ensure!(
            root.join(&path).is_dir() || !files::pair::sidecar(&path),
            "Укажите основной файл GLB"
        );
        if let Some(to) = &to {
            ensure!(!to.starts_with(&path), "Нельзя перенести папку внутрь себя");
            vacant(root, to)?;
        }
        if matches!(cmd, Command::AssetTrash(_)) {
            ensure!(
                root.join(&path).is_file(),
                "В корзину можно отправить только обычный файл"
            )
        }
        Ok(Some(Self {
            root: root.clone(),
            path,
            to,
            expected,
            revisions: generations(ed),
            scenes: ed
                .tabs
                .iter()
                .map(|s| {
                    (
                        s.id,
                        s.source_path().map(Path::to_owned),
                        s.document.clone(),
                    )
                })
                .collect(),
            stories: ed
                .stories
                .tabs
                .iter()
                .map(|s| (s.id, s.path.clone(), s.content.clone()))
                .collect(),
        }))
    }

    pub fn analyze(mut self, task: &jobs::Task) -> Result<Prepared> {
        let root = &self.root;
        let path = &self.path;
        task.stage("checking_dependencies");
        let before = inventory(root)?;
        let revision = fingerprint(root, path, &mut HashMap::new(), task)?;
        if self.expected.as_ref().is_some_and(|v| v != &revision) {
            return Err(reject("conflict", "Ресурс изменился на диске"));
        }
        let index = registry::index(root)?;
        let mut refs = Vec::new();
        let directory = root.join(path).is_dir();
        let targets: Vec<PathBuf> = if directory {
            files::scan(&root.join(path))?
                .into_iter()
                .filter(|f| !f.directory)
                .map(|e| path.join(e.path))
                .collect()
        } else {
            vec![path.clone()]
        };
        for p in &targets {
            task.check()?;
            for (id, source, doc) in &self.scenes {
                if source.as_ref() == Some(p)
                    || operations::document_references(doc, &index, root, p)
                {
                    refs.push(json!({"tab_id":id,"name":doc.name,"asset":rel(p),"open":true}));
                }
            }
            for (id, source, doc) in &mut self.stories {
                if source == p || doc.remap(p, p) {
                    refs.push(json!({"tab_id":id,"name":doc.title(),"asset":rel(p),"open":true}));
                }
            }
        }
        let on_disk = operations::references_many(root, &index, &targets, || task.check())
            .map_err(|e| {
                if task.cancelled() {
                    e
                } else {
                    reject("dependencies_unknown", format!("{}: {e:#}", path.display()))
                }
            })?;
        for (p, from) in on_disk {
            let fixed = native::is_packed(&from)
                || (kinds::is_model(&from) && !(directory && from.starts_with(path)));
            refs.push(json!({"path":rel(&from),"asset":rel(&p),"fixed":fixed}));
        }
        task.check()?;
        let plan = if let Some(to) = &self.to {
            if refs.iter().any(|r| r["fixed"] == true) {
                return Err(blocked(refs));
            }
            task.stage("preparing_references");
            Some(transfer::PreparedMove::read(root, path, to)?)
        } else {
            None
        };
        if inventory(root)? != before {
            return Err(reject(
                "conflict",
                "Состав проекта изменился во время проверки ссылок",
            ));
        }
        task.check()?;
        Ok(Prepared {
            path: self.path,
            to: self.to,
            revisions: self.revisions,
            files: before,
            revision,
            refs,
            plan,
        })
    }
}

impl Prepared {
    fn recheck(&self, root: &Path) -> Result<()> {
        if inventory(root)? != self.files || existing(root, &rel(&self.path))? != self.path {
            return Err(reject(
                "conflict",
                "Состав проекта изменился до завершения операции",
            ));
        }
        if let Some(to) = &self.to {
            checked(root, &rel(to))?;
            vacant(root, to)?;
        }
        Ok(())
    }

    pub fn publish(mut self, ed: &mut Editor, cmd: &Command) -> Result<Reply> {
        if generations(ed) != self.revisions {
            return Err(reject(
                "conflict",
                "Вкладки изменились во время проверки ссылок",
            ));
        }
        let root = ed.root.clone();
        let p = self.path.clone();
        let mut written: Vec<_> = self
            .plan
            .as_ref()
            .into_iter()
            .flat_map(|plan| plan.rewritten().map(rel))
            .collect();
        match cmd {
            Command::AssetRefs(_) => Ok(Reply::ok(
                json!({"path":rel(&p),"revision":self.revision,"complete":true,
                "can_trash":self.refs.is_empty()&&root.join(&p).is_file(),"can_move":!self.refs.iter().any(|r|r["fixed"]==true),"references":self.refs}),
            )),
            Command::AssetMove(_) => {
                let to = self.to.clone().context("Нет назначения")?;
                let mut moved = vec![json!({"from":rel(&p),"to":rel(&to)})];
                if let Some(side) = companion(&root, &p)? {
                    moved.push(json!({"from":rel(&side),"to":rel(&to.with_extension("editdata"))}));
                }
                let result = ed.move_file_checked(&p, &to, || {
                    self.recheck(&root)?;
                    Ok(self.plan.take())
                });
                let mut reply = match result {
                    Ok(()) => Reply::ok(
                        json!({"from":rel(&p),"path":rel(&to),"references":self.refs,"tabs":tabs::snapshot(ed)}),
                    ),
                    Err(e) if !root.join(&p).exists() && root.join(&to).exists() => Reply {
                        status: Status::Partial,
                        ..Reply::failed("partial", e)
                    },
                    Err(e) => return Err(e),
                };
                reply.effects =
                    json!({"moved":moved,"written_files":written,"references":self.refs});
                Ok(index_status(ed, reply))
            }
            Command::AssetTrash(_) => {
                if !ed.trash_ready() {
                    return Err(reject("busy", "Корзина занята"));
                }
                let _guard = transfer::Lock::idle(&ed.root)?;
                if !self.refs.is_empty() {
                    return Err(blocked(self.refs));
                }
                self.recheck(&root)?;
                let entry = files::trash::remove(&root, &p)?;
                let trashed = entry.paths().iter().map(|p| rel(p)).collect::<Vec<_>>();
                let id = ed.remember_deletion(entry, None);
                if ed.browser.selected.as_ref() == Some(&p) {
                    ed.browser.selected = None;
                }
                ed.refresh_after_change("Файл перемещён в корзину");
                let mut reply = Reply::ok(json!({"path":rel(&p),"deletion_id":id}));
                reply.effects = json!({"trashed":trashed});
                Ok(index_status(ed, reply))
            }
            Command::TabSave(a) => {
                if ed.story_destination(a.tab_id)? != self.to.clone().map(|to| (p.clone(), to)) {
                    return Err(reject("conflict", "Изменилось назначение документа"));
                }
                let mut result = tabs::save(ed, a, || {
                    self.recheck(&root)?;
                    Ok(self.plan.take())
                })?;
                result.effects["references"] = json!(self.refs);
                if let Some(path) = result.data["path"].as_str() {
                    written.push(path.to_owned())
                }
                written.sort();
                written.dedup();
                result.effects["written_files"] = json!(written);
                Ok(result)
            }
            _ => unreachable!(),
        }
    }
}
