//! Remove a take from FBX 7 without converting the scene through a mesh exporter.
//! ufbx supplies object identities and connections. The writer copies the
//! original properties, including compressed arrays and embedded textures.
mod writer;

use super::Removal;
use anyhow::{Context, Result, ensure};
use std::collections::{HashMap, HashSet};
use ufbx::DomNode;

enum Edit {
    Drop,
    Count(i32),
}

type Edits = HashMap<*const DomNode, Edit>;

fn load(bytes: &[u8]) -> Result<ufbx::SceneRoot> {
    ufbx::load_memory(
        bytes,
        ufbx::LoadOpts {
            file_format: ufbx::FileFormat::Fbx,
            retain_dom: true,
            load_external_files: false,
            node_depth_limit: 256,
            ..Default::default()
        },
    )
    .map_err(|e| anyhow::anyhow!("FBX · {}", e.description))
}

fn id(node: &DomNode) -> Result<i64> {
    let value = node
        .values
        .first()
        .context("В FBX отсутствует ID объекта")?
        .value_int;
    ensure!(value != 0, "Неизвестный ID объекта FBX");
    Ok(value)
}

fn stack_id(stack: &ufbx::AnimStack) -> Result<i64> {
    id(stack
        .element
        .dom_node
        .as_deref()
        .context("FBX без данных клипа")?)
}

pub(super) fn remove(bytes: &[u8], removal: &Removal) -> Result<Vec<u8>> {
    let scene = load(bytes)?;
    let meta = &scene.metadata;
    ensure!(
        (7000..8000).contains(&meta.version) && !meta.big_endian,
        "Запись доступна для FBX 7.x little-endian"
    );
    let root = scene.dom_root.as_deref().context("Нет структуры FBX")?;
    // The importer skips empty stacks. When that happens only accept a
    // uniquely named take, never an offset in the filtered preview list.
    let mut matches = scene
        .anim_stacks
        .iter()
        .filter(|s| s.element.name.as_ref() == removal.name);
    let first = matches.next().context("Клип FBX не найден")?;
    let unique = matches.next().is_none();
    let stack = if scene.anim_stacks.len() == removal.count {
        let stack = scene
            .anim_stacks
            .get(removal.index)
            .context("Нет такого клипа FBX")?;
        ensure!(
            stack.element.name.as_ref() == removal.name,
            "Изменился порядок клипов FBX"
        );
        stack.as_ref()
    } else {
        ensure!(unique, "Нельзя однозначно определить клип FBX");
        first.as_ref()
    };
    let selected = stack_id(stack)?;
    let objects = root.find("Objects").context("Нет объектов FBX")?;
    let connections = root.find("Connections").context("Нет связей FBX")?;
    let mut edges = Vec::new();
    for c in &connections.children {
        ensure!(
            c.name == "C" && c.values.len() >= 3,
            "Неизвестный тип связи FBX"
        );
        edges.push((c, c.values[1].value_int, c.values[2].value_int));
    }
    // A layer or curve can feed several takes. Remove it only when every
    // owner at the previous level of the graph is also being removed.
    let mut removed = HashSet::from([selected]);
    for (parent, child) in [
        ("AnimationStack", "AnimationLayer"),
        ("AnimationLayer", "AnimationCurveNode"),
        ("AnimationCurveNode", "AnimationCurve"),
    ] {
        let mut owners = HashSet::new();
        let mut children = HashSet::new();
        for obj in &objects.children {
            if obj.name == parent {
                owners.insert(id(obj)?);
            }
            if obj.name == child {
                children.insert(id(obj)?);
            }
        }
        let mut candidates = HashSet::new();
        let mut shared = HashSet::new();
        for &(_, src, dst) in &edges {
            if children.contains(&src) && owners.contains(&dst) {
                if removed.contains(&dst) {
                    candidates.insert(src);
                } else {
                    shared.insert(src);
                }
            }
        }
        removed.extend(candidates.difference(&shared).copied());
    }
    let mut edits = Edits::new();
    let mut counts = HashMap::<&str, i32>::new();
    for obj in &objects.children {
        if removed.contains(&id(obj)?) {
            ensure!(obj.name.starts_with("Animation"), "Конфликт ID в FBX");
            edits.insert(obj, Edit::Drop);
            *counts.entry(obj.name.as_ref()).or_default() += 1;
        }
    }
    ensure!(edits.len() == removed.len(), "Конфликт ID в FBX");
    for (c, src, dst) in edges {
        if removed.contains(&src) || removed.contains(&dst) {
            edits.insert(c, Edit::Drop);
        }
    }
    if let Some(definitions) = root.find("Definitions") {
        for def in &definitions.children {
            let (count, delta) = if def.name == "Count" {
                (def, i32::try_from(removed.len())?)
            } else if def.name == "ObjectType"
                && let Some(kind) = def.values.first()
                && let Some(&delta) = counts.get(kind.value_str.as_ref())
                && let Some(count) = def.find("Count")
            {
                (count, delta)
            } else {
                continue;
            };
            let previous =
                i32::try_from(count.values.first().context("Нет счётчика FBX")?.value_int)?;
            ensure!(previous >= delta, "Неверный счётчик FBX");
            edits.insert(count, Edit::Count(previous - delta));
        }
    }
    if unique {
        if let Some(takes) = root.find("Takes") {
            for take in &takes.children {
                if matches!(take.name.as_ref(), "Take" | "Current")
                    && take
                        .values
                        .first()
                        .is_some_and(|v| v.value_str.as_ref() == removal.name)
                {
                    edits.insert(take, Edit::Drop);
                }
            }
        }
        if let Some(documents) = root.find("Documents") {
            for doc in &documents.children {
                if let Some(props) = doc.find("Properties70") {
                    for p in &props.children {
                        if p.name == "P"
                            && p.values.len() >= 5
                            && p.values[0].value_str == "ActiveAnimStackName"
                            && p.values[4].value_str.as_ref() == removal.name
                        {
                            edits.insert(p, Edit::Drop);
                        }
                    }
                }
            }
        }
    }
    let output = writer::rewrite(bytes, root, meta, edits)?;
    let check = load(&output)?;
    let kept = |s: &ufbx::Scene| {
        s.anim_stacks
            .iter()
            .map(|a| stack_id(a))
            .collect::<Result<Vec<_>>>()
    };
    let mut expected = kept(&scene)?;
    expected.retain(|&id| id != selected);
    ensure!(
        kept(&check)? == expected
            && check.meshes.len() == scene.meshes.len()
            && check.nodes.len() == scene.nodes.len()
            && check.skin_deformers.len() == scene.skin_deformers.len()
            && check.materials.len() == scene.materials.len(),
        "Проверка изменённого FBX не прошла"
    );
    Ok(output)
}
