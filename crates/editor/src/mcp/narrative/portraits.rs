//! Portrait indices are part of dialogue lines. Stage a character change on a clone,
//! then check drafts and saved lines before moving or replacing an existing image.
use super::*;

pub(in crate::mcp) struct Change {
    id: u64,
    revision: u64,
    next: Character,
    scan: Option<Scan>,
}

struct Scan {
    root: PathBuf,
    path: PathBuf,
    old: Character,
    drafts: Vec<(u64, PathBuf, Content)>,
    revisions: Vec<(u64, u64)>,
}

fn versions(ed: &Editor) -> Vec<(u64, u64)> {
    ed.stories
        .tabs
        .iter()
        .map(|t| (t.id, t.draft_revision))
        .collect()
}

impl Change {
    pub fn new(ed: &Editor, a: &api::CharacterEdit) -> Result<Self> {
        use api::CharacterOp::*;
        let t = draft(ed, a.tab_id, a.expected_revision, a.ops.len())?;
        let Content::Character(old) = &t.content else {
            return Err(reject("wrong_tab", "Ожидался персонаж"));
        };
        let mut c = old.clone();
        let image = |path: &str| typed_path(ed, path, files::is_image);
        for (i, op) in a.ops.iter().enumerate() {
            (|| -> Result<()> {
                match op {
                    SetName { name } => c.name = checked_label(name)?,
                    SetDescription { description } => c.description = description.clone(),
                    AddPortrait { path, label } => c.portraits.push(Portrait {
                        uid: None,
                        label: label.clone(),
                        path: image(path)?,
                    }),
                    SetPortrait { index, path, label } => {
                        let p = c.portraits.get_mut(*index).context("Нет такого портрета")?;
                        if let Some(path) = path {
                            p.path = image(path)?;
                            p.uid = None
                        }
                        if let Some(label) = label {
                            p.label = label.clone()
                        }
                    }
                    DeletePortrait { index } => {
                        ensure!(*index < c.portraits.len(), "Нет такого портрета");
                        c.portraits.remove(*index);
                    }
                    MovePortrait { index, to } => {
                        ensure!(
                            *index < c.portraits.len() && *to < c.portraits.len(),
                            "Нет такого портрета"
                        );
                        let p = c.portraits.remove(*index);
                        c.portraits.insert(*to, p);
                    }
                }
                Ok(())
            })()
            .map_err(|e| invalid_op(i, e))?;
        }
        let changed = old
            .portraits
            .iter()
            .enumerate()
            .any(|(i, p)| c.portraits.get(i).is_none_or(|q| p.path != q.path));
        let scan = changed.then(|| Scan {
            root: ed.root.clone(),
            path: t.path.clone(),
            old: old.clone(),
            revisions: versions(ed),
            drafts: ed
                .stories
                .tabs
                .iter()
                .filter(|t| matches!(t.content, Content::Dialogue(_)))
                .map(|t| (t.id, t.path.clone(), t.content.clone()))
                .collect(),
        });
        Ok(Self {
            id: t.id,
            revision: t.draft_revision,
            next: c,
            scan,
        })
    }

    pub fn needs_scan(&self) -> bool {
        self.scan.is_some()
    }

    pub fn check(&self, task: &jobs::Task) -> Result<blake3::Hash> {
        let scan = self.scan.as_ref().context("Нет проверки портретов")?;
        task.stage("checking_portrait_references");
        let files_before = assets::inventory(&scan.root)?;
        let old = &scan.old;
        let new = &self.next;
        let speaker = rel(&scan.path);
        let mut issues = vec![];
        let mut affected = |source: &Path, id: Option<u64>, content: &Content| {
            if let Content::Dialogue(doc) = content {
                for n in &doc.nodes {
                    if n.speaker
                        .as_ref()
                        .is_none_or(|s| !astrae_dialogue::same_asset_path(s, &speaker))
                    {
                        continue;
                    }
                    let before = old.portraits.get(n.portrait).map(|p| &p.path);
                    let after = new.portraits.get(n.portrait).map(|p| &p.path);
                    if before != after {
                        issues.push(json!({"path":rel(source),"tab_id":id,"node_id":n.id,"portrait":n.portrait,"before":before,"after":after}));
                    }
                }
            }
        };
        for (id, path, content) in &scan.drafts {
            task.check()?;
            affected(path, Some(*id), content);
        }
        for file in crate::files::scan(&scan.root)?
            .iter()
            .filter(|e| !e.directory && files::is_dialogue(&e.path))
        {
            task.check()?;
            let content = Content::read(&scan.root, &file.path)
                .map_err(|e| reject("dependencies_unknown", e))?;
            affected(&file.path, None, &content);
        }
        if !issues.is_empty() {
            return Err(Rejected(
                "in_use",
                "Изменение подменит портрет в существующей реплике".into(),
                json!({"references":issues}),
            )
            .into());
        }
        Ok(files_before)
    }

    pub fn publish(self, ed: &mut Editor, files: Option<blake3::Hash>) -> Result<Reply> {
        draft(ed, self.id, self.revision, 1)?;
        let _guard = if let Some(scan) = &self.scan {
            let guard = crate::files::transfer::Lock::idle(&ed.root)?;
            if versions(ed) != scan.revisions || Some(assets::inventory(&ed.root)?) != files {
                return Err(reject(
                    "conflict",
                    "Диалоги или файлы изменились во время проверки портретов",
                ));
            }
            Some(guard)
        } else {
            None
        };
        let mut data = commit(ed, self.id, Content::Character(self.next))?;
        data["warnings"] = json!([]);
        Ok(Reply::ok(data))
    }
}
