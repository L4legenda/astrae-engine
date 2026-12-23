//! The document stays at rest. Only the chosen visible instance gets a pose.
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, OnceLock},
};

use astrae_assets::{
    Assets, MeshId, Vertex,
    model::{MeshBounds, ModelAnimation, ModelId, ModelPose, MotionTarget},
};
use astrae_render::{EditorShading, Gpu, RenderObject, Renderer};
use glam::Vec3;

use super::{PreviewScene, RenderNode, Tab};
use crate::files::animation::{Removal, Saved};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Rig {
    pub node: u64,
    source: ModelId,
    generation: u64,
}

#[derive(Clone)]
pub(crate) struct Clip {
    pub name: String,
    pub duration: f32,
    external: Option<Arc<External>>,
}

impl Clip {
    pub(crate) fn is_external(&self) -> bool {
        self.external.is_some()
    }
}

struct External {
    path: PathBuf,
    motion: ModelAnimation,
}

pub(crate) struct AnimationTarget {
    pub rig: Rig,
    pub name: String,
    pub clips: Arc<[Clip]>,
    pub character: bool,
    pub skinned: bool,
    instance: usize,
    model: ModelId,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct AnimationSample {
    pub tab: u64,
    pub rig: Rig,
    pub clip: usize,
    pub time: f32,
}

struct CachedPose {
    pose: ModelPose,
    flat: Option<MeshId>,
}

struct Applied {
    request: AnimationSample,
    clips: Arc<[Clip]>,
    instance: usize,
    model: ModelId,
    rest: RenderObject,
    flat: bool,
    bounds: Option<(Vec3, Vec3)>,
    vertices: OnceLock<Vec<Vertex>>,
}

#[derive(Default)]
pub(super) struct Animations {
    generation: u64,
    targets: Vec<AnimationTarget>,
    clips: HashMap<ModelId, Arc<[Clip]>>,
    poses: HashMap<ModelId, CachedPose>,
    imports: HashMap<(u64, Rig), Arc<[Clip]>>,
    applied: Option<Applied>,
}

fn embedded_clips(rig: &astrae_assets::model::Model) -> Arc<[Clip]> {
    rig.animations
        .iter()
        .enumerate()
        .map(|(index, clip)| {
            let name = clip.name.trim();
            let duration = rig.animation_duration(index);
            Clip {
                name: if name.is_empty() {
                    format!("Анимация {}", index + 1)
                } else {
                    name.to_owned()
                },
                duration: if duration.is_finite() { duration } else { 0. },
                external: None,
            }
        })
        .collect()
}

impl Animations {
    pub(super) fn reset(&mut self, reload: bool) {
        self.applied = None;
        self.targets.clear();
        if reload {
            self.generation = self.generation.wrapping_add(1);
            self.clips.clear();
            self.poses.clear();
            self.imports.clear();
        }
    }

    pub(super) fn restore_imports(&mut self, tab: u64) {
        if !self.imports.is_empty() {
            for target in &mut self.targets {
                if let Some(clips) = self.imports.get(&(tab, target.rig)) {
                    target.clips = Arc::clone(clips);
                }
            }
        }
    }

    pub(super) fn register(
        &mut self,
        assets: &Assets,
        node: &RenderNode,
        instance: usize,
        name: &str,
    ) {
        let Some(model) = assets.surface_model(node.mesh) else {
            return;
        };
        let source = assets.animation_source(model);
        let rig = assets.model(source);
        if rig.animations.is_empty() && rig.skins.is_empty() {
            return;
        }
        let clips = self
            .clips
            .entry(source)
            .or_insert_with(|| embedded_clips(rig));
        self.targets.push(AnimationTarget {
            rig: Rig {
                node: node.id,
                source,
                generation: self.generation,
            },
            name: if name.is_empty() {
                rig.name.clone()
            } else {
                name.to_owned()
            },
            clips: Arc::clone(clips),
            character: !rig.skins.is_empty() || model != source,
            skinned: !rig.skins.is_empty(),
            instance,
            model,
        });
    }

    fn vertices<'a>(&self, assets: &Assets, active: &'a Applied) -> &'a [Vertex] {
        active
            .vertices
            .get_or_init(|| self.poses[&active.model].pose.vertices(assets))
    }
}

impl PreviewScene {
    pub(crate) fn animation_targets(&self, tab: &Tab) -> &[AnimationTarget] {
        if self.last_tab == Some((tab.id, tab.scene_revision)) {
            &self.animations.targets
        } else {
            &[]
        }
    }

    pub(crate) fn motion_target(&self, target: &AnimationTarget) -> MotionTarget {
        self.assets.model(target.rig.source).motion_target()
    }

    pub(crate) fn prune_animations(&mut self, tabs: &[Tab]) {
        self.animations
            .imports
            .retain(|(id, _), _| tabs.iter().any(|tab| tab.id == *id));
    }

    /// Attach only after the background decoder returns to the same live rig.
    /// Reopening a file replaces its previous takes instead of duplicating them.
    pub(crate) fn attach_fbx(
        &mut self,
        tab: u64,
        rig: Rig,
        path: PathBuf,
        motions: Vec<ModelAnimation>,
    ) -> Option<usize> {
        if self.last_tab?.0 != tab || motions.is_empty() {
            return None;
        }
        let target = self.animations.targets.iter_mut().find(|t| t.rig == rig)?;
        let mut clips: Vec<_> = target
            .clips
            .iter()
            .filter(|c| c.external.as_ref().is_none_or(|x| x.path != path))
            .cloned()
            .collect();
        let first = clips.len();
        let file = path.file_stem()?.to_string_lossy();
        for (index, motion) in motions.into_iter().enumerate() {
            let name = if motion.name.trim().is_empty() {
                format!("{file} · {}", index + 1)
            } else {
                format!("{file} · {}", motion.name.trim())
            };
            clips.push(Clip {
                name,
                duration: motion.duration(),
                external: Some(Arc::new(External {
                    path: path.clone(),
                    motion,
                })),
            });
        }
        target.clips = clips.into();
        self.animations
            .imports
            .insert((tab, rig), Arc::clone(&target.clips));
        Some(first)
    }

    pub(crate) fn embedded_removal(
        &self,
        target: &AnimationTarget,
        index: usize,
    ) -> Option<Removal> {
        let source = target.rig.source;
        let (path, before) = self.assets.animation_file(source)?;
        let clips = &self.assets.model(source).animations;
        Some(Removal {
            path: path.to_owned(),
            before,
            index,
            name: clips.get(index)?.name.clone(),
            count: clips.len(),
        })
    }

    pub(crate) fn detach_motion(&mut self, tab: u64, rig: Rig, index: usize) -> bool {
        let Some(clips) = self.animations.imports.get_mut(&(tab, rig)) else {
            return false;
        };
        if !clips.get(index).is_some_and(Clip::is_external) {
            return false;
        }
        let mut kept = clips.to_vec();
        kept.remove(index);
        *clips = kept.into();
        if self.last_tab.is_some_and(|key| key.0 == tab)
            && let Some(t) = self.animations.targets.iter_mut().find(|t| t.rig == rig)
        {
            t.clips = Arc::clone(clips);
        }
        if !clips.iter().any(Clip::is_external) {
            self.animations.imports.remove(&(tab, rig));
        }
        true
    }

    /// Update all instances of this source, preserving per-tab external takes.
    pub(crate) fn animation_saved(&mut self, saved: &Saved) {
        let edit = &saved.removal;
        let sources =
            self.assets
                .forget_animation(&edit.path, edit.before, saved.after, edit.index);
        for source in sources {
            let Some(base) = self.animations.clips.get_mut(&source) else {
                continue;
            };
            *base = embedded_clips(self.assets.model(source));
            for ((_, rig), clips) in &mut self.animations.imports {
                if rig.source == source {
                    *clips = base
                        .iter()
                        .chain(clips.iter().filter(|c| c.is_external()))
                        .cloned()
                        .collect();
                }
            }
            for target in &mut self.animations.targets {
                if target.rig.source == source {
                    target.clips = base.clone();
                }
            }
        }
        if let Some((tab, _)) = self.last_tab {
            self.animations.restore_imports(tab);
        }
        self.animations
            .targets
            .retain(|t| t.skinned || !t.clips.is_empty());
    }

    pub(crate) fn animation_bounds(&self, target: &AnimationTarget) -> MeshBounds {
        let node = &self.nodes[target.instance];
        let (min, max) = self.node_bounds(node.id, node.mesh);
        MeshBounds { min, max }.transformed(node.model)
    }

    /// Called after the second scene sync. Re-check the identity here because a
    /// tab change, asset reload or visibility edit may have occurred during UI.
    pub(crate) fn set_animation(
        &mut self,
        request: Option<AnimationSample>,
        shading: EditorShading,
    ) {
        let state = &mut self.animations;
        let flat = matches!(shading, EditorShading::Wire | EditorShading::Solid)
            || !self.materials_main.active();
        let next = request.and_then(|sample| {
            if self.last_tab?.0 != sample.tab || !sample.time.is_finite() {
                return None;
            }
            let target = state.targets.iter().find(|t| t.rig == sample.rig)?;
            target.clips.get(sample.clip)?;
            Some((sample, target.instance, target.model, &target.clips))
        });
        if let Some(active) = &state.applied {
            if next.is_some_and(|(sample, _, _, clips)| {
                sample == active.request && flat == active.flat && Arc::ptr_eq(clips, &active.clips)
            }) {
                return;
            }
            if next.is_none_or(|(_, instance, _, _)| {
                active.instance != instance || active.flat != flat
            }) {
                self.frame.objects[active.instance] = active.rest;
                self.materials_main.set_model_pose(
                    &mut self.assets,
                    &self.frame,
                    active.instance,
                    None,
                );
                state.applied = None;
                self.revision += 1;
                self.static_revision = self.revision;
            }
        }
        let Some((sample, instance, model, clips)) = next else {
            return;
        };
        let cached = state.poses.entry(model).or_insert_with(|| CachedPose {
            pose: ModelPose::new(&self.assets, model),
            flat: None,
        });
        if let Some(external) = &clips[sample.clip].external {
            cached
                .pose
                .sample_motion(&mut self.assets, &external.motion, sample.time);
        } else {
            cached
                .pose
                .sample(&mut self.assets, sample.clip, sample.time);
        }
        self.materials_main.set_model_pose(
            &mut self.assets,
            &self.frame,
            instance,
            Some(&cached.pose),
        );
        self.revision += 1;
        let rest = state
            .applied
            .as_ref()
            .map_or(self.frame.objects[instance], |a| a.rest);
        if flat && state.applied.is_none() {
            let mesh = *cached.flat.get_or_insert_with(|| {
                self.assets
                    .add_mesh(self.assets.mesh(self.nodes[instance].mesh).clone())
            });
            self.frame.objects[instance] = rest.with_dynamic_mesh(mesh);
            self.static_revision = self.revision;
        }
        state.applied = Some(Applied {
            request: sample,
            clips: Arc::clone(clips),
            instance,
            model,
            rest,
            flat,
            bounds: cached.pose.bounds(&self.assets).map(|b| (b.min, b.max)),
            vertices: OnceLock::new(),
        });
    }

    pub(in crate::preview) fn upload_pose(&self, gpu: &Gpu, renderer: &mut Renderer) {
        if let Some(active) = &self.animations.applied
            && active.flat
        {
            renderer.write_editor_vertices(
                gpu,
                &self.assets,
                &self.frame.objects[active.instance],
                self.animations.vertices(&self.assets, active),
            );
        }
    }

    pub(super) fn node_bounds(&self, id: u64, mesh: MeshId) -> (Vec3, Vec3) {
        self.animations
            .applied
            .as_ref()
            .filter(|a| a.request.rig.node == id)
            .and_then(|a| a.bounds)
            .unwrap_or_else(|| self.bounds[&mesh])
    }

    pub(super) fn node_vertices(&self, node: &RenderNode) -> &[Vertex] {
        if let Some(active) = &self.animations.applied
            && active.request.rig.node == node.id
        {
            return self.animations.vertices(&self.assets, active);
        }
        &self.assets.mesh(node.mesh).vertices
    }
}

#[cfg(test)]
#[path = "../../../../../ai-tests/editor/checks/animations.rs"]
mod tests;
