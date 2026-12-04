//! The hit volumes of the player and the dummies: their boxes, posed and leaned.

#[cfg(test)]
mod body_volume_tests;
#[cfg(test)]
mod cooldown_tests;

use glam::{Quat, Vec3};
use moho_physics::{CharacterBody, HitVolume};
use searchlight_rules::prelude::*;

use super::SearchlightSim;
use crate::tag::SurfaceTag;
use crate::tuning::SHIPPED_BODY;

/// The six hit volumes of the shipped-body player, the same boxes as a dummy's but tagged
/// [`SurfaceTag::Player`].
pub fn player_hit_volumes() -> [HitVolume; 6] {
    body_volumes(&SHIPPED_BODY, SurfaceTag::Player)
}

/// The six hit volumes of a shipped-body dummy numbered `target`, one per body part, in the
/// body frame around the capsule centre. Each is tagged `SurfaceTag::Part` for its part.
///
/// The body faces +Z at yaw 0, so its left side is +X. The head sits directly on the torso
/// and the legs under it, reaching the feet of the hull, so a level ray from the player's eye
/// height meets a part rather than passing through a gap at the neck.
pub fn dummy_hit_volumes(target: u16) -> [HitVolume; 6] {
    dummy_hit_volumes_of(&SHIPPED_BODY, target)
}

/// [`dummy_hit_volumes`] for a dummy built on `body`, whose legs reach the feet of its hull.
pub(crate) fn dummy_hit_volumes_of(body: &CharacterBody, target: u16) -> [HitVolume; 6] {
    body_volumes(body, |part| SurfaceTag::Part { target, part })
}

/// Torso box centre height above the capsule centre, in metres.
const TORSO_CENTRE_Y: f32 = 0.25;

/// Torso box half height, in metres.
const TORSO_HALF_Y: f32 = 0.35;

/// Head box centre height above the capsule centre, in metres.
const HEAD_CENTRE_Y: f32 = 0.72;

/// The hip pivot height above the capsule centre, in metres: the bottom of the torso box. The
/// lean rolls the upper body about it.
const HIP_Y: f32 = TORSO_CENTRE_Y - TORSO_HALF_Y;

/// The hip pivot the lean rolls `volumes` (the player's six, in [`BodyPart::ALL`] order) about,
/// the bottom of the torso box, and how far the head centre sits above it.
pub(super) fn lean_pivot(volumes: &[HitVolume; 6]) -> (Vec3, f32) {
    let [head, torso, ..] = volumes;
    let hip = Vec3::new(0.0, torso.offset.y - torso.half_extents.y, 0.0);
    (hip, head.offset.y - hip.y)
}

/// `upright` (the player's volumes in [`BodyPart::ALL`] order) with `lean` laid over them: head,
/// torso and arms rolled about the hips and slid so the head follows the leaned eye; the legs
/// stay.
pub(super) fn lean_volumes(
    upright: &[HitVolume; 6],
    lean: Lean,
    tuning: &LeanTuning,
) -> [HitVolume; 6] {
    let (hip, head_rise) = lean_pivot(upright);
    let offsets = leaned_parts(lean, tuning, head_rise);
    let mut leaned = *upright;
    for (volume, offset) in leaned.iter_mut().zip(offsets) {
        let (point, rotation) = offset.apply(volume.offset - hip, volume.rotation);
        volume.offset = point + hip;
        volume.rotation = rotation;
    }
    leaned
}

/// How much shallower than the thinnest of the torso and legs the hip piece is, in metres, so a
/// shot from the front or back meets any of those parts before the piece.
const HIP_PIECE_DEPTH_MARGIN: f32 = 0.01;

/// The smallest half extent a hip piece may have, in metres, to be worth holding.
const MIN_HIP_PIECE_HALF: f32 = 1e-3;

/// The seventh hit volume of a player who is not upright, reported as torso, spanning the hip
/// band that `volumes` (the six posed volumes in [`BodyPart::ALL`] order) leave open: across
/// from the outer edge of one leg to the other, up from the lower of the legs' tops and the
/// torso's lowest bottom corner to the highest point of the torso's and arms' bottom edges.
///
/// Built from the posed boxes, not the standing constants, so any pose that moves the six
/// parts gets a matching piece.
pub(super) fn hip_piece(volumes: &[HitVolume; 6]) -> HitVolume {
    let of = |part: BodyPart| volumes[part.index()];
    let bottom_corners = |volume: HitVolume| {
        let half = volume.half_extents;
        [-1.0_f32, 1.0].into_iter().flat_map(move |x| {
            [-1.0_f32, 1.0].into_iter().map(move |z| {
                volume.offset + volume.rotation * Vec3::new(x * half.x, -half.y, z * half.z)
            })
        })
    };
    let torso = of(BodyPart::Torso);
    let legs = [of(BodyPart::LeftLeg), of(BodyPart::RightLeg)];
    let arms = [of(BodyPart::LeftArm), of(BodyPart::RightArm)];

    // Half the extent of the box's rotated shape along each world axis.
    let reach = |volume: HitVolume| {
        let axes = glam::Mat3::from_quat(volume.rotation);
        let half = volume.half_extents;
        axes.x_axis.abs() * half.x + axes.y_axis.abs() * half.y + axes.z_axis.abs() * half.z
    };

    let left = legs
        .iter()
        .map(|&leg| leg.offset.x - reach(leg).x)
        .fold(f32::INFINITY, f32::min);
    let right = legs
        .iter()
        .map(|&leg| leg.offset.x + reach(leg).x)
        .fold(f32::NEG_INFINITY, f32::max);
    let low = legs
        .iter()
        .map(|&leg| leg.offset.y + reach(leg).y)
        .chain(bottom_corners(torso).map(|corner| corner.y))
        .fold(f32::INFINITY, f32::min);
    let high = bottom_corners(torso)
        .chain(arms.into_iter().flat_map(bottom_corners))
        .map(|corner| corner.y)
        .fold(f32::NEG_INFINITY, f32::max);
    let half_depth = legs
        .iter()
        .map(|&leg| reach(leg).z)
        .fold(reach(torso).z, f32::min)
        - HIP_PIECE_DEPTH_MARGIN;

    HitVolume {
        offset: Vec3::new((left + right) / 2.0, (low + high) / 2.0, 0.0),
        rotation: Quat::IDENTITY,
        half_extents: Vec3::new((right - left) / 2.0, (high - low) / 2.0, half_depth),
        tag: SurfaceTag::Player(BodyPart::Torso).into(),
    }
}

/// The hit volumes the physics world holds for the player: the six `leaned` volumes, and the
/// hip piece after them unless the body stands upright (`posed` is whether it is crouched or
/// blending) and the lean is upright.
fn player_world_volumes(leaned: &[HitVolume; 6], lean: Lean, posed: bool) -> Vec<HitVolume> {
    let mut volumes = leaned.to_vec();
    if lean.amount() != 0.0 || posed {
        let piece = hip_piece(leaned);
        // A body lying along the facing leaves no hip band: the piece would be flat or inverted.
        if piece.half_extents.min_element() > MIN_HIP_PIECE_HALF {
            volumes.push(piece);
        }
    }
    volumes
}

/// The six hit volumes every body shares, in [`BodyPart::ALL`] order, each tagged by `tag_of`
/// for its part. The legs run from the torso's bottom to the feet of `body`'s hull.
pub(super) fn body_volumes(
    body: &CharacterBody,
    tag_of: impl Fn(BodyPart) -> SurfaceTag,
) -> [HitVolume; 6] {
    let volume = |part, offset: Vec3, half_extents: Vec3| HitVolume {
        offset,
        rotation: Quat::IDENTITY,
        half_extents,
        tag: tag_of(part).into(),
    };
    let arm = Vec3::new(0.1, 0.3, 0.1);
    let torso_bottom = HIP_Y;
    let feet = -body.standing.hull.length / 2.0;
    let leg_centre_y = (torso_bottom + feet) / 2.0;
    let leg = Vec3::new(0.1, (torso_bottom - feet) / 2.0, 0.1);
    [
        volume(
            BodyPart::Head,
            Vec3::new(0.0, HEAD_CENTRE_Y, 0.0),
            Vec3::new(0.12, 0.12, 0.12),
        ),
        volume(
            BodyPart::Torso,
            Vec3::new(0.0, TORSO_CENTRE_Y, 0.0),
            Vec3::new(0.2, TORSO_HALF_Y, 0.12),
        ),
        volume(BodyPart::LeftArm, Vec3::new(0.3, 0.25, 0.0), arm),
        volume(BodyPart::RightArm, Vec3::new(-0.3, 0.25, 0.0), arm),
        volume(BodyPart::LeftLeg, Vec3::new(0.12, leg_centre_y, 0.0), leg),
        volume(BodyPart::RightLeg, Vec3::new(-0.12, leg_centre_y, 0.0), leg),
    ]
}

impl SearchlightSim {
    /// The player's six volumes as the body is posed now, in the body frame around the capsule
    /// centre: the stance blended by the leg fraction. A feet-anchored leg measures each part up
    /// from the feet; a head-anchored one (an airborne leg) down from the top of the hull, as the
    /// engine measures the eye, so the volumes stay with the view.
    pub(super) fn posed_volumes(&self) -> [HitVolume; 6] {
        let state = self.player();
        if self.is_standing() {
            return self.upright_volumes;
        }
        let (from, to, fraction) = self.stance_leg();
        let posed = blended_pose(from, to, fraction);
        let (from_pose, to_pose) = (pose(from), pose(to));
        let hull_top = |stance| self.stature(stance).hull.length;
        let mut volumes = self.upright_volumes;
        for (slot, (volume, part)) in volumes.iter_mut().zip(BodyPart::ALL).enumerate() {
            let blended = posed[slot];
            let y = match state.anchor {
                moho_physics::Anchor::Feet => {
                    blended.offset.y - self.hull_centre_height(state.stance)
                }
                moho_physics::Anchor::Head => {
                    let depth_from = hull_top(state.from) - from_pose[slot].offset.y;
                    let depth_to = hull_top(state.stance) - to_pose[slot].offset.y;
                    hull_top(state.stance) / 2.0 - (depth_from + (depth_to - depth_from) * fraction)
                }
            };
            *volume = HitVolume {
                offset: Vec3::new(blended.offset.x, y, blended.offset.z),
                rotation: blended.rotation,
                half_extents: blended.half_extents,
                tag: SurfaceTag::Player(part).into(),
            };
        }
        volumes
    }

    /// Poses the player's volumes for the body and lean as they stand now, and hands them to the
    /// world if they changed.
    pub(super) fn apply_player_volumes(&mut self) {
        let posed = self.posed_volumes();
        let leaning = self.lean.amount() != 0.0;
        let not_standing = !self.is_standing();
        let leaned = if leaning {
            lean_volumes(&posed, self.lean, &self.lean_body_tuning())
        } else {
            posed
        };
        let piece = leaning || not_standing;
        if leaned != self.leaned_volumes || piece != self.hip_piece_held {
            self.leaned_volumes = leaned;
            self.hip_piece_held = piece;
            self.world
                .set_hit_volumes(
                    self.player,
                    &player_world_volumes(&leaned, self.lean, not_standing),
                )
                .expect("the sim never removes the player");
        }
    }

    /// The player's hit volumes as they stand now, posed for the stance and leaned, in
    /// [`BodyPart::ALL`] order and the body frame around the capsule centre.
    pub fn player_hit_volumes(&self) -> &[HitVolume] {
        &self.leaned_volumes
    }
}

#[cfg(test)]
mod dummy_pose_tests {

    use super::*;
    use crate::input::SearchlightCommand;
    use crate::test_support::{DT, flat_floor, mag, rifle_from, run_until_hit, test_config};

    #[test]
    fn a_dummy_still_takes_hits_where_it_stood_after_many_ticks() {
        let torso = SurfaceTag::Part {
            target: 0,
            part: BodyPart::Torso,
        };
        let volume = dummy_hit_volumes(0)
            .into_iter()
            .find(|v| v.tag == torso.into())
            .expect("a torso volume");
        let mut config = test_config(rifle_from(mag(30, 5)), vec![]);
        crate::test_support::muzzle_on_the_eye_axis(&mut config);
        crate::test_support::set_eye_above_centre(&mut config, volume.offset.y);
        let mut sim = SearchlightSim::new(
            flat_floor(),
            Vec3::ZERO,
            &[Vec3::new(0.0, 0.0, 8.0)],
            config,
        );
        for _ in 0..600 {
            sim.tick(&SearchlightCommand::default(), DT);
        }

        run_until_hit(
            &mut sim,
            &SearchlightCommand {
                fire: true,
                ..SearchlightCommand::default()
            },
        );

        assert_eq!(sim.dummy_body(0).expect("dummy 0 exists").health(), 70);
    }
}
