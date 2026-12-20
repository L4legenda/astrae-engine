use std::collections::{HashMap, HashSet};

use astrae_assets::authoring::{Document, Node};
use egui::Modifiers;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Node(u64),
    Camera,
    Environment,
}

#[derive(Default, PartialEq, Eq, Clone)]
pub struct Selection(Vec<Target>);

impl Selection {
    pub fn targets(&self) -> impl Iterator<Item = Target> + '_ {
        self.0.iter().copied()
    }

    pub fn active(&self) -> Option<Target> {
        self.0.last().copied()
    }

    pub fn contains(&self, target: Target) -> bool {
        self.0.contains(&target)
    }

    pub fn replace(&mut self, target: Option<Target>) {
        self.0.clear();
        self.0.extend(target);
    }

    pub fn apply(
        &mut self,
        targets: impl IntoIterator<Item = Target>,
        mods: Modifiers,
        click: bool,
    ) {
        if !mods.ctrl && !mods.shift {
            self.0.clear();
        }
        for target in targets {
            if let Some(index) = self.0.iter().position(|item| *item == target) {
                if mods.ctrl || (mods.shift && click) {
                    self.0.remove(index);
                }
            } else if !mods.ctrl {
                self.0.push(target);
            }
        }
    }

    pub fn ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.0.iter().filter_map(|target| match target {
            Target::Node(id) => Some(*id),
            _ => None,
        })
    }

    pub fn roots(&self, doc: &Document) -> HashSet<u64> {
        let selected: HashSet<_> = self.ids().collect();
        let parents: HashMap<_, _> = doc
            .nodes
            .iter()
            .map(|node| (node.id, node.parent))
            .collect();
        selected
            .iter()
            .copied()
            .filter(|id| {
                let mut ancestor = parents.get(id).copied().flatten();
                while let Some(parent) = ancestor {
                    if selected.contains(&parent) {
                        return false;
                    }
                    ancestor = parents.get(&parent).copied().flatten();
                }
                true
            })
            .collect()
    }

    pub fn prune(&mut self, doc: &Document) {
        let present: HashSet<_> = doc.nodes.iter().map(|node| node.id).collect();
        self.0.retain(|target| match target {
            Target::Node(id) => present.contains(id),
            _ => true,
        });
    }

    pub fn remap(&mut self, replacements: &HashMap<u64, u64>) {
        self.0.retain_mut(|target| match target {
            Target::Node(id) => {
                if let Some(&replacement) = replacements.get(id) {
                    *id = replacement;
                    true
                } else {
                    false
                }
            }
            _ => false,
        });
    }
}

pub fn branch_ids(nodes: &[Node], mut ids: HashSet<u64>) -> HashSet<u64> {
    let mut children = HashMap::<_, Vec<_>>::new();
    for node in nodes {
        if let Some(parent) = node.parent {
            children.entry(parent).or_default().push(node.id);
        }
    }
    let mut pending: Vec<_> = ids.iter().copied().collect();
    while let Some(id) = pending.pop() {
        if let Some(branch) = children.get(&id) {
            pending.extend(branch.iter().copied().filter(|child| ids.insert(*child)));
        }
    }
    ids
}
