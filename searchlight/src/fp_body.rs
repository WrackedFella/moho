//! The body the player sees: its aim chain, the pose a frame draws, the rifle and magazine placed
//! on it, and the head bob check.

use std::sync::Arc;

use glam::{Affine3A, Quat, Vec2, Vec3};
use moho_level::anim::{AimLink, Animator, ClipPlayer, Playback, Pose, Region};
use moho_level::humanoid::Bone;
use moho_level::{Model, ModelMesh};
use searchlight_rules::Stage;
use searchlight_rules::prelude::*;
use thiserror::Error;

use crate::TICK_HZ;
use crate::body::{
    BODY, BodyError, MAGAZINE, PLAYER_BODY, RIFLE, is_under, node_name, reload_clip,
};
use crate::head_bob::{Bob, HeadBobLevel};
use crate::lean::lean_offset;
use crate::tuning::{SHIPPED_BODY, SHIPPED_HELD_BODY, SHIPPED_JOG_SPEED, SHIPPED_LEAN};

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
/// bone sits just behind `drawn.eye` ([`head_spot`]). `animator` is not changed.
///
/// # Panics
/// When `model` lacks `pelvis`, `spine_01` or `head`; [`crate::body::check`] refuses such a body.
#[must_use]
pub fn frame_pose(
    model: &Model,
    animator: &Animator,
    drawn: &Drawn,
    held: &HeldBodyTuning,
    lean: &LeanTuning,
) -> FramePose {
    let nodes = drawn_nodes(model, animator, drawn, held, lean);
    let standing =
        Affine3A::from_rotation_translation(Quat::from_rotation_y(drawn.yaw), drawn.feet);
    let head = standing.transform_point3(nodes[bone(model, Bone::Head)].translation.into());
    let spot = head_spot(drawn.eye, view_forward(drawn.yaw, drawn.pitch), held);
    let root = Affine3A::from_translation(pin_offset(head, spot, drawn.hold)) * standing;
    FramePose { root, nodes }
}

/// The nodes of a clone of `animator` at `drawn.pitch` through the body's pitch limit, with
/// `drawn.lean` laid over the upper body: [`frame_pose`] before the pin. `animator` is not
/// changed.
///
/// # Panics
/// When `model` lacks `pelvis`, `spine_01` or `head`.
pub(crate) fn drawn_nodes(
    model: &Model,
    animator: &Animator,
    drawn: &Drawn,
    held: &HeldBodyTuning,
    lean: &LeanTuning,
) -> Vec<Affine3A> {
    let mut pitched = animator.clone();
    pitched.set_aim_pitch(body_pitch(drawn.pitch, held));
    let mut nodes = pitched.pose(model).nodes().to_vec();
    let head = bone(model, Bone::Head);
    lay_lean(model, &mut nodes, head, drawn.lean, lean);
    nodes
}

/// The unit view direction at `yaw` and `pitch` (positive up); the body faces +Z at yaw 0.
pub(crate) fn view_forward(yaw: f32, pitch: f32) -> Vec3 {
    Quat::from_rotation_y(yaw) * Quat::from_rotation_x(-pitch) * Vec3::Z
}

/// Lays `lean` over `nodes`, the posed nodes of `model` whose head bone is node `head`:
/// everything from `spine_01` up takes the rigid roll and slide [`leaned_parts`] gives the upper
/// body's hit volumes, about the posed pelvis, so the head lands the lean's shift to the side.
/// The pelvis and legs stay.
fn lay_lean(model: &Model, nodes: &mut [Affine3A], head: usize, lean: Lean, tuning: &LeanTuning) {
    if lean.amount() == 0.0 {
        return;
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
const REMOVE_GRAB: f32 = 0.5;

/// The fraction of reload `clip` at which the off hand takes the magazine from the well: the
/// clip's `grab` mark, part of the asset contract with the art. `None` for a clip with no mark.
#[must_use]
pub fn grab_mark(clip: &str) -> Option<f32> {
    (clip == reload_clip(Stage::Remove)).then_some(REMOVE_GRAB)
}

/// The `draw` mark of `rifle_check`: the fraction of the clip at which the off hand takes the
/// magazine from the well.
const CHECK_DRAW: f32 = 0.3;

/// The `reseat` mark of `rifle_check`: the fraction of the clip at which the magazine is back in
/// the well.
const CHECK_RESEAT: f32 = 0.7;

/// The marks of the `rifle_check` clip, as fractions of it: the off hand draws the magazine from
/// the well at `draw` and puts it back at `reseat`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CheckMarks {
    /// The fraction at which the magazine leaves the well for the off hand.
    pub draw: f32,
    /// The fraction at which the magazine is back in the well.
    pub reseat: f32,
}

/// The marks of the check clip, part of the asset contract with the art.
#[must_use]
pub fn check_marks() -> CheckMarks {
    CheckMarks {
        draw: CHECK_DRAW,
        reseat: CHECK_RESEAT,
    }
}

/// The magazine check as a frame draws it: how far into the clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckView {
    /// The ticks the check has run.
    pub elapsed: u32,
    /// The ticks the check takes.
    pub ticks: u32,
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
        Self::at_mark(held, reload_clip(Stage::Remove), REMOVE_GRAB)
    }

    /// The off hand's inverse times the magazine's place in the well, in `clip` at `fraction`.
    fn at_mark(held: &HeldModels, clip: &str, fraction: f32) -> Result<Self, MissingPoint> {
        let index = held
            .body
            .clip(clip)
            .unwrap_or_else(|| panic!("the body was checked for {clip}"));
        let time = held.body.clips()[index].duration() * fraction;
        let pose = FramePose::standing(Affine3A::IDENTITY, &held.body.pose(index, time));
        let hand = off_hand(&held.body, &pose);
        let rifle_root = rifle_transform(&held.body, &pose, &held.rifle)?;
        let well = magazine_transform(rifle_root, &held.rifle, &held.magazine)?;
        Ok(Self(hand.inverse() * well))
    }

    /// The offset the body's `rifle_check` has at its `draw` mark, as [`Self::load`] takes the
    /// remove clip's at its `grab` mark.
    ///
    /// # Errors
    /// [`MissingPoint`] naming the point a model lacks.
    ///
    /// # Panics
    /// When the body lacks `rifle_check`; [`crate::body::check`] refuses such a body.
    pub fn load_check(held: &HeldModels) -> Result<Self, MissingPoint> {
        Self::at_mark(held, crate::body::CHECK_CLIP, CHECK_DRAW)
    }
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

/// Where the magazine is drawn in `pose` during a check, or `None` when none is: in the well
/// until the clip's `draw` mark, in the off hand at `grab` from the hand until its `reseat`
/// mark, in the well after, and in the well when no check runs and the rifle holds one.
///
/// # Errors
/// [`MissingPoint`] naming the point a model lacks.
pub fn check_magazine_place(
    held: &HeldModels,
    grab: &GrabOffset,
    pose: &FramePose,
    check: Option<CheckView>,
    rifle_holds_magazine: bool,
    rifle_root: Affine3A,
) -> Result<Option<Affine3A>, MissingPoint> {
    let hand_has_it = check.is_some_and(|view| {
        let elapsed = view.elapsed as f32;
        let ticks = view.ticks as f32;
        elapsed >= CHECK_DRAW * ticks && elapsed < CHECK_RESEAT * ticks
    });
    place_magazine(
        held,
        grab,
        pose,
        hand_has_it,
        (rifle_holds_magazine, rifle_root),
    )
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
            elapsed as f32 >= REMOVE_GRAB * ticks as f32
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
struct Stretch {
    ticks: u32,
    walking: bool,
    lean: Option<LeanSide>,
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
struct ListedClip {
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
const BORE_CLIPS: [ListedClip; 5] = [
    needed("rifle_idle"),
    needed("rifle_walk"),
    if_present("rifle_jog_slow"),
    if_present("rifle_jog"),
    if_present("rifle_run"),
];

/// The shouldered clips checked for the grip only: the crouch holds the rifle shouldered, but its
/// muzzle is not what the sim fires from. Low-ready, raise and lower are not listed: they leave the
/// shouldered pose on purpose.
const CROUCH_CLIPS: [ListedClip; 2] = [
    if_present("rifle_crouch_idle"),
    if_present("rifle_crouch_walk"),
];

/// The limits the clips are checked against.
#[derive(Clone, Copy, Debug)]
struct Limits {
    /// How far the bore may point off the view, in degrees.
    degrees: f32,
    /// How far the muzzle may move within one clip, in metres.
    sway: f32,
    /// How far `hold_l` may be from `grip_l`, in metres.
    grip: f32,
}

#[cfg(test)]
impl Limits {
    const SHIPPED: Self = Self {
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

/// How far the left hand's `hold_l` may be from the rifle's `grip_l`, in metres, at any moment of
/// a shouldered rifle clip.
pub const GRIP_TOLERANCE: f32 = 0.02;

/// [`bore_check`]'s checks over the clips as arguments, with the shipped limits: the clips of
/// `required` the body must have, and those of `optional` it is checked for only when it has them.
#[cfg(test)]
fn check_clips(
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
fn check_bore(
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
fn check_listed(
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
        let player = ClipPlayer::new(body, clip, Playback::Loop)
            .unwrap_or_else(|error| panic!("the body was checked for its clips: {error}"));
        let mut animator = Animator::new(player);
        animator.set_aim_chain(aim_chain(body));
        let ticks = (body.clips()[index].duration() / dt).ceil().max(1.0) as u32;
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
            let distance = Vec3::from(pose.world(hold_l).translation)
                .distance(Vec3::from((placed * grip_l).translation));
            if distance > max_grip {
                return Err(BoreFault::HandOffGrip {
                    clip,
                    time,
                    distance,
                });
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
fn widest_pair(spots: &[Vec3]) -> Option<(usize, usize, f32)> {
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
fn bob_stretches(run: &BobRun) -> impl Iterator<Item = (f32, Stretch)> {
    [0.0, run.held.up_limit, -run.held.down_limit]
        .into_iter()
        .flat_map(|pitch| BOB_RUN.into_iter().map(move |stretch| (pitch, stretch)))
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
    let spine = bone(model, Bone::Spine);
    animator
        .play_action(model, clip, Playback::Ticks(ticks), Region::From(spine))
        .unwrap_or_else(|error| panic!("the body was checked for its clips: {error}"));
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
struct View {
    eye: Vec3,
    forward: Vec3,
    right: Vec3,
    up: Vec3,
}

impl View {
    /// The camera at `eye` looking along the unit `forward`, rolled `roll` radians about it as
    /// [`crate::lean::rolled_view_matrix`] rolls the drawn view.
    fn new(eye: Vec3, forward: Vec3, roll: f32) -> Self {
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
    fn local(&self, point: Vec3) -> (Vec2, f32) {
        let offset = point - self.eye;
        (
            Vec2::new(offset.dot(self.right), offset.dot(self.up)),
            offset.dot(self.forward),
        )
    }
}

/// The nearest skin of `model` in `pose` that [`WIDEST_VIEW`] from `view` sees nearer than
/// [`SKIN_CLEARANCE`], as the node it moves with and its depth (0 when it reaches behind the
/// eye). A triangle counts when a vertex is on screen under that depth, or when it crosses
/// the plane at that depth on screen. `palette` is scratch.
fn skin_in_view(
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
fn posed_vertices(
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
fn cap_crossing(local: [(Vec2, f32); 3]) -> Option<(Vec2, Vec2)> {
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
fn segment_meets_box(from: Vec2, to: Vec2, half: Vec2) -> bool {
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

#[cfg(test)]
mod tests {
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};

    use glam::{Quat, Vec3};
    use moho_level::anim::{ClipPlayer, Playback};
    use moho_level::load_model;

    use super::*;
    use crate::assets_root;
    use crate::body::{MAGAZINE, PLAYER_BODY, RIFLE};
    use crate::test_support::edit_glb_json;

    const LIMIT: f32 = FRAC_PI_4;
    const EYE_AHEAD: f32 = 0.10;

    fn held() -> HeldBodyTuning {
        HeldBodyTuning {
            walk_from: 0.3,
            band_margin: 0.15,
            stretch: 1.6,
            up_limit: LIMIT,
            down_limit: LIMIT,
            eye_ahead: EYE_AHEAD,
            crouch_lift: 0.0,
            prone_lift: 0.02,
        }
    }

    fn lean_tuning() -> LeanTuning {
        LeanTuning {
            shift: 0.35,
            roll: 12.0_f32.to_radians(),
            prone_shift: 0.2,
            prone_roll: 6.0_f32.to_radians(),
            blend_seconds: 0.25,
            speed_factor: 0.5,
        }
    }

    fn load(name: &str) -> Model {
        load_model(&assets_root().join(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
    }

    fn node(model: &Model, name: &str) -> usize {
        model
            .nodes()
            .iter()
            .position(|node| node.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("the model has no node {name}"))
    }

    fn animator(model: &Model) -> Animator {
        let base = ClipPlayer::new(model, "rifle_idle", Playback::Loop).expect("the body idles");
        let mut animator = Animator::new(base);
        animator.set_aim_chain(aim_chain(model));
        animator
    }

    fn lean_toward(side: LeanSide, seconds: f32) -> Lean {
        Lean::default().step(Some(side), LeanReach::FULL, seconds, &lean_tuning())
    }

    fn drawn(pitch: f32, lean: Lean) -> Drawn {
        Drawn {
            yaw: 0.0,
            pitch,
            eye: Vec3::new(0.0, 1.63, 0.0),
            feet: Vec3::ZERO,
            lean,
            hold: VerticalHold::Floor,
        }
    }

    fn posed(model: &Model, animator: &Animator, drawn: &Drawn) -> FramePose {
        frame_pose(model, animator, drawn, &held(), &lean_tuning())
    }

    fn moved(a: Affine3A, b: Affine3A) -> bool {
        !a.abs_diff_eq(b, 1e-3)
    }

    /// The placeholder body with the spine bones in `extra` chained under `spine_01`, each under
    /// the one before.
    fn body_with_spines(extra: &[&str]) -> Model {
        let bytes = std::fs::read(assets_root().join(PLAYER_BODY)).expect("the placeholder body");
        let edited = edit_glb_json(&bytes, |json| {
            let nodes = json["nodes"].as_array_mut().expect("nodes");
            let mut parent = nodes
                .iter()
                .position(|node| node["name"] == "spine_01")
                .expect("the body has spine_01");
            for name in extra {
                let child = nodes.len();
                nodes.push(serde_json::json!({ "name": name, "translation": [0.0, 0.1, 0.0] }));
                let parent_node = nodes[parent].as_object_mut().expect("node object");
                parent_node
                    .entry("children")
                    .or_insert_with(|| serde_json::json!([]))
                    .as_array_mut()
                    .expect("children")
                    .push(serde_json::json!(child));
                parent = child;
            }
        });
        let dir = tempfile::tempdir().expect("temp folder");
        let path = dir.path().join("body.glb");
        std::fs::write(&path, edited).expect("temp body");
        load_model(&path).expect("the edited body loads")
    }

    fn chain_names(model: &Model) -> Vec<(String, f32)> {
        aim_chain(model)
            .iter()
            .map(|link| {
                let name = model.nodes()[link.node].name.clone().expect("a named bone");
                (name, link.pitch_share)
            })
            .collect()
    }

    #[test]
    fn clip_names_are_the_art_contract() {
        assert_eq!(clip_name(HeldClip::Idle), "rifle_idle");
        assert_eq!(clip_name(HeldClip::Walk), "rifle_walk");
        assert_eq!(clip_name(HeldClip::JogSlow), "rifle_jog_slow");
        assert_eq!(clip_name(HeldClip::Jog), "rifle_jog");
        assert_eq!(clip_name(HeldClip::Run), "rifle_run");
    }

    /// How far the planted foot may move over the floor during one stance, in metres.
    const SLIDE_TOLERANCE: f32 = 0.08;

    /// A foot is planted while it is this near the lowest the lower foot reaches, in metres.
    const CONTACT_HEIGHT: f32 = 0.03;

    /// What `play_for_speed` did for a body that moved forward at a steady speed.
    struct Walked {
        /// The clip the base played at the end.
        clip: String,
        /// The rate it played at at the end.
        rate: f32,
        /// How far the planted foot moved over the floor in each whole stance, in metres.
        slides: Vec<f32>,
        /// How far either foot moved in the body's own frame over the run, along its length.
        foot_travel: f32,
    }

    /// Plays `model` as the sim does, at `speed` m/s forward for six seconds, and measures every
    /// whole stance of the lower foot (the first and last, cut by the run's ends, are left out): the
    /// foot's travel in the body's frame plus how far the body moved over the same time.
    fn walk_at(model: &Model, speed: f32) -> Walked {
        let gaits = crate::body::gaits(model).expect("the body's strides are measured");
        let feet = [node(model, "foot_l"), node(model, "foot_r")];
        let dt = 1.0 / TICK_HZ as f32;
        let mut animator = animator(model);
        let mut lower = Vec::new();
        let mut travel = [(f32::MAX, f32::MIN); 2];
        for tick in 0..360 {
            animator.advance(model, dt);
            play_for_speed(model, &mut animator, speed, &gaits, &held());
            if tick < 60 {
                continue;
            }
            let pose = animator.pose(model);
            let spots = feet.map(|foot| pose.nodes()[foot].translation);
            for (range, spot) in travel.iter_mut().zip(spots) {
                *range = (range.0.min(spot.z), range.1.max(spot.z));
            }
            let foot = usize::from(spots[1].y < spots[0].y);
            lower.push((foot, spots[foot].y, spots[foot].z, tick as f32 * dt));
        }
        let floor = lower.iter().map(|step| step.1).fold(f32::MAX, f32::min);
        let mut stances: Vec<Vec<(usize, f32, f32, f32)>> = Vec::new();
        let mut previous = None;
        for &step in &lower {
            let planted = step.1 <= floor + CONTACT_HEIGHT;
            if planted && previous == Some(step.0) {
                stances.last_mut().expect("a stance began").push(step);
            } else if planted {
                stances.push(vec![step]);
            }
            previous = planted.then_some(step.0);
        }
        let whole = stances.len().saturating_sub(2);
        let slides = stances
            .iter()
            .skip(1)
            .take(whole)
            .filter(|stance| stance.len() >= 3)
            .map(|stance| {
                let (first, last) = (stance[0], stance[stance.len() - 1]);
                ((last.2 - first.2) + speed * (last.3 - first.3)).abs()
            })
            .collect();
        let clip = model.clips()[animator.base().clip()]
            .name()
            .expect("the clip is named")
            .to_owned();
        Walked {
            clip,
            rate: animator.base().speed(),
            slides,
            foot_travel: travel
                .iter()
                .map(|range| range.1 - range.0)
                .fold(0.0, f32::max),
        }
    }

    fn assert_planted_foot_holds(walked: &Walked, speed: f32) {
        assert!(
            walked.slides.len() >= 2,
            "{speed} m/s: the {} clip planted a foot for {} whole stances, no sliding check",
            walked.clip,
            walked.slides.len()
        );
        for slide in &walked.slides {
            assert!(
                *slide < SLIDE_TOLERANCE,
                "{speed} m/s, {} at rate {}: the planted foot slid {slide} m (limit {SLIDE_TOLERANCE}), stances {:?}",
                walked.clip,
                walked.rate,
                walked.slides
            );
        }
    }

    #[test]
    fn the_mannequins_planted_foot_slides_under_tolerance_at_each_example_speed() {
        let model = load(PLAYER_BODY);
        let rows = [
            (1.9, "rifle_walk"),
            (3.0, "rifle_jog_slow"),
            (crate::tuning::SHIPPED_JOG_SPEED, "rifle_jog"),
            (crate::tuning::SHIPPED_SPRINT_SPEED, "rifle_run"),
        ];

        for (speed, clip) in rows {
            let walked = walk_at(&model, speed);

            assert_eq!(walked.clip, clip, "{speed} m/s");
            assert_planted_foot_holds(&walked, speed);
        }
    }

    #[test]
    fn planted_foot_slide_stays_under_tolerance_from_a_stop_to_a_sprint() {
        let model = load(PLAYER_BODY);
        let still = walk_at(&model, 0.0);
        assert_eq!(still.clip, "rifle_idle");
        assert!(still.foot_travel < 0.01, "{}", still.foot_travel);

        // Below 1.2 m/s the walk clip would play slower than its stretch allows: the ramp from a
        // stop, which the check leaves out.
        for step in 0..=27 {
            let speed = 1.25 + 0.25 * step as f32;

            let walked = walk_at(&model, speed);

            assert_planted_foot_holds(&walked, speed);
        }
    }

    #[test]
    fn each_gait_clip_plays_at_the_rate_that_matches_its_stride_to_the_speed() {
        let model = load(PLAYER_BODY);
        let gaits = crate::body::gaits(&model).expect("the body's strides are measured");
        let rows = [
            (1.9, HeldClip::Walk),
            (3.0, HeldClip::JogSlow),
            (6.0, HeldClip::Jog),
            (8.0, HeldClip::Run),
        ];

        for (speed, clip) in rows {
            let mut animator = animator(&model);
            animator.advance(&model, 1.0 / TICK_HZ as f32);

            play_for_speed(&model, &mut animator, speed, &gaits, &held());

            let stride = gaits.stride(clip).expect("the clip is measured");
            assert_eq!(
                model.clips()[animator.base().clip()].name(),
                Some(clip_name(clip)),
                "{speed} m/s"
            );
            assert!(
                (animator.base().speed() - speed / stride).abs() < 1e-3,
                "{speed} m/s plays {} at {}, not {}",
                clip_name(clip),
                animator.base().speed(),
                speed / stride
            );
        }
    }

    #[test]
    fn stopping_after_a_sprint_plays_rifle_idle_at_rate_exactly_one() {
        let model = load(PLAYER_BODY);
        let gaits = crate::body::gaits(&model).expect("the body's strides are measured");
        let mut animator = animator(&model);
        animator.advance(&model, 1.0 / TICK_HZ as f32);
        play_for_speed(&model, &mut animator, 9.0, &gaits, &held());
        assert_eq!(
            animator.base().clip(),
            model.clip("rifle_run").expect("run")
        );
        assert!(animator.base().speed() != 1.0, "the sprint rate is not 1");

        animator.advance(&model, 1.0 / TICK_HZ as f32);
        play_for_speed(&model, &mut animator, 0.0, &gaits, &held());

        assert_eq!(
            animator.base().clip(),
            model.clip("rifle_idle").expect("idle")
        );
        assert_eq!(animator.base().speed(), 1.0);
    }

    #[test]
    fn a_speed_wavering_over_the_jog_edge_keeps_the_clip_the_animator_plays() {
        let model = load(PLAYER_BODY);
        let gaits = crate::body::gaits(&model).expect("the body's strides are measured");
        let stride = |clip| gaits.stride(clip).expect("the clip is measured");
        let edge = (stride(HeldClip::JogSlow) * stride(HeldClip::Jog)).sqrt();
        let mut animator = animator(&model);
        let name_of = |animator: &Animator| {
            model.clips()[animator.base().clip()]
                .name()
                .map(str::to_owned)
        };
        play_for_speed(&model, &mut animator, edge - 0.5, &gaits, &held());
        assert_eq!(name_of(&animator).as_deref(), Some("rifle_jog_slow"));

        animator.advance(&model, 0.1);
        play_for_speed(&model, &mut animator, edge + 0.17, &gaits, &held());
        assert_eq!(name_of(&animator).as_deref(), Some("rifle_jog"));
        animator.advance(&model, 0.1);
        let at = animator.base().time();

        play_for_speed(&model, &mut animator, edge - 0.05, &gaits, &held());

        assert_eq!(name_of(&animator).as_deref(), Some("rifle_jog"));
        assert_eq!(animator.base().time(), at, "the clip is not restarted");
        let wanted = (edge - 0.05) / stride(HeldClip::Jog);
        assert!(
            (animator.base().speed() - wanted).abs() < 1e-3,
            "plays at {}, not {wanted}",
            animator.base().speed()
        );
    }

    #[test]
    fn a_speed_change_inside_a_band_keeps_the_clip_playing_and_changes_only_its_rate() {
        let model = load(PLAYER_BODY);
        let gaits = crate::body::gaits(&model).expect("the body's strides are measured");
        let mut animator = animator(&model);
        play_for_speed(&model, &mut animator, 6.0, &gaits, &held());
        animator.advance(&model, 0.3);
        let at = animator.base().time();

        play_for_speed(&model, &mut animator, 6.3, &gaits, &held());

        assert_eq!(animator.base().time(), at, "the same clip is not restarted");
        let stride = gaits.stride(HeldClip::Jog).expect("the jog is measured");
        assert!(
            (animator.base().speed() - 6.3 / stride).abs() < 1e-3,
            "{}",
            animator.base().speed()
        );
    }

    #[test]
    fn aim_chain_uses_each_spine_bone_the_model_has_equally() {
        let one = load(PLAYER_BODY);
        let three = body_with_spines(&["spine_02", "spine_03"]);
        let skipping = body_with_spines(&["spine_03"]);

        let on_one = chain_names(&one);
        let on_three = chain_names(&three);
        let on_two = chain_names(&skipping);

        assert_eq!(on_one, [("spine_01".to_owned(), 1.0)]);
        let names: Vec<&str> = on_three.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["spine_01", "spine_02", "spine_03"]);
        for (name, share) in &on_three {
            assert!((share - 1.0 / 3.0).abs() < 1e-6, "{name}: {share}");
        }
        let names: Vec<&str> = on_two.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["spine_01", "spine_03"]);
        for (name, share) in &on_two {
            assert!((share - 0.5).abs() < 1e-6, "{name}: {share}");
        }
    }

    const LEG_BONES: [&str; 7] = [
        "pelvis", "thigh_l", "calf_l", "foot_l", "thigh_r", "calf_r", "foot_r",
    ];

    #[test]
    fn pitch_turns_spine_and_arms_and_leaves_leg_bones_unchanged() {
        let model = load(PLAYER_BODY);
        let animator = animator(&model);
        let level = posed(&model, &animator, &drawn(0.0, Lean::default()));

        let up = posed(&model, &animator, &drawn(0.5, Lean::default()));
        let down = posed(&model, &animator, &drawn(-0.5, Lean::default()));

        for (look, pose) in [("up", &up), ("down", &down)] {
            for bone in LEG_BONES {
                let at = node(&model, bone);
                assert!(
                    pose.nodes()[at].abs_diff_eq(level.nodes()[at], 1e-6),
                    "looking {look} moved {bone}"
                );
            }
            for bone in [
                "spine_01",
                "upperarm_l",
                "hand_l",
                "upperarm_r",
                "lowerarm_r",
                "hand_r",
                "head",
            ] {
                let at = node(&model, bone);
                assert!(
                    moved(pose.nodes()[at], level.nodes()[at]),
                    "looking {look} left {bone} where it was"
                );
            }
        }
        let hand = node(&model, "hand_r");
        let height = |pose: &FramePose| pose.nodes()[hand].translation.y;
        assert!(height(&up) > height(&level) + 0.02, "the rifle hand rises");
        assert!(
            height(&down) < height(&level) - 0.02,
            "the rifle hand drops"
        );
    }

    #[test]
    fn frame_pose_uses_drawn_pitch_and_leaves_sim_animator() {
        let model = load(PLAYER_BODY);
        let mut animator = animator(&model);
        animator.set_aim_pitch(0.1);
        let reference = |pitch: f32| {
            let mut clone = animator.clone();
            clone.set_aim_pitch(pitch);
            clone.pose(&model)
        };

        let inside = posed(&model, &animator, &drawn(0.4, Lean::default()));
        let over = posed(&model, &animator, &drawn(1.2, Lean::default()));
        let under = posed(&model, &animator, &drawn(-1.2, Lean::default()));

        for (what, pose, expected) in [
            ("inside the limit", &inside, reference(0.4)),
            ("above the up limit", &over, reference(LIMIT)),
            ("below the down limit", &under, reference(-LIMIT)),
        ] {
            assert_eq!(pose.nodes().len(), expected.nodes().len(), "{what}");
            for (i, (got, want)) in pose.nodes().iter().zip(expected.nodes()).enumerate() {
                assert!(got.abs_diff_eq(*want, 1e-5), "{what}: node {i}");
            }
        }
    }

    #[test]
    fn leaned_upper_body_head_lands_at_lean_shift_legs_stay() {
        let model = load(PLAYER_BODY);
        let animator = animator(&model);
        let upright = posed(&model, &animator, &drawn(0.0, Lean::default()));
        let head = node(&model, "head");
        let roll = 12.0_f32.to_radians();
        let cases = [
            ("right", lean_toward(LeanSide::Right, 10.0), 1.0),
            ("left", lean_toward(LeanSide::Left, 10.0), -1.0),
            ("half right", lean_toward(LeanSide::Right, 0.125), 0.5),
        ];

        for (name, lean, fraction) in cases {
            let leaned = posed(&model, &animator, &drawn(0.0, lean));

            let was = upright.nodes()[head];
            let now = leaned.nodes()[head];
            assert!(
                (now.translation.x - was.translation.x + 0.35 * fraction).abs() < 2e-3,
                "{name}: the head is at x {}, was {}",
                now.translation.x,
                was.translation.x
            );
            assert!(
                (now.translation.z - was.translation.z).abs() < 1e-4,
                "{name}: the slide is sideways only"
            );
            let turned = Quat::from_mat3a(&now.matrix3);
            let expected = Quat::from_rotation_z(roll * fraction) * Quat::from_mat3a(&was.matrix3);
            assert!(turned.angle_between(expected) < 1e-3, "{name}: the roll");
            // The head starts 0.65 m above the pelvis (1.60 m over 0.95 m), the hip pivot, and
            // the roll tips it that far along a circle: it drops 0.65 * (1 - cos roll).
            let drop = 0.65 * (1.0 - (roll * fraction).abs().cos());
            assert!(
                (now.translation.y - (was.translation.y - drop)).abs() < 1e-3,
                "{name}: the head is at y {}, should drop {drop} from {}",
                now.translation.y,
                was.translation.y
            );
            let rigid = ["spine_01", "neck_01", "head", "hand_r", "hand_l"];
            for (i, a) in rigid.iter().enumerate() {
                for b in &rigid[i + 1..] {
                    let (a, b) = (node(&model, a), node(&model, b));
                    let apart = |pose: &FramePose| {
                        pose.nodes()[a]
                            .translation
                            .distance(pose.nodes()[b].translation)
                    };
                    assert!(
                        (apart(&leaned) - apart(&upright)).abs() < 1e-4,
                        "{name}: the upper body is not rigid between nodes {a} and {b}"
                    );
                }
            }
            for bone in LEG_BONES {
                let at = node(&model, bone);
                assert!(
                    leaned.nodes()[at].abs_diff_eq(upright.nodes()[at], 1e-6),
                    "{name}: {bone} moved"
                );
            }
            for bone in ["spine_01", "hand_r"] {
                let at = node(&model, bone);
                assert!(
                    moved(leaned.nodes()[at], upright.nodes()[at]),
                    "{name}: {bone} stayed upright"
                );
            }
        }
    }

    /// A drawn view that turns, stands off the origin, pitches and leans.
    fn busy() -> Drawn {
        Drawn {
            yaw: 0.7,
            pitch: 0.3,
            eye: Vec3::new(1.0, 1.63, 2.0),
            feet: Vec3::new(1.0, 0.0, 2.0),
            lean: lean_toward(LeanSide::Right, 10.0),
            hold: VerticalHold::Floor,
        }
    }

    #[test]
    fn frame_pose_is_unchanged_by_the_drawn_nodes_split() {
        let model = load(PLAYER_BODY);
        let mut animator = animator(&model);
        animator.set_aim_pitch(0.1);
        for drawn in [busy(), drawn(-1.2, Lean::default())] {
            let mut pitched = animator.clone();
            pitched.set_aim_pitch(body_pitch(drawn.pitch, &held()));
            let unleaned = pitched.pose(&model);

            let nodes = drawn_nodes(&model, &animator, &drawn, &held(), &lean_tuning());
            let pose = posed(&model, &animator, &drawn);

            assert_eq!(nodes.len(), model.nodes().len(), "one transform per node");
            assert_eq!(pose.nodes().len(), nodes.len());
            for (i, (got, want)) in pose.nodes().iter().zip(&nodes).enumerate() {
                assert!(got.abs_diff_eq(*want, 1e-6), "node {i} of {drawn:?}");
            }
            let pelvis = node(&model, "pelvis");
            let spine = node(&model, "spine_01");
            let head = node(&model, "head");
            assert!(
                nodes[pelvis].abs_diff_eq(unleaned.nodes()[pelvis], 1e-6),
                "the pelvis keeps the pitched pose"
            );
            assert_eq!(
                nodes[spine].abs_diff_eq(unleaned.nodes()[spine], 1e-4),
                drawn.lean.amount() == 0.0,
                "the lean moves the upper body and only then"
            );
            let standing =
                Affine3A::from_rotation_translation(Quat::from_rotation_y(drawn.yaw), drawn.feet);
            let at = standing.transform_point3(nodes[head].translation.into());
            let spot = head_spot(drawn.eye, view_forward(drawn.yaw, drawn.pitch), &held());
            let root =
                Affine3A::from_translation(pin_offset(at, spot, VerticalHold::Floor)) * standing;
            assert!(pose.root().abs_diff_eq(root, 1e-5), "the pin of {drawn:?}");
        }
    }

    #[test]
    fn the_body_stands_on_the_feet_turned_by_the_yaw_with_its_head_just_behind_the_eye() {
        let model = load(PLAYER_BODY);
        let animator = animator(&model);
        let floor = 0.3;
        let drawn = Drawn {
            feet: Vec3::new(1.0, floor, 2.0),
            eye: Vec3::new(1.4, floor + 1.63, 2.5),
            ..busy()
        };

        let pose = posed(&model, &animator, &drawn);

        let head = pose.world(node(&model, "head")).translation;
        // At yaw 0.7 and pitch 0.3 the view's level part is cos 0.3 * (sin 0.7, 0, cos 0.7); the
        // head sits EYE_AHEAD back along it.
        let spot =
            drawn.eye - Vec3::new(0.7_f32.sin(), 0.0, 0.7_f32.cos()) * 0.3_f32.cos() * EYE_AHEAD;
        assert!((head.x - spot.x).abs() < 1e-3, "{head:?} vs {spot:?}");
        assert!((head.z - spot.z).abs() < 1e-3, "{head:?} vs {spot:?}");
        let rest_y = |name: &str| model.node(name).expect("a bone").rest.translation.y;
        for bone in ["foot_l", "foot_r"] {
            let at = pose.world(node(&model, bone)).translation;
            assert!(
                (at.y - (floor + rest_y(bone))).abs() < 1e-3,
                "{bone} is at {at:?}, the floor is at {floor}"
            );
        }
        let pelvis = pose.world(node(&model, "pelvis")).translation;
        assert!(
            (pelvis.y - (floor + rest_y("pelvis"))).abs() < 1e-3,
            "{pelvis:?}"
        );
        let forward = pose.root().matrix3 * Vec3::Z;
        assert!(
            forward.distance(Vec3::new(0.7_f32.sin(), 0.0, 0.7_f32.cos())) < 1e-4,
            "{forward:?}"
        );
    }

    fn rifle() -> Model {
        load(RIFLE)
    }

    fn magazine() -> Model {
        load(MAGAZINE)
    }

    #[test]
    fn rifle_grip_r_sits_on_hold_r() {
        let body = load(PLAYER_BODY);
        let rifle = rifle();
        let animator = animator(&body);

        let pose = posed(&body, &animator, &busy());
        let other = posed(&body, &animator, &drawn(-0.4, Lean::default()));
        let placed = rifle_transform(&body, &pose, &rifle).expect("the rifle has grip_r");

        let grip = placed * rifle.node("grip_r").expect("grip_r").rest;
        let hold = pose.world(node(&body, "hold_r"));
        assert!(grip.abs_diff_eq(hold, 1e-4), "{grip:?} vs {hold:?}");
        let hand = pose.world(node(&body, "hand_r"));
        assert!(
            hold.translation.distance(hand.translation) < 0.2,
            "hold_r is at the hand"
        );
        let elsewhere = rifle_transform(&body, &other, &rifle).expect("the rifle has grip_r");
        assert!(moved(placed, elsewhere), "the rifle follows the hand");
    }

    #[test]
    fn a_rifle_without_a_grip_point_is_refused_naming_it() {
        let body = load(PLAYER_BODY);
        let not_a_rifle = magazine();
        let animator = animator(&body);
        let pose = posed(&body, &animator, &busy());

        let refused = rifle_transform(&body, &pose, &not_a_rifle);

        assert_eq!(refused, Err(MissingPoint { node: "grip_r" }));
    }

    #[test]
    fn the_shipped_muzzle_offset_sits_on_the_drawn_rifles_muzzle_at_the_start_of_each_base_clip() {
        let body = load(PLAYER_BODY);
        let rifle = rifle();
        let eye = Vec3::new(0.0, SHIPPED_BODY.standing.eye_height, 0.0);
        let level = Drawn {
            yaw: 0.0,
            pitch: 0.0,
            eye,
            feet: Vec3::ZERO,
            lean: Lean::default(),
            hold: VerticalHold::Floor,
        };
        let roots = moho_core::content::ContentRoots::base(&crate::content_root())
            .expect("the shipped content");
        let config = crate::tuning::shipped(&roots, crate::kit::START_KIT_ID)
            .expect("the shipped tuning loads");
        let shipped_muzzle = config.muzzle.place(eye, -Vec3::X, Vec3::Y, Vec3::Z);

        for clip in [HeldClip::Idle, HeldClip::Walk] {
            let player = ClipPlayer::new(&body, clip_name(clip), Playback::Loop).expect("the clip");
            let mut animator = Animator::new(player);
            animator.set_aim_chain(aim_chain(&body));
            let pose = frame_pose(&body, &animator, &level, &SHIPPED_HELD_BODY, &SHIPPED_LEAN);
            let placed = rifle_transform(&body, &pose, &rifle).expect("the rifle has grip_r");
            let drawn_muzzle = Vec3::from(
                (placed * rifle.node("muzzle").expect("the rifle has a muzzle").rest).translation,
            );

            assert!(
                drawn_muzzle.distance(shipped_muzzle) < 0.01,
                "{}: the drawn muzzle is at {drawn_muzzle:?}, the shipped offset puts it at {shipped_muzzle:?}",
                clip_name(clip)
            );
        }
    }

    /// The shipped prone eye's height above the floor.
    fn prone_eye_height() -> f32 {
        SHIPPED_BODY
            .prone
            .expect("the shipped body goes prone")
            .eye_height
    }

    /// The shipped crouched eye's height above the floor.
    fn crouched_eye_height() -> f32 {
        SHIPPED_BODY
            .crouched
            .expect("the shipped body crouches")
            .eye_height
    }

    /// A level view from `eye`, the feet on the floor straight under it at height `feet_y`.
    fn level_from(eye: Vec3, feet_y: f32, hold: VerticalHold) -> Drawn {
        Drawn {
            eye,
            feet: Vec3::new(eye.x, feet_y, eye.z),
            hold,
            ..drawn(0.0, Lean::default())
        }
    }

    /// Where `hold_r` and `hold_l` stand relative to `drawn.eye`.
    fn hands_from_the_eye(model: &Model, pose: &FramePose, drawn: &Drawn) -> [Vec3; 2] {
        ["hold_r", "hold_l"]
            .map(|name| Vec3::from(pose.world(node(model, name)).translation) - drawn.eye)
    }

    /// The lowest point of the held rifle and its magazine in `pose`.
    fn lowest_of_rifle_and_magazine(body: &Model, pose: &FramePose) -> f32 {
        let rifle = rifle();
        let magazine = magazine();
        let rifle_root = rifle_transform(body, pose, &rifle).expect("the rifle has grip_r");
        let magazine_root =
            magazine_transform(rifle_root, &rifle, &magazine).expect("both points exist");
        [(&rifle, rifle_root), (&magazine, magazine_root)]
            .into_iter()
            .flat_map(|(model, root)| {
                model.placements(root).flat_map(move |(index, placed)| {
                    model.meshes()[index]
                        .mesh
                        .positions()
                        .iter()
                        .map(move |&at| placed.transform_point3(Vec3::from(at)).y)
                })
            })
            .fold(f32::INFINITY, f32::min)
    }

    #[test]
    fn the_rifle_sits_the_same_under_the_eye_in_every_stance() {
        let body = load(PLAYER_BODY);
        let animator = animator(&body);
        let tuning = HeldBodyTuning {
            crouch_lift: 0.05,
            prone_lift: 0.08,
            ..held()
        };
        let standing_head_y = posed(&body, &animator, &drawn(0.0, Lean::default()))
            .world(node(&body, "head"))
            .translation
            .y;
        let standing_eye = Vec3::new(3.0, standing_head_y, -2.0);
        let standing = level_from(standing_eye, 0.0, VerticalHold::Floor);
        let reference = hands_from_the_eye(
            &body,
            &frame_pose(&body, &animator, &standing, &tuning, &lean_tuning()),
            &standing,
        );
        let rows = [
            ("crouched", crouched_eye_height(), tuning.crouch_lift),
            ("prone", prone_eye_height(), tuning.prone_lift),
        ];

        for (name, eye_height, lift) in rows {
            let drawn = level_from(
                Vec3::new(3.0, eye_height, -2.0),
                0.0,
                VerticalHold::Eye { lift },
            );

            let pose = frame_pose(&body, &animator, &drawn, &tuning, &lean_tuning());

            let hands = hands_from_the_eye(&body, &pose, &drawn);
            for ((hand, standing), point) in hands.into_iter().zip(reference).zip(["r", "l"]) {
                let expected = standing + Vec3::Y * lift;
                assert!(
                    hand.distance(expected) < 1e-3,
                    "{name} hold_{point} is {hand:?} from the eye, expected {expected:?}"
                );
            }
        }
    }

    #[test]
    fn the_prone_rifle_and_magazine_clear_the_floor() {
        let body = load(PLAYER_BODY);
        let animator = animator(&body);
        let floor = 0.0;
        let eye = Vec3::new(0.0, floor + prone_eye_height(), 0.0);

        for feet_y in [floor - 1.5, floor - 0.9, floor, floor + 0.9] {
            let drawn = level_from(
                eye,
                feet_y,
                VerticalHold::Eye {
                    lift: SHIPPED_HELD_BODY.prone_lift,
                },
            );

            let pose = frame_pose(&body, &animator, &drawn, &SHIPPED_HELD_BODY, &SHIPPED_LEAN);

            let lowest = lowest_of_rifle_and_magazine(&body, &pose);
            assert!(
                lowest >= floor,
                "feet at {feet_y}: the rifle reaches {lowest}, below the floor at {floor}"
            );
            assert!(
                lowest < floor + 0.1,
                "feet at {feet_y}: the lowest point {lowest} is not held near the floor"
            );
        }
    }

    #[test]
    fn feet_do_not_move_the_rifle_when_not_standing() {
        let body = load(PLAYER_BODY);
        let rifle = rifle();
        let animator = animator(&body);
        let eye = Vec3::new(1.0, crouched_eye_height(), 2.0);
        let placed = |hold: VerticalHold, feet_y: f32| {
            let drawn = level_from(eye, feet_y, hold);
            let pose = frame_pose(&body, &animator, &drawn, &held(), &lean_tuning());
            rifle_transform(&body, &pose, &rifle).expect("the rifle has grip_r")
        };
        let eye_hold = VerticalHold::Eye { lift: 0.02 };

        let on_the_floor = placed(eye_hold, 0.0);
        let below = placed(eye_hold, -0.9);
        let above = placed(eye_hold, 0.9);

        assert!(on_the_floor.abs_diff_eq(below, 1e-4), "feet 0.9 m lower");
        assert!(on_the_floor.abs_diff_eq(above, 1e-4), "feet 0.9 m higher");
        let floored = placed(VerticalHold::Floor, 0.0);
        assert!(
            moved(floored, placed(VerticalHold::Floor, 0.9)),
            "Floor reads the feet, so this test can tell them apart"
        );
    }

    /// The posed head bone's world position under the Eye pin of `drawn`.
    fn pinned_head(model: &Model, drawn: &Drawn) -> Vec3 {
        let pose = frame_pose(model, &animator(model), drawn, &held(), &lean_tuning());
        Vec3::from(pose.world(node(model, "head")).translation)
    }

    #[test]
    fn a_lean_moves_the_pinned_head_sideways_and_never_off_the_eye_height() {
        let body = load(PLAYER_BODY);
        let lift = 0.05;

        for side in [LeanSide::Right, LeanSide::Left] {
            let drawn = Drawn {
                lean: lean_toward(side, 10.0),
                hold: VerticalHold::Eye { lift },
                ..busy()
            };

            let head = pinned_head(&body, &drawn);

            assert!(
                drawn.lean.amount().abs() > 0.99,
                "{side:?} reaches the full lean"
            );
            assert!(
                (head.y - (drawn.eye.y + lift)).abs() < 1e-4,
                "{side:?}: the head is at {head:?}, the eye at {:?}",
                drawn.eye
            );
        }
    }

    #[test]
    fn a_pitch_past_the_body_limit_keeps_the_pinned_head_on_the_eye() {
        let body = load(PLAYER_BODY);

        for pitch in [1.5, -1.5] {
            let drawn = Drawn {
                pitch,
                lean: Lean::default(),
                hold: VerticalHold::Eye { lift: 0.0 },
                ..busy()
            };

            let head = pinned_head(&body, &drawn);

            let spot = head_spot(drawn.eye, view_forward(drawn.yaw, pitch), &held());
            assert!(
                (head.y - drawn.eye.y).abs() < 1e-4,
                "pitch {pitch}: {head:?}"
            );
            assert!(
                (head.x - spot.x).abs() < 1e-4,
                "pitch {pitch}: {head:?} vs {spot:?}"
            );
            assert!(
                (head.z - spot.z).abs() < 1e-4,
                "pitch {pitch}: {head:?} vs {spot:?}"
            );
        }
    }

    #[test]
    fn a_turned_view_over_offset_feet_pins_the_head_under_the_eye_spot() {
        let body = load(PLAYER_BODY);
        let lift = 0.02;
        let drawn = Drawn {
            yaw: 2.0,
            pitch: 0.0,
            eye: Vec3::new(4.0, 0.5, 6.0),
            feet: Vec3::new(5.0, -3.0, 7.0),
            lean: Lean::default(),
            hold: VerticalHold::Eye { lift },
        };

        let head = pinned_head(&body, &drawn);

        let spot = head_spot(drawn.eye, view_forward(2.0, 0.0), &held());
        assert!((head.y - (drawn.eye.y + lift)).abs() < 1e-4, "{head:?}");
        assert!((head.x - spot.x).abs() < 1e-4, "{head:?} vs {spot:?}");
        assert!((head.z - spot.z).abs() < 1e-4, "{head:?} vs {spot:?}");
    }

    #[test]
    fn magazine_attach_sits_on_the_rifle_magazine_point() {
        let rifle = rifle();
        let magazine = magazine();
        let root = Affine3A::from_rotation_translation(
            Quat::from_rotation_y(0.7) * Quat::from_rotation_x(0.2),
            Vec3::new(1.0, 1.2, 2.0),
        );

        let placed = magazine_transform(root, &rifle, &magazine).expect("both points exist");

        let attach = placed * magazine.node("attach").expect("attach").rest;
        let socket = root * rifle.node("magazine").expect("magazine point").rest;
        assert!(attach.abs_diff_eq(socket, 1e-4), "{attach:?} vs {socket:?}");
    }

    #[test]
    fn a_magazine_without_an_attach_point_is_refused_naming_it() {
        let rifle = rifle();

        let refused = magazine_transform(Affine3A::IDENTITY, &rifle, &rifle);

        assert_eq!(refused, Err(MissingPoint { node: "attach" }));
    }

    fn held_models() -> HeldModels {
        HeldModels {
            body: Arc::new(load(PLAYER_BODY)),
            full_body: Arc::new(load(crate::body::BODY)),
            rifle: Arc::new(load(RIFLE)),
            magazine: Arc::new(load(MAGAZINE)),
        }
    }

    const REMOVE_CLIP: &str = "rifle_mag_out";
    const SEAT_CLIP: &str = "rifle_mag_in";
    const CHARGE_CLIP: &str = "rifle_charge";
    /// Ticks the test stages take: fine enough that a tick is under a tenth of a percent of a clip.
    const STAGE_TICKS: u32 = 1000;
    /// How far, in metres, a placement may differ and still be the same place.
    const SAME_PLACE: f32 = 5e-3;

    /// The body in `clip` at `fraction` of it, standing somewhere and turned, so a placement that
    /// ignores the root is caught.
    fn clip_pose(held: &HeldModels, clip: &str, fraction: f32) -> FramePose {
        let index = held
            .body
            .clip(clip)
            .unwrap_or_else(|| panic!("the body has the clip {clip}"));
        let time = held.body.clips()[index].duration() * fraction;
        let root = Affine3A::from_rotation_translation(
            Quat::from_rotation_y(0.6),
            Vec3::new(2.0, 0.1, -1.0),
        );
        FramePose::standing(root, &held.body.pose(index, time))
    }

    fn rifle_root(held: &HeldModels, pose: &FramePose) -> Affine3A {
        rifle_transform(&held.body, pose, &held.rifle).expect("the rifle has grip_r")
    }

    fn off_hand(held: &HeldModels, pose: &FramePose) -> Affine3A {
        pose.world(node(&held.body, "hand_l"))
    }

    /// Where the rifle's well holds the magazine in `pose`.
    fn well(held: &HeldModels, pose: &FramePose) -> Affine3A {
        magazine_transform(rifle_root(held, pose), &held.rifle, &held.magazine)
            .expect("both points exist")
    }

    /// The fraction of a stage that `elapsed` ticks of it are.
    fn fraction(elapsed: u32) -> f32 {
        elapsed as f32 / STAGE_TICKS as f32
    }

    fn view(stage: Stage, elapsed: u32) -> Option<ReloadView> {
        Some(ReloadView {
            stage,
            elapsed,
            ticks: STAGE_TICKS,
        })
    }

    /// The tick of the remove stage the grab mark falls on.
    fn grab_elapsed() -> u32 {
        let mark = grab_mark(REMOVE_CLIP).expect("rifle_mag_out has a grab mark");
        (mark * STAGE_TICKS as f32).round() as u32
    }

    /// What `magazine_place` answers for `pose` in `reload`, the rifle holding a magazine or not.
    fn placed(
        held: &HeldModels,
        pose: &FramePose,
        reload: Option<ReloadView>,
        rifle_holds_magazine: bool,
    ) -> Option<Affine3A> {
        let grab = GrabOffset::load(held).expect("the models have their points");
        magazine_place(
            held,
            &grab,
            pose,
            reload,
            rifle_holds_magazine,
            rifle_root(held, pose),
        )
        .expect("the models have their points")
    }

    /// Where a magazine the off hand took at the grab mark is drawn in `pose`: the hand's
    /// transform times the hand-to-well offset the remove clip had at its mark.
    fn in_the_hand(held: &HeldModels, pose: &FramePose) -> Affine3A {
        let mark = grab_mark(REMOVE_CLIP).expect("rifle_mag_out has a grab mark");
        let at_mark = clip_pose(held, REMOVE_CLIP, mark);
        let offset = off_hand(held, &at_mark).inverse() * well(held, &at_mark);
        off_hand(held, pose) * offset
    }

    /// `pose` with the node `name` moved 0.3 m up, 0.2 m back and 0.1 m aside in the body's frame,
    /// the nodes below it following: the shipped clips are placeholders that hold the hands still,
    /// so a test that needs the hand or the rifle to move moves it itself.
    fn with_moved(held: &HeldModels, pose: &FramePose, name: &str) -> FramePose {
        let target = node(&held.body, name);
        let shift = Affine3A::from_translation(Vec3::new(0.1, 0.3, -0.2));
        let nodes = pose
            .nodes()
            .iter()
            .enumerate()
            .map(|(index, node)| {
                if is_under(&held.body, index, target) {
                    shift * *node
                } else {
                    *node
                }
            })
            .collect();
        FramePose::from_nodes(pose.root(), nodes)
    }

    fn hand_away(held: &HeldModels, pose: &FramePose) -> FramePose {
        with_moved(held, pose, "hand_l")
    }

    fn rifle_away(held: &HeldModels, pose: &FramePose) -> FramePose {
        with_moved(held, pose, "hand_r")
    }

    #[track_caller]
    fn assert_same_place(place: Option<Affine3A>, expected: Affine3A, what: &str) {
        let place = place.unwrap_or_else(|| panic!("{what}: no magazine is drawn"));
        assert!(
            place.abs_diff_eq(expected, SAME_PLACE),
            "{what}: drawn at {place:?}, expected {expected:?}"
        );
    }

    #[test]
    fn at_the_grab_mark_the_magazine_in_hand_sits_where_the_well_held_it() {
        let held = held_models();
        let at_mark = grab_elapsed();
        let before = at_mark / 2;
        let after = (at_mark + STAGE_TICKS) / 2;

        let seen_before = hand_away(&held, &clip_pose(&held, REMOVE_CLIP, fraction(before)));
        let seen_at = clip_pose(&held, REMOVE_CLIP, fraction(at_mark));
        let seen_after = hand_away(&held, &clip_pose(&held, REMOVE_CLIP, fraction(after)));

        assert_same_place(
            placed(&held, &seen_before, view(Stage::Remove, before), true),
            well(&held, &seen_before),
            "before the grab the magazine stays in the well",
        );
        assert_same_place(
            placed(&held, &seen_at, view(Stage::Remove, at_mark), true),
            well(&held, &seen_at),
            "at the grab mark it has not jumped",
        );
        assert_same_place(
            placed(&held, &seen_after, view(Stage::Remove, after), true),
            in_the_hand(&held, &seen_after),
            "after the grab it follows the hand",
        );
        assert!(
            moved(in_the_hand(&held, &seen_after), well(&held, &seen_after)),
            "the hand is away from the well, so the two places differ"
        );
    }

    #[test]
    fn after_the_remove_stage_no_magazine_is_in_the_hand() {
        let held = held_models();
        let last_tick = STAGE_TICKS - 1;

        let last = hand_away(&held, &clip_pose(&held, REMOVE_CLIP, fraction(last_tick)));
        let ended = clip_pose(&held, REMOVE_CLIP, 1.0);

        assert_same_place(
            placed(&held, &last, view(Stage::Remove, last_tick), true),
            in_the_hand(&held, &last),
            "until the clip's end the old magazine is in the hand",
        );
        assert_eq!(
            placed(&held, &ended, view(Stage::Remove, STAGE_TICKS), false),
            None,
            "at the clip's end the old magazine is put away"
        );
    }

    #[test]
    fn from_the_seat_tick_the_magazine_follows_the_rifle() {
        let held = held_models();
        let starting = hand_away(&held, &clip_pose(&held, SEAT_CLIP, 0.0));
        let seating = hand_away(&held, &clip_pose(&held, CHARGE_CLIP, 0.0));
        let later = rifle_away(&held, &seating);

        assert_same_place(
            placed(&held, &starting, view(Stage::Seat, 0), false),
            in_the_hand(&held, &starting),
            "the new magazine is in the hand from the seat stage's start",
        );
        assert_same_place(
            placed(&held, &seating, view(Stage::Charge, 0), true),
            well(&held, &seating),
            "on the tick the seat ends, a charge following",
        );
        assert_same_place(
            placed(&held, &later, None, true),
            well(&held, &later),
            "after the reload, the rifle moving on",
        );
        assert!(
            moved(well(&held, &seating), well(&held, &later)),
            "the rifle moved between the two"
        );
    }

    #[test]
    fn a_rifle_with_no_magazine_and_no_seat_draws_no_magazine() {
        let held = held_models();
        let pose = clip_pose(&held, REMOVE_CLIP, 1.0);

        let interrupted = placed(&held, &pose, None, false);

        assert_eq!(interrupted, None);
    }

    #[test]
    fn during_the_charge_the_magazine_sits_in_the_well() {
        let held = held_models();

        for elapsed in [0, STAGE_TICKS / 2, STAGE_TICKS - 1] {
            let pose = hand_away(&held, &clip_pose(&held, CHARGE_CLIP, fraction(elapsed)));

            assert_same_place(
                placed(&held, &pose, view(Stage::Charge, elapsed), true),
                well(&held, &pose),
                &format!("charge tick {elapsed}"),
            );
            assert!(
                moved(well(&held, &pose), in_the_hand(&held, &pose)),
                "the hand is away from the well, so the two places differ"
            );
        }
    }

    #[test]
    fn the_shipped_seat_ends_where_the_remove_took_the_magazine() {
        let held = held_models();
        let mark = grab_mark(REMOVE_CLIP).expect("rifle_mag_out has a grab mark");
        let taken = clip_pose(&held, REMOVE_CLIP, mark);
        let seated = clip_pose(&held, SEAT_CLIP, 1.0);

        let offset_taken = (off_hand(&held, &taken).inverse() * well(&held, &taken)).translation;
        let offset_seated = (off_hand(&held, &seated).inverse() * well(&held, &seated)).translation;

        let apart = offset_taken.distance(offset_seated);
        assert!(
            apart <= 0.01,
            "the hand's offset to the well is {offset_taken:?} at the grab and {offset_seated:?} \
             at the seat's end: {apart} m apart"
        );
    }

    #[test]
    fn the_magazine_leaves_the_well_for_the_hand_on_exactly_the_grab_tick() {
        let held = held_models();
        let ticks = 10;
        let mark = grab_mark(REMOVE_CLIP).expect("rifle_mag_out has a grab mark");
        let grab_tick = (mark * ticks as f32).round() as u32;
        let before = hand_away(
            &held,
            &clip_pose(&held, REMOVE_CLIP, (grab_tick as f32 - 1.0) / ticks as f32),
        );
        let at = hand_away(&held, &clip_pose(&held, REMOVE_CLIP, mark));
        let remove = |elapsed| {
            Some(ReloadView {
                stage: Stage::Remove,
                elapsed,
                ticks,
            })
        };

        let one_tick_early = placed(&held, &before, remove(grab_tick - 1), true);
        let on_the_tick = placed(&held, &at, remove(grab_tick), true);

        assert_same_place(
            one_tick_early,
            well(&held, &before),
            "one tick before the mark",
        );
        assert_same_place(on_the_tick, in_the_hand(&held, &at), "on the mark's tick");
        assert!(
            moved(well(&held, &at), in_the_hand(&held, &at)),
            "the hand is away from the well, so the two places differ"
        );
    }

    /// The placeholder body whose `rifle_mag_out` is one rotation channel of `rifle_walk` turned
    /// onto the left upper arm, its keys rewritten to a steady 2.4 rad swing about X: the left hand moves
    /// while the rifle stays, so the hand's offset to the well changes over the clip.
    fn body_whose_remove_clip_moves_the_hands() -> Model {
        let bytes = std::fs::read(assets_root().join(PLAYER_BODY)).expect("the placeholder body");
        let mut gltf = crate::test_support::Gltf::parse(&bytes);
        let upper_arm = gltf.node("upperarm_l");
        let animations = gltf.json["animations"].as_array_mut().expect("animations");
        let mut walk = animations
            .iter()
            .find(|clip| clip["name"] == "rifle_walk")
            .expect("the body walks with the rifle")
            .clone();
        walk["name"] = serde_json::json!(REMOVE_CLIP);
        let channels = walk["channels"].as_array_mut().expect("channels");
        channels.retain(|channel| channel["target"]["path"] == "rotation");
        channels.truncate(1);
        channels[0]["target"]["node"] = serde_json::json!(upper_arm);
        let sampler = channels[0]["sampler"].as_u64().expect("sampler") as usize;
        let output = walk["samplers"][sampler]["output"]
            .as_u64()
            .expect("output") as usize;
        let at = animations
            .iter()
            .position(|clip| clip["name"] == REMOVE_CLIP)
            .expect("the body has rifle_mag_out");
        animations[at] = walk;
        let accessor = &gltf.json["accessors"][output];
        let count = accessor["count"].as_u64().expect("count") as usize;
        let view =
            &gltf.json["bufferViews"][accessor["bufferView"].as_u64().expect("view") as usize];
        let start = view["byteOffset"].as_u64().unwrap_or(0) as usize
            + accessor["byteOffset"].as_u64().unwrap_or(0) as usize;
        // The swing spans 2.4 rad over the clip whatever its key count, so no sample lands on a
        // whole turn back at the start.
        for key in 0..count {
            let half = key as f32 / (count - 1) as f32 * 2.4 / 2.0;
            let quat = [half.sin(), 0.0, 0.0, half.cos()];
            for (part, value) in quat.iter().enumerate() {
                let at = start + (key * 4 + part) * 4;
                gltf.bin[at..at + 4].copy_from_slice(&value.to_le_bytes());
            }
        }
        model_from(&gltf.pack(), "body.glb")
    }

    #[test]
    fn the_grab_offset_is_taken_at_the_grab_mark_of_the_remove_clip() {
        let held = held_with_body(body_whose_remove_clip_moves_the_hands());
        let mark = grab_mark(REMOVE_CLIP).expect("rifle_mag_out has a grab mark");
        let offset_in = |fraction: f32| {
            let pose = clip_pose(&held, REMOVE_CLIP, fraction);
            off_hand(&held, &pose).inverse() * well(&held, &pose)
        };
        let (start, taken, end) = (offset_in(0.0), offset_in(mark), offset_in(1.0));

        let loaded = GrabOffset::load(&held).expect("the models have their points");

        assert!(
            start.translation.distance(taken.translation) > 0.02
                && end.translation.distance(taken.translation) > 0.02,
            "the test clip must move the hand relative to the well: {start:?} {taken:?} {end:?}"
        );
        assert!(
            loaded.0.abs_diff_eq(taken, 1e-3),
            "loaded {:?}, the mark's offset is {taken:?}",
            loaded.0
        );
    }

    const CHECK_CLIP: &str = "rifle_check";

    /// The placeholder body whose `clip` is one rotation channel of `rifle_walk` turned onto the
    /// left upper arm, as [`body_whose_remove_clip_moves_the_hands`] does for the remove clip:
    /// the left hand moves while the rifle stays.
    fn body_whose_clip_moves_the_hands(clip: &str) -> Model {
        let bytes = std::fs::read(assets_root().join(PLAYER_BODY)).expect("the placeholder body");
        let mut gltf = crate::test_support::Gltf::parse(&bytes);
        let upper_arm = gltf.node("upperarm_l");
        let animations = gltf.json["animations"].as_array_mut().expect("animations");
        let mut walk = animations
            .iter()
            .find(|candidate| candidate["name"] == "rifle_walk")
            .expect("the body walks with the rifle")
            .clone();
        walk["name"] = serde_json::json!(clip);
        let channels = walk["channels"].as_array_mut().expect("channels");
        channels.retain(|channel| channel["target"]["path"] == "rotation");
        channels.truncate(1);
        channels[0]["target"]["node"] = serde_json::json!(upper_arm);
        let sampler = channels[0]["sampler"].as_u64().expect("sampler") as usize;
        let output = walk["samplers"][sampler]["output"]
            .as_u64()
            .expect("output") as usize;
        let at = animations
            .iter()
            .position(|candidate| candidate["name"] == clip)
            .expect("the body has the clip");
        animations[at] = walk;
        let accessor = &gltf.json["accessors"][output];
        let count = accessor["count"].as_u64().expect("count") as usize;
        let view =
            &gltf.json["bufferViews"][accessor["bufferView"].as_u64().expect("view") as usize];
        let start = view["byteOffset"].as_u64().unwrap_or(0) as usize
            + accessor["byteOffset"].as_u64().unwrap_or(0) as usize;
        // The swing spans 2.4 rad over the clip whatever its key count, so no sample lands on a
        // whole turn back at the start.
        for key in 0..count {
            let half = key as f32 / (count - 1) as f32 * 2.4 / 2.0;
            let quat = [half.sin(), 0.0, 0.0, half.cos()];
            for (part, value) in quat.iter().enumerate() {
                let at = start + (key * 4 + part) * 4;
                gltf.bin[at..at + 4].copy_from_slice(&value.to_le_bytes());
            }
        }
        model_from(&gltf.pack(), "body.glb")
    }

    /// The hand-to-well offset `clip` has at `fraction` of it.
    fn hand_to_well(held: &HeldModels, clip: &str, fraction: f32) -> Affine3A {
        let pose = clip_pose(held, clip, fraction);
        off_hand(held, &pose).inverse() * well(held, &pose)
    }

    #[test]
    fn between_draw_and_reseat_the_check_holds_the_magazine_in_the_off_hand() {
        let held = held_with_body(body_whose_clip_moves_the_hands(CHECK_CLIP));
        let marks = check_marks();
        assert!(
            0.0 < marks.draw && marks.draw < marks.reseat && marks.reseat < 1.0,
            "the magazine is drawn, then reseated, inside the clip: {marks:?}"
        );
        let draw_tick = (marks.draw * STAGE_TICKS as f32).round() as u32;
        let reseat_tick = (marks.reseat * STAGE_TICKS as f32).round() as u32;
        let grab = GrabOffset::load_check(&held).expect("the models have their points");
        let drawn_offset = hand_to_well(&held, CHECK_CLIP, marks.draw);
        assert!(
            grab.0.abs_diff_eq(drawn_offset, 1e-3),
            "the check's grab offset is the clip's at its draw mark: {:?} vs {drawn_offset:?}",
            grab.0
        );
        let seen = |elapsed: u32| {
            let pose = hand_away(&held, &clip_pose(&held, CHECK_CLIP, fraction(elapsed)));
            let view = CheckView {
                elapsed,
                ticks: STAGE_TICKS,
            };
            let place = check_magazine_place(
                &held,
                &grab,
                &pose,
                Some(view),
                true,
                rifle_root(&held, &pose),
            )
            .expect("the models have their points");
            (pose, place)
        };
        let in_the_off_hand = |pose: &FramePose| off_hand(&held, pose) * drawn_offset;
        let middle = (draw_tick + reseat_tick) / 2;

        let (start_pose, at_start) = seen(0);
        let (before_pose, before) = seen(draw_tick / 2);
        let (early_pose, early) = seen(draw_tick + (middle - draw_tick) / 2);
        let (middle_pose, midway) = seen(middle);
        let (late_pose, late) = seen(middle + (reseat_tick - middle) / 2);
        let (after_pose, after) = seen((reseat_tick + STAGE_TICKS) / 2);
        let (end_pose, at_end) = seen(STAGE_TICKS);

        assert_same_place(
            at_start,
            well(&held, &start_pose),
            "at the start the magazine is in the well",
        );
        assert_same_place(
            before,
            well(&held, &before_pose),
            "before the draw the magazine is in the well",
        );
        assert_same_place(
            early,
            in_the_off_hand(&early_pose),
            "after the draw it is in the off hand",
        );
        assert_same_place(
            midway,
            in_the_off_hand(&middle_pose),
            "between draw and reseat it follows the off hand",
        );
        assert_same_place(
            late,
            in_the_off_hand(&late_pose),
            "before the reseat it is still in the off hand",
        );
        assert_same_place(
            after,
            well(&held, &after_pose),
            "after the reseat it is back in the well",
        );
        assert_same_place(
            at_end,
            well(&held, &end_pose),
            "after the check, in the well",
        );
        assert!(
            moved(in_the_off_hand(&middle_pose), well(&held, &middle_pose)),
            "the hand is away from the well, so the two places differ"
        );
    }

    #[test]
    fn a_cancelled_check_draws_the_magazine_in_the_well() {
        let held = held_with_body(body_whose_clip_moves_the_hands(CHECK_CLIP));
        let grab = GrabOffset::load_check(&held).expect("the models have their points");
        let pose = hand_away(&held, &clip_pose(&held, CHECK_CLIP, 0.5));

        let place = check_magazine_place(&held, &grab, &pose, None, true, rifle_root(&held, &pose))
            .expect("the models have their points");

        assert_same_place(
            place,
            well(&held, &pose),
            "no check runs, the magazine seats",
        );
    }

    #[test]
    fn the_shipped_check_clip_reseats_where_it_drew_the_magazine() {
        let held = held_models();
        let marks = check_marks();
        assert!(
            0.0 < marks.draw && marks.draw < marks.reseat && marks.reseat < 1.0,
            "the magazine is drawn, then reseated, inside the clip: {marks:?}"
        );

        let drawn = hand_to_well(&held, CHECK_CLIP, marks.draw).translation;
        let reseated = hand_to_well(&held, CHECK_CLIP, marks.reseat).translation;

        let apart = drawn.distance(reseated);
        assert!(
            apart <= 0.01,
            "the hand's offset to the well is {drawn:?} at the draw and {reseated:?} at the \
             reseat: {apart} m apart"
        );
    }

    fn rifle_with_muzzle_turned(degrees: f64) -> Model {
        let bytes = std::fs::read(assets_root().join(RIFLE)).expect("the placeholder rifle");
        let edited = edit_glb_json(&bytes, |json| {
            let half = degrees.to_radians() / 2.0;
            let muzzle = json["nodes"]
                .as_array_mut()
                .expect("nodes")
                .iter_mut()
                .find(|node| node["name"] == "muzzle")
                .expect("the rifle has a muzzle");
            muzzle["rotation"] = serde_json::json!([0.0, half.sin(), 0.0, half.cos()]);
        });
        let dir = tempfile::tempdir().expect("temp folder");
        let path = dir.path().join("rifle.glb");
        std::fs::write(&path, edited).expect("temp rifle");
        load_model(&path).expect("the edited rifle loads")
    }

    #[test]
    fn bore_check_passes_on_the_placeholder_rifle() {
        let result = bore_check(&held_models(), &BobRun::shipped());

        assert_eq!(result, Ok(()));
    }

    #[test]
    fn bore_check_passes_a_bore_one_and_a_half_degrees_off_the_view() {
        let held = HeldModels {
            rifle: Arc::new(rifle_with_muzzle_turned(1.5)),
            ..held_models()
        };

        assert_eq!(bore_check(&held, &BobRun::shipped()), Ok(()));
    }

    #[test]
    fn bore_check_names_the_clip_of_a_bore_two_and_a_half_degrees_off_the_view() {
        let held = HeldModels {
            rifle: Arc::new(rifle_with_muzzle_turned(2.5)),
            ..held_models()
        };

        let result = bore_check(&held, &BobRun::shipped());

        let Err(BoreFault::OffView {
            clip,
            time,
            degrees,
        }) = result
        else {
            panic!("expected a bore off the view, got {result:?}");
        };
        assert_eq!(clip, "rifle_idle");
        assert_eq!(time, 0.0);
        assert!((degrees - 2.5).abs() < 0.01, "{degrees}");
    }

    #[test]
    fn a_walking_muzzle_that_moves_past_the_limit_is_named_with_its_clip_and_moments() {
        let limit = 0.005;

        let result = check_bore(&held_models(), &BobRun::shipped(), 2.0, limit);

        let Err(BoreFault::Sways {
            clip,
            from,
            to,
            distance,
        }) = result
        else {
            panic!("the placeholder walk moves its muzzle over 5 mm, got {result:?}");
        };
        assert!(["rifle_idle", "rifle_walk"].contains(&clip), "{clip}");
        assert!(from < to, "{from} {to}");
        assert!(distance > limit, "{distance}");
    }

    #[test]
    fn bore_check_refuses_a_rifle_without_a_muzzle() {
        let held = HeldModels {
            rifle: Arc::new(load(MAGAZINE)),
            ..held_models()
        };

        let result = bore_check(&held, &BobRun::shipped());

        assert_eq!(result, Err(BoreFault::NoMuzzle));
    }

    fn model_from(bytes: &[u8], file: &str) -> Model {
        let dir = tempfile::tempdir().expect("temp folder");
        let path = dir.path().join(file);
        std::fs::write(&path, bytes).expect("temp model");
        load_model(&path).expect("the edited model loads")
    }

    /// The placeholder rifle with `grip_l` moved `metres` along the rifle's length.
    fn rifle_with_grip_l_moved(metres: f64) -> Model {
        let bytes = std::fs::read(assets_root().join(RIFLE)).expect("the placeholder rifle");
        let edited = edit_glb_json(&bytes, |json| {
            let grip = json["nodes"]
                .as_array_mut()
                .expect("nodes")
                .iter_mut()
                .find(|node| node["name"] == "grip_l")
                .expect("the rifle has grip_l");
            let at = grip["translation"][2].as_f64().expect("grip_l is placed");
            grip["translation"][2] = serde_json::json!(at + metres);
        });
        model_from(&edited, "rifle.glb")
    }

    /// The placeholder body whose clips in `names` leave the left arm unkeyed, so the hand stays
    /// at the rest pose. A clip the body has is edited in place; a name it lacks becomes a copy of
    /// `rifle_walk` with the same edit.
    fn body_with_a_loose_left_arm_in(names: &[&str]) -> Model {
        let bytes = std::fs::read(assets_root().join(PLAYER_BODY)).expect("the placeholder body");
        let edited = edit_glb_json(&bytes, |json| {
            let arm: Vec<usize> = ["upperarm_l", "lowerarm_l", "hand_l"]
                .iter()
                .map(|name| {
                    json["nodes"]
                        .as_array()
                        .expect("nodes")
                        .iter()
                        .position(|node| node["name"] == *name)
                        .unwrap_or_else(|| panic!("the body has {name}"))
                })
                .collect();
            let animations = json["animations"].as_array_mut().expect("animations");
            let walk = animations
                .iter()
                .find(|clip| clip["name"] == "rifle_walk")
                .expect("the body walks with the rifle")
                .clone();
            for name in names {
                let existing = animations.iter().position(|clip| clip["name"] == *name);
                let mut clip = existing.map_or_else(|| walk.clone(), |at| animations[at].clone());
                clip["name"] = serde_json::json!(name);
                clip["channels"]
                    .as_array_mut()
                    .expect("channels")
                    .retain(|channel| {
                        let target = channel["target"]["node"].as_u64().expect("a target node");
                        !arm.contains(&(target as usize))
                    });
                match existing {
                    Some(at) => animations[at] = clip,
                    None => animations.push(clip),
                }
            }
        });
        model_from(&edited, "body.glb")
    }

    fn held_with_body(body: Model) -> HeldModels {
        HeldModels {
            body: Arc::new(body),
            ..held_models()
        }
    }

    #[test]
    fn a_rifle_whose_left_grip_is_four_centimetres_off_names_the_clip_and_the_moment() {
        let held = HeldModels {
            rifle: Arc::new(rifle_with_grip_l_moved(0.04)),
            ..held_models()
        };

        let result = bore_check(&held, &BobRun::shipped());

        let Err(
            fault @ BoreFault::HandOffGrip {
                clip,
                time,
                distance,
            },
        ) = result
        else {
            panic!("expected the left hand off its grip, got {result:?}");
        };
        assert_eq!(clip, "rifle_idle");
        assert_eq!(time, 0.0);
        assert!((distance - 0.04).abs() < 0.01, "{distance}");
        let message = fault.to_string();
        assert!(message.contains("rifle_idle"), "{message}");
        assert!(message.contains("left hand"), "{message}");
    }

    #[test]
    fn a_left_grip_one_and_a_half_centimetres_off_passes() {
        let held = HeldModels {
            rifle: Arc::new(rifle_with_grip_l_moved(0.015)),
            ..held_models()
        };

        let result = bore_check(&held, &BobRun::shipped());

        assert_eq!(result, Ok(()));
    }

    #[test]
    fn a_left_hand_that_misses_only_in_the_walk_clip_names_the_walk_clip() {
        let held = held_with_body(body_with_a_loose_left_arm_in(&["rifle_walk"]));

        let result = bore_check(&held, &BobRun::shipped());

        let Err(BoreFault::HandOffGrip { clip, distance, .. }) = result else {
            panic!("expected the left hand off its grip in the walk, got {result:?}");
        };
        assert_eq!(clip, "rifle_walk");
        assert!(distance > GRIP_TOLERANCE, "{distance}");
    }

    #[test]
    fn a_listed_clip_the_body_has_is_checked_for_its_grip() {
        let held = held_with_body(body_with_a_loose_left_arm_in(&["rifle_walk"]));

        let only_idle = check_clips(&held, &BobRun::shipped(), &["rifle_idle"], &[]);
        let with_walk = check_clips(&held, &BobRun::shipped(), &["rifle_idle"], &["rifle_walk"]);

        assert_eq!(only_idle, Ok(()));
        assert!(
            matches!(
                with_walk,
                Err(BoreFault::HandOffGrip {
                    clip: "rifle_walk",
                    ..
                })
            ),
            "{with_walk:?}"
        );
    }

    #[test]
    fn a_listed_clip_the_body_lacks_is_skipped() {
        let held = held_models();

        let result = check_clips(
            &held,
            &BobRun::shipped(),
            &["rifle_idle"],
            &["rifle_jog_not_in_this_body"],
        );

        assert_eq!(result, Ok(()));
    }

    #[test]
    fn a_body_without_a_gait_clip_is_not_refused() {
        for name in [
            "rifle_jog_slow",
            "rifle_jog",
            "rifle_run",
            "rifle_crouch_idle",
            "rifle_crouch_walk",
        ] {
            let held = HeldModels {
                body: Arc::new(crate::test_support::model_without_clip(
                    PLAYER_BODY,
                    &[name],
                )),
                full_body: Arc::new(crate::test_support::model_without_clip(
                    crate::body::BODY,
                    &[name],
                )),
                ..held_models()
            };
            assert!(held.body.clip(name).is_none(), "the body has {name}");

            let result = bore_check(&held, &BobRun::shipped());

            assert_eq!(result, Ok(()), "{name}");
        }
    }

    #[test]
    fn a_body_with_a_gait_clip_gets_it_checked_for_its_grip() {
        for name in [
            "rifle_jog_slow",
            "rifle_jog",
            "rifle_run",
            "rifle_crouch_idle",
            "rifle_crouch_walk",
        ] {
            let held = held_with_body(body_with_a_loose_left_arm_in(&[name]));

            let result = bore_check(&held, &BobRun::shipped());

            assert!(
                matches!(&result, Err(BoreFault::HandOffGrip { clip, .. }) if *clip == name),
                "{name}: {result:?}"
            );
        }
    }

    #[test]
    fn a_body_with_a_low_ready_clip_is_not_checked_for_its_grip() {
        let held = held_with_body(body_with_a_loose_left_arm_in(&["rifle_low_ready"]));

        let result = bore_check(&held, &BobRun::shipped());

        assert_eq!(result, Ok(()));
    }

    #[test]
    fn the_placeholder_holds_the_grip_within_one_centimetre() {
        let limits = Limits {
            grip: 0.01,
            ..Limits::SHIPPED
        };

        let result = check_listed(
            &held_models(),
            &BobRun::shipped(),
            limits,
            &BORE_CLIPS,
            &CROUCH_CLIPS,
        );

        assert_eq!(result, Ok(()));
    }

    /// The placeholder body whose clips `names` are copies of `rifle_walk` (or `rifle_walk` itself)
    /// with the rotation of `bone` unkeyed, so the bone stays at its rest rotation in them.
    fn body_with_an_unkeyed_bone_in(names: &[&str], bone: &str) -> Model {
        let bytes = std::fs::read(assets_root().join(PLAYER_BODY)).expect("the placeholder body");
        let edited = edit_glb_json(&bytes, |json| {
            let bone = json["nodes"]
                .as_array()
                .expect("nodes")
                .iter()
                .position(|node| node["name"] == bone)
                .unwrap_or_else(|| panic!("the body has {bone}"));
            let animations = json["animations"].as_array_mut().expect("animations");
            let walk = animations
                .iter()
                .find(|clip| clip["name"] == "rifle_walk")
                .expect("the body walks with the rifle")
                .clone();
            animations.retain(|clip| !names.iter().any(|name| clip["name"] == *name));
            for name in names {
                let mut clip = walk.clone();
                clip["name"] = serde_json::json!(name);
                clip["channels"]
                    .as_array_mut()
                    .expect("channels")
                    .retain(|channel| channel["target"]["node"].as_u64() != Some(bone as u64));
                animations.push(clip);
            }
        });
        model_from(&edited, "body.glb")
    }

    #[test]
    fn a_gait_clip_that_turns_the_bore_off_the_view_is_refused_naming_it() {
        for name in ["rifle_jog_slow", "rifle_jog", "rifle_run"] {
            let held = held_with_body(body_with_an_unkeyed_bone_in(&[name], "hand_r"));

            let result = bore_check(&held, &BobRun::shipped());

            assert!(
                matches!(&result, Err(BoreFault::OffView { clip, .. }) if *clip == name),
                "{name}: {result:?}"
            );
        }
    }

    #[test]
    fn a_crouch_clip_with_a_loose_left_hand_is_refused_naming_it() {
        let held = held_with_body(body_with_a_loose_left_arm_in(&["rifle_crouch_idle"]));

        let result = bore_check(&held, &BobRun::shipped());

        let Err(BoreFault::HandOffGrip { clip, .. }) = result else {
            panic!("expected the left hand off its grip, got {result:?}");
        };
        assert_eq!(clip, "rifle_crouch_idle");
    }

    #[test]
    #[should_panic(expected = "checked for rifle_walk")]
    fn a_body_without_a_required_clip_panics_naming_it() {
        let bytes = std::fs::read(assets_root().join(PLAYER_BODY)).expect("the placeholder body");
        let edited = edit_glb_json(&bytes, |json| {
            let clip = json["animations"]
                .as_array_mut()
                .expect("animations")
                .iter_mut()
                .find(|clip| clip["name"] == "rifle_walk")
                .expect("the body walks with the rifle");
            clip["name"] = serde_json::json!("rifle_stroll");
        });
        let held = held_with_body(model_from(&edited, "body.glb"));

        let _ = bore_check(&held, &BobRun::shipped());
    }

    fn model_without_point(file: &str, point: &str) -> Model {
        let bytes = std::fs::read(assets_root().join(file)).expect("the model");
        let edited = edit_glb_json(&bytes, |json| {
            let node = json["nodes"]
                .as_array_mut()
                .expect("nodes")
                .iter_mut()
                .find(|node| node["name"] == point)
                .unwrap_or_else(|| panic!("{file} has {point}"));
            node["name"] = serde_json::json!("point_elsewhere");
        });
        model_from(&edited, "model.glb")
    }

    #[test]
    fn a_body_without_hold_l_is_refused() {
        let headless = HeldModels {
            body: Arc::new(model_without_point(PLAYER_BODY, "hold_l")),
            ..held_models()
        };
        let full = HeldModels {
            full_body: Arc::new(model_without_point(crate::body::BODY, "hold_l")),
            ..held_models()
        };

        let intact = held_models().check();
        let headless = headless.check();
        let full = full.check();

        assert!(intact.is_ok(), "{intact:?}");
        assert!(
            matches!(
                headless,
                Err(BodyError::NoPoint { file, point: "hold_l" }) if file == PLAYER_BODY
            ),
            "{headless:?}"
        );
        assert!(
            matches!(
                full,
                Err(BodyError::NoPoint { file, point: "hold_l" }) if file == crate::body::BODY
            ),
            "{full:?}"
        );
    }

    #[test]
    fn a_rifle_without_grip_l_is_refused() {
        let held = HeldModels {
            rifle: Arc::new(model_without_point(RIFLE, "grip_l")),
            ..held_models()
        };

        let refused = held.check();

        assert!(
            matches!(
                refused,
                Err(BodyError::NoPoint { file, point: "grip_l" }) if file == RIFLE
            ),
            "{refused:?}"
        );
    }

    #[test]
    fn the_widest_pair_is_the_furthest_two_spots_earlier_first() {
        let spots = [Vec3::ZERO, Vec3::X * 0.01, Vec3::X * 0.03, Vec3::X * 0.02];

        assert_eq!(widest_pair(&spots), Some((0, 2, 0.03)));
        assert_eq!(widest_pair(&spots[..1]), None);
    }

    #[test]
    fn bob_check_passes_on_the_placeholder_body() {
        let model = load(PLAYER_BODY);

        let gaits = crate::test_support::measured_gaits(&model);

        let result = bob_check(&model, &gaits, &BobRun::shipped());

        assert_eq!(result, Ok(()));
    }

    #[test]
    fn bob_check_reports_skin_in_view_nearer_than_the_clearance() {
        let model = load(PLAYER_BODY);
        let neck_height = model.node("neck_01").expect("neck_01").rest.translation.y;
        let run = BobRun {
            eye_height: neck_height,
            ..BobRun::shipped()
        };

        let gaits = crate::test_support::measured_gaits(&model);

        let result = bob_check(&model, &gaits, &run);

        let Err(BobFault::TooClose {
            tick,
            bone,
            distance,
        }) = result
        else {
            panic!("expected a bone too close to the eye, got {result:?}");
        };
        assert_eq!(
            tick, 0,
            "an eye at the neck is too close from the first tick"
        );
        assert_ne!(bone, "head", "the head is allowed under the eye");
        assert!(distance < SKIN_CLEARANCE, "{distance}");
        assert!(
            result_message(&model, &run).contains(&bone),
            "the message names the bone"
        );
    }

    /// The placeholder body with a bone `name` added under `pelvis` at `offset` from it, which
    /// the lean and the pitch do not turn (they turn the bones above `spine_01`).
    /// The body's highest skinned vertex whose normal points up, posed, with its owning bone.
    fn top_of_the_skin(model: &Model, pose: &FramePose) -> (Vec3, String) {
        let mut palette = Vec::new();
        let (mut points, mut owners) = (Vec::new(), Vec::new());
        let mut top: Option<(Vec3, String)> = None;
        for mesh in model.meshes() {
            posed_vertices(model, pose, mesh, &mut palette, &mut points, &mut owners);
            for ((&point, normal), &owner) in points.iter().zip(mesh.mesh.normals()).zip(&owners) {
                let higher = top.as_ref().is_none_or(|(best, _)| point.y > best.y);
                if normal[1] > 0.9 && higher {
                    top = Some((point, node_name(model, owner)));
                }
            }
        }
        top.expect("the body has skin that faces up")
    }

    #[test]
    fn skin_straight_ahead_inside_the_clearance_is_reported_and_skin_behind_is_not() {
        let model = load(PLAYER_BODY);
        let pose = posed(&model, &animator(&model), &drawn(0.0, Lean::default()));
        let (top, owner) = top_of_the_skin(&model, &pose);
        let above = top + Vec3::Y * 0.03;
        let mut palette = Vec::new();

        let looking_down = skin_in_view(
            &model,
            &pose,
            &View::new(above, view_forward(0.0, -FRAC_PI_2), 0.0),
            &mut palette,
        );
        let looking_up = skin_in_view(
            &model,
            &pose,
            &View::new(above, view_forward(0.0, FRAC_PI_2), 0.0),
            &mut palette,
        );

        let (bone, distance) = looking_down.expect("skin 3 cm straight ahead is in view");
        assert!(distance <= 0.03 + 1e-4, "{distance}");
        assert_eq!(bone, owner, "the vertex is named by its heaviest joint");
        assert_eq!(looking_up, None, "no skin is above the body's top");
    }

    #[test]
    fn a_segment_meets_the_box_through_its_corner_with_both_ends_outside() {
        let half = Vec2::new(0.14, 0.06);
        let rows = [
            // Both ends outside, cutting the bottom-left corner.
            (Vec2::new(-0.10, -0.08), Vec2::new(-0.16, -0.04), true),
            // Both ends outside, passing just beyond the corner.
            (Vec2::new(-0.12, -0.09), Vec2::new(-0.17, -0.06), false),
            // Through the middle, end to end.
            (Vec2::new(-1.0, 0.0), Vec2::new(1.0, 0.0), true),
            // Wholly inside.
            (Vec2::new(0.01, 0.01), Vec2::new(0.02, -0.01), true),
            // Upright, beside the box.
            (Vec2::new(0.15, -1.0), Vec2::new(0.15, 1.0), false),
            // A point on the edge.
            (Vec2::new(0.14, 0.0), Vec2::new(0.14, 0.0), true),
        ];

        for (from, to, meets) in rows {
            assert_eq!(segment_meets_box(from, to, half), meets, "{from} .. {to}");
            assert_eq!(segment_meets_box(to, from, half), meets, "{to} .. {from}");
        }
    }

    #[test]
    fn a_triangle_crosses_the_clearance_plane_on_the_two_edges_that_straddle_it() {
        let near = SKIN_CLEARANCE - 0.02;
        let far = SKIN_CLEARANCE + 0.02;
        let straddling = [
            (Vec2::new(0.0, 0.0), near),
            (Vec2::new(1.0, 0.0), far),
            (Vec2::new(0.0, 1.0), far),
        ];
        let behind = straddling.map(|(across, _)| (across, near));

        let (from, to) = cap_crossing(straddling).expect("it straddles the plane");

        assert!((from - Vec2::new(0.5, 0.0)).length() < 1e-4, "{from}");
        assert!((to - Vec2::new(0.0, 0.5)).length() < 1e-4, "{to}");
        assert_eq!(cap_crossing(behind), None);
    }

    #[test]
    fn the_view_rolls_like_the_drawn_view() {
        let eye = Vec3::new(0.3, 1.6, -2.0);
        let forward = view_forward(0.7, 0.3);
        let roll = 0.2;
        let matrix = crate::lean::rolled_view_matrix(eye, forward, roll);

        let view = View::new(eye, forward, roll);

        let point = Vec3::new(1.0, 2.0, 0.5);
        let drawn = matrix.transform_point3(point);
        let (across, depth) = view.local(point);
        assert!((across.x - drawn.x).abs() < 1e-4, "{across} vs {drawn}");
        assert!((across.y - drawn.y).abs() < 1e-4, "{across} vs {drawn}");
        assert!((depth + drawn.z).abs() < 1e-4, "{depth} vs {drawn}");
    }

    #[test]
    fn the_bob_run_walks_and_leans_both_ways_at_level_and_at_both_pitch_limits() {
        let run = BobRun::shipped();

        let covered: Vec<(f32, bool, Option<LeanSide>)> = bob_stretches(&run)
            .map(|(pitch, stretch)| (pitch, stretch.walking, stretch.lean))
            .collect();

        for pitch in [0.0, run.held.up_limit, -run.held.down_limit] {
            for walking in [false, true] {
                for lean in [None, Some(LeanSide::Left), Some(LeanSide::Right)] {
                    assert!(
                        covered.contains(&(pitch, walking, lean)),
                        "pitch {pitch}, walking {walking}, lean {lean:?} is never played"
                    );
                }
            }
        }
    }

    fn result_message(model: &Model, run: &BobRun) -> String {
        bob_check(model, &crate::test_support::measured_gaits(model), run)
            .expect_err("the check fails")
            .to_string()
    }

    /// The placeholder body whose `rifle_walk` also writes `bone`'s translation, using the keys
    /// another clip (a crouch or prone) writes to the pelvis: a translation that is not the
    /// bone's own offset from its parent.
    fn body_with_walk_pulling(bone: &str) -> Model {
        let bytes = std::fs::read(assets_root().join(PLAYER_BODY)).expect("the placeholder body");
        let edited = edit_glb_json(&bytes, |json| {
            let animations = json["animations"].as_array_mut().expect("animations");
            let mut keys = None;
            for animation in animations.iter() {
                for channel in animation["channels"].as_array().expect("channels") {
                    if channel["target"]["path"] == "translation" && keys.is_none() {
                        let sampler = &animation["samplers"]
                            [channel["sampler"].as_u64().expect("sampler index") as usize];
                        keys = Some((sampler["input"].clone(), sampler["output"].clone()));
                    }
                }
            }
            let (input, output) = keys.expect("some placeholder clip writes a translation");
            let target = json["nodes"]
                .as_array()
                .expect("nodes")
                .iter()
                .position(|node| node["name"] == bone)
                .expect("the body has the bone");
            let walk = json["animations"]
                .as_array_mut()
                .expect("animations")
                .iter_mut()
                .find(|animation| animation["name"] == "rifle_walk")
                .expect("rifle_walk");
            let sampler = walk["samplers"].as_array().expect("samplers").len();
            walk["samplers"]
                .as_array_mut()
                .expect("samplers")
                .push(serde_json::json!({
                    "input": input,
                    "output": output,
                    "interpolation": "LINEAR"
                }));
            walk["channels"]
                .as_array_mut()
                .expect("channels")
                .push(serde_json::json!({
                    "sampler": sampler,
                    "target": { "node": target, "path": "translation" }
                }));
        });
        let dir = tempfile::tempdir().expect("temp folder");
        let path = dir.path().join("body.glb");
        std::fs::write(&path, edited).expect("temp body");
        load_model(&path).expect("the edited body loads")
    }

    fn assert_stretch_names(bone: &str) {
        let model = body_with_walk_pulling(bone);

        let gaits = crate::test_support::measured_gaits(&model);

        let result = bob_check(&model, &gaits, &BobRun::shipped());

        let Err(BobFault::Stretched {
            tick,
            bone: named,
            rest,
            posed,
        }) = result
        else {
            panic!("expected {bone} to stretch, got {result:?}");
        };
        assert_eq!(named, bone);
        assert_eq!(tick, 20, "the first walking tick of the run");
        assert!((rest - posed).abs() > 1e-3, "{rest} vs {posed}");
    }

    #[test]
    fn bob_check_reports_a_stretched_leg_bone() {
        assert_stretch_names("calf_l");
    }

    #[test]
    fn bob_check_reports_a_stretched_upper_body_joint_other_than_the_lean_seam() {
        assert_stretch_names("neck_01");
        assert_stretch_names("hand_r");
    }

    #[test]
    fn bob_check_reports_the_lean_seam_opened_past_the_lean() {
        // The lean may open the pelvis to spine_01 joint by at most the lean's shift; a clip that
        // pulls spine_01 most of a metre from the pelvis is a stretch.
        assert_stretch_names("spine_01");
    }

    #[test]
    fn a_model_with_no_spine_bones_has_an_empty_aim_chain_and_still_poses() {
        let bytes = std::fs::read(assets_root().join(PLAYER_BODY)).expect("the placeholder body");
        let edited = edit_glb_json(&bytes, |json| {
            let spine = json["nodes"]
                .as_array_mut()
                .expect("nodes")
                .iter_mut()
                .find(|node| node["name"] == "spine_01")
                .expect("the body has spine_01");
            spine["name"] = serde_json::json!("torso_bone");
        });
        let dir = tempfile::tempdir().expect("temp folder");
        let path = dir.path().join("body.glb");
        std::fs::write(&path, edited).expect("temp body");
        let model = load_model(&path).expect("the edited body loads");

        let chain = aim_chain(&model);
        let animator = animator(&model);
        let level = posed(&model, &animator, &drawn(0.0, Lean::default()));
        let up = posed(&model, &animator, &drawn(0.5, Lean::default()));

        assert!(chain.is_empty(), "{chain:?}");
        for (i, (a, b)) in level.nodes().iter().zip(up.nodes()).enumerate() {
            assert!(a.abs_diff_eq(*b, 1e-6), "pitch moved node {i}");
        }
    }

    #[test]
    fn held_models_check_refuses_a_full_body_without_hold_r() {
        let bytes = std::fs::read(assets_root().join(crate::body::BODY)).expect("the full body");
        let edited = edit_glb_json(&bytes, |json| {
            let hold = json["nodes"]
                .as_array_mut()
                .expect("nodes")
                .iter_mut()
                .find(|node| node["name"] == "hold_r")
                .expect("the full body has hold_r");
            hold["name"] = serde_json::json!("hold_elsewhere");
        });
        let dir = tempfile::tempdir().expect("temp folder");
        let path = dir.path().join("body.glb");
        std::fs::write(&path, edited).expect("temp body");
        let intact = HeldModels {
            body: Arc::new(load(PLAYER_BODY)),
            full_body: Arc::new(load(crate::body::BODY)),
            rifle: Arc::new(rifle()),
            magazine: Arc::new(magazine()),
        };
        let without = HeldModels {
            full_body: Arc::new(load_model(&path).expect("the edited body loads")),
            ..intact.clone()
        };

        let accepted = intact.check();
        let refused = without.check();

        assert!(accepted.is_ok(), "{accepted:?}");
        assert!(
            matches!(
                refused,
                Err(BodyError::NoPoint { file, point: "hold_r" }) if file == crate::body::BODY
            ),
            "{refused:?}"
        );
    }
}
