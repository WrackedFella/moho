//! The body drawn for a low stance: a stock clip held still, its back raised until the head reaches
//! the eye, with the rifle and arms still placed from the view.

use glam::{Affine3A, Quat, Vec3};
use moho_level::Model;
use moho_level::anim::{AimLink, Animator, ClipPlayer, Playback};
use searchlight_rules::prelude::*;

use super::checks::lowest_skin;
use super::elbow_rest::Ground;
use super::view_anchor::{self, LowHold};
use super::{AIM_BONES, Drawn, Fist, FramePose, lay_fists_for, node_index};
use crate::held_pose::HeldPose;
use crate::tuning::{ElbowRest, LowStance};

/// The bone that takes back the spine's aim, so the head stays level.
const NECK: &str = "neck_01";

/// Where a low body sits this frame: how far under the eye its head is and how far back its rifle
/// is held, each blended across a stance change between the two ends' values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LowPlace {
    /// How far under the eye the head bone sits, in metres.
    pub head_under_eye: f32,
    /// How far further back than its standing place the rifle sits, in metres, in the view's frame.
    pub rifle_back: f32,
    /// The lowest height the left hand may sit over the floor, in metres; `None` for no clamp.
    pub hand_floor: Option<f32>,
    /// The direction the elbows close toward.
    pub elbow_rest: ElbowRest,
}

impl LowPlace {
    /// The place of `tuning`'s stance `blend` of the way from the standing rifle place, `blend` in
    /// `[0, 1]`: 0 puts the rifle where it sits standing, 1 puts it `tuning.rifle_back` further back.
    #[must_use]
    pub fn at(tuning: &LowStance, blend: f32) -> Self {
        Self {
            head_under_eye: tuning.head_under_eye,
            rifle_back: tuning.rifle_back * blend.clamp(0.0, 1.0),
            hand_floor: tuning.hand_floor,
            elbow_rest: tuning.elbow_rest,
        }
    }

    /// This place `fraction` of the way to `other`, `fraction` in `[0, 1]`.
    #[must_use]
    pub fn lerp(self, other: Self, fraction: f32) -> Self {
        let fraction = fraction.clamp(0.0, 1.0);
        Self {
            head_under_eye: self.head_under_eye
                + (other.head_under_eye - self.head_under_eye) * fraction,
            rifle_back: self.rifle_back + (other.rifle_back - self.rifle_back) * fraction,
            hand_floor: self.hand_floor.or(other.hand_floor),
            elbow_rest: ElbowRest {
                outward: blend(self.elbow_rest.outward, other.elbow_rest.outward, fraction),
                down: blend(self.elbow_rest.down, other.elbow_rest.down, fraction),
                forward: blend(self.elbow_rest.forward, other.elbow_rest.forward, fraction),
            },
        }
    }
}

/// The low body as a frame poses it.
#[derive(Clone, Copy, Debug)]
pub struct LowBody<'a> {
    /// The sim's low-stance animator.
    pub animator: &'a Animator,
    /// Where the body sits.
    pub place: LowPlace,
}

impl LowBody<'_> {
    /// The hold of this body.
    fn hold(&self) -> LowHold {
        LowHold {
            drop: self.place.head_under_eye,
            back: self.place.rifle_back,
            hand_floor: self.place.hand_floor,
        }
    }

    /// Where this body's elbows close to.
    pub(super) fn elbow_rest(&self) -> ElbowRest {
        self.place.elbow_rest
    }
}

/// `from` `fraction` of the way to `to`.
fn blend(from: f32, to: f32, fraction: f32) -> f32 {
    from + (to - from) * fraction
}

/// `model` in the clip of `tuning`, held at time 0, its back raised and its chest turned.
/// The spine bones it has share the raise and the turn equally and the neck takes the opposite of
/// both, so the head stays level.
///
/// # Panics
/// When `model` lacks the clip or `neck_01`; [`crate::body::check`] refuses such a body at launch.
#[must_use]
pub fn low_animator(model: &Model, tuning: &LowStance) -> Animator {
    let base = ClipPlayer::new(model, tuning.clip, Playback::Loop)
        .unwrap_or_else(|error| panic!("the body was checked for {}: {error}", tuning.clip));
    let spine: Vec<usize> = AIM_BONES
        .iter()
        .filter_map(|name| node_index(model, name))
        .collect();
    let share = 1.0 / spine.len() as f32;
    let neck = node_index(model, NECK).expect("the body was checked for its humanoid bones");
    let links = spine
        .into_iter()
        .map(|node| AimLink {
            node,
            pitch_share: share,
            yaw_share: share,
            look_share: 0.0,
        })
        .chain([AimLink {
            node: neck,
            pitch_share: -1.0,
            yaw_share: -1.0,
            look_share: 0.0,
        }]);
    let mut animator = Animator::new(base);
    animator.set_aim_chain(links);
    animator.set_aim_pitch(tuning.back_tilt);
    animator.set_aim_yaw(tuning.chest_turn);
    animator
}

/// The pose a frame draws for a body in a low stance: `low`'s pose, not bent by the view's pitch,
/// the upper body leaned, and the whole body moved so its head bone sits `low.place.head_under_eye`
/// under `drawn.eye`. The arms are solved to the rifle `animator` holds, placed from the view as
/// for a standing body, its lift measured from its standing place and slid back by the blend.
///
/// # Panics
/// When `model` lacks `pelvis`, `spine_01`, `head`, `neck_01`, `hold_l`, `hold_r` or the arm bones.
#[must_use]
pub fn frame_pose_low(
    model: &Model,
    animator: &Animator,
    low: &LowBody,
    drawn: &Drawn,
    tuning: (&HeldBodyTuning, &LeanTuning),
    fist: Option<&Fist>,
    pose: &HeldPose,
) -> FramePose {
    frame_pose_low_on(
        model,
        animator,
        low,
        drawn,
        tuning,
        fist,
        (pose, &Ground::NONE),
    )
}

/// [`frame_pose_low`] with the elbows resting on `ground`.
///
/// # Panics
/// As [`frame_pose_low`].
#[must_use]
pub(crate) fn frame_pose_low_on(
    model: &Model,
    animator: &Animator,
    low: &LowBody,
    drawn: &Drawn,
    tuning: (&HeldBodyTuning, &LeanTuning),
    fist: Option<&Fist>,
    (pose, ground): (&HeldPose, &Ground),
) -> FramePose {
    let nodes = drawn_nodes_low_on(model, animator, low, drawn, tuning, fist, (pose, ground));
    let root = view_anchor::low_root(model, &nodes, drawn, tuning.0, low.hold());
    FramePose { root, nodes }
}

/// The height of `model`'s lowest skin over its own origin in the held pose of `low`, in metres:
/// how far a body in that stance has to be lowered to stand on the floor. The pose is held still,
/// so one value serves every frame.
#[must_use]
pub fn low_sole_height(model: &Model, low: &Animator) -> f32 {
    let pose = FramePose::from_nodes(Affine3A::IDENTITY, low.pose(model).nodes().to_vec());
    lowest_skin(model, &pose, &mut Vec::new())
}

/// The root of the observer's low body: the drawn yaw and feet, lowered by `sole_height`
/// ([`low_sole_height`]) so its lowest skin is on the floor. It never reads the eye (ADR-0046).
#[must_use]
pub fn observer_root(drawn: &Drawn, sole_height: f32) -> Affine3A {
    Affine3A::from_rotation_translation(
        Quat::from_rotation_y(drawn.yaw),
        drawn.feet - Vec3::Y * sole_height,
    )
}

/// [`frame_pose_low`] before the pin: for the observer, which places its root with
/// [`observer_root`].
///
/// # Panics
/// As [`frame_pose_low`].
pub(crate) fn drawn_nodes_low(
    model: &Model,
    animator: &Animator,
    low: &LowBody,
    drawn: &Drawn,
    tuning: (&HeldBodyTuning, &LeanTuning),
    fist: Option<&Fist>,
    pose: &HeldPose,
) -> Vec<Affine3A> {
    drawn_nodes_low_on(
        model,
        animator,
        low,
        drawn,
        tuning,
        fist,
        (pose, &Ground::NONE),
    )
}

/// [`drawn_nodes_low`] with the elbows resting on `ground`.
///
/// # Panics
/// As [`frame_pose_low`].
pub(crate) fn drawn_nodes_low_on(
    model: &Model,
    animator: &Animator,
    low: &LowBody,
    drawn: &Drawn,
    tuning: (&HeldBodyTuning, &LeanTuning),
    fist: Option<&Fist>,
    (pose, ground): (&HeldPose, &Ground),
) -> Vec<Affine3A> {
    let mut nodes = view_anchor::anchored_nodes(
        model,
        low.animator,
        animator,
        drawn,
        tuning,
        (pose, ground, low.elbow_rest()),
        Some(low.hold()),
    );
    lay_fists_for(model, &mut nodes, fist, low.animator);
    nodes
}
