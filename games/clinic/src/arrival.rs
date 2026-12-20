//! A room starts revealing only after its actors and camera have been placed.
//! The loading overlay pauses Game::update, including this clock.
use std::ops::Range;

use astrae_assets::Assets;
use astrae_render::pbr::RadialReveal;
use glam::Vec3;

use crate::{rooms::Room, scene::Level};

pub(crate) struct Arrival {
    origin: Vec3,
    extent: f32,
    elapsed: f32,
    duration: f32,
}

impl Arrival {
    pub fn new(room: Room, origin: Vec3, level: &Level, assets: &Assets) -> Self {
        // Measure the actual room once. Static architecture determines the
        // wave speed, independent of visiting actors and the camera zoom.
        let extent = level
            .objects
            .iter()
            .enumerate()
            .filter(|(i, part)| part.skin.is_none() && !level.hidden_objects.contains(i))
            .filter_map(|(_, part)| {
                let bounds = assets
                    .model_mesh_bounds(part.mesh, None)?
                    .transformed(part.transform);
                let far = (bounds.min - origin).abs().max((bounds.max - origin).abs());
                Some(far.length_squared())
            })
            .fold(1.0_f32, f32::max)
            .sqrt();
        Self {
            origin,
            extent,
            elapsed: 0.0,
            duration: if room == Room::Office { 1.8 } else { 1.45 },
        }
    }

    pub fn advance(&mut self, dt: f32) -> bool {
        self.elapsed += dt;
        self.elapsed < self.duration
    }

    pub fn hud_opacity(&self) -> f32 {
        let t = ((self.elapsed / self.duration - 0.76) / 0.24).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    pub fn reveal(&self, player: Range<usize>) -> RadialReveal {
        RadialReveal {
            origin: self.origin,
            extent: self.extent,
            progress: self.elapsed / self.duration,
            subject: [player.start as u32, player.end as u32],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::{Game, Input};

    #[test]
    fn every_crossing_starts_at_the_actual_door_and_finishes_before_the_intro() {
        let mut game = Game::silent(crate::test_assets_root());
        assert!(game.arrival.is_none());
        game.start_game().unwrap();
        let mut first_entry = None;
        for room in [Room::Office, Room::Corridor, Room::Toilet, Room::Corridor] {
            if room != Room::Office {
                game.debug_travel(room).unwrap();
            }
            let arrival = game.arrival.as_ref().unwrap();
            let wave = arrival.reveal(5..14);
            assert_eq!(wave.subject, [5, 14]);
            assert_eq!(wave.origin, game.office.as_ref().unwrap().player.position);
            assert_eq!(wave.progress, 0.0);
            assert_eq!(arrival.hud_opacity(), 0.0);
            assert!(wave.extent.is_finite() && wave.extent > 4.0);
            if room == Room::Corridor
                && let Some(previous) = first_entry.replace(wave.origin)
            {
                assert_ne!(previous, wave.origin, "return via the WC door");
            }
            let mut last = 0.0;
            for _ in 0..115 {
                game.update(1.0 / 60.0, &Input::default());
                if let Some(arrival) = &game.arrival {
                    assert!(arrival.hud_opacity() >= last);
                    last = arrival.hud_opacity();
                    assert_eq!(arrival.origin, wave.origin);
                }
            }
            assert!(last > 0.95);
            assert!(game.arrival.is_none());
            assert!(!game.has_active_dialogue());
        }
    }
}
