//! Places the arms' hold points from the view instead of the body: the arms' clip is played at a
//! level view and the result is carried with the view's yaw, pitch and lean roll.

use glam::{Affine3A, Quat, Vec3};
use moho_level::Model;
use moho_level::anim::{Animator, Arm, Arms, HandTarget};
use moho_level::humanoid::Bone;
use searchlight_rules::prelude::*;

use crate::held_pose::HeldPose;
use crate::tuning::{ElbowRest, SHIPPED_BODY};

use super::elbow_rest::{Ground, direct_elbows};
use super::work_hand::lay_left_hand;
use super::wrist_bend::{bend_hands, undo_turns};
use super::{Drawn, Held, LEFT_HAND, RIFLE_HAND, bone, lay_lean, node_index, view_forward};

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

/// Where a low body of posed `nodes` stands in the world: [`pinned_root`] with the head bone
/// `low.drop` under the eye instead of at the hold's height.
pub(super) fn low_root(
    model: &Model,
    nodes: &[Affine3A],
    drawn: &Drawn,
    held: &HeldBodyTuning,
    low: LowHold,
) -> Affine3A {
    let under_the_eye = Drawn {
        hold: VerticalHold::Eye { lift: -low.drop },
        ..*drawn
    };
    pinned_root(model, nodes, &under_the_eye, held)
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
pub(super) fn arms(model: &Model) -> Arms {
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

/// How a low body differs from a standing one in where it is pinned and where the rifle sits.
#[derive(Clone, Copy, Debug)]
pub(super) struct LowHold {
    /// How far under the eye the head bone is pinned, in metres.
    pub(super) drop: f32,
    /// How far back from its standing place the rifle sits, in metres, in the view's frame.
    pub(super) back: f32,
    /// How far above the feet's level the left hand's target is least held, in metres, measured
    /// where the hold is carried with a level view; `None` for no clamp.
    pub(super) hand_floor: Option<f32>,
}

/// `hold`, a point in `view`'s frame, with its place raised to `floor` in the world when it is
/// lower, so the target never goes below `floor`; `hold` itself when there is no floor or it is
/// already above it.
fn above_floor(hold: Affine3A, view: Affine3A, floor: Option<f32>) -> Affine3A {
    let Some(floor) = floor else {
        return hold;
    };
    let mut world = view * hold;
    if world.translation.y >= floor {
        return hold;
    }
    world.translation.y = floor;
    view.inverse() * world
}

/// Where `source` holds the left and right hold points when the view is level, in the view's
/// frame: `source` at no pitch and no lean, standing under the eye as it does when the player
/// stands, then lifted by the hold's lift. Standing under the eye means the standing eye height
/// above the floor under it, so the lift is measured from the rifle's standing place, not from the
/// head bone, which stands a little under the eye.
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
    let (standing, lift) = match drawn.hold {
        VerticalHold::Floor => (level, 0.0),
        VerticalHold::Eye { lift } => (
            Drawn {
                feet: level
                    .feet
                    .with_y(level.eye.y - SHIPPED_BODY.standing.eye_height),
                hold: VerticalHold::Floor,
                ..level
            },
            lift,
        ),
    };
    let level_view = view_frame(&level, lean).inverse();
    let lifted = Affine3A::from_translation(Vec3::Y * lift);
    let holds_of = |animator: &Animator| {
        let mut level_source = animator.clone();
        level_source.set_aim_pitch(0.0);
        let pose = level_source.pose(model);
        let nodes = pose.nodes();
        let in_the_world = pinned_root(model, nodes, &standing, held);
        [LEFT_HAND.hold, RIFLE_HAND.hold]
            .map(|name| lifted * level_view * in_the_world * nodes[hold_node(model, name)])
    };
    let with_clip = holds_of(source);
    if source.action().is_none() {
        return with_clip;
    }
    // The clip says where the left hand holds the rifle relative to the right, not where the rifle
    // is: the rifle stays where the body without the action holds it.
    let mut bare = source.clone();
    bare.cancel_action();
    let [_, right] = holds_of(&bare);
    let [left_clip, right_clip] = with_clip;
    [right * right_clip.inverse() * left_clip, right]
}

/// `holds` moved by `pose` in the view's frame: turned about the right hand's hold point, then
/// moved by the pose's offsets, so the right hand stays on the rifle's grip and the left hand moves
/// with the rifle.
pub(super) fn posed_holds([left, right]: [Affine3A; 2], pose: &HeldPose) -> [Affine3A; 2] {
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
///
/// With `low` the body is `animator` as it stands, not pitched with the view, pinned with its head
/// `low.drop` under the eye, and the rifle sits `low.back` further back.
pub(super) fn anchored_nodes(
    model: &Model,
    animator: &Animator,
    source: &Animator,
    drawn: &Drawn,
    (held, lean): (&HeldBodyTuning, &LeanTuning),
    (pose, ground, rest): (Held, &Ground, ElbowRest),
    low: Option<LowHold>,
) -> Vec<Affine3A> {
    let back = Affine3A::from_translation(Vec3::new(0.0, 0.0, -low.map_or(0.0, |low| low.back)));
    let view = view_frame(drawn, lean);
    let [left_hold, right_hold] =
        posed_holds(level_holds(model, source, drawn, held, lean), pose.pose)
            .map(|hold| back * hold);
    let left_hold = lay_left_hand(model, source, pose.work, (right_hold, left_hold));
    // The floor is applied where the hold is carried with a level view, so it keeps a reload's path
    // off the floor and a view looking down, which takes the rifle to the floor, never changes it.
    // At prone low-ready the rifle clears the floor, so the grip is above it and is not moved.
    let level_view = view_frame(
        &Drawn {
            pitch: 0.0,
            lean: Lean::default(),
            ..*drawn
        },
        lean,
    );
    let left_hold = above_floor(
        left_hold,
        level_view,
        low.and_then(|low| low.hand_floor)
            .map(|height| drawn.feet.y + height),
    );
    let in_the_view = [left_hold, right_hold];

    let mut pitched = animator.clone();
    if low.is_none() {
        pitched.set_aim_pitch(body_pitch(drawn.pitch, held));
    }
    let posed = pitched.pose(model);
    let head = bone(model, Bone::Head);
    let mut nodes = posed.nodes().to_vec();
    let laid = lay_lean(model, &mut nodes, head, drawn.lean, lean, low.is_some());
    let world = match low {
        None => pinned_root(model, &nodes, drawn, held),
        Some(low) => low_root(model, &nodes, drawn, held, low),
    };

    let pelvis = bone(model, Bone::Pelvis);
    let [left, right] = in_the_view.map(|local| HandTarget {
        anchor: pelvis,
        offset: posed.nodes()[pelvis].inverse() * laid.inverse() * world.inverse() * view * local,
    });
    let floor = ground.local(world.translation.y);
    let ([left, right], turns) =
        bend_hands(model, posed.nodes(), laid, [left, right], (floor, rest));
    pitched.set_arms(Some(arms(model)));
    pitched.set_hand_targets(Some(left), Some(right));
    pitched.set_hand_weight(1.0);
    direct_elbows(model, &mut pitched, posed.nodes(), laid, floor, rest);
    let mut nodes = pitched.pose(model).nodes().to_vec();
    undo_turns(model, &mut nodes, turns);
    lay_lean(model, &mut nodes, head, drawn.lean, lean, low.is_some());
    nodes
}
