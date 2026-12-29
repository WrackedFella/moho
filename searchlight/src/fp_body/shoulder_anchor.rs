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

use super::view_anchor::{arms, posed_holds};
use super::{
    Drawn, Fist, LEFT_HAND, LowBody, RIFLE_HAND, aim_chain, bone, clip_name, drawn_nodes_held,
    drawn_nodes_low, lay_fists_for, lay_lean, node_index,
};
use crate::body::is_under;
use crate::held_pose::HeldPose;
use crate::tuning::SHIPPED_CHEST_SHARE;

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
    match hang.anchor {
        Anchor::View => drawn_nodes_held(model, animator, drawn, tuning, fist, hang.pose),
        Anchor::Shoulder => {
            let mut nodes = hung_from_shoulder(model, animator, None, drawn, tuning, hang);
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
    match hang.anchor {
        Anchor::View => drawn_nodes_low(model, animator, low, drawn, tuning, fist, hang.pose),
        Anchor::Shoulder => {
            let mut nodes = hung_from_shoulder(model, animator, Some(low), drawn, tuning, hang);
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

/// `source` pitched to `aim_pitch`, its chest turned back to the stance's angle plus
/// `1 - (1 - chest share) × raised` of the clip's twist past it, through yaw shares on the spine
/// bones alone, never the neck.
fn steadied(model: &Model, source: &Animator, aim_pitch: f32, raised: f32) -> Steadied {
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
    let stance = source.aim_yaw();
    let swing = twist_past_rest(model, chest, alone.pose(model).nodes()[chest]) - stance;
    let rifle_yaw = (1.0 - raised) * swing;
    let share = 1.0 - (1.0 - SHIPPED_CHEST_SHARE) * raised;
    if share >= 1.0 {
        return Steadied {
            body: plain,
            nodes: plain_nodes,
            chest_turn: None,
            rifle_yaw,
        };
    }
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
/// `source` with its base on `rifle_idle` at time 0 and its running action kept, so a reload or a
/// check moves the rifle and the left hand as in first person. A low body takes the place the
/// low stance's rule gives the hold points.
fn still_holds(
    model: &Model,
    source: &Animator,
    low: Option<&LowBody>,
    drawn: &Drawn,
    tuning: (&HeldBodyTuning, &LeanTuning),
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
        None => still.pose(model).nodes().to_vec(),
        Some(low) => {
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

/// The nodes of the body with its hold points at the posed right shoulder plus the still pose's
/// offset, turned by the aim and moved by `hang.pose`, the arms solved to them and the lean laid
/// over the upper body.
fn hung_from_shoulder(
    model: &Model,
    source: &Animator,
    low: Option<&LowBody>,
    drawn: &Drawn,
    tuning @ (held, lean): (&HeldBodyTuning, &LeanTuning),
    hang: Hang,
) -> Vec<Affine3A> {
    let Steadied {
        mut body,
        nodes: mut posed,
        chest_turn,
        rifle_yaw,
    } = match low {
        None => steadied(model, source, body_pitch(drawn.pitch, held), hang.raised),
        Some(low) => Steadied {
            body: low.animator.clone(),
            nodes: low.animator.pose(model).nodes().to_vec(),
            chest_turn: None,
            rifle_yaw: 0.0,
        },
    };
    let (head, pelvis) = (bone(model, Bone::Head), bone(model, Bone::Pelvis));
    let keep_height = low.is_some();

    restore_head(model, &mut posed, chest_turn);
    let pelvis_posed = posed[pelvis];
    let laid = lay_lean(model, &mut posed, head, drawn.lean, lean, keep_height);
    let shoulder = Vec3::from(posed[bone(model, Bone::UpperArmR)].translation);

    let (still_shoulder, still) = still_holds(model, source, low, drawn, tuning);
    let from_shoulder = Affine3A::from_translation(-still_shoulder);
    let aim = Quat::from_rotation_y(rifle_yaw) * Quat::from_rotation_x(-drawn.pitch);
    let aim_frame = Affine3A::from_rotation_translation(aim, shoulder);
    let [left, right] = posed_holds(still.map(|hold| from_shoulder * hold), hang.pose)
        .map(|hold| pelvis_posed.inverse() * laid.inverse() * aim_frame * hold);

    body.set_arms(Some(arms(model)));
    body.set_hand_targets(
        Some(HandTarget {
            anchor: pelvis,
            offset: left,
        }),
        Some(HandTarget {
            anchor: pelvis,
            offset: right,
        }),
    );
    body.set_hand_weight(1.0);
    let mut nodes = body.pose(model).nodes().to_vec();
    restore_head(model, &mut nodes, chest_turn);
    lay_lean(model, &mut nodes, head, drawn.lean, lean, keep_height);
    nodes
}
