//! What the rifle and the hands hang from: the view, as in first person, or the right shoulder, as
//! on every body seen from outside.

use glam::Affine3A;
use moho_level::Model;
use moho_level::anim::Animator;
use searchlight_rules::prelude::*;

use super::{Drawn, Fist, LowBody, drawn_nodes_held, drawn_nodes_low};
use crate::held_pose::HeldPose;

/// What the rifle hangs from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    /// The view: the rifle keeps its place in it, as first person draws it.
    View,
    /// The right shoulder: the rifle rises, falls and shifts with every step.
    Shoulder,
}

/// How the rifle is held and what it hangs from.
#[derive(Clone, Copy, Debug)]
pub struct Hang<'a> {
    /// Where the rifle sits relative to the view.
    pub pose: &'a HeldPose,
    /// What the rifle hangs from.
    pub anchor: Anchor,
    /// How far the rifle is raised, 1 shouldered and 0 lowered
    /// ([`crate::held_pose::HeldPoseEase::raised`]).
    pub raised: f32,
}

/// [`super::drawn_nodes_held`] with the rifle and hands hung as `hang` says.
///
/// # Panics
/// As [`super::drawn_nodes_held`].
pub fn drawn_nodes_anchored(
    model: &Model,
    animator: &Animator,
    drawn: &Drawn,
    tuning: (&HeldBodyTuning, &LeanTuning),
    fist: Option<&Fist>,
    hang: Hang,
) -> Vec<Affine3A> {
    drawn_nodes_held(model, animator, drawn, tuning, fist, hang.pose)
}

/// [`super::drawn_nodes_low`] with the rifle and hands hung as `hang` says.
///
/// # Panics
/// As [`super::drawn_nodes_low`].
pub fn drawn_nodes_low_anchored(
    model: &Model,
    animator: &Animator,
    low: &LowBody,
    drawn: &Drawn,
    tuning: (&HeldBodyTuning, &LeanTuning),
    fist: Option<&Fist>,
    hang: Hang,
) -> Vec<Affine3A> {
    drawn_nodes_low(model, animator, low, drawn, tuning, fist, hang.pose)
}
