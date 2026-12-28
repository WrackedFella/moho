//! The body drawn for a low stance: a stock clip held still, its back tilted until the head reaches
//! the eye, with the rifle and arms still placed from the view.

use glam::Affine3A;
use moho_level::Model;
use moho_level::anim::Animator;
use searchlight_rules::prelude::*;

use super::{Drawn, Fist, FramePose, drawn_nodes_held, frame_pose_held_with, idle_animator};
use crate::held_pose::HeldPose;
use crate::tuning::LowStance;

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

/// `model` in the clip of `tuning`, held at time 0, its back tilted and its chest turned, its aim
/// chain on the spine bones it has and the neck taking the opposite share.
///
/// Not yet written: this plays `rifle_idle`.
#[must_use]
pub fn low_animator(model: &Model, _tuning: &LowStance) -> Animator {
    idle_animator(model)
}

/// [`super::frame_pose_held_with`] for a body in a low stance: `low`'s pose with the head bone
/// under the eye by the tuning's drop, the hands on the rifle `animator` holds.
///
/// Not yet written: this poses the standing body.
#[must_use]
pub fn frame_pose_low(
    model: &Model,
    animator: &Animator,
    _low: &LowBody,
    drawn: &Drawn,
    tuning: (&HeldBodyTuning, &LeanTuning),
    fist: Option<&Fist>,
    pose: &HeldPose,
) -> FramePose {
    frame_pose_held_with(model, animator, drawn, tuning, fist, pose)
}

/// [`frame_pose_low`] before the pin: for the observer, whose body stands on the drawn feet.
///
/// Not yet written: this poses the standing body.
pub(crate) fn drawn_nodes_low(
    model: &Model,
    animator: &Animator,
    _low: &LowBody,
    drawn: &Drawn,
    tuning: (&HeldBodyTuning, &LeanTuning),
    fist: Option<&Fist>,
    pose: &HeldPose,
) -> Vec<Affine3A> {
    drawn_nodes_held(model, animator, drawn, tuning, fist, pose)
}
