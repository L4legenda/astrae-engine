use super::*;
use std::collections::{BTreeMap, HashSet, VecDeque};

struct Drafts {
    root: PathBuf,
    manifest: PathBuf,
    tabs: BTreeMap<PathBuf, (u64, u64, Content)>,
    values: BTreeMap<u64, Var>,
}
impl Sources for Drafts {
    fn root(&self) -> &Path {
        &self.root
    }
    fn draft_at(&self, path: &Path) -> Option<&Content> {
        self.tabs.get(path).map(|(_, _, content)| content)
    }
}

pub(in crate::mcp) fn start(
    ed: &Editor,
    a: &api::DialogueValidate,
    task: jobs::Task,
) -> Result<Reply> {
    let drafts = Drafts {
        root: ed.root.clone(),
        manifest: ed.manifest_path.clone(),
        tabs: ed
            .stories
            .tabs
            .iter()
            .map(|t| (t.path.clone(), (t.id, t.draft_revision, t.content.clone())))
            .collect(),
        values: ed.stories.tests.clone(),
    };
    let query = a.clone();
    task.run(move |task| check_graph(&drafts, &query, task))
}

pub(super) fn warnings(path: &Path, d: &Dialogue) -> Vec<Value> {
    d.node_warnings().into_iter().map(|w|json!({
        "path":rel(path),"node_id":w.node,"field":if w.answer.is_some(){"choices"}else{"node"},
        "answer":w.answer,"message":w.message,"severity":"warning"
    })).collect()
}

fn check_graph(ed: &Drafts, a: &api::DialogueValidate, task: &jobs::Task) -> Result<Reply> {
    task.stage("validating_graphs");
    let (path, content, rev) = match (a.tab_id, a.test_id.as_ref(), a.path.as_deref()) {
        (Some(id), None, None) => {
            let (path, (_, rev, content)) = ed
                .tabs
                .iter()
                .find(|(_, entry)| entry.0 == id)
                .ok_or_else(|| reject("wrong_tab", "Нужна вкладка диалога"))?;
            (path.clone(), content.clone(), Some(*rev))
        }
        (None, Some(_), Some(raw)) => {
            let path = assets::existing(&ed.root, raw)?;
            ensure!(files::is_dialogue(&path), "Ожидался .dialog");
            let rev = ed.tabs.get(&path).map(|entry| entry.1);
            let content = content_at(ed, &path)?;
            (path, content, rev)
        }
        _ => anyhow::bail!("Укажите tab_id либо test_id и path"),
    };
    let Content::Dialogue(doc) = content else {
        return Err(reject("wrong_tab", "Ожидался диалог"));
    };
    let (vars, cat_revision) = read_catalog(&ed.root)?;
    let mut queue = VecDeque::from([(path.clone(), doc.clone())]);
    let mut visited = HashSet::from([path.clone()]);
    let mut issues = vec![];
    while let Some((p, d)) = queue.pop_front() {
        task.check()?;
        issues.extend(warnings(&p, &d));
        for n in d.nodes {
            let mut error = |field: &str, answer: Option<usize>, why: String| {
                issues.push(json!({"path":rel(&p),"node_id":n.id,"field":field,"answer":answer,"message":why,"severity":"error"}));
            };
            if n.kind == NodeKind::Start && !n.output_connected(0) {
                error("start", None, "Нет перехода из начала".into())
            }
            for (idx, c) in std::iter::once((None, &n.condition)).chain(
                n.choices
                    .iter()
                    .enumerate()
                    .map(|(i, c)| (Some(i), &c.condition)),
            ) {
                if let Err(e) = batch::validate_condition(&vars, c) {
                    error("condition", idx, e.to_string())
                }
            }
            if let Some(s) = &n.speaker {
                let check = || -> Result<()> {
                    let name = character(ed, s, n.portrait)?;
                    if let Content::Character(c) = content_at(ed, Path::new(&name))?
                        && let Some(portrait) = c.portraits.get(n.portrait)
                    {
                        typed_path(ed, &portrait.path, files::is_image)?;
                    }
                    Ok(())
                };
                if let Err(e) = check() {
                    error("speaker", None, e.to_string())
                }
            }
            for dep in n
                .dialogue
                .iter()
                .chain(n.choices.iter().filter_map(|c| c.dialogue.as_ref()))
            {
                let linked = || -> Result<Option<(PathBuf, Dialogue)>> {
                    let path = PathBuf::from(typed_path(ed, dep, files::is_dialogue)?);
                    if visited.contains(&path) {
                        return Ok(None);
                    }
                    ensure!(visited.len() < 64, "Слишком много связанных графов");
                    let Content::Dialogue(d) = content_at(ed, &path)? else {
                        anyhow::bail!("Ожидался диалог")
                    };
                    Ok(Some((path, d)))
                };
                match linked() {
                    Ok(Some((p, d))) => {
                        visited.insert(p.clone());
                        queue.push_back((p, d))
                    }
                    Err(e) => error("dialogue", None, e.to_string()),
                    _ => (),
                }
            }
        }
    }
    task.check()?;
    let issue = match crate::editor::narrative::compile_graph(
        &ed.root,
        &ed.manifest,
        &path,
        &doc,
        &vars,
        &ed.values,
        |p| ed.draft_at(p).cloned(),
    ) {
        Ok(preview) => preview.issue,
        Err(e) => Some(format!("{e:#}")),
    };
    if let Some(message) = issue.as_ref() {
        issues.push(json!({"path":rel(&path),"node_id":doc.nodes.iter().find(|n|n.kind==NodeKind::Start).map(|n|n.id),
            "field":"preview","severity":"error","message":message}));
    }
    task.check()?;
    if Revision::read(&ed.root.join(".dialogue-variables.json"))? != cat_revision {
        return Err(reject(
            "conflict",
            "Каталог переменных изменился во время проверки",
        ));
    }
    let inputs = ed
        .tabs
        .iter()
        .map(|(path, (tab, rev, _))| json!({"tab_id":tab,"path":rel(path),"revision":rev}))
        .collect::<Vec<_>>();
    Ok(Reply::ok(
        json!({"path":rel(&path),"revision":rev,"catalog_revision":assets::version(cat_revision),"drafts":inputs,"test_id":a.test_id,
        "valid":!issues.iter().any(|e|e["severity"]=="error"),"preview_available":issue.is_none(),
        "issues":issues,"graphs":visited.len()}),
    ))
}
