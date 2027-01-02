//! What the rifle and the hands hang from: the view, as in first person, or the right shoulder, as
//! on every body seen from outside.
//!
//! From the shoulder the stock follows every step and the barrel points where the character aims.
//! The chest is steady while the rifle is raised, so the rifle does not shake with the clip's
//! twist; as the rifle lowers the chest's swing returns and the lowered rifle turns with it.

use glam::{Affine3A, Quat, Vec3};
use moho_level::Model;
use moho_level::anim::{AimLink, Animator, HandTarget, Playback};
use moho_level::humanoid::Bone;
use searchlight_rules::prelude::*;

use super::elbow_rest::{Ground, direct_elbows};
use super::low_stance::drawn_nodes_low_on;
use super::view_anchor::{arms, posed_holds};
use super::work_hand::lay_left_hand;
use super::wrist_bend::{bend_hands, undo_turns};
use super::{
    ChargeHandle, Drawn, Fist, Held, LEFT_HAND, LeftHandWork, LowBody, RIFLE_HAND, aim_chain, bone,
    clip_name, drawn_nodes_held, drawn_nodes_low, lay_fists_for, lay_lean, node_index,
};
use crate::body::is_under;
use crate::held_pose::HeldPose;
use crate::tuning::{SHIPPED_CHEST_SHARE, SHIPPED_ELBOW_REST};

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
    /// ([`crate::held_pose::HeldPoseEase::raised`]). The `View` anchor ignores it.
    pub raised: f32,
    /// The left hand's work and the handle it may pull, or `None` for a body with no work to show.
    pub work: Option<(&'a LeftHandWork, &'a ChargeHandle)>,
}

/// [`super::drawn_nodes_held`] with the rifle and hands hung as `hang` says. From the shoulder the
/// body is posed standing at the drawn yaw's frame: the nodes are in the body's own frame and
/// nothing reads `drawn.eye` or the pin.
///
/// # Panics
/// As [`super::drawn_nodes_held`], and when `model` lacks the `rifle_idle` clip.
pub fn drawn_nodes_anchored(
    model: &Model,
    animator: &Animator,
    drawn: &Drawn,
    tuning: (&HeldBodyTuning, &LeanTuning),
    fist: Option<&Fist>,
    hang: Hang,
) -> Vec<Affine3A> {
    drawn_nodes_anchored_with(model, animator, drawn, tuning, fist, (hang, None))
}

/// [`drawn_nodes_anchored`] with `still`, the body's [`StillHolds`] worked out once at load, when
/// there is one: a body with no running action takes its still pose from it instead of posing it
/// again, and one with an action takes its stance from it. The nodes are the same either way.
///
/// # Panics
/// As [`drawn_nodes_anchored`].
pub fn drawn_nodes_anchored_with(
    model: &Model,
    animator: &Animator,
    drawn: &Drawn,
    tuning: (&HeldBodyTuning, &LeanTuning),
    fist: Option<&Fist>,
    (hang, still): (Hang, Option<&StillHolds>),
) -> Vec<Affine3A> {
    match hang.anchor {
        Anchor::View => drawn_nodes_held(
            model,
            animator,
            drawn,
            tuning,
            fist,
            Held {
                pose: hang.pose,
                work: hang.work,
            },
        ),
        Anchor::Shoulder => {
            let mut nodes = hung_from_shoulder(model, animator, None, drawn, tuning, (hang, still));
            lay_fists_for(model, &mut nodes, fist, animator);
            nodes
        }
    }
}

/// [`super::drawn_nodes_low`] with the rifle and hands hung as `hang` says. From the shoulder the
/// rifle sits where the low stance's rule puts the hold points at `low.place`, from the shoulder
/// of the low body.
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
    drawn_nodes_low_anchored_on(
        model,
        animator,
        low,
        drawn,
        tuning,
        (fist, hang, &Ground::NONE),
    )
}

/// [`drawn_nodes_low_anchored`] with the elbows resting on `ground` where the rifle hangs from the
/// view.
///
/// # Panics
/// As [`drawn_nodes_low_anchored`].
pub(crate) fn drawn_nodes_low_anchored_on(
    model: &Model,
    animator: &Animator,
    low: &LowBody,
    drawn: &Drawn,
    tuning: (&HeldBodyTuning, &LeanTuning),
    (fist, hang, ground): (Option<&Fist>, Hang, &Ground),
) -> Vec<Affine3A> {
    match hang.anchor {
        Anchor::View => drawn_nodes_low_on(
            model,
            animator,
            low,
            drawn,
            tuning,
            fist,
            (
                Held {
                    pose: hang.pose,
                    work: hang.work,
                },
                ground,
            ),
        ),
        Anchor::Shoulder => {
            let mut nodes =
                hung_from_shoulder(model, animator, Some(low), drawn, tuning, (hang, None));
            lay_fists_for(model, &mut nodes, fist, low.animator);
            nodes
        }
    }
}

/// The body to pose and what the rifle needs from the steadying.
struct Steadied {
    /// The animator to pose the body with.
    body: Animator,
    /// `body` posed, before the arms and the lean.
    nodes: Vec<Affine3A>,
    /// The turn the chest got from the clip's pose, which the head gives back.
    chest_turn: Option<Quat>,
    /// How far, about the vertical, the lowered rifle turns with the chest, in radians.
    rifle_yaw: f32,
}

/// The twist about the vertical, in radians, of the chest bone `chest` posed at `at` past its rest
/// rotation: how `Animator::set_aim_yaw` measures the clip's own twist, so a chest bone that
/// rests twisted is held out the same way.
fn twist_past_rest(model: &Model, chest: usize, at: Affine3A) -> f32 {
    let clip = at.to_scale_rotation_translation().1;
    let rest = model.nodes()[chest].rest.to_scale_rotation_translation().1;
    let delta = clip * rest.conjugate();
    let (w, y) = if delta.w < 0.0 {
        (-delta.w, -delta.y)
    } else {
        (delta.w, delta.y)
    };
    2.0 * y.atan2(w)
}

/// The chest's twist past its rest in `rifle_idle` at time 0, level, with no action running: the
/// turn the standing pose gives the chest, in radians, which a raised rifle keeps. 0 for a model
/// without an aim chain.
fn stance_of(model: &Model, source: &Animator) -> f32 {
    let Some(chest) = aim_chain(model).iter().map(|link| link.node).max() else {
        return 0.0;
    };
    let idle = clip_name(HeldClip::Idle);
    let mut still = source.clone();
    still.cancel_action();
    still
        .base_mut()
        .play(model, idle, Playback::Loop)
        .unwrap_or_else(|error| panic!("the body was checked for {idle}: {error}"));
    still.set_aim_pitch(0.0);
    still.set_aim_yaw(0.0);
    twist_past_rest(model, chest, still.pose(model).nodes()[chest])
}

/// `source` pitched to `aim_pitch`, its chest turned back to `stance` plus
/// `1 - (1 - chest share) × raised` of the clip's twist past it, through yaw shares on the spine
/// bones alone, never the neck. Every `raised`, the lowered rifle's too, poses the body this way,
/// so the pose does not jump as the rifle finishes lowering.
fn steadied(
    model: &Model,
    source: &Animator,
    aim_pitch: f32,
    (raised, stance): (f32, f32),
) -> Steadied {
    let mut plain = source.clone();
    plain.set_aim_pitch(aim_pitch);
    let plain_nodes = plain.pose(model).nodes().to_vec();
    let chain = aim_chain(model);
    let Some(chest) = chain.iter().map(|link| link.node).max() else {
        return Steadied {
            body: plain,
            nodes: plain_nodes,
            chest_turn: None,
            rifle_yaw: 0.0,
        };
    };
    let raised = raised.clamp(0.0, 1.0);
    let mut alone = source.clone();
    alone.cancel_action();
    alone.set_aim_pitch(0.0);
    let swing = twist_past_rest(model, chest, alone.pose(model).nodes()[chest]) - stance;
    let rifle_yaw = (1.0 - raised) * swing;
    let share = 1.0 - (1.0 - SHIPPED_CHEST_SHARE) * raised;
    let mut steady = plain.clone();
    steady.set_aim_chain(chain.iter().map(|link| AimLink {
        yaw_share: link.pitch_share,
        ..*link
    }));
    steady.set_aim_yaw(stance + share * swing);
    let steady_nodes = steady.pose(model).nodes().to_vec();
    let turn_of = |nodes: &[Affine3A]| nodes[chest].to_scale_rotation_translation().1;
    Steadied {
        chest_turn: Some(turn_of(&steady_nodes) * turn_of(&plain_nodes).inverse()),
        body: steady,
        nodes: steady_nodes,
        rifle_yaw,
    }
}

/// Gives `nodes`' head, the neck and everything under it, the direction it had before the chest
/// turned by `chest_turn`: turned back about the neck's origin.
fn restore_head(model: &Model, nodes: &mut [Affine3A], chest_turn: Option<Quat>) {
    let Some(turn) = chest_turn else {
        return;
    };
    let neck = bone(model, Bone::Neck);
    let pivot = Vec3::from(nodes[neck].translation);
    let back = Affine3A::from_translation(pivot)
        * Affine3A::from_quat(turn.inverse())
        * Affine3A::from_translation(-pivot);
    for (index, node) in nodes.iter_mut().enumerate() {
        if is_under(model, index, neck) {
            *node = back * *node;
        }
    }
}

/// The right shoulder and both hold points, `[left, right]`, in the still pose at a level view:
/// `source` with its base on `rifle_idle` at time 0. A running action keeps the left hand where
/// its clip holds the rifle relative to the right, but does not move the rifle or the right hand.
/// A low body takes the place the low stance's rule gives the hold points.
fn still_holds(
    model: &Model,
    source: &Animator,
    low: Option<(&LowBody, &Drawn, (&HeldBodyTuning, &LeanTuning))>,
) -> (Vec3, [Affine3A; 2]) {
    let idle = clip_name(HeldClip::Idle);
    let mut still = source.clone();
    still
        .base_mut()
        .play(model, idle, Playback::Loop)
        .unwrap_or_else(|error| panic!("the body was checked for {idle}: {error}"));
    still.set_aim_pitch(0.0);
    still.set_aim_yaw(0.0);
    let nodes = match low {
        None => {
            // The clip says where the left hand holds the rifle relative to the right, not where
            // the rifle is: the shoulder and the right hold are the body's without the action.
            let with_clip = still.pose(model).nodes().to_vec();
            if still.action().is_none() {
                with_clip
            } else {
                still.cancel_action();
                let mut bare = still.pose(model).nodes().to_vec();
                let hold = |nodes: &[Affine3A], name: &str| {
                    nodes[node_index(model, name).unwrap_or_else(|| {
                        panic!("the player body was checked for the point {name}")
                    })]
                };
                let (right, left) = (
                    hold(&with_clip, RIFLE_HAND.hold),
                    hold(&with_clip, LEFT_HAND.hold),
                );
                let bare_right = hold(&bare, RIFLE_HAND.hold);
                let left_index = node_index(model, LEFT_HAND.hold)
                    .unwrap_or_else(|| panic!("the player body was checked for the point hold_l"));
                bare[left_index] = bare_right * right.inverse() * left;
                bare
            }
        }
        Some((low, drawn, tuning)) => {
            let level = Drawn {
                pitch: 0.0,
                lean: Lean::default(),
                ..*drawn
            };
            drawn_nodes_low(
                model,
                &still,
                low,
                &level,
                tuning,
                None,
                &HeldPose::SHOULDERED,
            )
        }
    };
    let hold = |name: &str| {
        nodes[node_index(model, name)
            .unwrap_or_else(|| panic!("the player body was checked for the point {name}"))]
    };
    (
        Vec3::from(nodes[bone(model, Bone::UpperArmR)].translation),
        [hold(LEFT_HAND.hold), hold(RIFLE_HAND.hold)],
    )
}

/// What a standing body's still pose gives the rifle and the hands, worked out once from the
/// model when the body is loaded: the right shoulder, both hold points `[left, right]` at a level
/// view with no action running, and the stance's angle. It depends on the model alone, so the
/// body drawn from it is still a pure function of the simulation's state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StillHolds {
    shoulder: Vec3,
    holds: [Affine3A; 2],
    stance: f32,
}

impl StillHolds {
    /// The still pose of `model` standing in `rifle_idle`.
    ///
    /// # Panics
    /// When `model` lacks `rifle_idle`, or the holds the player body was checked for.
    #[must_use]
    pub fn load(model: &Model) -> Self {
        let idle = super::idle_animator(model);
        let (shoulder, holds) = still_holds(model, &idle, None);
        Self {
            shoulder,
            holds,
            stance: stance_of(model, &idle),
        }
    }
}

/// The nodes of the body with its hold points at the posed right shoulder plus the still pose's
/// offset, turned by the aim and moved by `hang.pose`, the arms solved to them and the lean laid
/// over the upper body. A standing body with no running action takes the still pose from `still`
/// when it is given; every other body works it out.
fn hung_from_shoulder(
    model: &Model,
    source: &Animator,
    low: Option<&LowBody>,
    drawn: &Drawn,
    tuning @ (held, lean): (&HeldBodyTuning, &LeanTuning),
    (hang, stored): (Hang, Option<&StillHolds>),
) -> Vec<Affine3A> {
    let Steadied {
        mut body,
        nodes: mut posed,
        chest_turn,
        rifle_yaw,
    } = match low {
        None => {
            let stance = stored.map_or_else(|| stance_of(model, source), |stored| stored.stance);
            steadied(
                model,
                source,
                body_pitch(drawn.pitch, held),
                (hang.raised, stance),
            )
        }
        Some(low) => Steadied {
            body: low.animator.clone(),
            nodes: low.animator.pose(model).nodes().to_vec(),
            chest_turn: None,
            rifle_yaw: 0.0,
        },
    };
    let (head, pelvis) = (bone(model, Bone::Head), bone(model, Bone::Pelvis));
    let keep_height = low.is_some();

    let unsolved = posed.clone();
    restore_head(model, &mut posed, chest_turn);
    let pelvis_posed = posed[pelvis];
    let laid = lay_lean(model, &mut posed, head, drawn.lean, lean, keep_height);
    let shoulder = Vec3::from(posed[bone(model, Bone::UpperArmR)].translation);

    let (still_shoulder, still) = match (stored, low, source.action()) {
        (Some(stored), None, None) => (stored.shoulder, stored.holds),
        _ => still_holds(model, source, low.map(|low| (low, drawn, tuning))),
    };
    let from_shoulder = Affine3A::from_translation(-still_shoulder);
    let aim = Quat::from_rotation_y(rifle_yaw) * Quat::from_rotation_x(-drawn.pitch);
    let aim_frame = Affine3A::from_rotation_translation(aim, shoulder);
    let [left, right] = posed_holds(still.map(|hold| from_shoulder * hold), hang.pose);
    let left = lay_left_hand(model, source, hang.work, (right, left));
    let [left, right] =
        [left, right].map(|hold| pelvis_posed.inverse() * laid.inverse() * aim_frame * hold);

    let rest = low.map_or(SHIPPED_ELBOW_REST, LowBody::elbow_rest);
    let ([left, right], turns) = bend_hands(
        model,
        &unsolved,
        laid,
        [left, right].map(|offset| HandTarget {
            anchor: pelvis,
            offset,
        }),
        ([None; 2], rest),
    );
    body.set_arms(Some(arms(model)));
    body.set_hand_targets(Some(left), Some(right));
    body.set_hand_weight(1.0);
    direct_elbows(model, &mut body, &unsolved, laid, [None; 2], rest);
    let mut nodes = body.pose(model).nodes().to_vec();
    undo_turns(model, &mut nodes, turns);
    restore_head(model, &mut nodes, chest_turn);
    lay_lean(model, &mut nodes, head, drawn.lean, lean, keep_height);
    nodes
}
