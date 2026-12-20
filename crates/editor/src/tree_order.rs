use anyhow::{Context, Result, ensure};
use astrae_assets::authoring::{Document, Node};
use glam::Mat4;

use crate::{
    editor::Tab,
    selection::Target,
    transform::{components, degrees, scale},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Drop {
    Root,
    Inside(u64),
    Before(u64),
    After(u64),
}

struct Placement {
    index: usize,
    node: Node,
    insertion: usize,
}

impl Placement {
    fn new(doc: &Document, source: u64, drop: Drop, keep_world: bool) -> Result<Option<Self>> {
        let nodes = &doc.nodes;
        let index = nodes
            .iter()
            .position(|node| node.id == source)
            .context("Объект больше не существует")?;
        let original = &nodes[index];
        let (parent, anchor) = match drop {
            Drop::Root => (None, None),
            Drop::Inside(target) => {
                let target = nodes
                    .iter()
                    .find(|node| node.id == target)
                    .context("Целевой объект больше не существует")?;
                (Some(target.id), None)
            }
            Drop::Before(target) | Drop::After(target) => {
                let anchor = nodes
                    .iter()
                    .position(|node| node.id == target)
                    .context("Целевой объект больше не существует")?;
                if anchor == index {
                    return Ok(None);
                }
                (nodes[anchor].parent, Some(anchor))
            }
        };
        let mut node = original.clone();
        if parent != original.parent {
            let mut cursor = parent;
            while let Some(id) = cursor {
                ensure!(
                    id != source,
                    "Нельзя поместить объект внутрь себя или своей ветки"
                );
                cursor = nodes
                    .iter()
                    .find(|node| node.id == id)
                    .and_then(|node| node.parent);
            }
            if keep_world {
                let poses = doc.world_poses()?;
                let parent_pose = parent.map_or(Mat4::IDENTITY, |parent| poses[&parent].0);
                let local = parent_pose.inverse() * poses[&source].0;
                set_local_matrix(&mut node, local)?;
            }
            node.parent = parent;
        }

        let siblings: Vec<_> = nodes
            .iter()
            .enumerate()
            .filter_map(|(i, node)| (i != index && node.parent == parent).then_some(i))
            .collect();
        let position = anchor.map_or(siblings.len(), |anchor| {
            siblings.partition_point(|&i| i < anchor) + usize::from(matches!(drop, Drop::After(_)))
        });
        if parent == original.parent && siblings.partition_point(|&i| i < index) == position {
            return Ok(None);
        }
        let insert_before_removal = siblings
            .get(position)
            .copied()
            .or_else(|| siblings.last().map(|&i| i + 1))
            .or_else(|| {
                parent.and_then(|id| nodes.iter().position(|node| node.id == id).map(|i| i + 1))
            })
            .unwrap_or(nodes.len());
        let insertion = insert_before_removal - usize::from(index < insert_before_removal);
        Ok(Some(Self {
            index,
            node,
            insertion,
        }))
    }
}

pub(crate) fn set_local_matrix(node: &mut Node, local: Mat4) -> Result<()> {
    let (size, rotation) = components(local, scale(node));
    ensure!(
        local.is_finite()
            && rotation.is_finite()
            && size.is_finite()
            && size.abs().min_element() >= 1e-6,
        "Новый родитель требует недопустимого масштаба"
    );
    let expected = Mat4::from_scale_rotation_translation(size, rotation, local.w_axis.truncate());
    let scale_matches = (0..3).all(|axis| {
        let source = local.col(axis).truncate();
        let error = expected.col(axis).truncate() - source;
        error.abs().max_element() <= source.abs().max_element().max(1.) * 1e-5
    });
    ensure!(
        scale_matches,
        "Новый родитель требует сдвига осей, чтобы сохранить мировую позу"
    );
    node.transform.translation = local.w_axis.truncate().into();
    node.transform.rotation_degrees = degrees(rotation);
    if size.x > 0. && size.x == size.y && size.x == size.z {
        node.transform.scale = size.x;
        node.axis_scale = None;
    } else {
        node.transform.scale = 1.;
        node.axis_scale = Some(size.into());
    }
    Ok(())
}

pub fn can_place(tab: &Tab, source: u64, drop: Drop) -> bool {
    Placement::new(&tab.document, source, drop, true).is_ok_and(|plan| plan.is_some())
}

pub fn place(tab: &mut Tab, source: u64, drop: Drop) -> Result<bool> {
    place_with_pose(tab, source, drop, true)
}

pub(crate) fn place_with_pose(
    tab: &mut Tab,
    source: u64,
    drop: Drop,
    keep_world: bool,
) -> Result<bool> {
    let Some(placement) = Placement::new(&tab.document, source, drop, keep_world)? else {
        return Ok(false);
    };
    let before = tab.document.clone();
    tab.document.nodes.remove(placement.index);
    tab.document
        .nodes
        .insert(placement.insertion, placement.node);
    tab.selection.replace(Some(Target::Node(source)));
    tab.reveal_in_tree = tab.selection.active();
    tab.checkpoint(before);
    Ok(true)
}
