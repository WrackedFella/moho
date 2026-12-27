//! Places the arms' hold points from the view instead of the body: the arms' clip is played at a
//! level view and the result is carried with the view's yaw, pitch and lean roll.

use glam::{Affine3A, Quat, Vec3};
use moho_level::Model;
use moho_level::anim::{Animator, Arm, Arms, HandTarget};
use moho_level::humanoid::Bone;
use searchlight_rules::prelude::*;

use crate::held_pose::HeldPose;

use super::{Drawn, LEFT_HAND, RIFLE_HAND, bone, lay_lean, node_index, view_forward};

/// The view's frame in the world: X to the view's left, Y up, Z ahead, the origin at the eye, the
/// lean's roll tipping the top toward the right.
fn view_frame(drawn: &Drawn, tuning: &LeanTuning) -> Affine3A {
    let right = Quat::from_rotation_y(drawn.yaw) * -Vec3::X;
    let forward = view_forward(drawn.yaw, drawn.pitch);
    let up = right.cross(forward);
    let (sin, cos) = drawn.lean.roll(tuning).sin_cos();
    Affine3A::from_cols(
        (up * sin - right * cos).into(),
        (up * cos + right * sin).into(),
        forward.into(),
        drawn.eye.into(),
    )
}

/// Where the body of posed `nodes` stands in the world: the drawn yaw and feet, moved so its head
/// bone sits where [`head_spot`] puts it under `drawn.eye`.
pub(super) fn pinned_root(
    model: &Model,
    nodes: &[Affine3A],
    drawn: &Drawn,
    held: &HeldBodyTuning,
) -> Affine3A {
    let standing =
        Affine3A::from_rotation_translation(Quat::from_rotation_y(drawn.yaw), drawn.feet);
    let head = standing.transform_point3(nodes[bone(model, Bone::Head)].translation.into());
    let spot = head_spot(drawn.eye, view_forward(drawn.yaw, drawn.pitch), held);
    Affine3A::from_translation(pin_offset(head, spot, drawn.hold)) * standing
}

/// The index of `model`'s hold point `name`.
fn hold_node(model: &Model, name: &str) -> usize {
    node_index(model, name)
        .unwrap_or_else(|| panic!("the player body was checked for the point {name}"))
}

/// The arm of `model` ending at its hold point `grip`.
fn arm(model: &Model, (upper, lower, hand): (Bone, Bone, Bone), grip: &str) -> Arm {
    Arm {
        upper: bone(model, upper),
        lower: bone(model, lower),
        hand: bone(model, hand),
        grip: hold_node(model, grip),
    }
}

/// Both arms of `model`, each ending at its hold point.
fn arms(model: &Model) -> Arms {
    Arms {
        left: arm(
            model,
            (Bone::UpperArmL, Bone::LowerArmL, Bone::HandL),
            LEFT_HAND.hold,
        ),
        right: arm(
            model,
            (Bone::UpperArmR, Bone::LowerArmR, Bone::HandR),
            RIFLE_HAND.hold,
        ),
    }
}

/// Where `source` holds the left and right hold points when the view is level, in the view's
/// frame: `source` at no pitch, pinned under the eye as at `drawn` with no pitch and no lean.
fn level_holds(
    model: &Model,
    source: &Animator,
    drawn: &Drawn,
    held: &HeldBodyTuning,
    lean: &LeanTuning,
) -> [Affine3A; 2] {
    let level = Drawn {
        pitch: 0.0,
        lean: Lean::default(),
        ..*drawn
    };
    let mut level_source = source.clone();
    level_source.set_aim_pitch(0.0);
    let nodes = level_source.pose(model).nodes().to_vec();
    let in_the_world = pinned_root(model, &nodes, &level, held);
    let level_view = view_frame(&level, lean).inverse();
    [LEFT_HAND.hold, RIFLE_HAND.hold]
        .map(|name| level_view * in_the_world * nodes[hold_node(model, name)])
}

/// `holds` moved by `pose` in the view's frame: turned about the right hand's hold point, then
/// moved by the pose's offsets, so the right hand stays on the rifle's grip and the left hand moves
/// with the rifle.
fn posed_holds([left, right]: [Affine3A; 2], pose: &HeldPose) -> [Affine3A; 2] {
    let grip = Vec3::from(right.translation);
    let turn = Quat::from_rotation_y(pose.yaw)
        * Quat::from_rotation_x(pose.pitch)
        * Quat::from_rotation_z(-pose.roll);
    let about_the_grip = Affine3A::from_translation(Vec3::new(pose.side, -pose.down, -pose.back))
        * Affine3A::from_translation(grip)
        * Affine3A::from_quat(turn)
        * Affine3A::from_translation(-grip);
    [about_the_grip * left, about_the_grip * right]
}

/// The nodes of a clone of `animator` at `drawn.pitch` through the body's pitch limit, the hands
/// reaching the hold points `source` puts them at when the view is level, moved by `pose` and
/// carried with the view, and `drawn.lean` laid over the upper body.
///
/// `source` is the animator whose clip says where the hands hold the rifle; it is not the clip the
/// body plays, so a crouched or prone body can take its hold points from the standing rifle clip.
pub(super) fn anchored_nodes(
    model: &Model,
    animator: &Animator,
    source: &Animator,
    drawn: &Drawn,
    (held, lean): (&HeldBodyTuning, &LeanTuning),
    pose: &HeldPose,
) -> Vec<Affine3A> {
    let in_the_view = posed_holds(level_holds(model, source, drawn, held, lean), pose);

    let mut pitched = animator.clone();
    pitched.set_aim_pitch(body_pitch(drawn.pitch, held));
    let posed = pitched.pose(model);
    let head = bone(model, Bone::Head);
    let mut nodes = posed.nodes().to_vec();
    let laid = lay_lean(model, &mut nodes, head, drawn.lean, lean);
    let world = pinned_root(model, &nodes, drawn, held);

    let pelvis = bone(model, Bone::Pelvis);
    let view = view_frame(drawn, lean);
    let [left, right] = in_the_view.map(|local| HandTarget {
        anchor: pelvis,
        offset: posed.nodes()[pelvis].inverse() * laid.inverse() * world.inverse() * view * local,
    });
    pitched.set_arms(Some(arms(model)));
    pitched.set_hand_targets(Some(left), Some(right));
    pitched.set_hand_weight(1.0);
    let mut nodes = pitched.pose(model).nodes().to_vec();
    lay_lean(model, &mut nodes, head, drawn.lean, lean);
    nodes
}
