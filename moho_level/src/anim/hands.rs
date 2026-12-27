//! Hands on a held item: after the clip, the aim and the feet pose a humanoid, each arm reaches
//! its hand target, a point anchored to a posed node.

use glam::{Affine3A, Mat3A, Quat, Vec3};

use crate::Model;
use crate::anim::Pose;
use crate::anim::limb::{ARM, at, mark_subtree, move_marked, reach, reach_toward};

/// One arm's node indices into [`Model::nodes`], resolved once by the game.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arm {
    /// The shoulder node: the arm's root, whose origin is the shoulder joint.
    pub upper: usize,
    /// The elbow node: a child of `upper`.
    pub lower: usize,
    /// The wrist node: a child of `lower`.
    pub hand: usize,
    /// The node whose global meets the target: a child of `hand`, or `hand` itself.
    pub grip: usize,
}

/// Both arms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arms {
    /// The arm reaching the first of the two targets.
    pub left: Arm,
    /// The arm reaching the second of the two targets.
    pub right: Arm,
}

/// Where one grip point should be: `anchor`'s posed global times `offset`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HandTarget {
    /// The node the target rides, an index into [`Model::nodes`].
    pub anchor: usize,
    /// The target's transform in the anchor's frame; rigid, with no scale.
    pub offset: Affine3A,
}

/// `pose` with each targeted hand's grip on its target; see [`crate::anim::Animator::pose`]
/// for the contract.
///
/// With no target, or a `weight` of exactly 0, the pose comes back untouched. Both target
/// globals are resolved on `pose` before either arm moves, so a target anchored inside one arm
/// does not follow the other's reach.
///
/// An arm with an elbow direction (in the model's frame, any length) turns about its
/// shoulder-to-hand line to put the elbow there, by `weight` of the way; an arm without one
/// reaches as ever. A direction on an arm with no target does nothing.
///
/// # Panics
/// When an arm's or a target's node index is not a node of `model`.
pub(crate) fn grip(
    model: &Model,
    pose: Pose,
    arms: &Arms,
    targets: [Option<HandTarget>; 2],
    elbows: [Option<Vec3>; 2],
    weight: f32,
) -> Pose {
    if weight == 0.0 || targets.iter().all(Option::is_none) {
        return pose;
    }
    let globals = targets.map(|target| target.map(|t| pose.nodes[t.anchor] * t.offset));
    let mut nodes = pose.nodes;
    let mut mask = vec![false; nodes.len()];

    for (arm, goal, elbow) in [
        (&arms.right, globals[1], elbows[1]),
        (&arms.left, globals[0], elbows[0]),
    ] {
        if let Some(goal) = goal {
            reach_arm(model, &mut nodes, &mut mask, arm, &goal, elbow, weight);
        }
    }
    Pose::new(nodes)
}

/// Reach one arm of `nodes` toward the target global `goal` at `weight`.
fn reach_arm(
    model: &Model,
    nodes: &mut [Affine3A],
    mask: &mut [bool],
    arm: &Arm,
    goal: &Affine3A,
    elbow: Option<Vec3>,
    weight: f32,
) {
    let (wrist, grip) = (at(nodes, arm.hand), at(nodes, arm.grip));
    // Globals carry their ancestors' scale, which `Quat::from_mat3a` would read as rotation.
    let (_, clip_turn, _) = nodes[arm.grip].to_scale_rotation_translation();
    let (_, target_turn, _) = goal.to_scale_rotation_translation();
    let turn = Quat::IDENTITY.slerp(target_turn * clip_turn.inverse(), weight);
    let grip_goal = grip.lerp(Vec3::from(goal.translation), weight);
    let wrist_goal = grip_goal - turn * (grip - wrist);
    let dropped_hand = nodes[arm.hand];

    let joints = [arm.upper, arm.lower, arm.hand];
    let new_wrist = match elbow {
        Some(toward) => reach_toward(
            model,
            nodes,
            mask,
            joints,
            wrist_goal,
            ARM,
            (toward, weight),
        ),
        None => reach(model, nodes, mask, joints, wrist_goal, ARM),
    };

    mark_subtree(model, arm.hand, mask);
    let turned_hand = Affine3A {
        matrix3: Mat3A::from_quat(turn) * dropped_hand.matrix3,
        translation: new_wrist.into(),
    };
    move_marked(nodes, mask, turned_hand * nodes[arm.hand].inverse());
}

#[cfg(test)]
mod tests {
    use glam::{Affine3A, Quat, Vec3};
    use proptest::prelude::*;

    use super::{Arm, Arms, HandTarget, grip};
    use crate::anim::Pose;
    use crate::{Model, ModelNode};

    const CHEST: usize = 0;
    const LEFT: Arm = Arm {
        upper: 1,
        lower: 2,
        hand: 3,
        grip: 4,
    };
    const RIGHT: Arm = Arm {
        upper: 5,
        lower: 6,
        hand: 7,
        grip: 8,
    };

    fn arms() -> Arms {
        Arms {
            left: LEFT,
            right: RIGHT,
        }
    }

    /// A chest over two bent arms of unequal segments (0.2693 m upper, 0.2550 m lower) and a
    /// grip 0.08 m ahead of each wrist.
    fn rig() -> (Model, Pose) {
        let at = |x: f32, y: f32, z: f32| Affine3A::from_translation(Vec3::new(x, y, z));
        let rests = [
            at(0.0, 1.0, 0.0),
            at(-0.1, 1.3, 0.0),
            at(-0.1, 1.05, 0.1),
            at(-0.15, 0.85, -0.05),
            at(-0.15, 0.85, 0.03),
            at(0.1, 1.3, 0.0),
            at(0.1, 1.05, 0.1),
            at(0.15, 0.85, -0.05),
            at(0.15, 0.85, 0.03),
        ];
        let parents = [
            None,
            Some(0),
            Some(1),
            Some(2),
            Some(3),
            Some(0),
            Some(5),
            Some(6),
            Some(7),
        ];
        let nodes = rests
            .iter()
            .zip(parents)
            .map(|(&rest, parent)| ModelNode {
                name: None,
                parent,
                local: parent.map_or(rest, |p: usize| rests[p].inverse() * rest),
                rest,
            })
            .collect();
        (
            Model::for_tests(nodes, Vec::new()),
            Pose::new(rests.to_vec()),
        )
    }

    fn origin(pose: &Pose, node: usize) -> Vec3 {
        Vec3::from(pose.nodes()[node].translation)
    }

    fn length(pose: &Pose, parent: usize, child: usize) -> f32 {
        origin(pose, parent).distance(origin(pose, child))
    }

    fn rotation() -> impl Strategy<Value = Quat> {
        prop::array::uniform4(-1.0_f32..1.0)
            .prop_filter("a rotation has a direction", |q| {
                Vec3::new(q[0], q[1], q[2]).length_squared() + q[3] * q[3] > 1e-3
            })
            .prop_map(|q| Quat::from_xyzw(q[0], q[1], q[2], q[3]).normalize())
    }

    fn point() -> impl Strategy<Value = Vec3> {
        prop_oneof![
            4 => prop::array::uniform3(-3.0_f32..3.0).prop_map(Vec3::from),
            // Within the unreachable inner ball around the left shoulder.
            1 => prop::array::uniform3(-0.05_f32..0.05)
                .prop_map(|d| Vec3::new(-0.1, 1.3, 0.0) + Vec3::from(d)),
            // The grip goal exactly on the shoulder.
            1 => Just(Vec3::new(-0.1, 1.3, 0.0)),
        ]
    }

    fn hand() -> impl Strategy<Value = (Vec3, Quat)> {
        (point(), rotation())
    }

    proptest! {
        #[test]
        fn any_finite_target_keeps_arm_lengths_and_finite_nodes(
            weight in 0.001_f32..=1.0,
            left in hand(),
            right in prop::option::of(hand()),
        ) {
            let (model, clip) = rig();
            let target = |(point, turn): (Vec3, Quat)| HandTarget {
                anchor: CHEST,
                offset: Affine3A::from_rotation_translation(turn, point),
            };
            let targets = [Some(target(left)), right.map(target)];

            let held = grip(&model, clip.clone(), &arms(), targets, [None; 2], weight);

            for node in held.nodes() {
                prop_assert!(node.to_cols_array().iter().all(|v| v.is_finite()), "{node:?}");
            }
            for arm in [LEFT, RIGHT] {
                for (parent, child) in [(arm.upper, arm.lower), (arm.lower, arm.hand), (arm.hand, arm.grip)] {
                    let (was, is) = (length(&clip, parent, child), length(&held, parent, child));
                    prop_assert!((was - is).abs() <= 1e-3, "{parent}->{child}: {was} != {is}");
                }
                prop_assert!(
                    origin(&held, arm.upper).abs_diff_eq(origin(&clip, arm.upper), 1e-5),
                    "the shoulder moved"
                );
            }
        }

        #[test]
        fn any_reachable_target_is_met_at_full_weight(
            near in prop::array::uniform3(-0.6_f32..0.6),
            turn in rotation(),
        ) {
            let (model, clip) = rig();
            let goal = origin(&clip, LEFT.upper) + Vec3::from(near);
            // The clip grip faces the identity, so the whole turn is the target's.
            let wrist_goal = goal - turn * (origin(&clip, LEFT.grip) - origin(&clip, LEFT.hand));
            let (upper, lower) = (length(&clip, LEFT.upper, LEFT.lower), length(&clip, LEFT.lower, LEFT.hand));
            let wanted = wrist_goal.distance(origin(&clip, LEFT.upper));
            prop_assume!(wanted >= (upper - lower).abs() + 1e-3 && wanted <= upper + lower - 1e-3);
            let target = HandTarget {
                anchor: CHEST,
                offset: Affine3A::from_rotation_translation(turn, goal - origin(&clip, CHEST)),
            };

            let held = grip(
                &model,
                clip.clone(),
                &arms(),
                [Some(target), None],
                [None; 2],
                1.0,
            );

            let at = origin(&held, LEFT.grip);
            prop_assert!(at.distance(goal) <= 1e-3, "grip {at} != {goal}");
        }
    }

    #[test]
    fn a_wrist_goal_on_the_shoulder_or_at_full_extension_keeps_finite_nodes_and_lengths() {
        let (model, clip) = rig();
        let shoulder = origin(&clip, LEFT.upper);
        let grip_offset = origin(&clip, LEFT.grip) - origin(&clip, LEFT.hand);
        let (upper, lower) = (
            length(&clip, LEFT.upper, LEFT.lower),
            length(&clip, LEFT.lower, LEFT.hand),
        );
        let along = Vec3::new(1.0, -1.0, 0.5).normalize();
        let cases = [
            ("on the shoulder", shoulder, (upper - lower).abs()),
            (
                "at full extension",
                shoulder + along * (upper + lower),
                upper + lower,
            ),
        ];

        for (what, wrist_goal, wrist_distance) in cases {
            let goal = wrist_goal + grip_offset;
            let target = HandTarget {
                anchor: CHEST,
                offset: Affine3A::from_translation(goal - origin(&clip, CHEST)),
            };

            let held = grip(
                &model,
                clip.clone(),
                &arms(),
                [Some(target), None],
                [None; 2],
                1.0,
            );

            for node in held.nodes() {
                assert!(
                    node.to_cols_array().iter().all(|v| v.is_finite()),
                    "{what}: {node:?}"
                );
            }
            for (parent, child) in [
                (LEFT.upper, LEFT.lower),
                (LEFT.lower, LEFT.hand),
                (LEFT.hand, LEFT.grip),
            ] {
                let (was, is) = (length(&clip, parent, child), length(&held, parent, child));
                assert!(
                    (was - is).abs() <= 1e-3,
                    "{what}: {parent}->{child}: {was} != {is}"
                );
            }
            let at = length(&held, LEFT.upper, LEFT.hand);
            assert!(
                (at - wrist_distance).abs() <= 1e-3,
                "{what}: the wrist is {at} from the shoulder, not {wrist_distance}"
            );
        }
    }

    /// The part of the elbow's offset from the shoulder that is off the shoulder-to-wrist line.
    fn bend_of(pose: &Pose, arm: Arm) -> Vec3 {
        let shoulder = origin(pose, arm.upper);
        let along = (origin(pose, arm.hand) - shoulder).normalize();
        let elbow = origin(pose, arm.lower) - shoulder;
        elbow - along * elbow.dot(along)
    }

    #[test]
    fn a_rig_under_a_scaled_ancestor_reaches_its_target_as_the_unscaled_rig_does() {
        let (model, clip) = rig();
        let scale = 0.01;
        let shrink = Affine3A::from_scale(Vec3::splat(scale));
        let small = Pose::new(clip.nodes().iter().map(|node| shrink * *node).collect());
        let in_chest = Vec3::new(-0.3, 0.1, 0.15);
        let turn = Quat::from_rotation_y(0.7);
        let target = HandTarget {
            anchor: CHEST,
            offset: Affine3A::from_rotation_translation(turn, in_chest),
        };

        let held = grip(
            &model,
            clip.clone(),
            &arms(),
            [Some(target), None],
            [None; 2],
            1.0,
        );
        let held_small = grip(
            &model,
            small.clone(),
            &arms(),
            [Some(target), None],
            [None; 2],
            1.0,
        );

        let (_, posed, _) = held_small.nodes()[LEFT.grip].to_scale_rotation_translation();
        assert!(posed.angle_between(turn) <= 1e-3, "grip turned {posed:?}");
        for (index, (big, little)) in held.nodes().iter().zip(held_small.nodes()).enumerate() {
            let expected = shrink * *big;
            assert!(
                little.abs_diff_eq(expected, 1e-5),
                "node {index}: {little:?} != {expected:?}"
            );
        }
        for arm in [LEFT.hand, LEFT.grip] {
            let columns = held_small.nodes()[arm].matrix3;
            for column in [columns.x_axis, columns.y_axis, columns.z_axis] {
                assert!(
                    (column.length() - scale).abs() <= 1e-5,
                    "node {arm} column {column}"
                );
            }
            assert!(
                columns.x_axis.dot(columns.y_axis).abs() <= 1e-7,
                "node {arm} sheared"
            );
        }
    }

    #[test]
    fn a_reachable_target_lands_the_grip_on_it_with_the_arm_lengths_kept() {
        let (model, clip) = rig();
        let in_chest = Vec3::new(-0.3, 0.1, 0.15);
        let goal = origin(&clip, CHEST) + in_chest;
        let turn = Quat::from_rotation_y(0.7);
        let target = HandTarget {
            anchor: CHEST,
            offset: Affine3A::from_rotation_translation(turn, in_chest),
        };

        let held = grip(
            &model,
            clip.clone(),
            &arms(),
            [Some(target), None],
            [None; 2],
            1.0,
        );

        assert!(
            origin(&held, LEFT.grip).abs_diff_eq(goal, 1e-3),
            "grip {} != {goal}",
            origin(&held, LEFT.grip)
        );
        let posed = Quat::from_mat3a(&held.nodes()[LEFT.grip].matrix3);
        assert!(posed.angle_between(turn) <= 1e-3, "grip turned {posed:?}");
        for (parent, child) in [(LEFT.upper, LEFT.lower), (LEFT.lower, LEFT.hand)] {
            let (was, is) = (length(&clip, parent, child), length(&held, parent, child));
            assert!((was - is).abs() <= 1e-3, "{parent}->{child}: {was} != {is}");
        }
        let (was, is) = (bend_of(&clip, LEFT), bend_of(&held, LEFT));
        assert!(
            was.length() > 0.05 && is.length() > 0.01,
            "both elbows are bent: {was}, {is}"
        );
        assert!(
            was.dot(is) > 0.0,
            "the elbow keeps its side: clip bends {was}, posed bends {is}"
        );
        assert_eq!(
            held.nodes()[RIGHT.hand].to_cols_array().map(f32::to_bits),
            clip.nodes()[RIGHT.hand].to_cols_array().map(f32::to_bits),
            "the untargeted arm keeps the clip"
        );
    }
}
