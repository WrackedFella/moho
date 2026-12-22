//! The hit volumes of the player and the dummies: the six body-part boxes, the lean laid over
//! them and the hip piece between the legs and the leaned upper body.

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

/// Torso box centre height above the feet, in metres.
const TORSO_CENTRE_Y: f32 = 1.165;

/// Torso box half height, in metres.
const TORSO_HALF_Y: f32 = 0.35;

/// Head box centre height above the feet, in metres.
const HEAD_CENTRE_Y: f32 = 1.635;

/// The hip pivot height above the feet, in metres: the bottom of the torso box. The lean rolls
/// the upper body about it.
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
    // The boxes are authored from the feet; the volumes sit around the hull centre.
    let centre_above_feet = body.centre_above_feet(moho_physics::Stance::Stand);
    let torso_bottom = HIP_Y - centre_above_feet;
    let feet = -centre_above_feet;
    let leg_centre_y = (torso_bottom + feet) / 2.0;
    let leg = Vec3::new(0.1, (torso_bottom - feet) / 2.0, 0.1);
    [
        volume(
            BodyPart::Head,
            Vec3::new(0.0, HEAD_CENTRE_Y - centre_above_feet, 0.0),
            Vec3::new(0.12, 0.12, 0.12),
        ),
        volume(
            BodyPart::Torso,
            Vec3::new(0.0, TORSO_CENTRE_Y - centre_above_feet, 0.0),
            Vec3::new(0.2, TORSO_HALF_Y, 0.12),
        ),
        volume(
            BodyPart::LeftArm,
            Vec3::new(0.3, TORSO_CENTRE_Y - centre_above_feet, 0.0),
            arm,
        ),
        volume(
            BodyPart::RightArm,
            Vec3::new(-0.3, TORSO_CENTRE_Y - centre_above_feet, 0.0),
            arm,
        ),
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
        let (top_from, top_to) = (hull_top(state.from), hull_top(state.stance));
        let centre_above_feet = self.body.centre_above_feet(state.stance);
        let top = top_to - centre_above_feet;
        let mut volumes = self.upright_volumes;
        for (slot, (volume, part)) in volumes.iter_mut().zip(BodyPart::ALL).enumerate() {
            let blended = posed[slot];
            let y = match state.anchor {
                moho_physics::Anchor::Feet => blended.offset.y - centre_above_feet,
                moho_physics::Anchor::Head => {
                    let depth_from = top_from - from_pose[slot].offset.y;
                    let depth_to = top_to - to_pose[slot].offset.y;
                    top - (depth_from + (depth_to - depth_from) * fraction)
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
}
#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use moho_physics::CharacterCommand;

    use super::super::test_fixtures::*;
    use super::super::*;
    use crate::test_support::{DT, flat_floor, run_until_settled, test_config, world_with};

    fn part_of(volume: &HitVolume) -> BodyPart {
        match SurfaceTag::try_from(volume.tag).expect("a body volume carries a body tag") {
            SurfaceTag::Part { part, .. } | SurfaceTag::Player(part) => part,
            other @ (SurfaceTag::World | SurfaceTag::Control(_)) => {
                panic!("not a body part: {other:?}")
            }
        }
    }

    #[test]
    fn body_volumes_fit_inside_the_hull() {
        const HALF_LENGTH: f32 = 0.915;
        const RADIUS: f32 = 0.405;
        const TOLERANCE: f32 = 1e-4;
        // The feet are one collision skin below the hull's bottom.
        let feet_below_centre = stand_height();
        let sets = [
            ("player", player_hit_volumes()),
            ("dummy", dummy_hit_volumes(0)),
        ];

        for (who, volumes) in sets {
            let mut legs = 0;
            let mut head_bottom = f32::MAX;
            let mut torso_top = f32::MIN;
            for volume in &volumes {
                assert_eq!(
                    volume.rotation,
                    Quat::IDENTITY,
                    "{who}: boxes are axis aligned"
                );
                let (centre, half) = (volume.offset, volume.half_extents);
                assert!(
                    centre.x.abs() + half.x <= RADIUS + TOLERANCE
                        && centre.z.abs() + half.z <= RADIUS + TOLERANCE,
                    "{who}: {volume:?} sticks out of the {RADIUS} m radius"
                );
                assert!(
                    centre.y + half.y <= HALF_LENGTH + TOLERANCE,
                    "{who}: {volume:?} rises above the {HALF_LENGTH} m half length"
                );
                assert!(
                    centre.y - half.y >= -feet_below_centre - TOLERANCE,
                    "{who}: {volume:?} sinks below the feet"
                );
                match part_of(volume) {
                    BodyPart::Head => head_bottom = centre.y - half.y,
                    BodyPart::Torso => torso_top = centre.y + half.y,
                    BodyPart::LeftLeg | BodyPart::RightLeg => {
                        legs += 1;
                        let bottom = centre.y - half.y;
                        assert!(
                            (bottom + feet_below_centre).abs() <= TOLERANCE,
                            "{who}: a leg ends at {bottom}, not at the feet (-{feet_below_centre})"
                        );
                    }
                    BodyPart::LeftArm | BodyPart::RightArm => {}
                }
            }
            assert_eq!(legs, 2, "{who}: both legs have a volume");
            assert!(
                (head_bottom - torso_top).abs() <= TOLERANCE,
                "{who}: the head ({head_bottom}) sits directly on the torso ({torso_top})"
            );
        }
    }

    #[test]
    fn a_shot_on_the_first_lean_tick_leaves_from_the_part_leaned_eye() {
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
        let plinth = (Vec3::new(-1.0, 0.0, 7.0), Vec3::new(1.0, 0.3, 9.0));
        // Its edge at x = -0.01 blocks the upright line (x = 0) but not an eye already 0.023 m
        // to the right, which is where the first lean tick puts it.
        let wall = (Vec3::new(-0.01, 0.0, 3.0), Vec3::new(2.0, 4.0, 4.0));
        let mut sim = SearchlightSim::new(
            world_with(&[floor, plinth, wall]),
            Vec3::ZERO,
            &[Vec3::new(-0.175, 0.3, 8.0)],
            test_config(rifle_with(5), vec![]),
        );
        let shot = SearchlightCommand {
            fire: true,
            lean: Some(LeanSide::Right),
            ..SearchlightCommand::default()
        };

        sim.tick(&shot, DT);

        let sideways = standing_eye(&sim).x - sim.player_eye().x;
        assert!(
            sideways > 0.01 + 1e-3 && sideways < 0.05,
            "the first tick should lean a little: {sideways}"
        );
        let mut feedback = sim.drain_feedback();
        feedback.extend(run_until_settled(&mut sim, &idle()));
        assert!(
            hit(&feedback),
            "the shot should leave from the eye as leaned that tick"
        );
    }

    /// Where the player's `part` centre stands upright, in the body frame around the capsule
    /// centre.
    fn upright_centre(part: BodyPart) -> Vec3 {
        player_hit_volumes()
            .into_iter()
            .find(|v| v.tag == SurfaceTag::Player(part).into())
            .expect("the player has a volume for every part")
            .offset
    }

    /// Where the player's `part` centre sits when fully leaning `side`, in the body frame
    /// (right is -X): head, torso and arms roll 12 degrees about the hips (0.10 m below the
    /// capsule centre) and slide so the head centre is 0.35 m toward `side`; the legs stay.
    fn leaned_centre(part: BodyPart, side: LeanSide) -> Vec3 {
        let sign = match side {
            LeanSide::Right => 1.0,
            LeanSide::Left => -1.0,
        };
        let hip = Vec3::new(0.0, -0.10, 0.0);
        let roll = Quat::from_rotation_z(sign * 12.0_f32.to_radians());
        let rolled = |point: Vec3| hip + roll * (point - hip);
        if matches!(part, BodyPart::LeftLeg | BodyPart::RightLeg) {
            return upright_centre(part);
        }
        let slide = -sign * 0.35 - rolled(upright_centre(BodyPart::Head)).x;
        rolled(upright_centre(part)) + Vec3::new(slide, 0.0, 0.0)
    }

    /// What a ray cast from 3 m in front of the player at the body-frame point `centre`, straight
    /// at it, strikes first.
    fn struck_at(sim: &SearchlightSim, centre: Vec3) -> Option<SurfaceTag> {
        let state = sim.player();
        let facing = Quat::from_rotation_y(state.yaw);
        let aim = state.position + facing * centre;
        let forward = facing * Vec3::Z;
        resolve_shot(
            &sim.world,
            ShotRay {
                origin: aim + forward * 3.0,
                direction: -forward,
                range: 10.0,
                ignore: None,
            },
        )
        .map(|strike| strike.tag)
    }

    /// A sim on open ground whose player has turned `yaw` radians and settled a full lean to
    /// `side`.
    fn leaned_player(yaw: f32, side: LeanSide) -> SearchlightSim {
        let mut sim = open_sim();
        let turn = SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: yaw,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        sim.tick(&turn, DT);
        hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);
        assert!(
            (sim.player_lean().amount().abs() - 1.0).abs() < 1e-4,
            "the lean never settled"
        );
        sim
    }

    #[test]
    fn a_ray_at_the_leaned_part_hits_it() {
        let cases = [
            (LeanSide::Left, BodyPart::Head),
            (LeanSide::Left, BodyPart::LeftArm),
            (LeanSide::Right, BodyPart::Head),
            (LeanSide::Right, BodyPart::RightArm),
        ];
        for yaw in [0.0, FRAC_PI_2] {
            for (side, part) in cases {
                let sim = leaned_player(yaw, side);

                let struck = struck_at(&sim, leaned_centre(part, side));

                assert_eq!(
                    struck,
                    Some(SurfaceTag::Player(part)),
                    "leaning {side:?} at yaw {yaw}: a ray at the {part:?}"
                );
            }
        }
    }

    #[test]
    fn legs_stay_at_the_standing_position_while_leaning() {
        for yaw in [0.0, FRAC_PI_2] {
            let sim = leaned_player(yaw, LeanSide::Right);

            let head = struck_at(&sim, leaned_centre(BodyPart::Head, LeanSide::Right));
            // 0.05 m below the torso's bottom: legs that rolled with the upper body would be
            // about 0.17 m off here.
            let legs = [0.12, -0.12].map(|x| struck_at(&sim, Vec3::new(x, -0.15, 0.0)));

            assert_eq!(
                head,
                Some(SurfaceTag::Player(BodyPart::Head)),
                "yaw {yaw}: the head did not follow the lean"
            );
            assert_eq!(
                legs,
                [
                    Some(SurfaceTag::Player(BodyPart::LeftLeg)),
                    Some(SurfaceTag::Player(BodyPart::RightLeg)),
                ],
                "yaw {yaw}: rays at the tops of the standing legs"
            );
        }
    }

    #[test]
    fn restarting_while_leaning_stands_the_hit_volumes_upright() {
        let mut sim = leaned_player(0.0, LeanSide::Right);
        sim.kill_player();

        sim.tick(
            &SearchlightCommand {
                restart: true,
                ..SearchlightCommand::default()
            },
            DT,
        );

        assert_eq!(sim.player_lean().amount(), 0.0);
        assert_eq!(
            struck_at(&sim, upright_centre(BodyPart::Head)),
            Some(SurfaceTag::Player(BodyPart::Head)),
            "a ray at the upright head"
        );
        assert_eq!(
            struck_at(&sim, leaned_centre(BodyPart::Head, LeanSide::Right)),
            None,
            "a ray where the leaned head was"
        );
    }

    /// Where the player's `part` centre sits leaning `amount` of a full lean to the right
    /// (negative leans left), in the body frame.
    fn leaned_centre_by(part: BodyPart, amount: f32) -> Vec3 {
        let hip = Vec3::new(0.0, -0.10, 0.0);
        let roll = Quat::from_rotation_z(amount * 12.0_f32.to_radians());
        let rolled = |point: Vec3| hip + roll * (point - hip);
        let slide = -amount * 0.35 - rolled(upright_centre(BodyPart::Head)).x;
        rolled(upright_centre(part)) + Vec3::new(slide, 0.0, 0.0)
    }

    #[test]
    fn a_partial_lean_holds_the_hit_volumes_at_that_amount() {
        const FACE: f32 = 0.45;
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
        let wall = (
            Vec3::new(-FACE - 1.0, 0.0, -5.0),
            Vec3::new(-FACE, 4.0, 5.0),
        );
        let mut sim = SearchlightSim::new(
            world_with(&[floor, wall]),
            Vec3::ZERO,
            &[],
            test_config(rifle_with(5), vec![]),
        );
        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
        let amount = sim.player_lean().amount();
        assert!(
            (amount - (FACE - 0.15) / 0.35).abs() < 0.02,
            "the wall should hold the lean part way, got {amount}"
        );

        let partial = struck_at(&sim, leaned_centre_by(BodyPart::Head, amount));
        let mut full = leaned_centre_by(BodyPart::Head, 1.0);
        // Inside the head of a full lean, 0.02 m clear of the head of this one.
        full.x -= 0.09;
        let beyond = struck_at(&sim, full);

        assert_eq!(partial, Some(SurfaceTag::Player(BodyPart::Head)));
        assert_ne!(beyond, Some(SurfaceTag::Player(BodyPart::Head)));
    }

    #[test]
    fn a_ray_at_the_head_as_leaned_last_tick_hits_it_throughout_the_blend() {
        let mut sim = open_sim();
        let mut previous = sim.player_lean().amount();

        for tick in 0..SETTLE_TICKS {
            sim.tick(&leaning(Some(LeanSide::Right)), DT);

            let struck = struck_at(&sim, leaned_centre_by(BodyPart::Head, previous));
            assert_eq!(
                struck,
                Some(SurfaceTag::Player(BodyPart::Head)),
                "tick {tick}: a ray at the head as leaned {previous} after the tick before"
            );
            previous = sim.player_lean().amount();
        }
    }

    /// The player's volume for `part` among six in [`BodyPart::ALL`] order or any other.
    fn volume_of(volumes: &[HitVolume; 6], part: BodyPart) -> HitVolume {
        *volumes
            .iter()
            .find(|v| v.tag == SurfaceTag::Player(part).into())
            .expect("the player has a volume for every part")
    }

    /// The player's six volumes leaning `amount` of a full lean (right positive), in the body
    /// frame.
    fn volumes_leaning(amount: f32, tuning: &LeanTuning) -> [HitVolume; 6] {
        let side = if amount < 0.0 {
            LeanSide::Left
        } else {
            LeanSide::Right
        };
        let lean = Lean::default().step(
            Some(side),
            LeanReach::FULL,
            amount.abs() * tuning.blend_seconds,
            tuning,
        );
        lean_volumes(&player_hit_volumes(), lean, tuning)
    }

    /// The body-frame heights of the hip band the lean opens in `volumes`: from the lower of the
    /// legs' tops and the torso's lowest bottom corner, up to the highest point of the torso's
    /// and arms' bottom edges.
    fn hip_band(volumes: &[HitVolume; 6]) -> (f32, f32) {
        let bottom_corners = |part| {
            let v = volume_of(volumes, part);
            [-1.0, 1.0].into_iter().flat_map(move |sx| {
                [-1.0, 1.0].into_iter().map(move |sz| {
                    let local = Vec3::new(
                        sx * v.half_extents.x,
                        -v.half_extents.y,
                        sz * v.half_extents.z,
                    );
                    (v.offset + v.rotation * local).y
                })
            })
        };
        let leg_top = |part| {
            let v = volume_of(volumes, part);
            v.offset.y + v.half_extents.y
        };
        let torso = bottom_corners(BodyPart::Torso);
        let arms = bottom_corners(BodyPart::LeftArm).chain(bottom_corners(BodyPart::RightArm));
        let lowest_torso = bottom_corners(BodyPart::Torso).fold(f32::INFINITY, f32::min);
        let low = leg_top(BodyPart::LeftLeg)
            .min(leg_top(BodyPart::RightLeg))
            .min(lowest_torso);
        let high = torso.chain(arms).fold(f32::NEG_INFINITY, f32::max);
        (low, high)
    }

    /// A sim on open ground whose player has turned `yaw` radians and is leaning `side` about
    /// halfway, with the amount a tick before the last (its hit volumes stand a step further
    /// on, which moves the hip band by millimetres).
    fn half_leaned_player(yaw: f32, side: LeanSide) -> (SearchlightSim, f32) {
        let mut sim = open_sim();
        let turn = SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: yaw,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        sim.tick(&turn, DT);
        let mut previous = sim.player_lean().amount();
        for _ in 0..SETTLE_TICKS {
            sim.tick(&leaning(Some(side)), DT);
            let now = sim.player_lean().amount();
            if now.abs() >= 0.5 {
                assert!(previous.abs() > 0.4, "not about half: {previous}");
                return (sim, previous);
            }
            previous = now;
        }
        panic!("the lean never reached half");
    }

    /// Ray targets at the centre line of the leg on the side away from a lean to `side`, 5 cm
    /// above the leg tops, in the body frame.
    fn far_hip(side: LeanSide) -> Vec3 {
        let x = match side {
            LeanSide::Right => 0.12,
            LeanSide::Left => -0.12,
        };
        Vec3::new(x, -0.05, 0.0)
    }

    #[test]
    fn a_shot_at_the_far_hip_of_a_leaning_player_hits_the_torso() {
        for yaw in [0.0, FRAC_PI_2] {
            for side in [LeanSide::Right, LeanSide::Left] {
                let sim = leaned_player(yaw, side);

                let struck = struck_at(&sim, far_hip(side));

                assert_eq!(
                    struck,
                    Some(SurfaceTag::Player(BodyPart::Torso)),
                    "leaning {side:?} at yaw {yaw}: a shot at the far hip"
                );
            }
        }
    }

    #[test]
    fn level_shots_across_a_leaning_players_hips_all_hit_a_part() {
        for yaw in [0.0, FRAC_PI_2] {
            for side in [LeanSide::Right, LeanSide::Left] {
                for full in [false, true] {
                    let (sim, amount) = if full {
                        let sim = leaned_player(yaw, side);
                        let amount = sim.player_lean().amount();
                        (sim, amount)
                    } else {
                        half_leaned_player(yaw, side)
                    };
                    let (_, top) = hip_band(&volumes_leaning(amount, sim.lean_tuning()));
                    let legs_top = -0.10;
                    let mut misses = Vec::new();

                    for column in 0..44 {
                        let x = -0.215 + 0.01 * column as f32;
                        let mut y = legs_top + 0.005;
                        while y < top - 0.005 {
                            let struck = struck_at(&sim, Vec3::new(x, y, 0.0));
                            if !matches!(struck, Some(SurfaceTag::Player(_))) {
                                misses.push((x, y, struck));
                            }
                            y += 0.01;
                        }
                    }

                    assert!(
                        misses.is_empty(),
                        "yaw {yaw}, {side:?}, full {full}, amount {amount}: {} shots passed \
                         through, first {:?}",
                        misses.len(),
                        misses.first()
                    );
                }
            }
        }
    }

    #[test]
    fn an_upright_player_has_exactly_the_six_part_volumes() {
        // The notch beside each hip, between the torso's side and the leg's outer edge below
        // the arm: only a hip piece present while upright would fill it.
        let notches = [0.21, -0.21].map(|x| Vec3::new(x, -0.075, 0.0));
        for yaw in [0.0, FRAC_PI_2] {
            let mut sim = open_sim();
            sim.tick(
                &SearchlightCommand {
                    movement: CharacterCommand {
                        yaw_delta: yaw,
                        ..CharacterCommand::default()
                    },
                    ..SearchlightCommand::default()
                },
                DT,
            );

            let at_parts = BodyPart::ALL.map(|part| struck_at(&sim, upright_centre(part)));
            let at_notches = notches.map(|notch| struck_at(&sim, notch));

            assert_eq!(
                at_parts,
                BodyPart::ALL.map(|part| Some(SurfaceTag::Player(part))),
                "yaw {yaw}: a shot at the centre of each part"
            );
            assert_eq!(
                at_notches,
                [None, None],
                "yaw {yaw}: the notches beside the hips"
            );
        }
    }

    #[test]
    fn releasing_the_lean_leaves_the_six_upright_volumes() {
        for side in [LeanSide::Right, LeanSide::Left] {
            let mut sim = leaned_player(0.0, side);
            let while_leaning = struck_at(&sim, far_hip(side));

            hold(&mut sim, &leaning(None), SETTLE_TICKS);

            assert_eq!(sim.player_lean().amount(), 0.0, "the lean never released");
            assert_eq!(
                while_leaning,
                Some(SurfaceTag::Player(BodyPart::Torso)),
                "{side:?}: the hip piece was there while leaning"
            );
            let notch = struck_at(&sim, Vec3::new(far_hip(side).x * 1.75, -0.075, 0.0));
            assert_eq!(
                notch, None,
                "{side:?}: the notch beside the hip once upright"
            );
        }
    }

    #[test]
    fn a_shot_at_a_leaning_players_leg_top_still_hits_the_leg() {
        // 1 cm under the leg tops, where the piece reaches down beside the legs but a shot from
        // the front meets the leg first.
        let legs = [(0.12, BodyPart::LeftLeg), (-0.12, BodyPart::RightLeg)];
        // The leg tops sit one collision skin lower than under a hull-centred pose.
        let skin = stand_height() - 0.915;
        for yaw in [0.0, FRAC_PI_2] {
            for side in [LeanSide::Right, LeanSide::Left] {
                let sim = leaned_player(yaw, side);

                for (x, leg) in legs {
                    let struck = struck_at(&sim, Vec3::new(x, -0.11 - skin, 0.0));

                    assert_eq!(
                        struck,
                        Some(SurfaceTag::Player(leg)),
                        "leaning {side:?} at yaw {yaw}: a shot at the top of the {leg:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn level_shots_across_the_hips_all_hit_a_part_while_the_lean_is_released() {
        for side in [LeanSide::Right, LeanSide::Left] {
            let mut sim = leaned_player(0.0, side);
            let mut previous = sim.player_lean().amount();
            let mut now = previous;
            while now.abs() > 0.5 {
                previous = now;
                sim.tick(&leaning(None), DT);
                now = sim.player_lean().amount();
            }
            // The world holds the lean of one of the two ticks (which one is the physics
            // world's business); a shot inside the band of both must hit either way.
            let (_, top_before) = hip_band(&volumes_leaning(previous, sim.lean_tuning()));
            let (_, top_now) = hip_band(&volumes_leaning(now, sim.lean_tuning()));
            let top = top_before.min(top_now);
            let mut misses = Vec::new();

            for column in 0..88 {
                let x = -0.2175 + 0.005 * column as f32;
                let mut y = -0.10 + 0.0005;
                while y < top - 0.0005 {
                    let struck = struck_at(&sim, Vec3::new(x, y, 0.0));
                    if !matches!(struck, Some(SurfaceTag::Player(_))) {
                        misses.push((x, y, struck));
                    }
                    y += 0.001;
                }
            }

            assert!(
                misses.is_empty(),
                "{side:?}, released from {previous} to {now}: {} shots passed through, \
                 first {:?}, last {:?}",
                misses.len(),
                misses.first(),
                misses.last()
            );
        }
    }

    /// An open-ground sim with a ball dropped high overhead, so it falls through every tick.
    fn sim_with_a_falling_ball() -> (SearchlightSim, moho_physics::LooseId) {
        let mut sim = open_sim();
        let mut spawn =
            moho_physics::LooseSpawn::new(moho_physics::LooseShape::Sphere { radius: 0.2 }, 1.0);
        spawn.position = Vec3::new(4.0, 50.0, 4.0);
        let ball = sim.world.spawn_loose(&spawn);
        (sim, ball)
    }

    /// Everything the world holds that moves, as `sim` has it now.
    fn dynamic_state(
        sim: &SearchlightSim,
        ball: moho_physics::LooseId,
    ) -> (
        CharacterState,
        moho_physics::LooseState,
        moho_physics::LoosePoses,
    ) {
        (
            sim.player(),
            sim.world.loose(ball).expect("the ball is in the world"),
            sim.world
                .loose_poses(ball)
                .expect("the ball is in the world"),
        )
    }

    #[test]
    fn starting_and_ending_a_lean_advance_the_world_no_extra_tick() {
        for side in [LeanSide::Right, LeanSide::Left] {
            let (mut leaner, ball) = sim_with_a_falling_ball();
            let (mut stander, _) = sim_with_a_falling_ball();
            // The lean starts on tick 0 and, after 10 ticks held, ends once the blend is back
            // at upright.
            let mut ticks = 0;
            let mut ended = false;
            let mut started_or_ended_ticks = 0;

            while ticks < 60 {
                let want = if ticks < 10 { Some(side) } else { None };
                let before = leaner.player_lean().amount();
                leaner.tick(&leaning(want), DT);
                stander.tick(&idle(), DT);
                ticks += 1;
                let after = leaner.player_lean().amount();
                if (before == 0.0) != (after == 0.0) {
                    started_or_ended_ticks += 1;
                    ended |= after == 0.0;
                }

                assert_eq!(
                    dynamic_state(&leaner, ball),
                    dynamic_state(&stander, ball),
                    "{side:?}, tick {ticks}: lean {before} -> {after}"
                );
            }

            assert!(ended, "{side:?}: the lean never came back to upright");
            assert_eq!(started_or_ended_ticks, 2, "{side:?}: one start and one end");
        }
    }

    proptest::proptest! {
        #[test]
        fn the_hip_piece_covers_every_point_between_the_legs_and_the_leaned_upper_body(
            amount in -1.0f32..=1.0,
            across in -1.0f32..=1.0,
            up in 0.0f32..=1.0,
            depth in -1.0f32..=1.0,
        ) {
            let tuning = test_config(rifle_with(5), vec![]).lean;
            let volumes = volumes_leaning(amount, &tuning);
            let (low, high) = hip_band(&volumes);
            let point = Vec3::new(across * 0.22, low + up * (high - low), depth * 0.09);

            let piece = hip_piece(&volumes);
            let local = piece.rotation.inverse() * (point - piece.offset);

            proptest::prop_assert_eq!(piece.tag, SurfaceTag::Player(BodyPart::Torso).into());
            proptest::prop_assert!(
                local.abs().cmple(piece.half_extents + Vec3::splat(1e-4)).all(),
                "amount {amount}: {point:?} is outside the piece {piece:?}"
            );
        }
    }

    #[test]
    fn the_hip_piece_follows_legs_that_are_rotated() {
        let mut volumes = player_hit_volumes();
        for part in [BodyPart::LeftLeg, BodyPart::RightLeg] {
            let slot = BodyPart::ALL
                .iter()
                .position(|&p| p == part)
                .expect("BodyPart::ALL lists every part");
            volumes[slot].rotation = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        }
        let legs = [
            volume_of(&volumes, BodyPart::LeftLeg),
            volume_of(&volumes, BodyPart::RightLeg),
        ];
        let corners = |leg: HitVolume| {
            let half = leg.half_extents;
            [-1.0_f32, 1.0]
                .into_iter()
                .flat_map(move |x| {
                    [-1.0_f32, 1.0].into_iter().flat_map(move |y| {
                        [-1.0_f32, 1.0].into_iter().map(move |z| {
                            leg.offset
                                + leg.rotation * Vec3::new(x * half.x, y * half.y, z * half.z)
                        })
                    })
                })
                .collect::<Vec<_>>()
        };
        let top_of = |leg: HitVolume| corners(leg).iter().map(|c| c.y).fold(f32::MIN, f32::max);
        let thickness_of = |leg: HitVolume| {
            corners(leg)
                .iter()
                .map(|c| (c.z - leg.offset.z).abs())
                .fold(f32::MIN, f32::max)
        };
        let outer_left = legs
            .iter()
            .flat_map(|&leg| corners(leg))
            .map(|c| c.x)
            .fold(f32::MAX, f32::min);
        let outer_right = legs
            .iter()
            .flat_map(|&leg| corners(leg))
            .map(|c| c.x)
            .fold(f32::MIN, f32::max);
        let lowest_top = legs.iter().map(|&leg| top_of(leg)).fold(f32::MAX, f32::min);
        let thinnest = legs
            .iter()
            .map(|&leg| thickness_of(leg))
            .fold(f32::MAX, f32::min);
        let tolerance = 1e-4;

        let piece = hip_piece(&volumes);

        assert!(
            piece.offset.y - piece.half_extents.y <= lowest_top + tolerance,
            "the piece starts at {} but the rotated legs end at {lowest_top}: {piece:?}",
            piece.offset.y - piece.half_extents.y
        );
        assert!(
            piece.offset.x - piece.half_extents.x <= outer_left + tolerance
                && piece.offset.x + piece.half_extents.x >= outer_right - tolerance,
            "the piece does not span the legs' x edges {outer_left}..{outer_right}: {piece:?}"
        );
        assert!(
            piece.half_extents.z <= thinnest + tolerance,
            "the piece is {} deep but the legs are only {thinnest} thick: {piece:?}",
            piece.half_extents.z
        );
    }

    #[test]
    fn a_ray_at_a_crouched_part_hits_it() {
        let crouched = searchlight_rules::pose(searchlight_rules::Stance::Crouched);
        let parts = [
            BodyPart::Head,
            BodyPart::Torso,
            BodyPart::LeftLeg,
            BodyPart::RightLeg,
        ];
        for yaw in [0.0, FRAC_PI_2] {
            let sim = turned(crouched_on(flat_floor()), yaw);

            for part in parts {
                let slot = BodyPart::ALL
                    .iter()
                    .position(|&p| p == part)
                    .expect("BodyPart::ALL lists every part");

                let struck = struck_from_the_feet(&sim, crouched[slot].offset);

                assert_eq!(
                    struck,
                    Some(SurfaceTag::Player(part)),
                    "yaw {yaw}: a ray at the crouched {part:?}"
                );
            }
        }
    }

    #[test]
    fn a_ray_at_the_standing_head_misses_a_crouched_player() {
        let crouched = crouched_on(flat_floor());
        let standing = settled_on(flat_floor());
        let head = Vec3::new(0.0, 1.635, 0.0);

        let over_the_crouched = struck_from_the_feet(&crouched, head);
        let over_the_standing = struck_from_the_feet(&standing, head);

        assert_eq!(
            over_the_standing,
            Some(SurfaceTag::Player(BodyPart::Head)),
            "a standing player's head is there"
        );
        assert_eq!(over_the_crouched, None);
        for height in [1.3, 1.5] {
            let struck = struck_from_the_feet(&crouched, Vec3::new(0.0, height, 0.0));

            assert_eq!(struck, None, "a ray {height} m above the feet");
        }
    }

    /// What a ray from 3 m behind `above_feet`, along the facing, strikes first.
    fn struck_from_behind(sim: &SearchlightSim, above_feet: Vec3) -> Option<SurfaceTag> {
        let state = sim.player();
        let facing = Quat::from_rotation_y(state.yaw);
        let feet = Vec3::new(state.position.x, 0.0, state.position.z);
        let forward = facing * Vec3::Z;
        resolve_shot(
            &sim.world,
            ShotRay {
                origin: feet + facing * above_feet - forward * 3.0,
                direction: forward,
                range: 10.0,
                ignore: None,
            },
        )
        .map(|strike| strike.tag)
    }

    #[test]
    fn a_ray_down_between_the_lying_legs_meets_no_torso() {
        let sim = prone_on(flat_floor());

        let struck = struck_from_above(&sim, Vec3::new(0.0, 0.0, -0.2));

        assert!(
            !matches!(struck, Some(SurfaceTag::Player(_))),
            "the gap between the lying legs: {struck:?}"
        );
    }

    #[test]
    fn a_ray_at_a_lying_part_hits_it() {
        let lying = searchlight_rules::pose(searchlight_rules::Stance::Prone);
        let parts = [
            BodyPart::Head,
            BodyPart::Torso,
            BodyPart::LeftLeg,
            BodyPart::RightLeg,
        ];
        for yaw in [0.0, FRAC_PI_2] {
            let sim = turned(prone_on(flat_floor()), yaw);

            for part in parts {
                let slot = BodyPart::ALL
                    .iter()
                    .position(|&p| p == part)
                    .expect("BodyPart::ALL lists every part");

                let struck = struck_from_above(&sim, lying[slot].offset);

                assert_eq!(
                    struck,
                    Some(SurfaceTag::Player(part)),
                    "yaw {yaw}: a ray down at the lying {part:?}"
                );
            }
        }
    }

    #[test]
    fn a_ray_along_the_length_meets_the_head_ahead_and_a_leg_behind() {
        let lying = searchlight_rules::pose(searchlight_rules::Stance::Prone);
        let slot = |part| {
            BodyPart::ALL
                .iter()
                .position(|&p| p == part)
                .expect("BodyPart::ALL lists every part")
        };
        for yaw in [0.0, FRAC_PI_2] {
            let sim = turned(prone_on(flat_floor()), yaw);

            let from_ahead = struck_from_the_feet(&sim, lying[slot(BodyPart::Head)].offset);
            let from_behind = struck_from_behind(&sim, lying[slot(BodyPart::LeftLeg)].offset);

            assert_eq!(
                from_ahead,
                Some(SurfaceTag::Player(BodyPart::Head)),
                "yaw {yaw}: the head lies ahead of the rest"
            );
            assert_eq!(
                from_behind,
                Some(SurfaceTag::Player(BodyPart::LeftLeg)),
                "yaw {yaw}: the legs trail behind the rest"
            );
        }
    }

    #[test]
    fn a_ray_over_a_prone_player_misses_where_the_taller_bodies_were() {
        let lying = prone_on(flat_floor());

        for height in [0.8, 1.025, 1.3, 1.635] {
            let struck = struck_from_the_feet(&lying, Vec3::new(0.0, height, 0.0));

            assert_eq!(struck, None, "a ray {height} m above the feet");
        }
    }

    #[test]
    fn the_dummy_hit_volumes_are_the_standing_pose() {
        let standing = searchlight_rules::pose(searchlight_rules::Stance::Standing);

        let dummy = dummy_hit_volumes(0);

        for (i, (volume, posed)) in dummy.iter().zip(&standing).enumerate() {
            let from_the_feet = volume.offset + Vec3::Y * stand_height();
            assert_eq!(part_of(volume), BodyPart::ALL[i]);
            assert!(
                from_the_feet.abs_diff_eq(posed.offset, 1e-4),
                "{:?}: {from_the_feet:?} vs {:?}",
                BodyPart::ALL[i],
                posed.offset
            );
            assert!(
                volume.half_extents.abs_diff_eq(posed.half_extents, 1e-4),
                "{:?}: {:?} vs {:?}",
                BodyPart::ALL[i],
                volume.half_extents,
                posed.half_extents
            );
            assert!(
                volume.rotation.abs_diff_eq(posed.rotation, 1e-5),
                "{:?}",
                BodyPart::ALL[i]
            );
        }
    }

    #[test]
    fn level_shots_across_a_crouched_players_hips_all_hit_a_part() {
        const MARGIN: f32 = 0.05;
        let sim = crouched_on(flat_floor());
        let volumes: [HitVolume; 6] = sim
            .player_hit_volumes()
            .try_into()
            .expect("the six posed volumes");
        // The join of torso and legs: the open hip band, if the pose leaves one, and 5 cm
        // either side, so the span is never empty.
        let (open_low, open_high) = hip_band(&volumes);
        let (low, high) = (open_low - MARGIN, open_high + MARGIN);
        let reach = |part| {
            let volume = volume_of(&volumes, part);
            let axes = glam::Mat3::from_quat(volume.rotation);
            let half = volume.half_extents;
            axes.x_axis.abs() * half.x + axes.y_axis.abs() * half.y + axes.z_axis.abs() * half.z
        };
        let across = |part| {
            let centre = volume_of(&volumes, part).offset.x;
            (centre - reach(part).x, centre + reach(part).x)
        };
        let (torso_left, torso_right) = across(BodyPart::Torso);
        let leg_spans = [across(BodyPart::LeftLeg), across(BodyPart::RightLeg)];
        let mut misses = Vec::new();
        let mut shots = 0;

        let mut x = torso_left + 0.005;
        while x < torso_right - 0.005 {
            // Columns over a leg: the gap between the legs is open below the join in any pose.
            if leg_spans.iter().any(|&(from, to)| from <= x && x <= to) {
                let mut y = low + 0.005;
                while y < high - 0.005 {
                    shots += 1;
                    let struck = struck_at(&sim, Vec3::new(x, y, 0.0));
                    if !matches!(struck, Some(SurfaceTag::Player(_))) {
                        misses.push((x, y, struck));
                    }
                    y += 0.01;
                }
            }
            x += 0.01;
        }

        assert!(shots >= 40, "only {shots} shots were fired");
        assert!(
            misses.is_empty(),
            "{} shots passed through the crouched hips, first {:?}",
            misses.len(),
            misses.first()
        );
    }

    fn rules_stance(stance: moho_physics::Stance) -> searchlight_rules::Stance {
        match stance {
            moho_physics::Stance::Stand => searchlight_rules::Stance::Standing,
            moho_physics::Stance::Crouch => searchlight_rules::Stance::Crouched,
            moho_physics::Stance::Prone => searchlight_rules::Stance::Prone,
        }
    }

    #[test]
    fn a_ray_at_the_head_of_the_blended_pose_hits_it_on_every_tick_of_a_leg() {
        type Beginning = Option<fn() -> SearchlightSim>;

        /// A prone-tuned player at rest crouched.
        fn crouched_for_prone() -> SearchlightSim {
            let mut sim = settled_for_prone_on(flat_floor());
            sim.tick(&crouch_press(), DT);
            hold(&mut sim, &idle(), SETTLE_TICKS);
            sim
        }

        let mut sim = settled_on(flat_floor());
        // (a player to start the row from, or `None` to go on with the last row's, the press, the
        // stance the leg goes to, the ticks of the leg)
        let rows: [(Beginning, _, _, _); 4] = [
            (
                None,
                crouch_press(),
                moho_physics::Stance::Crouch,
                CROUCH_TICKS,
            ),
            (
                None,
                crouch_press(),
                moho_physics::Stance::Stand,
                CROUCH_TICKS,
            ),
            (
                Some(crouched_for_prone),
                prone_press(),
                moho_physics::Stance::Prone,
                PRONE_TICKS,
            ),
            (
                None,
                crouch_press(),
                moho_physics::Stance::Crouch,
                PRONE_TICKS,
            ),
        ];

        for (start, press, legs_to, leg_ticks) in rows {
            if let Some(start) = start {
                sim = start();
            }
            sim.tick(&press, DT);
            for tick in 1..=leg_ticks {
                let state = sim.player();
                assert_eq!(
                    state.stance, legs_to,
                    "tick {tick}: the leg never started toward {legs_to:?}"
                );
                let fraction = f32::from(state.progress) / leg_ticks as f32;
                let head = searchlight_rules::blended_pose(
                    rules_stance(state.from),
                    rules_stance(state.stance),
                    fraction,
                )[0]
                .offset;

                let struck = struck_from_the_feet(&sim, head);

                assert_eq!(
                    struck,
                    Some(SurfaceTag::Player(BodyPart::Head)),
                    "tick {tick} of the leg to {legs_to:?}: a ray at the head posed {fraction} of the way"
                );
                sim.tick(&idle(), DT);
            }
        }
    }

    /// What a ray from 3 m ahead of the player, straight at `from_eye` measured from the eye the
    /// engine reports (the player may be in the air), strikes first.
    fn struck_from_the_eye(sim: &SearchlightSim, from_eye: Vec3) -> Option<SurfaceTag> {
        let state = sim.player();
        let facing = Quat::from_rotation_y(state.yaw);
        let forward = facing * Vec3::Z;
        resolve_shot(
            &sim.world,
            ShotRay {
                origin: sim.player_eye() + facing * from_eye + forward * 3.0,
                direction: -forward,
                range: 10.0,
                ignore: None,
            },
        )
        .map(|strike| strike.tag)
    }

    #[test]
    fn crouching_in_the_air_keeps_the_volumes_on_the_eye_and_lands_crouched() {
        let mut sim = settled_on(flat_floor());
        sim.tick(&jump_held(), DT);
        hold(&mut sim, &idle(), 5);
        assert!(!sim.player().grounded, "the player never left the ground");
        let mut heads = Vec::new();
        let mut landed = false;

        sim.tick(&crouch_press(), DT);
        for tick in 1..=120 {
            let state = sim.player();
            landed |= state.grounded;
            let fraction = if state.from == state.stance {
                1.0
            } else {
                f32::from(state.progress) / CROUCH_TICKS as f32
            };
            // The head's height above the eye, blended by the leg like the eye is: from the
            // standing head 0.005 m above the standing eye to the crouched head 0.025 m below
            // the crouched eye.
            let head_above_eye = |stance: moho_physics::Stance, eye: f32| {
                searchlight_rules::pose(rules_stance(stance))[0].offset.y - eye
            };
            let eye_of = |stance| match stance {
                moho_physics::Stance::Stand => STANDING_EYE,
                _ => CROUCHED_EYE,
            };
            let from = head_above_eye(state.from, eye_of(state.from));
            let to = head_above_eye(state.stance, eye_of(state.stance));
            let head = Vec3::Y * (from + (to - from) * fraction);
            heads.push((tick, state.grounded, struck_from_the_eye(&sim, head)));
            sim.tick(&idle(), DT);
        }

        assert!(
            heads
                .iter()
                .all(|(_, _, struck)| *struck == Some(SurfaceTag::Player(BodyPart::Head))),
            "a ray at the blended head missed on: {:?}",
            heads
                .iter()
                .filter(|(_, _, s)| *s != Some(SurfaceTag::Player(BodyPart::Head)))
                .collect::<Vec<_>>()
        );
        assert!(landed, "the player never landed");
        assert_eq!(sim.player().stance, moho_physics::Stance::Crouch);
        assert!(sim.player().grounded);
        // The engine rests a landed capsule about 1.2 cm above the floor.
        assert!(
            (sim.player_eye().y - CROUCHED_EYE).abs() < 0.02,
            "the eye rests at crouched height, got {}",
            sim.player_eye().y
        );
    }

    /// Where the crouched player's `part` centre sits when fully leaning `side`, in the body
    /// frame (right is -X) measured up from the feet: head, torso and arms roll 12 degrees about
    /// the hips (0.405 m up, the crouched torso's bottom) and slide so the head centre is 0.35 m
    /// toward `side`; the legs stay.
    fn crouched_leaned_centre(part: BodyPart, side: LeanSide) -> Vec3 {
        let sign = match side {
            LeanSide::Right => 1.0,
            LeanSide::Left => -1.0,
        };
        let slot = BodyPart::ALL
            .iter()
            .position(|&p| p == part)
            .expect("BodyPart::ALL lists every part");
        let crouched = searchlight_rules::pose(searchlight_rules::Stance::Crouched);
        let hip = Vec3::new(0.0, 0.405, 0.0);
        let roll = Quat::from_rotation_z(sign * 12.0_f32.to_radians());
        let rolled = |point: Vec3| hip + roll * (point - hip);
        if matches!(part, BodyPart::LeftLeg | BodyPart::RightLeg) {
            return crouched[slot].offset;
        }
        let slide = -sign * 0.35 - rolled(crouched[0].offset).x;
        rolled(crouched[slot].offset) + Vec3::new(slide, 0.0, 0.0)
    }

    #[test]
    fn a_crouched_player_leaning_is_struck_at_the_leaned_head_and_arm_and_not_where_they_were() {
        let arm_of = |side: LeanSide| match side {
            LeanSide::Left => BodyPart::LeftArm,
            LeanSide::Right => BodyPart::RightArm,
        };
        let crouched = searchlight_rules::pose(searchlight_rules::Stance::Crouched);
        let head_slot = 0;
        let arm_slot = |part: BodyPart| {
            BodyPart::ALL
                .iter()
                .position(|&p| p == part)
                .expect("BodyPart::ALL lists every part")
        };
        for yaw in [0.0, FRAC_PI_2] {
            for side in [LeanSide::Left, LeanSide::Right] {
                let mut sim = turned(crouched_on(flat_floor()), yaw);
                hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);
                assert!(
                    (sim.player_lean().amount().abs() - 1.0).abs() < 1e-4,
                    "the lean never settled"
                );
                let arm = arm_of(side);

                let at_leaned_head =
                    struck_from_the_feet(&sim, crouched_leaned_centre(BodyPart::Head, side));
                let at_unleaned_head = struck_from_the_feet(&sim, crouched[head_slot].offset);
                let at_leaned_arm = struck_from_the_feet(&sim, crouched_leaned_centre(arm, side));
                let at_unleaned_arm = struck_from_the_feet(&sim, crouched[arm_slot(arm)].offset);

                let who = format!("crouched, leaning {side:?} at yaw {yaw}");
                assert_eq!(
                    at_leaned_head,
                    Some(SurfaceTag::Player(BodyPart::Head)),
                    "{who}: a ray at the leaned head"
                );
                assert_ne!(
                    at_unleaned_head,
                    Some(SurfaceTag::Player(BodyPart::Head)),
                    "{who}: the head was still where the body is not leaned"
                );
                assert_eq!(
                    at_leaned_arm,
                    Some(SurfaceTag::Player(arm)),
                    "{who}: a ray at the leaned arm"
                );
                assert_ne!(
                    at_unleaned_arm,
                    Some(SurfaceTag::Player(arm)),
                    "{who}: the arm was still where the body is not leaned"
                );
            }
        }
    }

    #[test]
    fn crouching_in_the_air_keeps_the_head_volume_at_the_eye_on_every_tick_of_the_leg() {
        let mut sim = settled_on(flat_floor());
        sim.tick(&jump_held(), DT);
        hold(&mut sim, &idle(), 5);
        assert!(!sim.player().grounded, "the player never left the ground");
        let mut checked = 0;
        let mut misses = Vec::new();

        sim.tick(&crouch_press(), DT);
        for tick in 1..=CROUCH_TICKS {
            let state = sim.player();
            if state.grounded || state.from == state.stance {
                break;
            }
            checked += 1;
            let eye = sim.player_eye();
            let head = sim.leaned_centre(BodyPart::Head);
            let facing = Quat::from_rotation_y(state.yaw);
            let forward = facing * Vec3::Z;
            let struck = resolve_shot(
                &sim.world,
                ShotRay {
                    origin: eye + forward * 3.0,
                    direction: -forward,
                    range: 10.0,
                    ignore: None,
                },
            )
            .map(|strike| strike.tag);
            if (head.y - eye.y).abs() > 0.15 || struck != Some(SurfaceTag::Player(BodyPart::Head)) {
                misses.push((tick, head.y - eye.y, struck));
            }
            sim.tick(&idle(), DT);
        }

        assert!(checked >= 5, "too few airborne ticks of the leg: {checked}");
        assert!(
            misses.is_empty(),
            "the head left the eye on (tick, head minus eye, ray at the eye): {misses:?}"
        );
    }
}

#[cfg(test)]
mod hit_volume_and_cooldown_tests {
    use moho_physics::HitTag;

    use super::super::*;
    use crate::test_support::{DT, flat_floor, mag, rifle_from, run_until_settled, test_config};

    fn offset_of(volumes: &[HitVolume; 6], part: BodyPart) -> Vec3 {
        let tag = HitTag::from(SurfaceTag::Part { target: 4, part });
        volumes
            .iter()
            .find(|v| v.tag == tag)
            .expect("every part has a volume")
            .offset
    }

    #[test]
    fn dummy_volumes_put_left_parts_on_plus_x_right_on_minus_x_and_legs_below_the_torso() {
        let volumes = dummy_hit_volumes(4);

        let offsets = [
            BodyPart::Head,
            BodyPart::Torso,
            BodyPart::LeftArm,
            BodyPart::RightArm,
            BodyPart::LeftLeg,
            BodyPart::RightLeg,
        ]
        .map(|part| offset_of(&volumes, part).to_array());

        let centre_above_feet = stand_height();
        let torso = 1.165 - centre_above_feet;
        let legs = ((1.165 - 0.35 - centre_above_feet) + -centre_above_feet) / 2.0;
        assert_eq!(
            offsets,
            [
                [0.0, 1.635 - centre_above_feet, 0.0],
                [0.0, torso, 0.0],
                [0.3, torso, 0.0],
                [-0.3, torso, 0.0],
                [0.12, legs, 0.0],
                [-0.12, legs, 0.0],
            ]
        );
    }

    /// Ticks that fired when the trigger is pulled on each of `ticks` consecutive ticks.
    fn fired_ticks(cooldown_ticks: u32, ticks: usize) -> Vec<usize> {
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        config.cooldown_ticks = cooldown_ticks;
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
        let pull = SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        };
        (0..ticks)
            .filter(|_| {
                sim.tick(&pull, DT);
                sim.drain_feedback().contains(&Feedback::Fired)
            })
            .collect()
    }

    #[test]
    fn the_next_pull_is_accepted_exactly_cooldown_ticks_after_a_shot() {
        assert_eq!(fired_ticks(0, 4), [0, 1, 2, 3]);
        assert_eq!(fired_ticks(1, 4), [0, 1, 2, 3]);
        assert_eq!(fired_ticks(2, 6), [0, 2, 4]);
        assert_eq!(fired_ticks(3, 7), [0, 3, 6]);
    }

    #[test]
    fn a_held_trigger_on_a_weapon_the_config_does_not_define_fires_once() {
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        config.cooldown_ticks = 2;
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);

        let fired: Vec<usize> = (0..10)
            .filter(|&tick| {
                let command = SearchlightCommand {
                    fire: tick == 0,
                    fire_held: true,
                    ..SearchlightCommand::default()
                };
                sim.tick(&command, DT);
                sim.drain_feedback().contains(&Feedback::Fired)
            })
            .collect();

        assert_eq!(fired, [0], "5 cooldowns held fire one round");
    }

    /// Whether a level shot at a dummy `distance` ahead, from `eye_height` and sideways
    /// offset `x`, reports a hit.
    fn level_shot_hits(eye_height: f32, x: f32, distance: f32) -> bool {
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        crate::test_support::muzzle_on_the_eye_axis(&mut config);
        crate::test_support::set_eye_above_centre(&mut config, eye_height);
        let mut sim = SearchlightSim::new(
            flat_floor(),
            Vec3::new(x, 0.0, 0.0),
            &[Vec3::new(0.0, 0.0, distance)],
            config,
        );
        let pull = SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        };

        run_until_settled(&mut sim, &pull)
            .iter()
            .any(|fb| matches!(fb, Feedback::Hit { target: 0, .. }))
    }

    #[test]
    fn a_level_shot_from_the_shipped_eye_height_hits_the_dummy() {
        let hit = level_shot_hits(0.7, 0.0, 4.0);

        assert!(hit);
    }

    #[test]
    fn a_level_shot_hits_at_every_height_between_the_dummys_feet_and_crown() {
        let volumes = dummy_hit_volumes(0);
        let bottom = volumes
            .iter()
            .map(|v| v.offset.y - v.half_extents.y)
            .fold(f32::INFINITY, f32::min);
        let top = volumes
            .iter()
            .map(|v| v.offset.y + v.half_extents.y)
            .fold(f32::NEG_INFINITY, f32::max);
        // Sideways 0.1 is inside the head, torso and both legs, so only vertical gaps can miss.
        let x = 0.1;
        // The exact bottom and top planes are grazing rays, so start and stop one step inside.
        let steps = ((top - bottom) / 0.01).floor() as i32;

        let misses: Vec<f32> = (1..steps)
            .map(|step| bottom + step as f32 * 0.01)
            .filter(|&eye| !level_shot_hits(eye, x, 5.0))
            .collect();

        assert!(
            misses.is_empty(),
            "level shots passed through at {misses:?}"
        );
    }

    #[test]
    fn eye_height_reports_the_configured_height() {
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        config.character_body.standing.eye_height = 1.6;

        let sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);

        assert_eq!(sim.eye_height(), 1.6);
    }
}
