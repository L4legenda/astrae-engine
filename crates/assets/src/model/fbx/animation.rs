//! Bake layers, Euler rotation orders, pivots and non-linear curves with ufbx.
//! Both embedded and standalone takes use the same local-space tracks.
use super::*;

pub(super) fn clips(scene: &ufbx::Scene) -> Result<Vec<ModelAnimation>> {
    let mut clips = Vec::new();
    for stack in &scene.anim_stacks {
        let baked = ufbx::bake_anim(
            scene,
            &stack.anim,
            ufbx::BakeOpts {
                key_reduction_enabled: true,
                key_reduction_rotation: true,
                ..Default::default()
            },
        )
        .map_err(|e| anyhow::anyhow!("FBX animation {}: {}", stack.element.name, e.description))?;
        let (begin, end) = if baked.playback_duration > 0. {
            (baked.playback_time_begin, baked.playback_time_end)
        } else {
            (baked.key_time_min, baked.key_time_max)
        };
        let mut channels = Vec::new();
        for track in &baked.nodes {
            let node = track.typed_id as usize;
            ensure!(node < scene.nodes.len(), "FBX: missing animated node");
            for (keys, wrap) in [
                (
                    &track.translation_keys,
                    AnimationValues::Translations as fn(_) -> _,
                ),
                (&track.scale_keys, AnimationValues::Scales),
            ] {
                if keys.is_empty() {
                    continue;
                }
                let times = times(begin, end, keys.iter().map(|k| k.time))?;
                let values: Vec<_> = times
                    .iter()
                    .map(|&t| fbx_vector(ufbx::evaluate_baked_vec3(keys, begin + f64::from(t))))
                    .collect();
                ensure!(
                    values.iter().all(|v| v.is_finite()),
                    "FBX: invalid animation vector"
                );
                channels.push(AnimationChannel {
                    node,
                    times,
                    values: wrap(values),
                    interpolation: AnimationInterpolation::Linear,
                });
            }
            let keys = &track.rotation_keys;
            if !keys.is_empty() {
                let times = times(begin, end, keys.iter().map(|k| k.time))?;
                let values: Vec<_> = times
                    .iter()
                    .map(|&t| fbx_rotation(ufbx::evaluate_baked_quat(keys, begin + f64::from(t))))
                    .collect();
                ensure!(
                    values.iter().all(|v| v.is_finite()),
                    "FBX: invalid animation rotation"
                );
                channels.push(AnimationChannel {
                    node,
                    times,
                    values: AnimationValues::Rotations(values),
                    interpolation: AnimationInterpolation::Linear,
                });
            }
        }
        if !channels.is_empty() {
            clips.push(ModelAnimation {
                name: stack.element.name.to_string(),
                channels,
            });
        }
    }
    Ok(clips)
}

// A take may have leading/trailing holds or extra keys outside the playback range.
// Preserve the end time even after ufbx reduces constant channels to a single key.
fn times(begin: f64, end: f64, keys: impl Iterator<Item = f64>) -> Result<Vec<f32>> {
    let duration = (end - begin) as f32;
    ensure!(
        duration.is_finite() && duration >= 0.,
        "FBX: invalid take duration"
    );
    let mut times = vec![0.];
    times.extend(
        keys.map(|t| (t - begin) as f32)
            .filter(|&t| t > 0. && t < duration),
    );
    times.push(duration);
    times.dedup();
    Ok(times)
}
