//! Motion on the XZ plane for paths returned by NavGrid or authored waypoints.
use glam::{Vec2, Vec3};
use std::collections::VecDeque;

/// Distances use world units, angles use radians and times use seconds.
#[derive(Clone, Copy, Debug)]
pub struct WalkProfile {
    pub max_speed: f32,
    pub acceleration: f32,
    pub deceleration: f32,
    pub turn_rate: f32,
    /// Proportional gain for steering toward the travel direction.
    pub turn_response: f32,
    pub waypoint_tolerance: f32,
    /// Cap the time consumed by one simulation step.
    pub max_step: f32,
}

/// Movement state for one actor. Replace the path to redirect a moving actor.
#[derive(Clone, Debug)]
pub struct PathFollower {
    pub yaw: f32,
    pub speed: f32,
    pub path: VecDeque<Vec2>,
    profile: WalkProfile,
}

impl PathFollower {
    /// Reject invalid motion limits before they can produce an invalid simulation.
    pub fn new(yaw: f32, profile: WalkProfile) -> Option<Self> {
        if !yaw.is_finite()
            || ![
                profile.max_speed,
                profile.acceleration,
                profile.deceleration,
                profile.turn_response,
                profile.turn_rate,
                profile.max_step,
            ]
            .into_iter()
            .all(|n| n.is_finite() && n > 0.0)
            || !profile.waypoint_tolerance.is_finite()
            || profile.waypoint_tolerance < 0.0
        {
            return None;
        }
        Some(Self {
            yaw,
            speed: 0.0,
            path: VecDeque::new(),
            profile,
        })
    }

    pub fn stop(&mut self) {
        self.path.clear();
        self.speed = 0.0;
    }

    /// Advance along the path, preserving height. The facing axis is +Z at yaw zero.
    /// Return normalized speed for animation, or None on arrival (including an empty path).
    pub fn advance(&mut self, position: &mut Vec3, yaw: &mut f32, dt: f32) -> Option<f32> {
        if self.path.is_empty() {
            self.speed = 0.0;
            return None;
        }
        let profile = self.profile;
        if !dt.is_finite() || dt <= 0.0 {
            return Some(self.speed / profile.max_speed);
        }
        let dt = dt.min(profile.max_step);
        let start = Vec2::new(position.x, position.z);
        let distance_left: f32 = std::iter::once(start)
            .chain(self.path.iter().copied())
            .zip(self.path.iter())
            .map(|(from, to)| from.distance(*to))
            .sum();
        let target_speed = profile
            .max_speed
            .min((2.0 * profile.deceleration * distance_left).sqrt());
        self.speed += (target_speed - self.speed)
            .clamp(-profile.deceleration * dt, profile.acceleration * dt);
        let mut remaining_step = self.speed * dt;
        let mut current = start;
        while let Some(&waypoint) = self.path.front() {
            let offset = waypoint - current;
            let distance = offset.length();
            if distance <= remaining_step.max(profile.waypoint_tolerance) {
                current = waypoint;
                remaining_step = (remaining_step - distance).max(0.0);
                self.path.pop_front();
            } else {
                current += offset * (remaining_step / distance);
                break;
            }
        }
        position.x = current.x;
        position.z = current.y;

        let travel = current - start;
        if travel.length_squared() > 1e-8 {
            let target_yaw = travel.x.atan2(travel.y);
            let delta = (target_yaw - self.yaw + std::f32::consts::PI)
                .rem_euclid(2.0 * std::f32::consts::PI)
                - std::f32::consts::PI;
            self.yaw += (delta * profile.turn_response * dt)
                .clamp(-profile.turn_rate * dt, profile.turn_rate * dt);
            *yaw = self.yaw;
        }
        if self.path.is_empty() {
            self.speed = 0.0;
            None
        } else {
            Some(self.speed / profile.max_speed)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const PROFILE: WalkProfile = WalkProfile {
        max_speed: 2.0,
        acceleration: 4.0,
        deceleration: 5.0,
        turn_rate: 1.0,
        turn_response: 3.0,
        waypoint_tolerance: 0.0001,
        max_step: 0.1,
    };

    #[test]
    fn follows_multiple_waypoints_preserving_height_and_brakes_before_arrival() {
        let mut controller = PathFollower::new(0., PROFILE).unwrap();
        controller.path = [Vec2::ZERO, Vec2::new(0.01, 0.), Vec2::new(4., 0.)].into();
        let mut position = Vec3::Y;
        let mut yaw = 0.;
        let stride = controller.advance(&mut position, &mut yaw, 3.).unwrap();
        assert!((stride - 0.2).abs() < 1e-6);
        assert!((position.x - 0.04).abs() < 1e-6);
        assert!((yaw - 0.1).abs() < 1e-6);
        let mut braked = false;
        for _ in 0..100 {
            let previous = controller.speed;
            if controller.advance(&mut position, &mut yaw, 0.05).is_none() {
                break;
            }
            braked |= controller.speed < previous;
        }
        assert!(braked);
        assert!(controller.path.is_empty());
        assert_eq!(controller.speed, 0.);
        assert_eq!(position, Vec3::new(4., 1., 0.));
    }

    #[test]
    fn invalid_motion_is_rejected_and_stopped_actors_stay_put() {
        assert!(
            PathFollower::new(
                0.,
                WalkProfile {
                    max_speed: 0.,
                    ..PROFILE
                }
            )
            .is_none()
        );
        assert!(PathFollower::new(f32::NAN, PROFILE).is_none());
        let mut controller = PathFollower::new(1., PROFILE).unwrap();
        controller.path.push_back(Vec2::X);
        let mut position = Vec3::ZERO;
        let mut yaw = 1.;
        assert_eq!(controller.advance(&mut position, &mut yaw, -1.), Some(0.));
        controller.stop();
        assert_eq!(controller.advance(&mut position, &mut yaw, 1.), None);
        assert_eq!(position, Vec3::ZERO);
        assert_eq!(yaw, 1.);
    }
}
