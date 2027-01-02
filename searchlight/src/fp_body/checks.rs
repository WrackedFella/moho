//! The art checks: the head bob check and the bore check, which replay a body's clips against the
//! drawn view and the held rifle.

use glam::{Affine3A, Quat, Vec2, Vec3};
use moho_level::anim::{Animator, ClipPlayer, Playback};
use moho_level::humanoid::Bone;
use moho_level::{Model, ModelMesh};
use searchlight_rules::prelude::*;
use thiserror::Error;

use super::view_anchor::arms;
use super::work_hand::{hand_belongs, played};
use super::{
    ChargeHandle, CheckView, Drawn, ELBOW_BALL_RADIUS, FramePose, GrabOffset, Ground, HandWork,
    Held, HeldModels, LEFT_HAND, LET_GO_TICKS, LeftHandWork, LowBody, LowPlace, ReloadView,
    SKIN_CLEARANCE, WIDEST_VIEW, aim_chain, bone, check_magazine_place, drawn_nodes_low_on,
    frame_pose, frame_pose_held_with, frame_pose_low_on, hand_and_well, idle_animator,
    low_animator, magazine_place, node_index, play_for_speed, rifle_transform, view_forward,
};
use crate::TICK_HZ;
use crate::body::{RIFLE, is_under, node_name, reload_clip};
use crate::head_bob::{Bob, HeadBobLevel};
use crate::held_pose::{HeldPose, smoothstep};
use crate::lean::lean_offset;
use crate::tuning::{
    LowStance, SHIPPED_BODY, SHIPPED_CARRY, SHIPPED_CHARGE_POSE, SHIPPED_HELD_BODY,
    SHIPPED_JOG_SPEED, SHIPPED_LEAN, SHIPPED_PRONE_CHARGE_POSE, SHIPPED_WORK_POSE,
    SHIPPED_WRIST_BEND, WORK_LOWER_TICKS, WORK_RETURN_TICKS, low_ready_for, low_stance_for,
};
use searchlight_rules::Stage;
use searchlight_rules::Stance as Posture;

/// The scripted run of the head bob check.
#[derive(Clone, Debug)]
pub struct BobRun {
    /// The body's pitch limits and walking threshold.
    pub held: HeldBodyTuning,
    /// How the lean looks.
    pub lean: LeanTuning,
    /// The standing eye's height above the floor, in metres.
    pub eye_height: f32,
}

impl BobRun {
    /// The run with the shipped tuning, head bob at 100 %.
    #[must_use]
    pub fn shipped() -> Self {
        Self {
            held: SHIPPED_HELD_BODY,
            lean: SHIPPED_LEAN,
            eye_height: SHIPPED_BODY.standing.eye_height,
        }
    }
}

/// One stretch of the bob check's run: how long, whether the player walks, and the lean held.
#[derive(Clone, Copy, Debug)]
pub(super) struct Stretch {
    ticks: u32,
    pub(super) walking: bool,
    pub(super) lean: Option<LeanSide>,
}

impl Stretch {
    const fn new(ticks: u32, walking: bool, lean: Option<LeanSide>) -> Self {
        Self {
            ticks,
            walking,
            lean,
        }
    }
}

/// The run played at each pitch: stand, walk, walk leaning right then left, stand leaning right
/// then left, stand upright. Each lean holds well past its blend, so it reaches full.
const BOB_RUN: [Stretch; 7] = [
    Stretch::new(20, false, None),
    Stretch::new(60, true, None),
    Stretch::new(40, true, Some(LeanSide::Right)),
    Stretch::new(40, true, Some(LeanSide::Left)),
    Stretch::new(40, false, Some(LeanSide::Right)),
    Stretch::new(40, false, Some(LeanSide::Left)),
    Stretch::new(30, false, None),
];

/// How fast the bob check's player gains and loses speed, in metres per second squared. Gentle, so
/// the first moving tick is slower than a walk's edge and each gait clip plays on the way up to a
/// jog and back down.
const BOB_ACCELERATION: f32 = 20.0;

/// How far a bone may move from its rest length to its parent, in metres.
const STRETCH_TOLERANCE: f32 = 1e-3;

/// How far the head bone may sit from its spot just behind the eye, in metres.
const HEAD_TOLERANCE: f32 = 1e-3;

/// What the head bob check found wrong with a body.
#[derive(Debug, Error, PartialEq)]
#[non_exhaustive]
pub enum BobFault {
    /// Skin the view can see is nearer the eye than [`SKIN_CLEARANCE`].
    #[error(
        "tick {tick}: skin on {bone} is {distance:.3} m in front of the eye, under {SKIN_CLEARANCE} m"
    )]
    TooClose {
        /// The tick of the run.
        tick: u32,
        /// The node the skin moves with: a skinned vertex's heaviest joint, or a rigid mesh's node.
        bone: String,
        /// The nearest depth of that skin along the view, in metres, 0 when it reaches behind the
        /// eye.
        distance: f32,
    },
    /// A bone is not its rest length from its parent.
    #[error("tick {tick}: {bone} is {posed:.3} m from its parent, not {rest:.3} m")]
    Stretched {
        /// The tick of the run.
        tick: u32,
        /// The bone's node name.
        bone: String,
        /// Its rest length, in metres.
        rest: f32,
        /// Its length in the pose, in metres.
        posed: f32,
    },
    /// The head bone is not at its spot just behind the eye.
    #[error("tick {tick}: {bone} is {gap:.4} m from its spot behind the eye")]
    HeadOffEye {
        /// The tick of the run.
        tick: u32,
        /// The bone's node name, `head`.
        bone: String,
        /// The horizontal gap, in metres.
        gap: f32,
    },
}

/// Replays `run` on `model` (walk, lean left and right, pitch at 0, the up limit and the down
/// limit, head bob at 100 %) and checks every tick's frame pose against the drawn eye: no bone
/// stretches (the lean seam may open by the lean's shift), no skin the widest view can see is
/// nearer the eye than [`SKIN_CLEARANCE`], and the head bone is within 1 mm of its spot just
/// behind the eye horizontally. The player accelerates to the shipped speed, slowed by a held lean
/// as in the sim, and the body plays the clip the sim would pick for it at each speed on the way.
///
/// # Errors
/// The first [`BobFault`], naming the tick and the bone.
///
/// `gaits` are the stride speeds [`crate::body::check`] measured on `model`.
///
/// # Panics
/// When `model` lacks `rifle_idle`, `rifle_walk` or a humanoid bone; run [`crate::body::check`]
/// on it first.
pub fn bob_check(model: &Model, gaits: &Gaits, run: &BobRun) -> Result<(), BobFault> {
    let dt = 1.0 / TICK_HZ as f32;
    let full_bob = HeadBobLevel::new(HeadBobLevel::MAX).expect("100 % is a head bob level");
    let mut animator = idle_animator(model);
    let mut bob = Bob::REST;
    let mut lean = Lean::default();
    let mut palette = Vec::new();
    let mut tick = 0;
    let mut speed = 0.0_f32;
    for (pitch, stretch) in bob_stretches(run) {
        for _ in 0..stretch.ticks {
            let target = match (stretch.walking, stretch.lean) {
                (false, _) => 0.0,
                (true, None) => SHIPPED_JOG_SPEED,
                (true, Some(_)) => SHIPPED_JOG_SPEED * run.lean.speed_factor,
            };
            speed += (target - speed).clamp(-BOB_ACCELERATION * dt, BOB_ACCELERATION * dt);
            animator.advance(model, dt);
            play_for_speed(model, &mut animator, speed, gaits, &run.held);
            bob = bob.step(true, speed, SHIPPED_JOG_SPEED, dt);
            lean = lean.step(stretch.lean, LeanReach::FULL, dt, &run.lean);
            let drawn = Drawn {
                yaw: 0.0,
                pitch,
                eye: Vec3::Y * run.eye_height
                    + lean_offset(0.0, lean.shift(&run.lean))
                    + bob.offset(full_bob, 0.0),
                feet: Vec3::ZERO,
                lean,
                hold: VerticalHold::Floor,
            };
            let pose = frame_pose(model, &animator, &drawn, &run.held, &run.lean);
            let forward = view_forward(0.0, pitch);
            let spot = head_spot(drawn.eye, forward, &run.held);
            check_lengths(model, &pose, run.lean.shift, tick)?;
            let view = View::new(drawn.eye, forward, lean.amount() * run.lean.roll);
            if let Some((bone, distance)) = skin_in_view(model, &pose, &view, &mut palette) {
                return Err(BobFault::TooClose {
                    tick,
                    bone,
                    distance,
                });
            }
            check_head(model, &pose, spot, tick)?;
            tick += 1;
        }
    }
    Ok(())
}

/// How far the rifle's bore may point off the view, in degrees, at any moment of a base rifle
/// clip.
pub const BORE_TOLERANCE_DEGREES: f32 = 2.0;

/// How far the muzzle may move, in metres, between any two moments of one base rifle clip: the
/// sway the sim's fixed muzzle offset cannot follow.
pub const MUZZLE_SWAY: f32 = 0.02;

/// A rifle clip the checks play, by the name the art gives it.
#[derive(Clone, Copy, Debug)]
pub(super) struct ListedClip {
    name: &'static str,
    /// Whether the body must have the clip; a body without an optional one is not refused.
    required: bool,
}

const fn needed(name: &'static str) -> ListedClip {
    ListedClip {
        name,
        required: true,
    }
}

const fn if_present(name: &'static str) -> ListedClip {
    ListedClip {
        name,
        required: false,
    }
}

/// The base rifle clips the bore and the grip are checked over: the shouldered, aimed pose that
/// low-ready and every other held pose layers over. The gaits are checked when the body has them.
pub(super) const BORE_CLIPS: [ListedClip; 5] = [
    needed("rifle_idle"),
    needed("rifle_walk"),
    if_present("rifle_jog_slow"),
    if_present("rifle_jog"),
    if_present("rifle_run"),
];

/// The shouldered clips checked for the grip only: the crouch holds the rifle shouldered, but its
/// muzzle is not what the sim fires from.
pub(super) const CROUCH_CLIPS: [ListedClip; 2] = [
    if_present("rifle_crouch_idle"),
    if_present("rifle_crouch_walk"),
];

/// The limits the clips are checked against.
#[derive(Clone, Copy, Debug)]
pub(super) struct Limits {
    /// How far the bore may point off the view, in degrees.
    pub(super) degrees: f32,
    /// How far the muzzle may move within one clip, in metres.
    pub(super) sway: f32,
    /// How far `hold_l` may be from `grip_l`, in metres.
    pub(super) grip: f32,
}

#[cfg(test)]
impl Limits {
    pub(super) const SHIPPED: Self = Self {
        degrees: BORE_TOLERANCE_DEGREES,
        sway: MUZZLE_SWAY,
        grip: GRIP_TOLERANCE,
    };
}

/// What the bore check found wrong with the held rifle.
#[derive(Debug, Error, PartialEq)]
#[non_exhaustive]
pub enum BoreFault {
    /// The rifle has no `muzzle` point to measure.
    #[error("{RIFLE}: no point named muzzle")]
    NoMuzzle,
    /// The bore points off the view by more than [`BORE_TOLERANCE_DEGREES`].
    #[error(
        "{clip} at {time:.2} s: the bore points {degrees:.1} degrees off the view, over {BORE_TOLERANCE_DEGREES}"
    )]
    OffView {
        /// The clip's name.
        clip: &'static str,
        /// The time in the clip, in seconds.
        time: f32,
        /// The angle between the bore and the view, in degrees.
        degrees: f32,
    },
    /// The muzzle moves by more than [`MUZZLE_SWAY`] within one clip.
    #[error(
        "{clip}: the muzzle moves {distance:.3} m between {from:.2} s and {to:.2} s, over {MUZZLE_SWAY} m"
    )]
    Sways {
        /// The clip's name.
        clip: &'static str,
        /// The earlier of the two moments, in seconds.
        from: f32,
        /// The later of the two moments, in seconds.
        to: f32,
        /// How far apart the muzzle is at the two moments, in metres.
        distance: f32,
    },
    /// The left hand's `hold_l` is more than [`GRIP_TOLERANCE`] off the rifle's `grip_l`.
    #[error(
        "{clip} at {time:.2} s: the left hand is {:.1} cm off its grip on the rifle, over {} cm",
        distance * 100.0,
        GRIP_TOLERANCE * 100.0
    )]
    HandOffGrip {
        /// The clip's name.
        clip: &'static str,
        /// The time in the clip, in seconds.
        time: f32,
        /// The distance between `hold_l` and `grip_l`, in metres.
        distance: f32,
    },
}

/// The clip whose grip is also checked looking steeply up and down, and the view pitches, in
/// degrees, it is checked at: the view places the arms, so the hand must still reach the handguard.
const STEEP_GRIP_CLIP: &str = "rifle_idle";
const STEEP_GRIP_PITCHES: &[f32] = &[75.0, -75.0];

/// How far the left hand's `hold_l` may be from the rifle's `grip_l`, in metres, at any moment of
/// a shouldered rifle clip.
pub const GRIP_TOLERANCE: f32 = 0.02;

/// [`bore_check`]'s checks over the clips as arguments, with the shipped limits: the clips of
/// `required` the body must have, and those of `optional` it is checked for only when it has them.
#[cfg(test)]
pub(super) fn check_clips(
    held: &HeldModels,
    run: &BobRun,
    required: &[&'static str],
    optional: &[&'static str],
) -> Result<(), BoreFault> {
    let listed: Vec<ListedClip> = required
        .iter()
        .map(|&name| needed(name))
        .chain(optional.iter().map(|&name| if_present(name)))
        .collect();
    check_listed(held, run, Limits::SHIPPED, &listed, &[])
}

/// Plays each rifle clip of `held.body` through its loop at level pitch, standing, with no lean
/// and no bob, and checks the rifle placed in the hand. On `rifle_idle`, `rifle_walk` and the gait
/// clips the body has (`rifle_jog_slow`, `rifle_jog`, `rifle_run`): the bore (the muzzle's +Z)
/// never points more than [`BORE_TOLERANCE_DEGREES`] off the view, and the muzzle never moves more
/// than [`MUZZLE_SWAY`] from where it was at another moment of the clip. The sim fires from one
/// fixed muzzle offset, so a clip that breaks either draws rounds leaving somewhere other than the
/// rifle. On those and the crouch clips the body has (`rifle_crouch_idle`, `rifle_crouch_walk`):
/// the left hand's `hold_l` never strays more than [`GRIP_TOLERANCE`] from the rifle's `grip_l`.
/// The right hand needs no check: the rifle is placed by it. A body without a gait or crouch clip
/// is not refused.
///
/// # Errors
/// The first [`BoreFault`], naming the clip and the time.
///
/// # Panics
/// When the body lacks `rifle_idle`, `rifle_walk`, a humanoid bone, `hold_r` or `hold_l`, or the
/// rifle lacks `grip_r` or `grip_l`; [`crate::body::check`] and [`HeldModels::check`] refuse such
/// models.
pub fn bore_check(held: &HeldModels, run: &BobRun) -> Result<(), BoreFault> {
    check_bore(held, run, BORE_TOLERANCE_DEGREES, MUZZLE_SWAY)
}

/// [`bore_check`] with the bore's angle in degrees and the sway in metres as arguments.
pub(super) fn check_bore(
    held: &HeldModels,
    run: &BobRun,
    max_degrees: f32,
    max_sway: f32,
) -> Result<(), BoreFault> {
    let limits = Limits {
        degrees: max_degrees,
        sway: max_sway,
        grip: GRIP_TOLERANCE,
    };
    check_listed(held, run, limits, &BORE_CLIPS, &CROUCH_CLIPS)
}

/// Plays the clips of `bored` and of `grip_only` that `held.body` has, one pass over each: the
/// bore, the sway and the grip for `bored`, the grip alone for `grip_only`.
#[expect(clippy::too_many_lines, reason = "existing debt")]
pub(super) fn check_listed(
    held: &HeldModels,
    run: &BobRun,
    limits: Limits,
    bored: &[ListedClip],
    grip_only: &[ListedClip],
) -> Result<(), BoreFault> {
    let Limits {
        degrees: max_degrees,
        sway: max_sway,
        grip: max_grip,
    } = limits;
    let body = &*held.body;
    let muzzle = held.rifle.node("muzzle").ok_or(BoreFault::NoMuzzle)?.rest;
    let hold_l = node_index(body, LEFT_HAND.hold)
        .unwrap_or_else(|| panic!("the models were checked for {}", LEFT_HAND.hold));
    let grip_l = held
        .rifle
        .node(LEFT_HAND.grip)
        .unwrap_or_else(|| panic!("the models were checked for {}", LEFT_HAND.grip))
        .rest;
    let level = Drawn {
        yaw: 0.0,
        pitch: 0.0,
        eye: Vec3::Y * run.eye_height,
        feet: Vec3::ZERO,
        lean: Lean::default(),
        hold: VerticalHold::Floor,
    };
    let dt = 1.0 / TICK_HZ as f32;
    let listed = bored
        .iter()
        .map(|listed| (listed, true))
        .chain(grip_only.iter().map(|listed| (listed, false)));
    for (listed, bore_checked) in listed {
        let clip = listed.name;
        let Some(index) = body.clip(clip) else {
            assert!(!listed.required, "the body was checked for {clip}");
            continue;
        };
        let duration = body.clips()[index].duration();
        let ticks = (duration / dt).ceil().max(1.0) as u32;
        let player = ClipPlayer::new(body, clip, Playback::Loop)
            .unwrap_or_else(|error| panic!("the body was checked for its clips: {error}"));
        let mut animator = Animator::new(player);
        animator.set_aim_chain(aim_chain(body));
        let mut spots = Vec::new();
        for tick in 0..ticks {
            let time = tick as f32 * dt;
            let pose = frame_pose(body, &animator, &level, &run.held, &run.lean);
            let placed = rifle_transform(body, &pose, &held.rifle).unwrap_or_else(|error| {
                panic!("the models were checked for their points: {error}")
            });
            if bore_checked {
                let at = placed * muzzle;
                let bore = at.transform_vector3(Vec3::Z).normalize_or_zero();
                let degrees = bore.dot(Vec3::Z).clamp(-1.0, 1.0).acos().to_degrees();
                if degrees > max_degrees {
                    return Err(BoreFault::OffView {
                        clip,
                        time,
                        degrees,
                    });
                }
                spots.push(Vec3::from(at.translation));
            }
            let hand_off = |pose: &FramePose| {
                let placed = rifle_transform(body, pose, &held.rifle).unwrap_or_else(|error| {
                    panic!("the models were checked for their points: {error}")
                });
                Vec3::from(pose.world(hold_l).translation)
                    .distance(Vec3::from((placed * grip_l).translation))
            };
            let steep = if clip == STEEP_GRIP_CLIP {
                STEEP_GRIP_PITCHES
            } else {
                &[]
            };
            let looking = steep.iter().map(|&degrees| {
                let tilted = Drawn {
                    pitch: degrees.to_radians(),
                    ..level
                };
                frame_pose(body, &animator, &tilted, &run.held, &run.lean)
            });
            for distance in std::iter::once(hand_off(&pose)).chain(looking.map(|p| hand_off(&p))) {
                if distance > max_grip {
                    return Err(BoreFault::HandOffGrip {
                        clip,
                        time,
                        distance,
                    });
                }
            }
            animator.advance(body, dt);
        }
        if let Some((from, to, distance)) =
            widest_pair(&spots).filter(|&(_, _, far)| far > max_sway)
        {
            return Err(BoreFault::Sways {
                clip,
                from: from as f32 * dt,
                to: to as f32 * dt,
                distance,
            });
        }
    }
    Ok(())
}

/// The two indices of `spots`, earlier first, that are furthest apart, and that distance; none
/// for fewer than two spots.
pub(super) fn widest_pair(spots: &[Vec3]) -> Option<(usize, usize, f32)> {
    let mut widest: Option<(usize, usize, f32)> = None;
    for (from, a) in spots.iter().enumerate() {
        for (offset, b) in spots[from + 1..].iter().enumerate() {
            let distance = a.distance(*b);
            if widest.is_none_or(|(_, _, best)| distance > best) {
                widest = Some((from, from + 1 + offset, distance));
            }
        }
    }
    widest
}

/// The bob check's run in order: every stretch of [`BOB_RUN`] at pitch 0, then at the up limit,
/// then at the down limit.
pub(super) fn bob_stretches(run: &BobRun) -> impl Iterator<Item = (f32, Stretch)> {
    [0.0, run.held.up_limit, -run.held.down_limit]
        .into_iter()
        .flat_map(|pitch| BOB_RUN.into_iter().map(move |stretch| (pitch, stretch)))
}

/// Checks one tick's lengths from the pelvis down, below the clip's root motion, with the lean
/// seam allowed to open by `seam_opening`.
fn check_lengths(
    model: &Model,
    pose: &FramePose,
    seam_opening: f32,
    tick: u32,
) -> Result<(), BobFault> {
    let nodes = model.nodes();
    let pelvis = bone(model, Bone::Pelvis);
    // The one joint the stretch rule lets open, by at most the lean's shift: the lean slides the
    // upper body rigidly off the pelvis, so the root of the leaned upper body moves from its
    // parent. Every other bone keeps its rest length to its parent.
    let lean_seam = bone(model, Bone::Spine);
    for (index, node) in nodes.iter().enumerate() {
        let Some(parent) = node.parent else {
            continue;
        };
        if !is_under(model, parent, pelvis) {
            continue;
        }
        let tolerance = if index == lean_seam {
            seam_opening
        } else {
            STRETCH_TOLERANCE
        };
        let rest =
            Vec3::from(node.rest.translation).distance(nodes[parent].rest.translation.into());
        let posed = Vec3::from(pose.nodes[index].translation)
            .distance(pose.nodes[parent].translation.into());
        if (posed - rest).abs() > tolerance {
            return Err(BobFault::Stretched {
                tick,
                bone: node_name(model, index),
                rest,
                posed,
            });
        }
    }
    Ok(())
}

/// Checks that the head bone sits within [`HEAD_TOLERANCE`] of `spot` horizontally.
fn check_head(model: &Model, pose: &FramePose, spot: Vec3, tick: u32) -> Result<(), BobFault> {
    let head = bone(model, Bone::Head);
    let at = Vec3::from(pose.world(head).translation);
    let gap = (at - spot).with_y(0.0).length();
    if gap > HEAD_TOLERANCE {
        return Err(BobFault::HeadOffEye {
            tick,
            bone: node_name(model, head),
            gap,
        });
    }
    Ok(())
}

/// The drawn camera's frame: where it is and its unit axes, rolled like the drawn view.
pub(super) struct View {
    eye: Vec3,
    forward: Vec3,
    right: Vec3,
    up: Vec3,
}

impl View {
    /// The camera at `eye` looking along the unit `forward`, rolled `roll` radians about it as
    /// [`crate::lean::rolled_view_matrix`] rolls the drawn view.
    pub(super) fn new(eye: Vec3, forward: Vec3, roll: f32) -> Self {
        let rolled_up = Quat::from_axis_angle(forward, roll) * Vec3::Y;
        let right = forward.cross(rolled_up).normalize();
        Self {
            eye,
            forward,
            right,
            up: right.cross(forward),
        }
    }

    /// `point` as `(right, up)` across the view and its depth along it.
    pub(super) fn local(&self, point: Vec3) -> (Vec2, f32) {
        let offset = point - self.eye;
        (
            Vec2::new(offset.dot(self.right), offset.dot(self.up)),
            offset.dot(self.forward),
        )
    }
}

/// How far the magazine may end the seat clip from its slot, in metres.
pub const SEAT_TOLERANCE: f32 = 0.01;

/// What the seat check found wrong with a body.
#[derive(Debug, Error, PartialEq)]
#[non_exhaustive]
pub enum SeatFault {
    /// The magazine in the hand ends the seat clip further than [`SEAT_TOLERANCE`] from its slot.
    #[error(
        "{clip}: the magazine ends {:.1} cm from its slot, over {} cm",
        distance * 100.0,
        SEAT_TOLERANCE * 100.0
    )]
    OffSlot {
        /// The seat clip's name.
        clip: &'static str,
        /// How far the magazine is from its slot at the clip's end, in metres.
        distance: f32,
    },
}

/// Checks that the magazine the off hand holds from the remove clip's grab mark lies within
/// [`SEAT_TOLERANCE`] of the rifle's slot at the end of the seat clip: the offset to the hand is
/// taken at the grab mark ([`GrabOffset::load`]) and carried to the seat clip's last pose.
///
/// # Errors
/// [`SeatFault::OffSlot`] naming the clip and the distance.
///
/// # Panics
/// When the body lacks `rifle_mag_out`, `rifle_mag_in` or the off hand, or a model lacks a point;
/// [`crate::body::check`] and [`HeldModels::check`] refuse such models.
pub fn seat_check(held: &HeldModels) -> Result<(), SeatFault> {
    let clip = reload_clip(Stage::Seat);
    let grab = GrabOffset::load(held)
        .unwrap_or_else(|error| panic!("the models were checked for their points: {error}"));
    let (hand, slot) = hand_and_well(held, clip, 1.0)
        .unwrap_or_else(|error| panic!("the models were checked for their points: {error}"));
    let in_hand = hand * grab.0;
    let distance = Vec3::from(in_hand.translation).distance(slot.translation.into());
    if distance > SEAT_TOLERANCE {
        return Err(SeatFault::OffSlot { clip, distance });
    }
    Ok(())
}

/// How far the lower foot's skin may be from the floor, in metres, for the foot to be on it.
const FOOT_TOLERANCE: f32 = 0.01;

/// How far the full body's head bone may be from the height of the eye when it stands crouched on
/// the floor, in metres.
const LOW_HEAD_TOLERANCE: f32 = 0.05;

/// The view pitches, in degrees, a crouched body's hands are checked at, and the range its skin is
/// checked over (to 88 degrees, the furthest the player can look).
const LOW_GRIP_PITCHES: std::ops::RangeInclusive<i32> = -75..=75;
const LOW_SKIN_PITCHES: std::ops::RangeInclusive<i32> = -88..=88;

/// The pitches the wrist bend is checked at: within 45 degrees of level.
const WRIST_BEND_PITCHES: std::ops::RangeInclusive<i32> = -45..=45;

/// The most a wrist may bend on a hand that holds at its own length, in degrees: the rule's limit
/// and a degree for the passes that stop short of it.
const WRIST_BEND_LIMIT_DEGREES: f32 = SHIPPED_WRIST_BEND.limit_degrees + 1.0;

/// The leans the skin is checked at, as shares of a full lean, each side.
const LOW_SKIN_LEANS: [f32; 3] = [0.0, 0.4, 1.0];

/// The rifle heights the skin is checked at, as shares of the way from shouldered to low-ready:
/// shouldered, half lowered, three quarters lowered and low-ready.
const LOW_SKIN_RIFLES: [f32; 4] = [0.0, 0.5, 0.75, 1.0];

/// What the low stance check found wrong with a body.
#[derive(Debug, Error, PartialEq)]
#[non_exhaustive]
pub enum LowStanceFault {
    /// Skin the view can see is nearer the eye than [`SKIN_CLEARANCE`].
    #[error(
        "{stance}, looking {pitch} degrees up, lean {lean:+.1}, rifle {rifle} of the way to \
         low-ready: skin on {bone} is {distance:.3} m in front of the eye, under {SKIN_CLEARANCE} m"
    )]
    TooClose {
        /// The stance checked: `crouched` or `prone`.
        stance: &'static str,
        /// The view's pitch, in degrees up.
        pitch: i32,
        /// The lean, in units of a full lean: negative left, positive right.
        lean: f32,
        /// How far the rifle is lowered, 0 shouldered and 1 at low-ready.
        rifle: f32,
        /// The node the skin moves with.
        bone: String,
        /// The nearest depth of that skin along the view, in metres.
        distance: f32,
    },
    /// The lower foot is not within 1 cm of the floor.
    #[error(
        "{stance} {body}: the lowest skin is {gap:.3} m off the floor, over {FOOT_TOLERANCE} m"
    )]
    FootOffFloor {
        /// The stance checked: `crouched` or `prone`.
        stance: &'static str,
        /// Which body: the first-person body or the full body.
        body: &'static str,
        /// How far the lowest skin is above the floor, in metres, negative under it.
        gap: f32,
    },
    /// The full body, standing crouched on the floor, has its head too far from the eye's height.
    #[error(
        "{stance} full body: the head bone is {gap:.3} m above the eye, over \
         {LOW_HEAD_TOLERANCE} m from it"
    )]
    HeadOffEye {
        /// The stance checked: `crouched` or `prone`.
        stance: &'static str,
        /// How far the head bone is above the eye, in metres, negative under it.
        gap: f32,
    },
    /// The left hand is more than [`GRIP_TOLERANCE`] off the rifle's `grip_l`.
    #[error(
        "{stance} {body}, looking {pitch} degrees up: the left hand is {:.1} cm off its grip on \
         the rifle, over {} cm",
        distance * 100.0,
        GRIP_TOLERANCE * 100.0
    )]
    HandOffGrip {
        /// The stance checked: `crouched` or `prone`.
        stance: &'static str,
        /// Which body: the first-person body or the full body.
        body: &'static str,
        /// The view's pitch, in degrees up.
        pitch: i32,
        /// The distance between `hold_l` and `grip_l`, in metres.
        distance: f32,
    },
    /// A wrist bends more than [`WRIST_BEND_LIMIT_DEGREES`] on a hand that holds at its own length.
    #[error(
        "{stance} {body}, looking {pitch} degrees up: the {hand} wrist bends {degrees:.1} degrees \
         to fit the rifle, over {WRIST_BEND_LIMIT_DEGREES}"
    )]
    WristBent {
        /// The stance checked: `crouched` or `prone`.
        stance: &'static str,
        /// Which body: the first-person body or the full body.
        body: &'static str,
        /// The view's pitch, in degrees up.
        pitch: i32,
        /// Which hand: `left` or `right`.
        hand: &'static str,
        /// The angle between the forearm and the hand's direction on the rifle, in degrees.
        degrees: f32,
    },
}

/// Poses both bodies of `held` crouched and then prone, as the sim and the observer draw them (the
/// low stance's clip held still and the back raised, the first-person body pinned under the eye and
/// the full body at the drawn feet), and checks that, where the stance puts the body on its sole
/// (the crouch), the lower foot is within 1 cm of the floor,
/// that the full body's head is within 5 cm of the eye's height, that the left hand is within
/// [`GRIP_TOLERANCE`] of the rifle's `grip_l` at every 5 degrees from 75 down to 75 up, and that on
/// the first-person body no skin the widest view can see is nearer the eye than [`SKIN_CLEARANCE`]
/// at any whole degree of pitch from 88 down to 88 up, with no lean, a 40 % lean and a full lean to
/// each side, and the rifle shouldered, half lowered, three quarters lowered and at low-ready. The
/// arms are posed with the elbow directions the game uses, a prone body's over a flat floor. On a
/// body whose hold points are at a hand's own length from the wrists, no wrist bends more than
/// 16 degrees with the rifle shouldered, no lean, at every 5 degrees within 45 of level.
///
/// # Errors
/// The first [`LowStanceFault`].
///
/// # Panics
/// When a body lacks the low stance's clip, `rifle_idle` or a humanoid bone, or a model lacks a
/// point; [`crate::body::check`] and [`HeldModels::check`] refuse such models.
pub fn low_stance_check(held: &HeldModels) -> Result<(), LowStanceFault> {
    for WorkStance {
        name,
        posture,
        eye,
        hold,
    } in shipped_stances()
    {
        let VerticalHold::Eye { lift } = hold else {
            continue;
        };
        let stance = low_stance_for(posture).expect("the shipped stances draw a low body");
        check_stance(
            held,
            &CheckedStance {
                name,
                posture,
                stance,
                eye,
                lift,
            },
        )?;
    }
    Ok(())
}

/// The rifle's poses the work check draws: where it sits for the remove and seat stages and the
/// magazine check, and for the charge stage standing, crouched and prone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorkPoses {
    /// The pose of the remove and seat stages and the magazine check.
    pub work: HeldPose,
    /// The pose of the charge stage, standing and crouched.
    pub charge: HeldPose,
    /// The pose of the charge stage, prone.
    pub prone_charge: HeldPose,
}

impl WorkPoses {
    /// The poses the game ships.
    pub const SHIPPED: Self = Self {
        work: SHIPPED_WORK_POSE,
        charge: SHIPPED_CHARGE_POSE,
        prone_charge: SHIPPED_PRONE_CHARGE_POSE,
    };
}

/// What the work check found wrong with the left hand's work.
#[derive(Debug, Error, PartialEq)]
#[non_exhaustive]
pub enum WorkFault {
    /// The left hand is more than [`GRIP_TOLERANCE`] short of where its work puts it.
    #[error(
        "{stance} {work}, tick {tick}, looking {pitch} degrees up: the left hand is {:.1} cm short \
         of its work, over {} cm",
        distance * 100.0,
        GRIP_TOLERANCE * 100.0
    )]
    HandShort {
        /// The stance checked: `standing`, `crouched` or `prone`.
        stance: &'static str,
        /// The work checked: `remove`, `seat`, `charge` or `check`.
        work: &'static str,
        /// The tick of the work.
        tick: u32,
        /// The view's pitch, in degrees up.
        pitch: i32,
        /// How far short the hand stops, in metres.
        distance: f32,
    },
    /// Skin the widest view can see is nearer the eye than [`SKIN_CLEARANCE`].
    #[error(
        "{stance} {work}, tick {tick}, looking {pitch} degrees up: skin on {bone} is {:.1} cm \
         from the eye, under {} cm",
        distance * 100.0,
        SKIN_CLEARANCE * 100.0
    )]
    SkinTooNear {
        /// The stance checked: `standing`, `crouched` or `prone`.
        stance: &'static str,
        /// The work checked: `remove`, `seat`, `charge` or `check`.
        work: &'static str,
        /// The tick of the work.
        tick: u32,
        /// The view's pitch, in degrees up.
        pitch: i32,
        /// The node the skin moves with.
        bone: String,
        /// The nearest depth of that skin along the view, in metres.
        distance: f32,
    },
    /// A prone hand or magazine is under the floor.
    #[error(
        "{stance} {work}, tick {tick}, looking {pitch} degrees up: the {part} is {:.1} cm under \
         the floor",
        under * 100.0
    )]
    UnderFloor {
        /// The stance checked: always `prone`.
        stance: &'static str,
        /// The work checked: `remove`, `seat`, `charge` or `check`.
        work: &'static str,
        /// The tick of the work.
        tick: u32,
        /// The view's pitch, in degrees up.
        pitch: i32,
        /// What is under the floor: `hand` or `magazine`.
        part: &'static str,
        /// How far under the floor, in metres.
        under: f32,
    },
    /// The left wrist bends more than [`WRIST_BEND_LIMIT_DEGREES`] at a level view.
    #[error(
        "{stance} {work}, tick {tick}: the left wrist bends {degrees:.1} degrees, over \
         {WRIST_BEND_LIMIT_DEGREES}"
    )]
    WristBent {
        /// The stance checked: `standing`, `crouched` or `prone`.
        stance: &'static str,
        /// The work checked: `remove`, `seat`, `charge` or `check`.
        work: &'static str,
        /// The tick of the work.
        tick: u32,
        /// The angle between the forearm and the hand's direction on the rifle, in degrees.
        degrees: f32,
    },
}

/// Poses the first-person body of `held` in every stance during each stage of a reload and the
/// magazine check, the rifle in `poses`, and checks at every 5 degrees from 75 down to 75 up: the left hand
/// is within [`GRIP_TOLERANCE`] of where its work puts it, no skin the widest view can see is
/// nearer the eye than [`SKIN_CLEARANCE`], and at a level view a prone hand or magazine is above
/// the floor and the left wrist bends no more than [`WRIST_BEND_LIMIT_DEGREES`]. At each place the
/// checks run in that order, so the first fault found there is the hand's reach. It poses only what
/// the game draws: the rifle on the work pose from the raise's ticks on, the first 12 ticks of the
/// charge with the seat as the work let go of and the hand measured against its eased place, and the
/// charge and the check with the carry up and at low-ready.
///
/// # Errors
/// The first [`WorkFault`], naming the stance, the work, the tick and the angle.
///
/// # Panics
/// When a body lacks a clip of the reload or the check or a humanoid bone, or a model lacks a
/// point; [`crate::body::check`] and [`HeldModels::check`] refuse such models.
pub fn work_pose_check(held: &HeldModels, poses: &WorkPoses) -> Result<(), WorkFault> {
    work_pose_check_of(held, poses, WorkParts::ALL)
}

/// Which parts of [`work_pose_check`] run, so a test can look at one without the others' faults
/// hiding it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct WorkParts {
    /// The left hand's reach.
    pub(crate) reach: bool,
    /// The skin's clearance from the eye.
    pub(crate) clearance: bool,
    /// The prone hand and magazine above the floor.
    pub(crate) floor: bool,
    /// The left wrist's bend at a level view.
    pub(crate) wrist: bool,
}

impl WorkParts {
    /// Every part: what [`work_pose_check`] runs.
    pub(crate) const ALL: Self = Self {
        reach: true,
        clearance: true,
        floor: true,
        wrist: true,
    };
}

/// [`work_pose_check`] running only `parts`.
///
/// # Errors
/// As [`work_pose_check`].
///
/// # Panics
/// As [`work_pose_check`].
pub(crate) fn work_pose_check_of(
    held: &HeldModels,
    poses: &WorkPoses,
    parts: WorkParts,
) -> Result<(), WorkFault> {
    let pitches: Vec<i32> = LOW_GRIP_PITCHES.step_by(5).collect();
    work_pose_check_at(held, poses, parts, &pitches)
}

/// [`work_pose_check_of`] looking at `pitches`, in degrees up, instead of every 5 degrees.
///
/// # Errors
/// As [`work_pose_check`].
///
/// # Panics
/// As [`work_pose_check`].
pub(crate) fn work_pose_check_at(
    held: &HeldModels,
    poses: &WorkPoses,
    parts: WorkParts,
    pitches: &[i32],
) -> Result<(), WorkFault> {
    let handle = ChargeHandle::load(held)
        .unwrap_or_else(|error| panic!("the models were checked for their points: {error}"));
    let moments: Vec<WorkCase> = SHIPPED_WORK_TIMES
        .iter()
        .flat_map(WorkTimes::moments)
        .collect();
    for stance in shipped_stances() {
        check_work_stance(held, poses, &handle, (&stance, &moments, (parts, pitches)))?;
    }
    Ok(())
}

/// The shipped stances as the checks pose them, standing first. A body without a crouch or a
/// prone stature takes the eye height of the stance above it.
fn shipped_stances() -> [WorkStance; 3] {
    let crouched_eye = SHIPPED_BODY
        .crouched
        .map_or(SHIPPED_BODY.standing.eye_height, |stature| {
            stature.eye_height
        });
    let prone_eye = SHIPPED_BODY
        .prone
        .map_or(crouched_eye, |stature| stature.eye_height);
    [
        WorkStance {
            name: "standing",
            posture: Posture::Standing,
            eye: SHIPPED_BODY.standing.eye_height,
            hold: VerticalHold::Floor,
        },
        WorkStance {
            name: "crouched",
            posture: Posture::Crouched,
            eye: crouched_eye,
            hold: VerticalHold::Eye {
                lift: SHIPPED_HELD_BODY.crouch_lift,
            },
        },
        WorkStance {
            name: "prone",
            posture: Posture::Prone,
            eye: prone_eye,
            hold: VerticalHold::Eye {
                lift: SHIPPED_HELD_BODY.prone_lift,
            },
        },
    ]
}

/// The ticks a weapon's reload stages and magazine check run for.
#[derive(Clone, Copy, Debug)]
pub(crate) struct WorkTimes {
    pub(crate) remove: u32,
    pub(crate) seat: u32,
    pub(crate) charge: u32,
    pub(crate) check: u32,
}

/// The rifle's, the pistol's and the submachine gun's times, as `content/items.toml` ships them.
pub(crate) const SHIPPED_WORK_TIMES: [WorkTimes; 3] = [
    WorkTimes {
        remove: 39,
        seat: 75,
        charge: 60,
        check: 54,
    },
    WorkTimes {
        remove: 26,
        seat: 50,
        charge: 40,
        check: 54,
    },
    WorkTimes {
        remove: 33,
        seat: 62,
        charge: 50,
        check: 54,
    },
];

/// A moment of work the check poses the body at: the work with its ticks, and how many ticks of
/// the reload ran before its stage.
#[derive(Clone, Copy, Debug)]
pub(crate) struct WorkMoment {
    pub(crate) work: HandWork,
    pub(crate) before: u32,
    /// Whether the rifle is on the pose of the work itself, not part way to it.
    pub(crate) settled: bool,
}

/// A [`WorkMoment`] as the game draws it: with the work the left hand let go of and the ticks
/// since, and with the carry up or down at low-ready.
#[derive(Clone, Copy, Debug)]
pub(crate) struct WorkCase {
    pub(crate) moment: WorkMoment,
    pub(crate) let_go: Option<(HandWork, u32)>,
    pub(crate) carry_down: bool,
}

/// The ticks of a work of `ticks` ticks the body is posed at: every fourth of the first 13, while
/// the rifle is still rising, then every eighth of the work (the charge's spans at 0.35, 0.5 and
/// 0.65 of it fall between them, and 0.75 of it, where the rifle starts back, is one), and its
/// last tick.
fn sampled_ticks(ticks: u32) -> Vec<u32> {
    let mut at: Vec<u32> = (0..=12).step_by(4).collect();
    at.extend((1..=8).map(|eighth| ticks * eighth / 8));
    at.push(ticks.saturating_sub(1));
    at.retain(|tick| *tick < ticks);
    at.sort_unstable();
    at.dedup();
    at
}

impl WorkTimes {
    /// Every case of the remove, seat and charge stages and the check the check poses: the charge
    /// and the check with the carry up and at low-ready, the others with it up. The first 12 ticks of
    /// the charge have the seat's last tick as the work let go of.
    pub(crate) fn moments(&self) -> Vec<WorkCase> {
        let stages = [
            (Some(Stage::Remove), self.remove, 0),
            (Some(Stage::Seat), self.seat, self.remove),
            (Some(Stage::Charge), self.charge, self.remove + self.seat),
            (None, self.check, 0),
        ];
        stages
            .into_iter()
            .flat_map(|(stage, ticks, before)| {
                let work_at = move |elapsed| match stage {
                    Some(stage) => HandWork::Reload(ReloadView {
                        stage,
                        elapsed,
                        ticks,
                    }),
                    None => HandWork::Check(CheckView { elapsed, ticks }),
                };
                let seat_end = HandWork::Reload(ReloadView {
                    stage: Stage::Seat,
                    elapsed: self.seat.saturating_sub(1),
                    ticks: self.seat,
                });
                let raise = SHIPPED_CARRY.raise_ticks;
                // The pose of the work itself first, once the rifle has been raised to it, or half
                // way through the charge where the hand is on the handle, then the rifle as it
                // is eased.
                let settled_at = if stage == Some(Stage::Charge) {
                    ticks / 2
                } else {
                    raise
                };
                let settled = WorkMoment {
                    work: work_at(settled_at),
                    before,
                    settled: true,
                };
                let carries: &[bool] = match stage {
                    Some(Stage::Remove | Stage::Seat) => &[false],
                    Some(Stage::Charge) | None => &[false, true],
                };
                carries
                    .iter()
                    .flat_map(move |&carry_down| {
                        let sampled =
                            sampled_ticks(ticks)
                                .into_iter()
                                .map(move |elapsed| WorkMoment {
                                    work: work_at(elapsed),
                                    before,
                                    settled: false,
                                });
                        std::iter::once(settled)
                            .chain(sampled)
                            .map(move |moment| WorkCase {
                                moment,
                                let_go: (stage == Some(Stage::Charge)
                                    && !moment.settled
                                    && work_progress(moment.work).0 < LET_GO_TICKS)
                                    .then(|| (seat_end, work_progress(moment.work).0)),
                                carry_down,
                            })
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}

/// A stance as the work check poses it.
struct WorkStance {
    name: &'static str,
    posture: Posture,
    eye: f32,
    hold: VerticalHold,
}

/// The name of `work` in messages: `remove`, `seat`, `charge` or `check`, and with the carry down
/// `charge at low-ready` or `check at low-ready`.
fn work_named(work: HandWork, carry_down: bool) -> &'static str {
    match (work, carry_down) {
        (HandWork::Reload(view), false) => match view.stage {
            Stage::Remove => "remove",
            Stage::Seat => "seat",
            Stage::Charge => "charge",
        },
        (HandWork::Reload(view), true) => match view.stage {
            Stage::Remove => "remove at low-ready",
            Stage::Seat => "seat at low-ready",
            Stage::Charge => "charge at low-ready",
        },
        (HandWork::Check(_), false) => "check",
        (HandWork::Check(_), true) => "check at low-ready",
    }
}

/// The lowest point of the magazine drawn with `work` in `pose`, or `None` when none is drawn.
fn lowest_magazine(held: &HeldModels, pose: &FramePose, work: HandWork) -> Option<f32> {
    let rifle_root = rifle_transform(&held.body, pose, &held.rifle)
        .unwrap_or_else(|error| panic!("the models were checked for their points: {error}"));
    let place = match work {
        HandWork::Reload(view) => {
            let grab = GrabOffset::load(held)
                .unwrap_or_else(|error| panic!("the models were checked: {error}"));
            magazine_place(held, &grab, pose, Some(view), true, rifle_root)
        }
        HandWork::Check(view) => {
            let grab = GrabOffset::load_check(held)
                .unwrap_or_else(|error| panic!("the models were checked: {error}"));
            check_magazine_place(held, &grab, pose, Some(view), true, rifle_root)
        }
    }
    .unwrap_or_else(|error| panic!("the models were checked for their points: {error}"))?;
    let magazine = &held.magazine;
    magazine
        .placements(place)
        .flat_map(|(mesh, placed)| {
            magazine.meshes()[mesh]
                .mesh
                .positions()
                .iter()
                .map(move |point| placed.transform_point3(Vec3::from(*point)).y)
        })
        .reduce(f32::min)
}

/// [`work_pose_check`] of one stance, on the first-person body.
fn check_work_stance(
    held: &HeldModels,
    poses: &WorkPoses,
    handle: &ChargeHandle,
    (stance, moments, (parts, pitches)): (&WorkStance, &[WorkCase], (WorkParts, &[i32])),
) -> Result<(), WorkFault> {
    let WorkStance {
        name: stance_name,
        posture,
        eye,
        hold,
    } = *stance;
    let body = &*held.body;
    let lean_tuning = SHIPPED_LEAN.view_in(posture, posture, 1.0);
    let tuning = (&SHIPPED_HELD_BODY, &lean_tuning);
    let low_stance = low_stance_for(posture);
    let low = low_stance.map(|low_stance| low_animator(body, low_stance));
    let low_body = low_stance
        .zip(low.as_ref())
        .map(|(low_stance, animator)| LowBody {
            animator,
            place: LowPlace::at(low_stance, 1.0),
        });
    let prone = posture == Posture::Prone;
    let ground = Ground {
        heights: [prone.then_some(ELBOW_BALL_RADIUS); 2],
        root_y: None,
    };
    let left_hold = node_index(body, LEFT_HAND.hold)
        .unwrap_or_else(|| panic!("the models were checked for {}", LEFT_HAND.hold));
    let left_arm = arms(body).left;
    let idle = idle_animator(body);
    let mut palette = Vec::new();
    for case in moments {
        let work = case.moment.work;
        let (tick, _) = work_progress(work);
        let work_name = work_named(work, case.carry_down);
        let rifle = work_rifle_pose_carried(poses, &case.moment, prone, case.carry_down);
        let animator = played(body, &idle, work);
        let left = LeftHandWork {
            now: Some(work),
            let_go: case.let_go,
        };
        let want = hand_belongs(body, &idle, handle, &left);
        for &pitch in pitches {
            let drawn = Drawn {
                yaw: 0.0,
                pitch: (pitch as f32).to_radians(),
                eye: Vec3::Y * eye,
                feet: Vec3::ZERO,
                lean: Lean::default(),
                hold,
            };
            let held_now = Held {
                pose: &rifle,
                work: Some((&left, handle)),
            };
            let pose = match &low_body {
                None => frame_pose_held_with(body, &animator, &drawn, tuning, None, held_now),
                Some(low_body) => frame_pose_low_on(
                    body,
                    &animator,
                    low_body,
                    &drawn,
                    tuning,
                    None,
                    (held_now, &ground),
                ),
            };
            let at = WorkPlace {
                posture,
                stance: stance_name,
                work: work_name,
                tick,
                pitch,
            };
            check_work_place(
                (held, work, parts),
                (&pose, &drawn),
                (want, left_hold, &left_arm),
                (&at, &mut palette),
            )?;
        }
    }
    Ok(())
}

/// The ticks `work` has run and the ticks it takes.
pub(crate) fn work_progress(work: HandWork) -> (u32, u32) {
    match work {
        HandWork::Reload(view) => (view.elapsed, view.ticks),
        HandWork::Check(view) => (view.elapsed, view.ticks),
    }
}

/// The rifle's pose at `moment`, eased as the sim eases it: raised to the work pose over the
/// carry's raise ticks from the start of the reload or the check; through the charge, eased on to
/// the charge pose over the same ticks from the stage's first; and from 0.75 of the charge or the
/// check, back to shouldered over [`WORK_RETURN_TICKS`] from where it is then.
#[cfg(test)]
pub(crate) fn work_rifle_pose(poses: &WorkPoses, moment: &WorkMoment, prone: bool) -> HeldPose {
    work_rifle_pose_carried(poses, moment, prone, false)
}

/// [`work_rifle_pose`] with the carry up, or with `carry_down` at low-ready: raised from the
/// low-ready pose of the posture, and from 0.75 of the charge or the check, back to low-ready over
/// [`WORK_LOWER_TICKS`].
pub(crate) fn work_rifle_pose_carried(
    poses: &WorkPoses,
    moment: &WorkMoment,
    prone: bool,
    carry_down: bool,
) -> HeldPose {
    let (tick, ticks) = work_progress(moment.work);
    let (rest, back_ticks) = if carry_down {
        (
            low_ready_for(if prone {
                Posture::Prone
            } else {
                Posture::Standing
            }),
            WORK_LOWER_TICKS,
        )
    } else {
        (HeldPose::SHOULDERED, WORK_RETURN_TICKS)
    };
    let raise = SHIPPED_CARRY.raise_ticks.max(1) as f32;
    let charge_goal = if prone {
        poses.prone_charge
    } else {
        poses.charge
    };
    let (charging, returns) = match moment.work {
        HandWork::Reload(ReloadView {
            stage: Stage::Charge,
            ..
        }) => (true, true),
        HandWork::Reload(_) => (false, false),
        HandWork::Check(_) => (false, true),
    };
    if moment.settled {
        return if charging { charge_goal } else { poses.work };
    }
    let before_the_return = |tick: u32| {
        let raised = rest.toward(
            poses.work,
            smoothstep((moment.before + tick) as f32 / raise),
        );
        if charging {
            raised.toward(charge_goal, smoothstep(tick as f32 / raise))
        } else {
            raised
        }
    };
    let starts_back = (3 * ticks).div_ceil(4);
    if returns && tick >= starts_back {
        let t = (tick - starts_back) as f32 / back_ticks as f32;
        before_the_return(starts_back).toward(rest, smoothstep(t))
    } else {
        before_the_return(tick)
    }
}

/// Where the work check is looking, for a fault's message.
struct WorkPlace {
    posture: Posture,
    stance: &'static str,
    work: &'static str,
    tick: u32,
    pitch: i32,
}

/// One place of [`work_pose_check`]: in `pose`, drawn at `drawn`, with `want` the place in the
/// rifle's frame the work puts the left hold point `left_hold` (of arm `left_arm`), checks reach,
/// clearance, the prone floor and, at a level view, the left wrist, in that order.
fn check_work_place(
    (held, work, parts): (&HeldModels, HandWork, WorkParts),
    (pose, drawn): (&FramePose, &Drawn),
    (want, left_hold, left_arm): (Vec3, usize, &moho_level::anim::Arm),
    (at, palette): (&WorkPlace, &mut Vec<Affine3A>),
) -> Result<(), WorkFault> {
    let body = &*held.body;
    let placed = rifle_transform(body, pose, &held.rifle)
        .unwrap_or_else(|error| panic!("the models were checked for their points: {error}"));
    let hand = placed
        .inverse()
        .transform_point3(pose.world(left_hold).translation.into());
    let distance = hand.distance(want);
    if parts.reach && distance > GRIP_TOLERANCE {
        return Err(WorkFault::HandShort {
            stance: at.stance,
            work: at.work,
            tick: at.tick,
            pitch: at.pitch,
            distance,
        });
    }
    let view = View::new(drawn.eye, view_forward(0.0, drawn.pitch), 0.0);
    if let Some((bone, distance)) = parts
        .clearance
        .then(|| skin_in_view(body, pose, &view, palette))
        .flatten()
    {
        return Err(WorkFault::SkinTooNear {
            stance: at.stance,
            work: at.work,
            tick: at.tick,
            pitch: at.pitch,
            bone,
            distance,
        });
    }
    if parts.floor && at.posture == Posture::Prone && at.pitch == 0 {
        let magazine = lowest_magazine(held, pose, work).map(|lowest| ("magazine", lowest));
        let hand = Some(("hand", pose.world(left_hold).translation.y));
        let under = [hand, magazine]
            .into_iter()
            .flatten()
            .find(|(_, height)| *height < drawn.feet.y);
        if let Some((part, height)) = under {
            return Err(WorkFault::UnderFloor {
                stance: at.stance,
                work: at.work,
                tick: at.tick,
                pitch: at.pitch,
                part,
                under: drawn.feet.y - height,
            });
        }
    }
    if parts.wrist
        && at.pitch == 0
        && let Some(degrees) = wrist_bend_degrees(body, pose, left_arm)
        && degrees > WRIST_BEND_LIMIT_DEGREES
    {
        return Err(WorkFault::WristBent {
            stance: at.stance,
            work: at.work,
            tick: at.tick,
            degrees,
        });
    }
    Ok(())
}

/// A low stance as the check poses it: its name for messages, its pose, the eye's height above the
/// floor in it and the lift of the rifle's hold.
struct CheckedStance {
    name: &'static str,
    posture: Posture,
    stance: &'static LowStance,
    eye: f32,
    lift: f32,
}

/// The leans the skin is checked at: none, then [`LOW_SKIN_LEANS`] to each side.
fn skin_leans(lean_tuning: &LeanTuning) -> Vec<Lean> {
    let toward = |side, share: f32| {
        Lean::default().step(
            Some(side),
            LeanReach::FULL,
            share * lean_tuning.blend_seconds,
            lean_tuning,
        )
    };
    let mut leans = vec![Lean::default()];
    for share in LOW_SKIN_LEANS.into_iter().filter(|share| *share > 0.0) {
        leans.push(toward(LeanSide::Left, share));
        leans.push(toward(LeanSide::Right, share));
    }
    leans
}

/// `ready`, the rifle at low-ready, `share` of the way from shouldered.
fn rifle_lowered(ready: &HeldPose, share: f32) -> HeldPose {
    HeldPose::SHOULDERED.toward(*ready, share)
}

/// [`low_stance_check`] of one stance, on both bodies.
fn check_stance(held: &HeldModels, checked: &CheckedStance) -> Result<(), LowStanceFault> {
    let CheckedStance {
        name: stance_name,
        posture,
        stance,
        eye,
        lift,
    } = *checked;
    let at = |degrees: i32, lean: Lean| Drawn {
        yaw: 0.0,
        pitch: (degrees as f32).to_radians(),
        eye: Vec3::Y * eye,
        feet: Vec3::ZERO,
        lean,
        hold: VerticalHold::Eye { lift },
    };
    // The game rests a prone body's elbows on the floor its ball finds; the crouched body's are
    // never near it.
    let floor = (posture == Posture::Prone).then_some(ELBOW_BALL_RADIUS);
    let ready = low_ready_for(posture);
    // The lean of the stance the body is settled in, as the game draws it.
    let lean_tuning = SHIPPED_LEAN.view_in(posture, posture, 1.0);
    let tuning = (&SHIPPED_HELD_BODY, &lean_tuning);
    let grip_l = held
        .rifle
        .node(LEFT_HAND.grip)
        .unwrap_or_else(|| panic!("the models were checked for {}", LEFT_HAND.grip))
        .rest;
    let mut palette = Vec::new();
    for (name, body, pinned) in [
        ("first-person body", &*held.body, true),
        ("full body", &*held.full_body, false),
    ] {
        let rifle_clip = idle_animator(body);
        let low = low_animator(body, stance);
        let sole_height = if stance.on_sole {
            super::low_sole_height(body, &low)
        } else {
            0.0
        };
        let low_body = LowBody {
            animator: &low,
            place: LowPlace::at(stance, 1.0),
        };
        let pose_at = |drawn: &Drawn, rifle: &HeldPose| {
            let heights = [floor; 2];
            if pinned {
                let ground = Ground {
                    heights,
                    root_y: None,
                };
                frame_pose_low_on(
                    body,
                    &rifle_clip,
                    &low_body,
                    drawn,
                    tuning,
                    None,
                    (rifle, &ground),
                )
            } else {
                let root = super::observer_root(drawn, sole_height);
                let ground = Ground {
                    heights,
                    root_y: Some(root.translation.y),
                };
                let nodes = drawn_nodes_low_on(
                    body,
                    &rifle_clip,
                    &low_body,
                    drawn,
                    tuning,
                    None,
                    (rifle, &ground),
                );
                FramePose::from_nodes(root, nodes)
            }
        };
        let level = pose_at(&at(0, Lean::default()), &HeldPose::SHOULDERED);
        if stance.on_sole {
            check_low_foot(stance_name, name, body, &level, &mut palette)?;
        }
        if !pinned {
            check_low_head(stance_name, body, &level, eye)?;
        }
        let seen = (stance_name, name);
        check_low_grip(seen, (body, &held.rifle, grip_l), &|pitch| {
            pose_at(&at(pitch, Lean::default()), &HeldPose::SHOULDERED)
        })?;
        check_low_wrists(seen, body, &|pitch| {
            pose_at(&at(pitch, Lean::default()), &HeldPose::SHOULDERED)
        })?;
        if !pinned {
            continue;
        }
        check_low_skin(
            (stance_name, &lean_tuning),
            body,
            &ready,
            (&at, &pose_at),
            &mut palette,
        )?;
    }
    Ok(())
}

/// Checks that the left hand of `body` is within [`GRIP_TOLERANCE`] of the rifle's `grip_l` (at
/// `grip_l` in the rifle's own frame) at every 5 degrees in [`LOW_GRIP_PITCHES`], `pose_at` giving
/// the body looking at a pitch in degrees. `seen` names the stance and the body for the fault.
fn check_low_grip(
    (stance, name): (&'static str, &'static str),
    (body, rifle, grip_l): (&Model, &Model, Affine3A),
    pose_at: &impl Fn(i32) -> FramePose,
) -> Result<(), LowStanceFault> {
    let hold_l = node_index(body, LEFT_HAND.hold)
        .unwrap_or_else(|| panic!("the models were checked for {}", LEFT_HAND.hold));
    for pitch in LOW_GRIP_PITCHES.step_by(5) {
        let pose = pose_at(pitch);
        let placed = rifle_transform(body, &pose, rifle)
            .unwrap_or_else(|error| panic!("the models were checked for their points: {error}"));
        let distance = Vec3::from(pose.world(hold_l).translation)
            .distance(Vec3::from((placed * grip_l).translation));
        if distance > GRIP_TOLERANCE {
            return Err(LowStanceFault::HandOffGrip {
                stance,
                body: name,
                pitch,
                distance,
            });
        }
    }
    Ok(())
}

/// The angle, in degrees, between the forearm (elbow to wrist) and the hand's direction (wrist to
/// hold point) of `arm` in `pose`; `None` for a hand the rule does not bend: one whose hold point
/// is not at a hand's own length, or hangs from a finger instead of the hand (see
/// [`super::wrist_bend::holds_from_the_hand`]).
fn wrist_bend_degrees(body: &Model, pose: &FramePose, arm: &moho_level::anim::Arm) -> Option<f32> {
    let (lower, hand, hold) = (arm.lower, arm.hand, arm.grip);
    let rest = |node: usize| Vec3::from(body.nodes()[node].rest.translation);
    let length = rest(hold).distance(rest(hand));
    if !super::wrist_bend::holds_from_the_hand(body, hand, hold)
        || !SHIPPED_WRIST_BEND.holds_at_hand_length(length)
    {
        return None;
    }
    let place = |node: usize| Vec3::from(pose.world(node).translation);
    Some(
        (place(hand) - place(lower))
            .angle_between(place(hold) - place(hand))
            .to_degrees(),
    )
}

/// Checks that no wrist of `body` whose hold point is at a hand's own length from it bends more
/// than [`WRIST_BEND_LIMIT_DEGREES`] at every 5 degrees in [`WRIST_BEND_PITCHES`], with no lean:
/// the angle between the forearm (elbow to wrist) and the hand's direction (wrist to hold point).
/// `pose_at` gives the body looking at a pitch in degrees. A hand whose hold point is not at
/// its own length, or hangs from a finger instead of the hand (see
/// [`super::wrist_bend::holds_from_the_hand`]), is not bent by the rule and not checked.
pub(super) fn check_low_wrists(
    (stance, name): (&'static str, &'static str),
    body: &Model,
    pose_at: &impl Fn(i32) -> FramePose,
) -> Result<(), LowStanceFault> {
    let arms = arms(body);
    let hands = [("left", &arms.left), ("right", &arms.right)];
    for pitch in WRIST_BEND_PITCHES.step_by(5) {
        let pose = pose_at(pitch);
        for (side, arm) in hands {
            let Some(degrees) = wrist_bend_degrees(body, &pose, arm) else {
                continue;
            };
            if degrees > WRIST_BEND_LIMIT_DEGREES {
                return Err(LowStanceFault::WristBent {
                    stance,
                    body: name,
                    pitch,
                    hand: side,
                    degrees,
                });
            }
        }
    }
    Ok(())
}

/// Checks that on `body` no skin the widest view can see is nearer the eye than
/// [`SKIN_CLEARANCE`] at any whole degree of pitch in [`LOW_SKIN_PITCHES`], at each of
/// [`skin_leans`] and each of [`LOW_SKIN_RIFLES`] of the way from shouldered to the low-ready
/// `ready`. `at` gives the view at a pitch in degrees and a lean, and `pose_at` the body in it.
fn check_low_skin(
    (stance, lean_tuning): (&'static str, &LeanTuning),
    body: &Model,
    ready: &HeldPose,
    (at, pose_at): (
        &impl Fn(i32, Lean) -> Drawn,
        &impl Fn(&Drawn, &HeldPose) -> FramePose,
    ),
    palette: &mut Vec<Affine3A>,
) -> Result<(), LowStanceFault> {
    for (lean, rifle) in skin_leans(lean_tuning)
        .into_iter()
        .flat_map(|lean| LOW_SKIN_RIFLES.into_iter().map(move |rifle| (lean, rifle)))
    {
        let held = rifle_lowered(ready, rifle);
        for pitch in LOW_SKIN_PITCHES {
            let drawn = at(pitch, lean);
            let pose = pose_at(&drawn, &held);
            let roll = drawn.lean.roll(lean_tuning);
            let view = View::new(drawn.eye, view_forward(0.0, drawn.pitch), roll);
            if let Some((bone, distance)) = skin_in_view(body, &pose, &view, palette) {
                return Err(LowStanceFault::TooClose {
                    stance,
                    pitch,
                    lean: lean.amount(),
                    rifle,
                    bone,
                    distance,
                });
            }
        }
    }
    Ok(())
}

/// Checks that the lowest skin of `body` in `pose` is within [`FOOT_TOLERANCE`] of a floor at 0.
fn check_low_foot(
    stance: &'static str,
    name: &'static str,
    body: &Model,
    pose: &FramePose,
    palette: &mut Vec<Affine3A>,
) -> Result<(), LowStanceFault> {
    let gap = lowest_skin(body, pose, palette);
    if gap.abs() > FOOT_TOLERANCE {
        return Err(LowStanceFault::FootOffFloor {
            stance,
            body: name,
            gap,
        });
    }
    Ok(())
}

/// Checks that the head bone of `body` in `pose` is within [`LOW_HEAD_TOLERANCE`] of the height
/// `eye`.
fn check_low_head(
    stance: &'static str,
    body: &Model,
    pose: &FramePose,
    eye: f32,
) -> Result<(), LowStanceFault> {
    let gap = pose.world(bone(body, Bone::Head)).translation.y - eye;
    if gap.abs() > LOW_HEAD_TOLERANCE {
        return Err(LowStanceFault::HeadOffEye { stance, gap });
    }
    Ok(())
}

/// The height of the lowest skin of `model` in `pose`, in the world. `palette` is scratch.
pub(super) fn lowest_skin(model: &Model, pose: &FramePose, palette: &mut Vec<Affine3A>) -> f32 {
    let (mut points, mut owners) = (Vec::new(), Vec::new());
    let mut lowest = f32::INFINITY;
    for mesh in model.meshes() {
        posed_vertices(model, pose, mesh, palette, &mut points, &mut owners);
        lowest = points.iter().map(|point| point.y).fold(lowest, f32::min);
    }
    lowest
}

/// The nearest skin of `model` in `pose` that [`WIDEST_VIEW`] from `view` sees nearer than
/// [`SKIN_CLEARANCE`], as the node it moves with and its depth (0 when it reaches behind the
/// eye). A triangle counts when a vertex is on screen under that depth, or when it crosses
/// the plane at that depth on screen. `palette` is scratch.
pub(super) fn skin_in_view(
    model: &Model,
    pose: &FramePose,
    view: &View,
    palette: &mut Vec<Affine3A>,
) -> Option<(String, f32)> {
    let mut points = Vec::new();
    let mut owners = Vec::new();
    let mut nearest: Option<(usize, f32)> = None;
    for mesh in model.meshes() {
        posed_vertices(model, pose, mesh, palette, &mut points, &mut owners);
        for &[a, b, c] in mesh.mesh.indices().as_chunks::<3>().0 {
            let corners = [a, b, c].map(|index| index as usize);
            let local = corners.map(|corner| view.local(points[corner]));
            let vertex_in_view = local.iter().any(|&(across, depth)| {
                depth > 0.0
                    && depth < SKIN_CLEARANCE
                    && across.abs().cmple(WIDEST_VIEW * depth).all()
            });
            let cap_in_view = cap_crossing(local).is_some_and(|(from, to)| {
                segment_meets_box(from, to, WIDEST_VIEW * SKIN_CLEARANCE)
            });
            if vertex_in_view || cap_in_view {
                let (corner, depth) = corners
                    .into_iter()
                    .zip(local.map(|(_, depth)| depth.max(0.0)))
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .expect("a triangle has three corners");
                if nearest.is_none_or(|(_, best)| depth < best) {
                    nearest = Some((owners[corner], depth));
                }
            }
        }
    }
    nearest.map(|(owner, depth)| (node_name(model, owner), depth))
}

/// Writes `mesh`'s vertices as `pose` draws them into `points`, and the node each moves with into
/// `owners`: a skinned vertex blends its joints and is owned by the heaviest; a rigid mesh moves
/// with its node.
pub(super) fn posed_vertices(
    model: &Model,
    pose: &FramePose,
    mesh: &ModelMesh,
    palette: &mut Vec<Affine3A>,
    points: &mut Vec<Vec3>,
    owners: &mut Vec<usize>,
) {
    points.clear();
    owners.clear();
    let positions = mesh
        .mesh
        .positions()
        .iter()
        .map(|&position| Vec3::from(position));
    if let Some(skin) = &mesh.skin {
        pose.write_palette(model, skin.skin, palette);
        let joints = &model.skins()[skin.skin].joints;
        for ((position, influences), weights) in positions.zip(&skin.joints).zip(&skin.weights) {
            let blended = influences
                .iter()
                .zip(weights)
                .map(|(&joint, &weight)| {
                    palette[usize::from(joint)].transform_point3(position) * weight
                })
                .sum::<Vec3>();
            points.push(pose.root.transform_point3(blended));
            let heaviest = (0..4)
                .max_by(|&a, &b| weights[a].total_cmp(&weights[b]))
                .expect("four influences");
            owners.push(joints[usize::from(influences[heaviest])]);
        }
    } else {
        let place = pose.world(mesh.node);
        points.extend(positions.map(|position| place.transform_point3(position)));
        owners.resize(points.len(), mesh.node);
    }
}

/// Where the triangle with corners `local` (across the view, depth) crosses the plane at
/// [`SKIN_CLEARANCE`]: the two points across the view on its edges, or `None` when it lies to one
/// side.
pub(super) fn cap_crossing(local: [(Vec2, f32); 3]) -> Option<(Vec2, Vec2)> {
    let mut found = [Vec2::ZERO; 2];
    let mut count = 0;
    for (a, b) in [(0, 1), (1, 2), (2, 0)] {
        let (from, to) = (local[a].1 - SKIN_CLEARANCE, local[b].1 - SKIN_CLEARANCE);
        if (from < 0.0) != (to < 0.0) && count < 2 {
            found[count] = local[a].0.lerp(local[b].0, from / (from - to));
            count += 1;
        }
    }
    (count == 2).then_some((found[0], found[1]))
}

/// Whether the segment `from`..`to` touches the box of half extents `half` round the origin:
/// the segment clipped to each slab of the box, Liang–Barsky.
pub(super) fn segment_meets_box(from: Vec2, to: Vec2, half: Vec2) -> bool {
    let along = to - from;
    let (mut enter, mut leave) = (0.0_f32, 1.0_f32);
    for axis in 0..2 {
        if along[axis] == 0.0 {
            if from[axis].abs() > half[axis] {
                return false;
            }
            continue;
        }
        let t0 = (-half[axis] - from[axis]) / along[axis];
        let t1 = (half[axis] - from[axis]) / along[axis];
        enter = enter.max(t0.min(t1));
        leave = leave.min(t0.max(t1));
    }
    enter <= leave
}
