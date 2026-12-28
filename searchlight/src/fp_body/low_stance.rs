//! The body drawn for a low stance: a stock clip held still, its back tilted until the head reaches
//! the eye, with the rifle and arms still placed from the view.

use glam::Affine3A;
use moho_level::Model;
use moho_level::anim::{AimLink, Animator, ClipPlayer, Playback};
use searchlight_rules::prelude::*;

use super::view_anchor::{self, LowHold};
use super::{AIM_BONES, Drawn, Fist, FramePose, lay_fists_for, node_index};
use crate::held_pose::HeldPose;
use crate::tuning::LowStance;

/// The bone that takes back the spine's aim, so the head stays level.
const NECK: &str = "neck_01";

/// The low body as a frame poses it.
#[derive(Clone, Copy, Debug)]
pub struct LowBody<'a> {
    /// The sim's low-stance animator.
    pub animator: &'a Animator,
    /// How the body is posed.
    pub tuning: &'a LowStance,
    /// How far the stance change has got, in `[0, 1]`: 0 where the rifle sits standing, 1 where it
    /// sits at its crouched place, `tuning.rifle_back` further back.
    pub blend: f32,
}

impl LowBody<'_> {
    fn hold(&self) -> LowHold {
        LowHold {
            drop: self.tuning.head_under_eye,
            back: self.tuning.rifle_back * self.blend.clamp(0.0, 1.0),
        }
    }
}

/// `model` in the clip of `tuning`, held at time 0, its back tilted forward and its chest turned.
/// The spine bones it has share the tilt and the turn equally and the neck takes the opposite of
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
    animator.set_aim_pitch(-tuning.back_tilt);
    animator.set_aim_yaw(tuning.chest_turn);
    animator
}

/// The pose a frame draws for a body in a low stance: `low`'s pose, not bent by the view's pitch,
/// the upper body leaned, and the whole body moved so its head bone sits `low.tuning.head_under_eye`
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
    let nodes = drawn_nodes_low(model, animator, low, drawn, tuning, fist, pose);
    let root = view_anchor::low_root(model, &nodes, drawn, tuning.0, low.hold());
    FramePose { root, nodes }
}

/// [`frame_pose_low`] before the pin: for the observer, whose body stands on the drawn feet.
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
    let mut nodes = view_anchor::anchored_nodes(
        model,
        low.animator,
        animator,
        drawn,
        tuning,
        pose,
        Some(low.hold()),
    );
    lay_fists_for(model, &mut nodes, fist, low.animator);
    nodes
}
