//! The left hand on the rifle while work runs: a reload's stages and the magazine check, and the
//! hand that lets go of them.
//!
//! The clip says where the left hand holds the rifle relative to the right, whatever the rifle's
//! pose. The charge moves the hand from there to the charging handle, pulls it back and returns it;
//! when work ends or changes, the hand eases from where the work had it to where it belongs now.

use std::num::NonZeroU32;

use glam::{Affine3A, Vec3};
use moho_level::Model;
use moho_level::anim::Animator;
use searchlight_rules::Stage;

use super::{
    CheckView, HeldModels, LEFT_HAND, MissingPoint, RIFLE_HAND, ReloadView, node_index,
    play_upper_body_action, reload_clip,
};
use crate::body::{CHECK_CLIP, is_under};
use crate::held_pose::{HeldPose, smoothstep};

/// The rifle's node the charging handle's meshes hang from: the asset contract with the art.
const HANDLE_NODE: &str = "charging_handle";

/// The ticks the hand takes to ease from work it let go of to where it belongs now.
pub const LET_GO_TICKS: u32 = 12;

/// How far the charge pulls the handle back, in metres.
const PULL: f32 = 0.063;

/// How far to the left of the handle the hand starts and ends its charge, in metres.
const OFF_TO_THE_LEFT: f32 = 0.08;

/// The work the left hand does on the rifle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandWork {
    /// A reload's stage, and how far into it.
    Reload(ReloadView),
    /// The magazine check, and how far into it.
    Check(CheckView),
}

impl HandWork {
    /// The ticks the work has run and the ticks it takes.
    #[must_use]
    pub fn progress(self) -> (u32, u32) {
        match self {
            Self::Reload(view) => (view.elapsed, view.ticks),
            Self::Check(view) => (view.elapsed, view.ticks),
        }
    }

    /// Whether the rifle is on its way back from the work: the charge stage or the check, from
    /// 0.75 of its ticks. Remove and seat never return.
    #[must_use]
    pub fn returns(self) -> bool {
        let (elapsed, ticks) = self.progress();
        let returning = match self {
            Self::Reload(view) => view.stage == Stage::Charge,
            Self::Check(_) => true,
        };
        returning && elapsed * 4 >= ticks * 3
    }
}

/// `ticks`, or one for a work of no ticks.
fn at_least_one(ticks: u32) -> NonZeroU32 {
    NonZeroU32::new(ticks).unwrap_or(NonZeroU32::MIN)
}

/// The work the left hand does now, and the work it last let go of with the ticks since: plain
/// sim state, from which a frame works out the hand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LeftHandWork {
    /// The work running now.
    pub now: Option<HandWork>,
    /// The work last let go of, as it ran on the tick before it ended or was cut, and the ticks
    /// since.
    pub let_go: Option<(HandWork, u32)>,
}

/// Where the rifle's charging handle is, in the rifle's own frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChargeHandle {
    place: Vec3,
    /// The rifle's `grip_r` at rest: the rifle's frame from the right hold point's.
    grip: Affine3A,
}

impl ChargeHandle {
    /// The handle of the rifle of `held`: the centre of the bounds of the meshes under its
    /// `charging_handle` node, in the rifle's frame. The node's own origin is at the grip, so its
    /// translation says nothing.
    ///
    /// # Errors
    /// [`MissingPoint`] naming `charging_handle` when the rifle has no such node or no mesh under it.
    pub fn load(held: &HeldModels) -> Result<Self, MissingPoint> {
        let rifle = &*held.rifle;
        let missing = || MissingPoint { node: HANDLE_NODE };
        let handle = node_index(rifle, HANDLE_NODE).ok_or_else(missing)?;
        let grip = rifle
            .node(RIFLE_HAND.grip)
            .ok_or(MissingPoint {
                node: RIFLE_HAND.grip,
            })?
            .rest;
        let corners = rifle
            .meshes()
            .iter()
            .filter(|mesh| is_under(rifle, mesh.node, handle))
            .flat_map(|mesh| {
                let placed = rifle.nodes()[mesh.node].rest;
                mesh.mesh
                    .positions()
                    .iter()
                    .map(move |point| placed.transform_point3(Vec3::from(*point)))
            })
            .fold(None, |corners: Option<(Vec3, Vec3)>, point| {
                Some(corners.map_or((point, point), |(min, max)| {
                    (min.min(point), max.max(point))
                }))
            });
        let (min, max) = corners.ok_or_else(missing)?;
        Ok(Self {
            place: (min + max) / 2.0,
            grip,
        })
    }

    /// The handle's place in the rifle's frame.
    #[must_use]
    pub fn place(&self) -> Vec3 {
        self.place
    }
}

/// How the rifle is held and where the left hand's work is: what a frame draws the rifle and the
/// hands from.
#[derive(Clone, Copy, Debug)]
pub struct Held<'a> {
    /// Where the rifle sits relative to the view.
    pub pose: &'a HeldPose,
    /// The hand's work and the handle it may pull, or `None` for a body with no work to show.
    pub work: Option<(&'a LeftHandWork, &'a ChargeHandle)>,
}

impl<'a> From<&'a HeldPose> for Held<'a> {
    fn from(pose: &'a HeldPose) -> Self {
        Self { pose, work: None }
    }
}

/// Where the charge puts the hand in the rifle's frame at `t` of the stage, and how much of the way
/// from the clip's hold it is there: off to the left of the handle, onto it, back with it, held,
/// and off to the left again, each span smoothstepped.
fn charge_path(handle: Vec3, t: f32) -> (Vec3, f32) {
    let left = Vec3::X * OFF_TO_THE_LEFT;
    let back = -Vec3::Z * PULL;
    if t < 0.35 {
        let share = smoothstep(t / 0.35);
        (handle + left * (1.0 - share), share)
    } else if t < 0.5 {
        (handle + back * smoothstep((t - 0.35) / 0.15), 1.0)
    } else if t < 0.65 {
        (handle + back, 1.0)
    } else {
        let share = smoothstep((t - 0.65) / 0.35);
        (handle + back + left * share, 1.0 - share)
    }
}

/// `from` moved `weight` of the way to `to`: the place by a line, the turn by the shortest arc.
fn blend(from: Affine3A, to: Affine3A, weight: f32) -> Affine3A {
    let (_, from_turn, from_place) = from.to_scale_rotation_translation();
    let (_, to_turn, to_place) = to.to_scale_rotation_translation();
    Affine3A::from_rotation_translation(
        from_turn.slerp(to_turn, weight),
        from_place.lerp(to_place, weight),
    )
}

/// A clone of `animator` with the clip of `work` playing over its upper body as far as the work has
/// run.
pub(super) fn played(model: &Model, animator: &Animator, work: HandWork) -> Animator {
    let (clip, elapsed, ticks) = match work {
        HandWork::Reload(view) => (reload_clip(view.stage), view.elapsed, view.ticks),
        HandWork::Check(view) => (CHECK_CLIP, view.elapsed, view.ticks),
    };
    let mut played = animator.clone();
    play_upper_body_action(model, &mut played, clip, at_least_one(ticks));
    for _ in 0..elapsed {
        played.advance(model, 1.0 / crate::TICK_HZ as f32);
    }
    played
}

/// The left hold point in the frame of the right one, as `animator`'s clip has it, with `work`'s
/// clip playing over it as far as it has run.
fn clip_hold(model: &Model, animator: &Animator, work: HandWork) -> Affine3A {
    let mut played = played(model, animator, work);
    played.set_aim_pitch(0.0);
    let pose = played.pose(model);
    let nodes = pose.nodes();
    let hold = |name: &str| {
        nodes[node_index(model, name)
            .unwrap_or_else(|| panic!("the player body was checked for the point {name}"))]
    };
    hold(RIFLE_HAND.hold).inverse() * hold(LEFT_HAND.hold)
}

/// Where the left hold point belongs in the frame of the right one during `work`, given `clip`, the
/// hold the clip has at that moment: `clip` itself, and through the charge the handle's path
/// blended with it.
fn belongs(handle: &ChargeHandle, work: HandWork, clip: Affine3A) -> Affine3A {
    let HandWork::Reload(ReloadView {
        stage: Stage::Charge,
        elapsed,
        ticks,
    }) = work
    else {
        return clip;
    };
    let (place, share) = charge_path(
        handle.place,
        elapsed as f32 / at_least_one(ticks).get() as f32,
    );
    let (_, turn, _) = handle.grip.to_scale_rotation_translation();
    let onto = Affine3A::from_rotation_translation(
        turn.inverse(),
        handle.grip.inverse().transform_point3(place),
    );
    blend(clip, onto, share)
}

/// Where the left hold point belongs in the rifle's own frame while `left` runs, eased from the
/// work it let go of, with `model`'s `animator` (no action running) as the body the clip plays
/// over. `left` must have work running.
pub(super) fn hand_belongs(
    model: &Model,
    animator: &Animator,
    handle: &ChargeHandle,
    left: &LeftHandWork,
) -> Vec3 {
    let work = left.now.expect("the hand is checked while work runs");
    let clip = clip_hold(model, animator, work);
    let at = eased(model, animator, handle, left, clip);
    handle.grip.transform_point3(at.translation.into())
}

/// The left hold point in the frame of the right one as `left` places it, from `clip`, the hold the
/// body's clip has now: the work let go of moves to the clip's hold over [`LET_GO_TICKS`], and the
/// work then places the hand from that, so the charge's path, which leaves the clip's hold behind,
/// is never off it. `source` is the animator the body is drawn from, for the clip of the work let go
/// of.
fn eased(
    model: &Model,
    source: &Animator,
    handle: &ChargeHandle,
    left: &LeftHandWork,
    clip: Affine3A,
) -> Affine3A {
    let clip = match left.let_go {
        Some((gone, since)) if since < LET_GO_TICKS => {
            let held = belongs(handle, gone, clip_hold(model, source, gone));
            blend(held, clip, smoothstep(since as f32 / LET_GO_TICKS as f32))
        }
        _ => clip,
    };
    left.now.map_or(clip, |work| belongs(handle, work, clip))
}

/// `left`, the left hold point carried with the rifle, moved to where the work puts it: in the
/// frame of `right`, the right hold point, the hand is where `work` says, eased from the work it
/// let go of. `left` stays when there is no work and nothing let go of.
///
/// `source` is the animator the body is drawn from, for the clip of the work let go of.
pub(super) fn lay_left_hand(
    model: &Model,
    source: &Animator,
    work: Option<(&LeftHandWork, &ChargeHandle)>,
    (right, left): (Affine3A, Affine3A),
) -> Affine3A {
    let Some((work, handle)) = work else {
        return left;
    };
    if work.now.is_none() && work.let_go.is_none() {
        return left;
    }
    let clip = right.inverse() * left;
    right * eased(model, source, handle, work, clip)
}
