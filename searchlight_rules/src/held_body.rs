//! Held body rules: which clip the body the player sees plays, how far the rifle pitches with the
//! view, and where the body stands so its head sits just behind the eye.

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
    /// How far the eye sits ahead of the head bone, in metres, along the level forward: the head
    /// bone is the skull's centre, and the eyes are in front of it.
    pub eye_ahead: f32,
}

/// The clip for a player moving `horizontal_speed` m/s along the ground: walk at or above
/// `tuning.walk_from`, idle below.
#[must_use]
pub fn held_clip(horizontal_speed: f32, tuning: &HeldBodyTuning) -> HeldClip {
    if horizontal_speed >= tuning.walk_from {
        HeldClip::Walk
    } else {
        HeldClip::Idle
    }
}

/// The pitch, in radians (positive up), the body takes for a view pitched `view_pitch`: the view
/// clamped to `[-down_limit, up_limit]`. Beyond the limit only the camera moves.
#[must_use]
pub fn body_pitch(view_pitch: f32, tuning: &HeldBodyTuning) -> f32 {
    view_pitch.clamp(-tuning.down_limit, tuning.up_limit)
}

/// Where the head bone sits, horizontally, for an eye at `eye` looking along the unit `forward`:
/// the eye sits `tuning.eye_ahead` ahead of the skull's centre along the view, so the spot is that
/// far back along the view's level part. Looking level it is the whole distance; looking straight
/// up or down the eye is over the head bone. The spot is at the eye's height.
#[must_use]
pub fn head_spot(eye: Vec3, forward: Vec3, tuning: &HeldBodyTuning) -> Vec3 {
    eye - Vec3::new(forward.x, 0.0, forward.z) * tuning.eye_ahead
}

/// The horizontal vector that moves a body whose posed head bone is at `head` so the bone sits
/// under `spot`. Its Y is always 0, so the feet stay on the floor.
#[must_use]
pub fn pin_offset(head: Vec3, spot: Vec3) -> Vec3 {
    Vec3::new(spot.x - head.x, 0.0, spot.z - head.z)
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
            eye_ahead: 0.10,
        }
    }

    #[test]
    fn speed_at_threshold_walks_and_below_idles() {
        let rows = [
            (0.3, 0.3, HeldClip::Walk),
            (0.3, 0.3 - 1e-4, HeldClip::Idle),
            (0.3, 5.9, HeldClip::Walk),
            (0.3, 0.0, HeldClip::Idle),
            (2.5, 2.5, HeldClip::Walk),
            (2.5, 2.4, HeldClip::Idle),
            (2.5, 0.3, HeldClip::Idle),
        ];

        for (walk_from, speed, expected) in rows {
            let tuning = HeldBodyTuning {
                walk_from,
                ..starting()
            };

            assert_eq!(
                held_clip(speed, &tuning),
                expected,
                "walk_from {walk_from}, speed {speed}"
            );
        }
    }

    #[test]
    fn a_nan_or_negative_speed_holds_idle() {
        let tuning = starting();

        assert_eq!(held_clip(f32::NAN, &tuning), HeldClip::Idle);
        assert_eq!(held_clip(-1.0, &tuning), HeldClip::Idle);
    }

    proptest! {
        #[test]
        fn body_pitch_clamps_to_limits_and_passes_inside(
            up in 0.1f32..1.5,
            down in 0.1f32..1.5,
            view in -1.54f32..1.54,
        ) {
            let tuning = HeldBodyTuning { up_limit: up, down_limit: down, ..starting() };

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

        #[test]
        fn head_spot_is_eye_ahead_back_along_the_view_level_part(
            eye in (-50.0f32..50.0, -5.0f32..5.0, -50.0f32..50.0),
            yaw in -3.1f32..3.1,
            pitch in -1.5f32..1.5,
            ahead in 0.0f32..0.3,
        ) {
            let eye = Vec3::new(eye.0, eye.1, eye.2);
            let level = Vec3::new(yaw.sin(), 0.0, yaw.cos());
            let forward = level * pitch.cos() + Vec3::Y * pitch.sin();
            let tuning = HeldBodyTuning { eye_ahead: ahead, ..starting() };

            let spot = head_spot(eye, forward, &tuning);

            prop_assert!((spot.y - eye.y).abs() < 1e-5, "{spot:?} vs {eye:?}");
            let back = eye - spot;
            let expected = level * pitch.cos() * ahead;
            prop_assert!((back - expected).length() < 1e-4, "{back:?} vs {expected:?}");
        }
    }
}
