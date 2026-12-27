//! The body the player sees: its aim chain, the pose a frame draws, the rifle and magazine placed
//! on it. The art checks live in `checks`.

#[cfg(test)]
mod aim_tests;
#[cfg(test)]
mod attach_tests;
#[cfg(test)]
mod bob_tests;
#[cfg(test)]
mod bore_tests;
#[cfg(test)]
mod carry_pose_tests;
mod checks;
mod fist;
#[cfg(test)]
mod fist_challenge_tests;
#[cfg(test)]
mod fist_order_tests;
#[cfg(test)]
mod fist_tests;
#[cfg(test)]
mod gait_tests;
#[cfg(test)]
mod grip_tests;
mod magazine_check;
#[cfg(test)]
mod reload_view_tests;
#[cfg(test)]
mod seat_check_tests;
#[cfg(test)]
mod test_fixtures;
mod view_anchor;
#[cfg(test)]
mod view_anchor_tests;

use std::num::NonZeroU32;
use std::sync::Arc;

use glam::{Affine3A, Quat, Vec2, Vec3};
use moho_level::Model;
use moho_level::anim::{AimLink, Animator, ClipPlayer, Playback, Pose, Region};
use moho_level::humanoid::Bone;
use searchlight_rules::Stage;
use searchlight_rules::prelude::*;
use thiserror::Error;

pub use checks::{
    BORE_TOLERANCE_DEGREES, BobFault, BobRun, BoreFault, GRIP_TOLERANCE, MUZZLE_SWAY,
    SEAT_TOLERANCE, SeatFault, bob_check, bore_check, seat_check,
};

pub use magazine_check::{CheckMarks, CheckView, check_magazine_place, check_marks};

#[cfg(test)]
pub(crate) use fist::lay_fists;
pub use fist::{FingerBones, Fist, FistError, finger_bones, finger_report};
pub(crate) use fist::{lay_fists_for, posed_nodes};

use crate::body::{
    ACTION_CLIPS, BODY, BodyError, MAGAZINE, PLAYER_BODY, RIFLE, is_under, reload_clip,
};

/// How near the eye, in metres of view depth, the body's skin may come where a view can see it:
/// 5 mm past the game's 0.05 m near plane, so the view never cuts the body open.
pub const SKIN_CLEARANCE: f32 = 0.055;

/// The widest view's half extents as tangents, `(right, up)`: a 90 degree vertical view at 21:9.
/// Skin outside it is off screen at every view setting.
const WIDEST_VIEW: Vec2 = Vec2::new(21.0 / 9.0, 1.0);

/// The spine bones the aim pitch is shared over, those a model has, bottom first.
const AIM_BONES: [&str; 3] = ["spine_01", "spine_02", "spine_03"];

/// The hand that holds the rifle: the body's point and the rifle's point that meet. One value, so
/// a change of hand is a change of data.
#[derive(Clone, Copy, Debug)]
struct Grip {
    /// The body's point, a child of the hand.
    hold: &'static str,
    /// The rifle's point that sits on it.
    grip: &'static str,
}

const RIFLE_HAND: Grip = Grip {
    hold: "hold_r",
    grip: "grip_r",
};

/// The left hand's point on the body and on the rifle: the support hand's grip on the handguard.
const LEFT_HAND: Grip = Grip {
    hold: "hold_l",
    grip: "grip_l",
};

/// The rifle's point the magazine sits on, and the magazine's point that sits there.
const MAGAZINE_SOCKET: &str = "magazine";
const MAGAZINE_ATTACH: &str = "attach";

/// The index of `model`'s first node called `name`.
fn node_index(model: &Model, name: &str) -> Option<usize> {
    model
        .nodes()
        .iter()
        .position(|node| node.name.as_deref() == Some(name))
}

/// The index of humanoid `bone`, which every body the game draws has: the first node with its
/// name, as [`moho_level::humanoid::Humanoid`] resolves it.
///
/// # Panics
/// When `model` has no such node; [`crate::body::check`] refuses such a body at launch.
fn bone(model: &Model, bone: Bone) -> usize {
    let name = bone.name();
    node_index(model, name)
        .unwrap_or_else(|| panic!("the player body was checked for the humanoid bone {name}"))
}

/// The three models the player holds the rifle with.
#[derive(Clone, Debug)]
pub struct HeldModels {
    /// The headless body, `body::PLAYER_BODY`.
    pub body: Arc<Model>,
    /// The full body with its head that enemies are drawn as, `body::BODY`.
    pub full_body: Arc<Model>,
    /// The rifle, `body::RIFLE`.
    pub rifle: Arc<Model>,
    /// The rifle's magazine, `body::MAGAZINE`.
    pub magazine: Arc<Model>,
}

impl HeldModels {
    /// Checks that each model has the points the rifle and magazine are placed and held by: the
    /// bodies' `hold_r` and `hold_l`, the rifle's `grip_r`, `grip_l` and `magazine`, the
    /// magazine's `attach`.
    ///
    /// # Errors
    /// [`BodyError::NoPoint`] naming the asset and the first point it lacks.
    pub fn check(&self) -> Result<(), BodyError> {
        let required = [
            (PLAYER_BODY, &self.body, RIFLE_HAND.hold),
            (BODY, &self.full_body, RIFLE_HAND.hold),
            (PLAYER_BODY, &self.body, LEFT_HAND.hold),
            (BODY, &self.full_body, LEFT_HAND.hold),
            (RIFLE, &self.rifle, RIFLE_HAND.grip),
            (RIFLE, &self.rifle, LEFT_HAND.grip),
            (RIFLE, &self.rifle, MAGAZINE_SOCKET),
            (MAGAZINE, &self.magazine, MAGAZINE_ATTACH),
        ];
        for (file, model, point) in required {
            if model.node(point).is_none() {
                return Err(BodyError::NoPoint { file, point });
            }
        }
        Ok(())
    }
}

/// A point a model must have and does not.
#[derive(Debug, Error, PartialEq, Eq)]
#[error("no point named {node}")]
pub struct MissingPoint {
    /// The node name looked for.
    pub node: &'static str,
}

/// The clip name of `clip`: the asset contract with the art.
#[must_use]
pub fn clip_name(clip: HeldClip) -> &'static str {
    match clip {
        HeldClip::Idle => "rifle_idle",
        HeldClip::Walk => "rifle_walk",
        HeldClip::JogSlow => "rifle_jog_slow",
        HeldClip::Jog => "rifle_jog",
        HeldClip::Run => "rifle_run",
    }
}

/// The clip an enemy's body plays once as it falls: the asset contract with the art.
pub const DEATH_CLIP: &str = "death";

/// `model` playing `rifle_idle` from its start, looping, its aim chain on the spine bones it has.
///
/// # Panics
/// When `model` lacks `rifle_idle`; [`crate::body::check`] refuses such a body at launch.
#[must_use]
pub fn idle_animator(model: &Model) -> Animator {
    let idle = clip_name(HeldClip::Idle);
    let base = ClipPlayer::new(model, idle, Playback::Loop)
        .unwrap_or_else(|error| panic!("the body was checked for {idle}: {error}"));
    let mut animator = Animator::new(base);
    animator.set_aim_chain(aim_chain(model));
    animator
}

/// The aim chain of `model`: those of `spine_01`, `spine_02` and `spine_03` it has, in that
/// order, sharing the pitch equally.
#[must_use]
pub fn aim_chain(model: &Model) -> Vec<AimLink> {
    let nodes: Vec<usize> = AIM_BONES
        .iter()
        .filter_map(|name| node_index(model, name))
        .collect();
    let pitch_share = 1.0 / nodes.len() as f32;
    nodes
        .into_iter()
        .map(|node| AimLink {
            node,
            pitch_share,
            yaw_share: 0.0,
            look_share: 0.0,
        })
        .collect()
}

/// Where the player's view is as a frame draws it.
#[derive(Clone, Copy, Debug)]
pub struct Drawn {
    /// The drawn yaw in radians; the body faces +Z at 0.
    pub yaw: f32,
    /// The drawn view pitch in radians, positive up, as the camera has it before any body limit.
    pub pitch: f32,
    /// The drawn eye: interpolated eye plus the lean shift plus the head bob.
    pub eye: Vec3,
    /// The floor point the capsule's bottom stands on.
    pub feet: Vec3,
    /// The drawn lean.
    pub lean: Lean,
    /// How the body's height is pinned: by the feet, or with the head under the eye.
    pub hold: VerticalHold,
}

/// The body as a frame draws it: node transforms in the body's own frame with the lean laid
/// over them, and the root that stands the body in the world.
#[derive(Clone, Debug)]
pub struct FramePose {
    root: Affine3A,
    nodes: Vec<Affine3A>,
}

impl FramePose {
    /// Where the body's origin stands in the world: the drawn yaw, the feet and the pin.
    pub fn root(&self) -> Affine3A {
        self.root
    }

    /// One transform per model node in the body's own frame, after the pitch and the lean.
    pub fn nodes(&self) -> &[Affine3A] {
        &self.nodes
    }

    /// Node `node` in the world.
    pub fn world(&self, node: usize) -> Affine3A {
        self.root * self.nodes[node]
    }

    /// `pose`'s nodes of a body that stands at `root` in the world, not pinned under a camera.
    pub(crate) fn standing(root: Affine3A, pose: &Pose) -> Self {
        Self::from_nodes(root, pose.nodes().to_vec())
    }

    /// `nodes` of a body that stands at `root` in the world, not pinned under a camera.
    pub(crate) fn from_nodes(root: Affine3A, nodes: Vec<Affine3A>) -> Self {
        Self { root, nodes }
    }

    /// Writes the joint palette of skin `skin` of `model`, in the body's own frame, into
    /// `palette`, so a caller drawing every frame reuses one buffer.
    ///
    /// # Panics
    /// When `skin` is not a skin of `model` or this pose is not of `model`.
    pub(crate) fn write_palette(&self, model: &Model, skin: usize, palette: &mut Vec<Affine3A>) {
        let skin = &model.skins()[skin];
        palette.clear();
        palette.extend(
            skin.joints
                .iter()
                .zip(&skin.inverse_binds)
                .map(|(&joint, &inverse_bind)| self.nodes[joint] * inverse_bind),
        );
    }
}

/// The pose a frame draws: a clone of the sim's `animator` at `drawn.pitch` through the body's
/// pitch limit, the upper body leaned like the hit volumes, and the whole body moved so its head
/// bone sits just behind `drawn.eye` ([`head_spot`]). The arms are solved to hold points carried
/// with the view: where the clip holds the rifle at a level view, kept in the view's frame at its
/// yaw, pitch and lean roll, so the rifle keeps its place in the view at every pitch.
/// `animator` is not changed.
///
/// # Panics
/// When `model` lacks `pelvis`, `spine_01`, `head`, `hold_l`, `hold_r` or the arm bones
/// (`upperarm`, `lowerarm` and `hand`, both sides); [`crate::body::check`] refuses such a body.
#[must_use]
pub fn frame_pose(
    model: &Model,
    animator: &Animator,
    drawn: &Drawn,
    held: &HeldBodyTuning,
    lean: &LeanTuning,
) -> FramePose {
    frame_pose_with(model, animator, drawn, held, lean, None)
}

/// [`frame_pose`] with the rifle and both hands moved by `pose` in the view's frame, about the right
/// hand's grip, so the rifle and the hands stay together.
///
/// # Panics
/// As [`frame_pose`].
#[must_use]
pub fn frame_pose_held(
    model: &Model,
    animator: &Animator,
    drawn: &Drawn,
    (held, lean): (&HeldBodyTuning, &LeanTuning),
    _pose: &crate::held_pose::HeldPose,
) -> FramePose {
    frame_pose(model, animator, drawn, held, lean)
}

/// [`frame_pose`] with `fist`, when there is one, laid over the hands' fingers.
///
/// # Panics
/// When `model` lacks `pelvis`, `spine_01` or `head`; [`crate::body::check`] refuses such a body.
#[must_use]
pub fn frame_pose_with(
    model: &Model,
    animator: &Animator,
    drawn: &Drawn,
    held: &HeldBodyTuning,
    lean: &LeanTuning,
    fist: Option<&Fist>,
) -> FramePose {
    let nodes = drawn_nodes_with(model, animator, drawn, held, lean, fist);
    let root = view_anchor::pinned_root(model, &nodes, drawn, held);
    FramePose { root, nodes }
}

/// The nodes of a clone of `animator` at `drawn.pitch` through the body's pitch limit, with
/// `drawn.lean` laid over the upper body: [`frame_pose`] before the pin. The arms are solved to
/// hold points carried with the view, as in [`frame_pose`]. `animator` is not changed.
///
/// # Panics
/// When `model` lacks `pelvis`, `spine_01`, `head`, `hold_l`, `hold_r` or the arm bones
/// (`upperarm`, `lowerarm` and `hand`, both sides).
#[cfg(test)]
pub(crate) fn drawn_nodes(
    model: &Model,
    animator: &Animator,
    drawn: &Drawn,
    held: &HeldBodyTuning,
    lean: &LeanTuning,
) -> Vec<Affine3A> {
    drawn_nodes_with(model, animator, drawn, held, lean, None)
}

/// [`drawn_nodes`] with `fist`, when there is one, laid over the hands' fingers after the lean.
/// The arms are solved to hold points carried with the view, as in [`frame_pose`].
///
/// # Panics
/// When `model` lacks `pelvis`, `spine_01`, `head`, `hold_l`, `hold_r` or the arm bones
/// (`upperarm`, `lowerarm` and `hand`, both sides).
pub(crate) fn drawn_nodes_with(
    model: &Model,
    animator: &Animator,
    drawn: &Drawn,
    held: &HeldBodyTuning,
    lean: &LeanTuning,
    fist: Option<&Fist>,
) -> Vec<Affine3A> {
    let mut nodes = view_anchor::anchored_nodes(model, animator, animator, drawn, held, lean);
    lay_fists_for(model, &mut nodes, fist, animator);
    nodes
}

/// The unit view direction at `yaw` and `pitch` (positive up); the body faces +Z at yaw 0.
pub(crate) fn view_forward(yaw: f32, pitch: f32) -> Vec3 {
    Quat::from_rotation_y(yaw) * Quat::from_rotation_x(-pitch) * Vec3::Z
}

/// Lays `lean` over `nodes`, the posed nodes of `model` whose head bone is node `head`:
/// everything from `spine_01` up takes the rigid roll and slide [`leaned_parts`] gives the upper
/// body's hit volumes, about the posed pelvis, so the head lands the lean's shift to the side.
/// The pelvis and legs stay. Returns the transform it laid over those nodes, the identity when
/// there is no lean.
fn lay_lean(
    model: &Model,
    nodes: &mut [Affine3A],
    head: usize,
    lean: Lean,
    tuning: &LeanTuning,
) -> Affine3A {
    if lean.amount() == 0.0 {
        return Affine3A::IDENTITY;
    }
    let pelvis = Vec3::from(nodes[bone(model, Bone::Pelvis)].translation);
    let head = Vec3::from(nodes[head].translation);
    let upper: PartOffset = BodyPart::ALL
        .into_iter()
        .zip(leaned_parts(lean, tuning, head.y - pelvis.y))
        .find_map(|(part, offset)| (part == BodyPart::Torso).then_some(offset))
        .expect("BodyPart::ALL lists the torso");
    let slide = Affine3A::from_rotation_translation(
        upper.rotation,
        pelvis + upper.translation - upper.rotation * pelvis,
    );
    let spine = bone(model, Bone::Spine);
    for (index, node) in nodes.iter_mut().enumerate() {
        if is_under(model, index, spine) {
            *node = slide * *node;
        }
    }
    slide
}

/// Where the rifle's model is placed so its `grip_r` sits on the body's `hold_r` in `pose`.
///
/// # Errors
/// [`MissingPoint`] naming the point the body or the rifle lacks.
pub fn rifle_transform(
    body: &Model,
    pose: &FramePose,
    rifle: &Model,
) -> Result<Affine3A, MissingPoint> {
    let hold = node_index(body, RIFLE_HAND.hold).ok_or(MissingPoint {
        node: RIFLE_HAND.hold,
    })?;
    let grip = rifle.node(RIFLE_HAND.grip).ok_or(MissingPoint {
        node: RIFLE_HAND.grip,
    })?;
    Ok(pose.world(hold) * grip.rest.inverse())
}

/// Where the magazine's model is placed so its `attach` sits on the rifle's `magazine` point,
/// the rifle's model standing at `rifle_root`.
///
/// # Errors
/// [`MissingPoint`] naming the point the rifle or the magazine lacks.
pub fn magazine_transform(
    rifle_root: Affine3A,
    rifle: &Model,
    magazine: &Model,
) -> Result<Affine3A, MissingPoint> {
    let socket = rifle.node(MAGAZINE_SOCKET).ok_or(MissingPoint {
        node: MAGAZINE_SOCKET,
    })?;
    let attach = magazine.node(MAGAZINE_ATTACH).ok_or(MissingPoint {
        node: MAGAZINE_ATTACH,
    })?;
    Ok(rifle_root * socket.rest * attach.rest.inverse())
}

/// The `grab` mark of `rifle_mag_out`: the fraction of the clip at which the off hand takes the
/// magazine from the well.
const REMOVE_GRAB: f32 = 0.30;

/// The fraction of reload `clip` at which the off hand takes the magazine from the well: the
/// clip's `grab` mark, part of the asset contract with the art. `None` for a clip with no mark.
#[must_use]
pub fn grab_mark(clip: &str) -> Option<f32> {
    (clip == reload_clip(Stage::Remove)).then_some(REMOVE_GRAB)
}

fn remove_grab() -> f32 {
    grab_mark(reload_clip(Stage::Remove)).expect("the remove clip has a grab mark")
}

/// The reload as a frame draws it: the stage running and how far into it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReloadView {
    /// The stage running.
    pub stage: Stage,
    /// The ticks the stage has run.
    pub elapsed: u32,
    /// The ticks the stage takes.
    pub ticks: u32,
}

/// Where the magazine sits in the off hand: the hand's inverse times the well, in the pose of
/// `rifle_mag_out` at its `grab` mark.
#[derive(Clone, Copy, Debug)]
pub struct GrabOffset(Affine3A);

impl GrabOffset {
    /// The offset the body's `rifle_mag_out` has at its `grab` mark: the off hand's inverse
    /// times the magazine's place in the well. The hand and the rifle share the clip's pose, so
    /// the base clip under the upper body does not change it.
    ///
    /// # Errors
    /// [`MissingPoint`] naming the point a model lacks.
    ///
    /// # Panics
    /// When the body lacks `rifle_mag_out`; [`crate::body::check`] refuses such a body.
    pub fn load(held: &HeldModels) -> Result<Self, MissingPoint> {
        Self::at_mark(held, reload_clip(Stage::Remove), remove_grab())
    }

    /// The off hand's inverse times the magazine's place in the well, in `clip` at `fraction`.
    fn at_mark(held: &HeldModels, clip: &str, fraction: f32) -> Result<Self, MissingPoint> {
        let (hand, well) = hand_and_well(held, clip, fraction)?;
        Ok(Self(hand.inverse() * well))
    }
}

/// The off hand and the magazine's place in the well, both in the world, in `clip` at `fraction`
/// of it with the body standing at the origin.
///
/// # Errors
/// [`MissingPoint`] naming the point a model lacks.
///
/// # Panics
/// When the body lacks `clip` or the off hand; [`crate::body::check`] refuses such a body.
fn hand_and_well(
    held: &HeldModels,
    clip: &str,
    fraction: f32,
) -> Result<(Affine3A, Affine3A), MissingPoint> {
    let index = held
        .body
        .clip(clip)
        .unwrap_or_else(|| panic!("the body was checked for {clip}"));
    let time = held.body.clips()[index].duration() * fraction;
    let pose = FramePose::standing(Affine3A::IDENTITY, &held.body.pose(index, time));
    let hand = off_hand(&held.body, &pose);
    let rifle_root = rifle_transform(&held.body, &pose, &held.rifle)?;
    let well = magazine_transform(rifle_root, &held.rifle, &held.magazine)?;
    Ok((hand, well))
}

/// The off hand's node in `pose`, in the world.
///
/// # Panics
/// When `body` has no off hand; [`crate::body::check`] refuses such a body at launch.
fn off_hand(body: &Model, pose: &FramePose) -> Affine3A {
    pose.world(bone(body, Bone::HandL))
}

/// Where the magazine is drawn in `pose`, with the rifle at `rifle_root`, or `None` when none is.
///
/// It sits in the well while the rifle holds one and no stage moves it. From the grab mark of
/// the remove stage to the stage's end it is in the off hand, at `grab` from the hand, and so
/// is the new one through the seat stage. With an empty well and no seat running there is none.
///
/// # Errors
/// [`MissingPoint`] naming the point a model lacks.
pub fn magazine_place(
    held: &HeldModels,
    grab: &GrabOffset,
    pose: &FramePose,
    reload: Option<ReloadView>,
    rifle_holds_magazine: bool,
    rifle_root: Affine3A,
) -> Result<Option<Affine3A>, MissingPoint> {
    let hand_has_it = match reload {
        Some(ReloadView {
            stage: Stage::Remove,
            elapsed,
            ticks,
        }) => {
            if elapsed >= ticks {
                return Ok(None);
            }
            elapsed as f32 >= remove_grab() * ticks as f32
        }
        Some(ReloadView {
            stage: Stage::Seat, ..
        }) => true,
        _ => false,
    };
    place_magazine(
        held,
        grab,
        pose,
        hand_has_it,
        (rifle_holds_magazine, rifle_root),
    )
}

/// Where the magazine is drawn: in the off hand at `grab` from the hand when `hand_has_it`, else
/// in the well when the rifle holds one, else nowhere.
fn place_magazine(
    held: &HeldModels,
    grab: &GrabOffset,
    pose: &FramePose,
    hand_has_it: bool,
    (rifle_holds_magazine, rifle_root): (bool, Affine3A),
) -> Result<Option<Affine3A>, MissingPoint> {
    if hand_has_it {
        return Ok(Some(off_hand(&held.body, pose) * grab.0));
    }
    if rifle_holds_magazine {
        return Ok(Some(magazine_transform(
            rifle_root,
            &held.rifle,
            &held.magazine,
        )?));
    }
    Ok(None)
}

/// Switches `animator`'s base to the clip [`held_clip`] picks for a player moving `speed` m/s
/// along the ground, looping from its start, unless it already plays it, and sets the rate that
/// matches the clip's stride to the speed. The clip it plays now is the rule's previous clip. The
/// sim and the bob check each call it at their own point in the tick, after the animator has
/// advanced.
///
/// # Panics
/// When `model` lacks the clip; [`crate::body::check`] refuses such a body.
pub(crate) fn play_for_speed(
    model: &Model,
    animator: &mut Animator,
    speed: f32,
    gaits: &Gaits,
    tuning: &HeldBodyTuning,
) {
    let playing = animator.base().clip();
    let previous = [
        HeldClip::Walk,
        HeldClip::JogSlow,
        HeldClip::Jog,
        HeldClip::Run,
    ]
    .into_iter()
    .find(|&clip| model.clip(clip_name(clip)) == Some(playing))
    .unwrap_or(HeldClip::Idle);
    let play = held_clip(speed, previous, gaits, tuning);
    let name = clip_name(play.clip);
    if model.clip(name) != Some(playing) {
        animator
            .base_mut()
            .play(model, name, Playback::Loop)
            .unwrap_or_else(|error| panic!("the body was checked for its clips: {error}"));
    }
    animator.base_mut().set_speed(play.rate);
}

/// Plays `clip` over the upper body of `animator`, from the spine down, once across `ticks`
/// ticks; the legs go on with the base clip.
///
/// # Panics
/// When `model` lacks the clip or the spine; [`crate::body::check`] refuses such a body.
pub(crate) fn play_upper_body_action(
    model: &Model,
    animator: &mut Animator,
    clip: &str,
    ticks: std::num::NonZeroU32,
) {
    play_upper_body(model, animator, clip, Playback::Ticks(ticks));
}

/// Plays `clip` over the upper body of `animator`, from the spine down, as `playback` says.
fn play_upper_body(model: &Model, animator: &mut Animator, clip: &str, playback: Playback) {
    let spine = bone(model, Bone::Spine);
    animator
        .play_action(model, clip, playback, Region::From(spine))
        .unwrap_or_else(|error| panic!("the body was checked for its clips: {error}"));
}

/// The clip the carry plays over the upper body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpperClip {
    /// `rifle_lower`, the rifle going down.
    Lower,
    /// `rifle_lowready`, the rifle held down.
    LowReady,
    /// `rifle_raise`, the rifle coming up.
    Raise,
}

/// The carry clip the upper body plays: a `timed` clip (a reload or a check) keeps the upper body
/// and gives none; else the `sprint` pose, else the `carry` pose, else none.
#[must_use]
pub fn upper_clip(
    timed: bool,
    sprint: Option<UpperClip>,
    carry: Option<UpperClip>,
) -> Option<UpperClip> {
    if timed { None } else { sprint.or(carry) }
}

impl UpperClip {
    /// The clip name: the asset contract with the art.
    const fn name(self) -> &'static str {
        match self {
            Self::Lower => ACTION_CLIPS[0],
            Self::LowReady => ACTION_CLIPS[1],
            Self::Raise => ACTION_CLIPS[2],
        }
    }

    /// How the clip plays: the low-ready hold loops; the lower and the raise run across the
    /// tuning's ticks.
    fn playback(self, tuning: &CarryTuning) -> Playback {
        let ticks = match self {
            Self::Lower => tuning.lower_ticks,
            Self::Raise => tuning.raise_ticks,
            Self::LowReady => 0,
        };
        NonZeroU32::new(ticks).map_or(Playback::Loop, Playback::Ticks)
    }

    /// The clip a rifle drawn as `pose` plays: none when shouldered or sprint-lowered.
    fn of_carry(pose: CarryPose) -> Option<Self> {
        match pose {
            CarryPose::Lowering => Some(Self::Lower),
            CarryPose::LowReady => Some(Self::LowReady),
            CarryPose::Raising => Some(Self::Raise),
            CarryPose::Shouldered | CarryPose::SprintLow => None,
        }
    }
}

/// Plays the carry clip for a rifle drawn as `pose` over the upper body of `animator`: `rifle_lower`
/// and `rifle_raise` once across the tuning's ticks, `rifle_lowready` looped, each started when the
/// pose enters it and left running after. A timed action (a reload or a check) keeps the upper
/// body, and the pose resumes after it. A body without the clips keeps the rifle shouldered.
pub(crate) fn play_carry_pose(
    model: &Model,
    animator: &mut Animator,
    pose: CarryPose,
    tuning: &CarryTuning,
) {
    let playing = animator.action();
    let carry_playing = playing.is_some_and(|action| {
        model.clips()[action.clip()]
            .name()
            .is_some_and(|name| ACTION_CLIPS.contains(&name))
    });
    let timed = playing.is_some() && !carry_playing;
    let Some(wanted) = upper_clip(timed, None, UpperClip::of_carry(pose)) else {
        if carry_playing && playing.is_some_and(|action| !action.is_finished(model)) {
            animator.cancel_action();
        }
        return;
    };
    let name = wanted.name();
    let Some(clip) = model.clip(name) else {
        return;
    };
    if playing.is_some_and(|action| action.clip() == clip) {
        return;
    }
    play_upper_body(model, animator, name, wanted.playback(tuning));
}

/// Poses `animator` for a character in `state`: the clip its ground speed calls for
/// ([`play_for_speed`]) and the body pitched with its view within the held body's limits.
///
/// # Panics
/// When `model` lacks the clip; [`crate::body::check`] refuses such a body.
pub(crate) fn pose_from_state(
    model: &Model,
    animator: &mut Animator,
    state: &moho_physics::CharacterState,
    gaits: &Gaits,
    tuning: &HeldBodyTuning,
) {
    let speed = Vec2::new(state.velocity.x, state.velocity.z).length();
    play_for_speed(model, animator, speed, gaits, tuning);
    animator.set_aim_pitch(body_pitch(state.pitch, tuning));
}
