//! Camera-local visibility and draw order. A colour copy for refraction can
//! split one queue into two render passes without classifying the scene again.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    All,
    Opaque,
    Transparent,
}

#[derive(Clone, Copy)]
struct Draw {
    index: u32,
    priority: i8,
    transparent: bool,
    depth: f32,
}

#[derive(Default)]
pub(super) struct DrawList(Vec<Draw>);

impl DrawList {
    fn sort_layers(&mut self) {
        // The original object index makes the order stable without sort scratch.
        self.0.sort_unstable_by_key(|d| (d.priority, d.index));
    }

    fn sort_blends(&mut self) {
        self.0.sort_unstable_by(|a, b| {
            a.priority
                .cmp(&b.priority)
                .then_with(|| b.depth.total_cmp(&a.depth))
                .then_with(|| a.index.cmp(&b.index))
        });
    }

    fn indices(&self, phase: Phase) -> impl Iterator<Item = u32> + '_ {
        self.0
            .iter()
            .filter(move |draw| match phase {
                Phase::All => true,
                Phase::Opaque => !draw.transparent,
                Phase::Transparent => draw.transparent,
            })
            .map(|draw| draw.index)
    }

    pub(super) fn draws<'a>(
        &'a self,
        objects: &'a [PbrObject<'_>],
        phase: Phase,
    ) -> impl Iterator<Item = ((ModelMeshId, PbrMaterialId), u32)> + 'a {
        self.indices(phase).map(|index| {
            let object = &objects[index as usize];
            ((object.mesh, object.material), index)
        })
    }
}

#[derive(Default)]
pub(super) struct DrawQueue {
    pub visible: Vec<bool>,
    pub reflected: bool,
    pub opaque: DrawList,
    pub masks: DrawList,
    pub blends: DrawList,
    pub adds: DrawList,
    pub prepass: DrawList,
    pub effects: DrawList,
    pub pending: Vec<(PbrMaterialId, surface::Variant)>,
    /// Kept in original instance order so adjacent motion draws can be merged.
    pub motion: Vec<u32>,
    pub proximity: bool,
    pub refraction: bool,
    pub camera_dependent_shadows: bool,
    pub custom_opaque: bool,
}

impl DrawQueue {
    pub(super) fn prepare(
        &mut self,
        frame: &PbrFrame<'_>,
        bounds: &[Option<MeshBounds>],
        frustum: &Frustum,
        materials: &[GpuMaterial],
        reflected: bool,
    ) {
        debug_assert_eq!(bounds.len(), frame.objects.len());
        self.visible.clear();
        self.reflected = reflected;
        self.visible.reserve(bounds.len());
        self.opaque.0.clear();
        self.masks.0.clear();
        self.blends.0.clear();
        self.adds.0.clear();
        self.prepass.0.clear();
        self.effects.0.clear();
        self.pending.clear();
        self.motion.clear();
        self.proximity = false;
        self.refraction = false;
        self.camera_dependent_shadows = false;
        self.custom_opaque = false;
        let mut has_priority = false;
        let track_motion = !reflected && frame.uses_temporal_aa();
        for (index, (object, bounds)) in frame.objects.iter().zip(bounds).enumerate() {
            let visible = !(reflected && object.mirror)
                && bounds.is_none_or(|b| frustum.intersects_bounds(b.min, b.max));
            self.visible.push(visible);
            let Some(material) = materials.get(object.material.0) else {
                continue;
            };
            let surface = material.surface.as_ref();
            // A caster outside the camera frustum can still affect a visible receiver.
            self.camera_dependent_shadows |=
                surface.is_some_and(|s| s.camera_dependent && s.casts_shadows);
            if !visible {
                continue;
            }
            if let Some(s) = surface {
                self.proximity |= s.proximity;
                self.refraction |= s.refraction;
            }
            if object.outline_only {
                continue;
            }
            if let Some(surface) = surface {
                let variant = surface::Variant::new(object.opacity, reflected);
                if surface.resolved(variant).is_none() {
                    self.pending.push((object.material, variant));
                }
            }
            let alpha = material.alpha_mode_at(object.opacity);
            let silhouette = surface.is_some_and(|s| s.silhouette.is_some());
            let draw = Draw {
                index: index as u32,
                priority: surface.map_or(0, |s| s.priority),
                transparent: matches!(alpha, AlphaMode::Blend | AlphaMode::Add),
                depth: 0.0,
            };
            has_priority |= draw.priority != 0;
            if track_motion
                && object.motion_id.is_some()
                && !object.mirror
                && !draw.transparent
                && surface.is_none_or(|s| !s.key.points)
            {
                self.motion.push(draw.index);
            }
            if surface.is_some_and(|s| s.prepass) {
                self.prepass.0.push(draw);
            }
            if silhouette {
                self.effects.0.push(draw);
            }
            match alpha {
                AlphaMode::Opaque if object.assembly_progress.is_some() || silhouette => {
                    self.masks.0.push(draw)
                }
                AlphaMode::Opaque => {
                    self.custom_opaque |= surface.is_some();
                    self.opaque.0.push(draw);
                }
                AlphaMode::Mask => self.masks.0.push(draw),
                AlphaMode::Add => self.adds.0.push(draw),
                AlphaMode::Blend => {
                    // Project once per object, including for orthographic and mirrored views.
                    let center = bounds.map_or_else(
                        || object.transform.w_axis.truncate(),
                        |b| (b.min + b.max) * 0.5,
                    );
                    let depth = frame.view_projection.project_point3(center).z;
                    self.blends.0.push(Draw { depth, ..draw });
                }
            }
        }
        self.blends.sort_blends();
        if has_priority {
            self.opaque.sort_layers();
            self.masks.sort_layers();
            self.adds.sort_layers();
            self.prepass.sort_layers();
            self.effects.sort_layers();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translucent_objects_follow_the_camera_and_keep_equal_depth_order() {
        let mut draws = DrawList::default();
        for (index, depth) in [0.1, 0.8, 0.1, 0.6].into_iter().enumerate() {
            draws.0.push(Draw {
                index: index as u32,
                priority: 0,
                transparent: true,
                depth,
            });
        }
        draws.sort_blends();
        assert_eq!(draws.indices(Phase::All).collect::<Vec<_>>(), [1, 3, 0, 2]);
        for draw in &mut draws.0 {
            draw.depth = 1.0 - draw.depth;
        }
        draws.sort_blends();
        assert_eq!(draws.indices(Phase::All).collect::<Vec<_>>(), [0, 2, 3, 1]);
    }

    #[test]
    fn priorities_precede_depth_and_split_auxiliary_passes_keep_authored_order() {
        let mut draws = DrawList::default();
        for (index, priority) in [1, -1, 1, -1, 1, 0].into_iter().enumerate() {
            draws.0.push(Draw {
                index: index as u32,
                priority,
                transparent: index % 3 != 0,
                depth: index as f32,
            });
        }
        draws.sort_blends();
        assert_eq!(
            draws.indices(Phase::All).collect::<Vec<_>>(),
            [3, 1, 5, 4, 2, 0]
        );
        draws.sort_layers();
        assert_eq!(
            draws.indices(Phase::All).collect::<Vec<_>>(),
            [1, 3, 5, 0, 2, 4]
        );
        assert_eq!(draws.indices(Phase::Opaque).collect::<Vec<_>>(), [3, 0]);
        assert_eq!(
            draws.indices(Phase::Transparent).collect::<Vec<_>>(),
            [1, 5, 2, 4]
        );
    }
}
