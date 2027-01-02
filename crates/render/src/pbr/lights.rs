//! Assign shadow layers and pack the shader's light slots in one traversal.
use super::*;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
pub(super) struct LightSlot {
    position_range: [f32; 4],
    direction_kind: [f32; 4],
    color_intensity: [f32; 4],
    shadow: [f32; 4],
    half_width: [f32; 4],
    half_height: [f32; 4],
}

const _: () = assert!(size_of::<[LightSlot; MAX_LIGHTS]>() <= 16 * 1024);

/// Only projection inputs belong in the shadow cache. The colour, intensity
/// and slot number of a light can change without changing its depth map.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct ShadowLights {
    pub point: [Option<(Vec3, f32)>; MAX_SHADOW_LIGHTS],
    pub directional: Option<Vec3>,
}

impl ShadowLights {
    fn assign(&mut self, light: &Light) -> f32 {
        if light.shadows {
            match light.kind {
                LightKind::Directional if self.directional.is_none() => {
                    self.directional = Some(light.direction);
                    return -2.;
                }
                LightKind::Point | LightKind::Spot { .. } if light.range > 0. => {
                    if let Some(index) = self.point.iter().position(Option::is_none) {
                        self.point[index] = Some((light.position, light.range));
                        return (index * SHADOW_FACES) as f32;
                    }
                }
                _ => {}
            }
        }
        -1.
    }

    pub(super) fn is_empty(&self) -> bool {
        self.point[0].is_none() && self.directional.is_none()
    }
}

impl LightSlot {
    fn new(light: &Light, layer: f32) -> Self {
        let mut shadow = [layer, 0., 0., f32::from(light.contact_shadows)];
        let mut axes = [[0.; 4]; 2];
        let kind = match light.kind {
            LightKind::Directional => 0.,
            LightKind::Point => 1.,
            LightKind::Spot {
                inner_cos,
                outer_cos,
            } => {
                shadow[1] = inner_cos;
                shadow[2] = outer_cos;
                2.
            }
            LightKind::Rect {
                half_width,
                half_height,
            } => {
                axes = [
                    half_width.extend(0.).to_array(),
                    half_height.extend(0.).to_array(),
                ];
                3.
            }
        };
        Self {
            position_range: light.position.extend(light.range).to_array(),
            direction_kind: light.direction.extend(kind).to_array(),
            color_intensity: [light.color.x, light.color.y, light.color.z, light.intensity],
            shadow,
            half_width: axes[0],
            half_height: axes[1],
        }
    }
}

/// Keep a dense prefix and one sentinel, so small rooms skip unused slots.
/// The bool reports changes to the GPU uniform independently of shadow reuse.
pub(super) fn prepare(lights: &[Light], slots: &mut Vec<LightSlot>) -> (ShadowLights, bool) {
    let count = lights.len().min(MAX_LIGHTS);
    let len = (count + 1).min(MAX_LIGHTS);
    let mut changed = slots.len() != len;
    slots.resize(len, LightSlot::zeroed());
    let mut shadows = ShadowLights::default();
    for (slot, light) in slots[..count].iter_mut().zip(lights) {
        let next = LightSlot::new(light, shadows.assign(light));
        if *slot != next {
            changed = true;
            *slot = next;
        }
    }
    if count < MAX_LIGHTS && slots[count].direction_kind[3] != -1.0 {
        slots[count].direction_kind[3] = -1.0;
        changed = true;
    }
    (shadows, changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animated_colour_updates_uniforms_without_invalidating_depth() {
        let mut point = Light::point(Vec3::ZERO, Vec3::ONE, 1., 10.).with_shadows();
        let sun = Light::directional(Vec3::NEG_Y, Vec3::ONE, 1.).with_shadows();
        let mut slots = Vec::new();
        let (first, changed) = prepare(&[point, sun], &mut slots);
        assert!(changed);
        assert!(!prepare(&[point, sun], &mut slots).1);
        point.color = Vec3::Z;
        point.intensity = 0.2;
        let (same, changed) = prepare(&[sun, point], &mut slots);
        assert!(changed);
        assert_eq!(first, same);
        assert_eq!(slots[0].shadow[0], -2.);
        assert_eq!(slots[1].shadow[0], 0.);
        point.range += 1.;
        assert_ne!(first, prepare(&[sun, point], &mut slots).0);
    }

    #[test]
    fn caps_layer_assignment_and_restores_the_sentinel_on_shrink() {
        let lamp = Light::point(Vec3::ZERO, Vec3::ONE, 1., 10.).with_shadows();
        let sun = Light::directional(Vec3::Y, Vec3::ONE, 1.).with_shadows();
        let mut lights = vec![lamp; MAX_LIGHTS];
        lights.push(sun);
        let mut slots = Vec::new();
        let (shadows, _) = prepare(&lights, &mut slots);
        assert!(shadows.directional.is_none());
        assert_eq!(slots.len(), MAX_LIGHTS);
        for (index, slot) in slots.iter().enumerate() {
            let expected = if index < MAX_SHADOW_LIGHTS {
                (index * SHADOW_FACES) as f32
            } else {
                -1.
            };
            assert_eq!(slot.shadow[0], expected);
        }
        let (_, changed) = prepare(&[sun, sun], &mut slots);
        assert!(changed);
        assert_eq!(slots[0].shadow[0], -2.);
        assert_eq!(slots[1].shadow[0], -1.);
        assert_eq!(slots[2].direction_kind[3], -1.);
        assert!(prepare(&[], &mut slots).0.is_empty());
        assert_eq!(slots.len(), 1);
        assert_eq!(slots[0].direction_kind[3], -1.);
        assert!(!prepare(&[], &mut slots).1);
    }
}
