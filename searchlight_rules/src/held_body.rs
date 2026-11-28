//! Held body rules: which clip the body the player sees plays, how far the rifle pitches with the
//! view, and where the body stands so its head sits under the eye.

use glam::Vec3;
use serde::{Deserialize, Serialize};

/// The clip the player's body plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeldClip {
    Idle,
    Walk,
}

/// When the held body walks and how far it pitches with the view.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HeldBodyTuning {
    /// Horizontal speed, in metres per second, at and above which the body walks.
    pub walk_from: f32,
    /// The most the body pitches up with the view, in radians.
    pub up_limit: f32,
    /// The most the body pitches down with the view, in radians.
    pub down_limit: f32,
}

/// The clip for a player moving `horizontal_speed` m/s along the ground: walk at or above
/// `tuning.walk_from`, idle below.
#[must_use]
pub fn held_clip(horizontal_speed: f32, tuning: &HeldBodyTuning) -> HeldClip {
    let _ = (horizontal_speed, tuning);
    todo!("held_clip: walk at or above walk_from, idle below")
}

/// The pitch, in radians (positive up), the body takes for a view pitched `view_pitch`: the view
/// clamped to `[-down_limit, up_limit]`. Beyond the limit only the camera moves.
#[must_use]
pub fn body_pitch(view_pitch: f32, tuning: &HeldBodyTuning) -> f32 {
    let _ = (view_pitch, tuning);
    todo!("body_pitch: clamp the view pitch to the limits")
}

/// The horizontal vector that moves a body whose posed head bone is at `head` so the bone sits
/// under `eye`. Its Y is always 0, so the feet stay on the floor.
#[must_use]
pub fn pin_offset(head: Vec3, eye: Vec3) -> Vec3 {
    let _ = (head, eye);
    todo!("pin_offset: the horizontal gap from the head to the eye")
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    /// The starting values: walk from 0.3 m/s, pitch 45 degrees either way.
    fn starting() -> HeldBodyTuning {
        HeldBodyTuning {
            walk_from: 0.3,
            up_limit: 45.0_f32.to_radians(),
            down_limit: 45.0_f32.to_radians(),
        }
    }

    #[test]
    fn speed_at_threshold_walks_and_below_idles() {
        let tuning = starting();

        let at = held_clip(0.3, &tuning);
        let just_below = held_clip(0.3 - 1e-4, &tuning);
        let above = held_clip(5.9, &tuning);
        let standing = held_clip(0.0, &tuning);

        assert_eq!(at, HeldClip::Walk);
        assert_eq!(just_below, HeldClip::Idle);
        assert_eq!(above, HeldClip::Walk);
        assert_eq!(standing, HeldClip::Idle);
    }

    #[test]
    fn the_walk_threshold_is_the_tunings_not_a_constant() {
        let brisk = HeldBodyTuning {
            walk_from: 2.5,
            ..starting()
        };

        assert_eq!(held_clip(2.5, &brisk), HeldClip::Walk);
        assert_eq!(held_clip(2.4, &brisk), HeldClip::Idle);
        assert_eq!(held_clip(0.3, &brisk), HeldClip::Idle);
    }

    proptest! {
        #[test]
        fn body_pitch_clamps_to_limits_and_passes_inside(
            up in 0.1f32..1.5,
            down in 0.1f32..1.5,
            view in -1.54f32..1.54,
        ) {
            let tuning = HeldBodyTuning { walk_from: 0.3, up_limit: up, down_limit: down };

            let pitch = body_pitch(view, &tuning);

            if view > up {
                prop_assert_eq!(pitch, up);
            } else if view < -down {
                prop_assert_eq!(pitch, -down);
            } else {
                prop_assert_eq!(pitch, view);
            }
        }

        #[test]
        fn pin_offset_has_no_vertical_and_closes_horizontal_gap(
            head in (-50.0f32..50.0, -5.0f32..5.0, -50.0f32..50.0),
            eye in (-50.0f32..50.0, -5.0f32..5.0, -50.0f32..50.0),
        ) {
            let head = Vec3::new(head.0, head.1, head.2);
            let eye = Vec3::new(eye.0, eye.1, eye.2);

            let offset = pin_offset(head, eye);

            prop_assert_eq!(offset.y, 0.0);
            prop_assert!(((head + offset).x - eye.x).abs() < 1e-4, "{head:?} + {offset:?} vs {eye:?}");
            prop_assert!(((head + offset).z - eye.z).abs() < 1e-4, "{head:?} + {offset:?} vs {eye:?}");
        }
    }
}
