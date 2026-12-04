//! Grounded feet: after the clip, upper-body layer and aim pitch pose a humanoid, plant each
//! foot on a target point the sim gives it.

use glam::{Affine3A, Mat3A, Quat, Vec3};

use crate::Model;
use crate::anim::Pose;

/// One leg's node indices into [`Model::nodes`], resolved once by the game.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Leg {
    /// The hip node: the leg's root, whose origin is the hip joint.
    pub thigh: usize,
    /// The knee node: a child of `thigh`, whose origin is the knee joint.
    pub calf: usize,
    /// The ankle node: a child of `calf`, whose origin is the ankle joint.
    pub foot: usize,
    /// The node whose origin is the sole's contact point and whose +Y axis is the sole's up.
    pub sole: usize,
}

/// Both legs, the pelvis they hang from and how far the pelvis may drop, in metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Feet {
    /// The node the pelvis drop moves, with everything below it; an ancestor of both thighs.
    pub pelvis: usize,
    /// The leg planted on the first of the two targets.
    pub left: Leg,
    /// The leg planted on the second of the two targets.
    pub right: Leg,
    /// The most the pelvis may drop, in metres, along model -Y.
    pub max_drop: f32,
}

/// Where one sole should land, in the model's frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FootTarget {
    /// Where the sole's origin should land, in metres in the model's frame.
    pub point: Vec3,
    /// The surface's up in the model's frame; it need not be unit length.
    pub up: Vec3,
}

/// Where `node` sits in `nodes`.
fn at(nodes: &[Affine3A], node: usize) -> Vec3 {
    Vec3::from(nodes[node].translation)
}

/// `v` scaled to unit length, or `fallback` when it has none.
fn unit(v: Vec3, fallback: Vec3) -> Vec3 {
    let length = v.length();
    if length > 1e-12 { v / length } else { fallback }
}

/// The shortest rotation taking unit `from` to unit `to`. Built as the normalized
/// quaternion `(from × to, 1 + from · to)`, which keeps the cross product's precision for
/// near-parallel vectors where `Quat::from_rotation_arc` collapses to identity in `f32`.
fn arc_between(from: Vec3, to: Vec3) -> Quat {
    let cos = from.dot(to);
    if cos < -0.999_999 {
        return Quat::from_axis_angle(from.any_orthonormal_vector(), std::f32::consts::PI);
    }
    let cross = from.cross(to);
    Quat::from_xyzw(cross.x, cross.y, cross.z, 1.0 + cos).normalize()
}

/// Mark in `mask` the node `root` and every node below it. Parents precede children in walk
/// order, so one pass finds them all.
fn mark_subtree(model: &Model, root: usize, mask: &mut [bool]) {
    mask.fill(false);
    mask[root] = true;
    for (index, node) in model.nodes().iter().enumerate().skip(root + 1) {
        mask[index] = node.parent.is_some_and(|parent| mask[parent]);
    }
}

/// Apply `motion` to every node of `nodes` that `mask` marks.
fn move_marked(nodes: &mut [Affine3A], mask: &[bool], motion: Affine3A) {
    for (node, _) in nodes.iter_mut().zip(mask).filter(|(_, marked)| **marked) {
        *node = motion * *node;
    }
}

/// `pivot` stays put while `turn` rotates everything else.
fn turn_about(pivot: Vec3, turn: Quat) -> Affine3A {
    Affine3A::from_translation(pivot)
        * Affine3A::from_quat(turn)
        * Affine3A::from_translation(-pivot)
}

/// How far the pelvis moves along Y when `pose`'s feet are planted: `weight` times the lowest
/// target's offset below its clip sole, at most `feet.max_drop` down, and never up. 0 with no
/// target or a `weight` of exactly 0.
///
/// # Panics
/// When a leg's node index is not a node of `pose`.
pub(crate) fn pelvis_drop(
    pose: &Pose,
    feet: &Feet,
    targets: [Option<FootTarget>; 2],
    weight: f32,
) -> f32 {
    let lowest = [feet.left, feet.right]
        .iter()
        .zip(&targets)
        .filter_map(|(leg, target)| Some(target.as_ref()?.point.y - at(&pose.nodes, leg.sole).y))
        .fold(0.0_f32, f32::min);
    weight * lowest.max(-feet.max_drop).min(0.0)
}

/// `pose` with the pelvis node and everything below it moved by `drop` along Y.
pub(crate) fn lower(model: &Model, pose: Pose, pelvis: usize, drop: f32) -> Pose {
    if drop == 0.0 {
        return pose;
    }
    let mut nodes = pose.nodes;
    let mut mask = vec![false; nodes.len()];
    drop_pelvis(model, &mut nodes, &mut mask, pelvis, drop);
    Pose::new(nodes)
}

/// Move the pelvis node and everything below it by `drop` along Y, using `mask` as scratch.
/// A `drop` of exactly 0 changes nothing.
fn drop_pelvis(model: &Model, nodes: &mut [Affine3A], mask: &mut [bool], pelvis: usize, drop: f32) {
    if drop != 0.0 {
        mark_subtree(model, pelvis, mask);
        move_marked(
            nodes,
            mask,
            Affine3A::from_translation(Vec3::new(0.0, drop, 0.0)),
        );
    }
}

/// `pose` with each targeted foot planted, in the model's frame; see [`crate::anim::Animator::pose`]
/// for the contract.
///
/// With no target, or a `weight` of exactly 0, the pose comes back untouched.
///
/// # Panics
/// When a leg's or the pelvis's node index is not a node of `model`.
pub(crate) fn plant(
    model: &Model,
    pose: Pose,
    feet: &Feet,
    targets: [Option<FootTarget>; 2],
    weight: f32,
) -> Pose {
    if weight == 0.0 || targets.iter().all(Option::is_none) {
        return pose;
    }
    let drop = pelvis_drop(&pose, feet, targets, weight);
    let mut nodes = pose.nodes;
    let mut mask = vec![false; nodes.len()];
    drop_pelvis(model, &mut nodes, &mut mask, feet.pelvis, drop);

    for (leg, target) in [feet.left, feet.right].iter().zip(&targets) {
        if let Some(target) = target {
            plant_leg(model, &mut nodes, &mut mask, leg, target, weight);
        }
    }
    Pose::new(nodes)
}

/// Plant one leg of the dropped `nodes` on `target` at `weight`.
fn plant_leg(
    model: &Model,
    nodes: &mut [Affine3A],
    mask: &mut [bool],
    leg: &Leg,
    target: &FootTarget,
    weight: f32,
) {
    let (hip, knee, ankle, sole) = (
        at(nodes, leg.thigh),
        at(nodes, leg.calf),
        at(nodes, leg.foot),
        at(nodes, leg.sole),
    );
    let dropped_foot = nodes[leg.foot];
    let sole_up = unit(Vec3::from(nodes[leg.sole].matrix3.y_axis), Vec3::Y);
    let target_up = unit(target.up, Vec3::Y);

    let surface = surface_up(sole_up, target_up, weight);
    let goal = sole.lerp(target.point, weight);
    let foot_turn = arc_between(sole_up, surface);
    let ankle_goal = goal - foot_turn * (sole - ankle);

    let (thigh_len, calf_len) = (knee.distance(hip), ankle.distance(knee));
    let wanted = ankle_goal - hip;
    let reach = clamped_reach(wanted.length(), thigh_len, calf_len);
    let along = unit(wanted, unit(ankle - hip, Vec3::NEG_Y));
    let pole = bend_pole(hip, knee, ankle, along);

    let forward = (reach * reach + thigh_len * thigh_len - calf_len * calf_len) / (2.0 * reach);
    let bend = (thigh_len * thigh_len - forward * forward).max(0.0).sqrt();
    let new_knee = hip + along * forward + pole * bend;
    let new_ankle = hip + along * reach;

    turn_subtree(
        model,
        nodes,
        mask,
        leg.thigh,
        hip,
        (knee - hip, new_knee - hip),
    );
    let swung_ankle = at(nodes, leg.foot);
    turn_subtree(
        model,
        nodes,
        mask,
        leg.calf,
        new_knee,
        (swung_ankle - new_knee, new_ankle - new_knee),
    );

    mark_subtree(model, leg.foot, mask);
    let planted_foot = Affine3A {
        matrix3: Mat3A::from_quat(foot_turn) * dropped_foot.matrix3,
        translation: new_ankle.into(),
    };
    move_marked(nodes, mask, planted_foot * nodes[leg.foot].inverse());
}

/// The unit up a sole turns to: `sole_up` blended toward `target_up` by `weight`, or
/// `target_up` itself when the blend cancels out.
fn surface_up(sole_up: Vec3, target_up: Vec3, weight: f32) -> Vec3 {
    let blended = sole_up.lerp(target_up, weight);
    if blended.length_squared() > 1e-12 {
        blended.normalize()
    } else {
        target_up
    }
}

/// The hip-to-ankle distance a leg of segments `thigh_len` and `calf_len` can take nearest to
/// `wanted`: never beyond straight, never inside the folded leg, and never 0.
fn clamped_reach(wanted: f32, thigh_len: f32, calf_len: f32) -> f32 {
    wanted
        .max((thigh_len - calf_len).abs())
        .min(thigh_len + calf_len)
        .max(1e-6)
}

/// The unit direction the knee bends away from the hip-to-ankle direction `along`: the clip
/// knee's own side, or forward (+Z) when the clip leg is straight and has no plane.
fn bend_pole(hip: Vec3, knee: Vec3, ankle: Vec3, along: Vec3) -> Vec3 {
    let clip_dir = unit(ankle - hip, Vec3::NEG_Y);
    let knee_offset = knee - hip;
    let clip_side = knee_offset - clip_dir * knee_offset.dot(clip_dir);
    let side = if clip_side.length() > 1e-4 * knee.distance(hip) {
        knee_offset
    } else {
        Vec3::Z
    };
    let mut pole = side - along * side.dot(along);
    if pole.length_squared() <= 1e-12 {
        pole = Vec3::X - along * Vec3::X.dot(along);
    }
    unit(pole, Vec3::Z)
}

/// Turn the subtree at `root` about `pivot` by the shortest arc from the first direction of
/// `arc` to the second.
fn turn_subtree(
    model: &Model,
    nodes: &mut [Affine3A],
    mask: &mut [bool],
    root: usize,
    pivot: Vec3,
    arc: (Vec3, Vec3),
) {
    mark_subtree(model, root, mask);
    let turn = arc_between(unit(arc.0, Vec3::NEG_Y), unit(arc.1, Vec3::NEG_Y));
    move_marked(nodes, mask, turn_about(pivot, turn));
}

#[cfg(test)]
mod tests {
    use glam::{Affine3A, Vec3};
    use proptest::prelude::*;

    use super::{Feet, FootTarget, Leg, plant};
    use crate::anim::Pose;
    use crate::{Model, ModelNode};

    const PELVIS: usize = 0;
    const LEFT: Leg = Leg {
        thigh: 1,
        calf: 2,
        foot: 3,
        sole: 4,
    };
    const RIGHT: Leg = Leg {
        thigh: 5,
        calf: 6,
        foot: 7,
        sole: 8,
    };

    /// A pelvis over two bent legs of unequal segments (0.4272 m thigh, 0.3354 m calf), so
    /// `|a - b|` is a real lower bound on the hip-to-ankle reach.
    fn rig() -> (Model, Pose) {
        let at = |x: f32, y: f32, z: f32| Affine3A::from_translation(Vec3::new(x, y, z));
        let rests = [
            at(0.0, 1.0, 0.0),
            at(-0.1, 0.95, 0.0),
            at(-0.1, 0.55, 0.15),
            at(-0.1, 0.25, 0.0),
            at(-0.1, 0.2, 0.05),
            at(0.1, 0.95, 0.0),
            at(0.1, 0.55, 0.15),
            at(0.1, 0.25, 0.0),
            at(0.1, 0.2, 0.05),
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

    fn feet() -> Feet {
        Feet {
            pelvis: PELVIS,
            left: LEFT,
            right: RIGHT,
            max_drop: 0.3,
        }
    }

    fn origin(pose: &Pose, node: usize) -> Vec3 {
        Vec3::from(pose.nodes()[node].translation)
    }

    fn length(pose: &Pose, parent: usize, child: usize) -> f32 {
        origin(pose, parent).distance(origin(pose, child))
    }

    fn point() -> impl Strategy<Value = Vec3> {
        prop_oneof![
            4 => prop::array::uniform3(-3.0_f32..3.0).prop_map(Vec3::from),
            // Within the unreachable inner ball around the left hip.
            1 => prop::array::uniform3(-0.1_f32..0.1)
                .prop_map(|d| Vec3::new(-0.1, 0.95, 0.0) + Vec3::from(d)),
            // The ankle goal exactly on the hip: the sole's offset from the ankle is (0, -0.05, 0.05).
            1 => Just(Vec3::new(-0.1, 0.95, 0.0) + Vec3::new(0.0, -0.05, 0.05)),
        ]
    }

    fn up() -> impl Strategy<Value = Vec3> {
        prop_oneof![
            4 => prop::array::uniform3(-1.0_f32..1.0).prop_map(Vec3::from),
            1 => Just(Vec3::Y),
        ]
        .prop_filter("up is not zero", |up| up.length() > 1e-3)
    }

    /// A target pair, with the degenerate goal on the left hip and a flat sole hit on purpose.
    fn foot() -> impl Strategy<Value = (Vec3, Vec3)> {
        prop_oneof![
            8 => (point(), up()),
            1 => Just((Vec3::new(-0.1, 0.95, 0.0) + Vec3::new(0.0, -0.05, 0.05), Vec3::Y)),
        ]
    }

    proptest! {
        #[test]
        fn any_finite_target_keeps_bone_lengths_and_finite_nodes(
            left in foot(),
            right in prop::option::of(foot()),
        ) {
            let (model, clip) = rig();
            let targets = [
                Some(FootTarget { point: left.0, up: left.1 }),
                right.map(|(point, up)| FootTarget { point, up }),
            ];

            let planted = plant(&model, clip.clone(), &feet(), targets, 1.0);

            for node in planted.nodes() {
                prop_assert!(node.to_cols_array().iter().all(|v| v.is_finite()), "{node:?}");
            }
            for leg in [LEFT, RIGHT] {
                for (parent, child) in [(leg.thigh, leg.calf), (leg.calf, leg.foot), (leg.foot, leg.sole)] {
                    let (was, is) = (length(&clip, parent, child), length(&planted, parent, child));
                    prop_assert!((was - is).abs() <= 1e-3, "{parent}->{child}: {was} != {is}");
                }
            }
            for (leg, target) in [LEFT, RIGHT].into_iter().zip(targets) {
                if let Some(target) = target {
                    let sole_up = planted.nodes()[leg.sole].matrix3.y_axis;
                    let want = target.up.normalize();
                    prop_assert!(
                        Vec3::from(sole_up).abs_diff_eq(want, 1e-3),
                        "sole up {sole_up:?} != {want:?}"
                    );
                }
            }
            prop_assert!(origin(&planted, PELVIS).y <= origin(&clip, PELVIS).y + 1e-6);
            prop_assert!(origin(&planted, PELVIS).y >= origin(&clip, PELVIS).y - 0.3 - 1e-4);
        }

        #[test]
        fn any_weight_keeps_lengths_finite_nodes_and_a_bounded_pelvis_drop(
            weight in 0.001_f32..=1.0,
            left in foot(),
            right in prop::option::of(foot()),
        ) {
            let (model, clip) = rig();
            let targets = [
                Some(FootTarget { point: left.0, up: left.1 }),
                right.map(|(point, up)| FootTarget { point, up }),
            ];

            let planted = plant(&model, clip.clone(), &feet(), targets, weight);

            for node in planted.nodes() {
                prop_assert!(node.to_cols_array().iter().all(|v| v.is_finite()), "{node:?}");
            }
            for leg in [LEFT, RIGHT] {
                for (parent, child) in [(leg.thigh, leg.calf), (leg.calf, leg.foot), (leg.foot, leg.sole)] {
                    let (was, is) = (length(&clip, parent, child), length(&planted, parent, child));
                    prop_assert!((was - is).abs() <= 1e-3, "{parent}->{child}: {was} != {is}");
                }
            }
            let dropped = origin(&clip, PELVIS).y - origin(&planted, PELVIS).y;
            prop_assert!(dropped >= -1e-6, "the pelvis rose by {}", -dropped);
            prop_assert!(dropped <= weight * 0.3 + 1e-4, "dropped {dropped} at weight {weight}");
        }
    }

    /// Two legs whose thigh and calf are both 0.4031 m, so the reach has no inner bound.
    fn equal_rig() -> (Model, Pose) {
        let at = |x: f32, y: f32, z: f32| Affine3A::from_translation(Vec3::new(x, y, z));
        let rests = [
            at(0.0, 1.0, 0.0),
            at(-0.1, 0.95, 0.0),
            at(-0.1, 0.6, 0.2),
            at(-0.1, 0.25, 0.0),
            at(-0.1, 0.2, 0.05),
            at(0.1, 0.95, 0.0),
            at(0.1, 0.6, 0.2),
            at(0.1, 0.25, 0.0),
            at(0.1, 0.2, 0.05),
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

    #[test]
    fn equal_length_legs_with_the_goal_on_or_next_to_the_hip_stay_finite_and_rigid() {
        let (model, clip) = equal_rig();
        let hip = Vec3::new(-0.1, 0.95, 0.0);
        let ankle_to_sole = Vec3::new(0.0, -0.05, 0.05);
        assert!(
            (length(&clip, LEFT.thigh, LEFT.calf) - length(&clip, LEFT.calf, LEFT.foot)).abs()
                < 1e-6,
            "the fixture's segments are equal"
        );

        for offset in [Vec3::ZERO, Vec3::new(1e-7, 0.0, 0.0)] {
            let target = FootTarget {
                point: hip + ankle_to_sole + offset,
                up: Vec3::Y,
            };

            let planted = plant(&model, clip.clone(), &feet(), [Some(target), None], 1.0);

            for node in planted.nodes() {
                assert!(
                    node.to_cols_array().iter().all(|v| v.is_finite()),
                    "offset {offset}: {node:?}"
                );
            }
            for leg in [LEFT, RIGHT] {
                for (parent, child) in [
                    (leg.thigh, leg.calf),
                    (leg.calf, leg.foot),
                    (leg.foot, leg.sole),
                ] {
                    let (was, is) = (
                        length(&clip, parent, child),
                        length(&planted, parent, child),
                    );
                    assert!(
                        (was - is).abs() <= 1e-3,
                        "offset {offset}, {parent}->{child}: {was} != {is}"
                    );
                }
            }
            assert!(origin(&planted, PELVIS).y <= origin(&clip, PELVIS).y + 1e-6);
        }
    }

    /// Pins the thresholds and fallbacks of the helpers one at a time.
    mod helpers {
        use glam::{Affine3A, Vec3};

        use super::{FootTarget, LEFT, PELVIS, RIGHT, feet, origin};
        use crate::anim::Pose;
        use crate::anim::feet::{bend_pole, plant, surface_up, unit};
        use crate::{Model, ModelNode};

        fn assert_near(actual: Vec3, expected: Vec3, what: &str) {
            assert!(
                actual.abs_diff_eq(expected, 1e-5),
                "{what}: {actual} != {expected}"
            );
        }

        #[test]
        fn a_vector_exactly_at_the_unit_threshold_has_no_direction() {
            let at_threshold = Vec3::new(1e-12, 0.0, 0.0);
            assert_eq!(
                at_threshold.length(),
                1e-12,
                "the fixture sits on the threshold"
            );

            let result = unit(at_threshold, Vec3::Y);

            assert_eq!(result, Vec3::Y);
            assert_eq!(unit(Vec3::new(2e-12, 0.0, 0.0), Vec3::Y), Vec3::X);
        }

        #[test]
        fn a_blend_whose_length_squared_is_exactly_the_threshold_falls_back_to_the_target_up() {
            let threshold = 1e-12_f32;
            let base = threshold.sqrt().to_bits();
            let at_threshold = (base - 256..base + 256)
                .map(f32::from_bits)
                .find(|x| x * x == threshold)
                .expect("a float squares to exactly the threshold");
            // Halfway from `2v` to nothing lands exactly on `v`.
            let sole_up = Vec3::new(2.0 * at_threshold, 0.0, 0.0);
            assert_eq!(sole_up.lerp(Vec3::ZERO, 0.5).length_squared(), threshold);

            let surface = surface_up(sole_up, Vec3::ZERO, 0.5);

            assert_eq!(surface, Vec3::ZERO);
        }

        /// A rig whose coordinates are multiples of 1/16, so a goal on the hip is exact. The left
        /// ankle is not under the left hip: the clip's hip-to-ankle direction is (0.2, -1, 0).
        fn slanted_rig() -> (Model, Pose) {
            let at = |x: f32, y: f32, z: f32| Affine3A::from_translation(Vec3::new(x, y, z));
            let rests = [
                at(0.0, 1.0, 0.0),
                at(-0.125, 0.875, 0.0),
                at(-0.125, 0.5, 0.125),
                at(0.0, 0.25, 0.0),
                at(0.0, 0.1875, 0.0625),
                at(0.125, 0.875, 0.0),
                at(0.125, 0.5, 0.125),
                at(0.25, 0.25, 0.0),
                at(0.25, 0.1875, 0.0625),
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

        #[test]
        fn a_goal_exactly_on_the_hip_leaves_the_ankle_along_the_clips_hip_to_ankle_line() {
            let (model, clip) = slanted_rig();
            let hip = origin(&clip, LEFT.thigh);
            let ankle = origin(&clip, LEFT.foot);
            let target = FootTarget {
                point: hip + (origin(&clip, LEFT.sole) - ankle),
                up: Vec3::Y,
            };

            let planted = plant(&model, clip.clone(), &feet(), [Some(target), None], 1.0);

            let (a, b) = (
                origin(&clip, LEFT.calf).distance(hip),
                ankle.distance(origin(&clip, LEFT.calf)),
            );
            let along = (ankle - hip).normalize();
            assert_near(
                origin(&planted, LEFT.foot),
                hip + along * (a - b).abs(),
                "the ankle folds along the clip's own direction",
            );
            assert_eq!(origin(&planted, PELVIS), origin(&clip, PELVIS));
            assert_eq!(origin(&planted, RIGHT.thigh), origin(&clip, RIGHT.thigh));
        }

        /// A leg whose knee lies exactly on the hip-to-ankle line, slanted so no axis hides a
        /// wrong direction.
        const STRAIGHT: (Vec3, Vec3, Vec3) = (
            Vec3::new(0.1, 1.0, 0.1),
            Vec3::new(0.3, 0.5, 0.2),
            Vec3::new(0.5, 0.0, 0.3),
        );

        fn perpendicular(v: Vec3, along: Vec3) -> Vec3 {
            (v - along * v.dot(along)).normalize()
        }

        #[test]
        fn a_straight_clip_leg_bends_forward_whatever_its_slant() {
            let (hip, knee, ankle) = STRAIGHT;
            let along = (ankle - hip).normalize();

            let pole = bend_pole(hip, knee, ankle, along);

            assert_near(pole, perpendicular(Vec3::Z, along), "forward pole");
        }

        #[test]
        fn a_knee_just_above_a_ten_thousandth_of_the_thigh_off_the_line_bends_to_its_own_side() {
            let (hip, ankle) = (Vec3::ZERO, Vec3::new(0.0, -2.0, 0.0));
            let knee = Vec3::new(2e-4, -1.0, 0.0);

            let pole = bend_pole(hip, knee, ankle, Vec3::NEG_Y);

            assert_near(pole, Vec3::X, "the clip's own side");
        }

        #[test]
        fn a_knee_exactly_a_ten_thousandth_of_the_thigh_off_the_line_has_no_plane() {
            let (hip, ankle) = (Vec3::ZERO, Vec3::new(0.0, -2.0, 0.0));
            let knee = Vec3::new(1e-4, -1.0, 0.0);
            let side = knee - Vec3::NEG_Y * knee.dot(Vec3::NEG_Y);
            assert_eq!(
                side.length(),
                1e-4 * knee.distance(hip),
                "the fixture sits on the threshold"
            );

            let pole = bend_pole(hip, knee, ankle, Vec3::NEG_Y);

            assert_near(pole, Vec3::Z, "the forward fallback");
        }

        #[test]
        fn the_threshold_scales_with_the_thigh_length() {
            let (hip, ankle) = (Vec3::ZERO, Vec3::new(0.0, -4.0, 0.0));
            let knee = Vec3::new(1e-4, -2.0, 0.0);

            let pole = bend_pole(hip, knee, ankle, Vec3::NEG_Y);

            assert_near(
                pole,
                Vec3::Z,
                "1e-4 off a 2 m thigh is under a ten-thousandth of it",
            );
        }

        #[test]
        fn a_goal_along_the_knee_offset_bends_toward_plus_x() {
            let (hip, knee, ankle) = (
                Vec3::new(0.1, 1.0, 0.0),
                Vec3::new(0.4, 0.6, 0.1),
                Vec3::new(0.1, 0.2, 0.0),
            );
            let along = (knee - hip).normalize();

            let pole = bend_pole(hip, knee, ankle, along);

            assert_near(pole, perpendicular(Vec3::X, along), "sideways fallback");
            assert!(pole.x > 0.0, "the knee moves toward +X, got {pole}");
        }
    }

    mod arc {
        use glam::{Quat, Vec3};

        use super::super::arc_between;

        /// The normalized `(from × to, 1 + from · to)` quaternion `arc_between` builds away from
        /// the antiparallel case.
        fn cross_form(from: Vec3, to: Vec3) -> Quat {
            let c = from.cross(to);
            Quat::from_xyzw(c.x, c.y, c.z, 1.0 + from.dot(to)).normalize()
        }

        #[test]
        fn antiparallel_vectors_turn_into_each_other_with_a_finite_unit_quaternion() {
            let turn = arc_between(Vec3::X, Vec3::NEG_X);

            assert!(turn.is_finite() && turn.is_normalized(), "got {turn:?}");
            assert!((turn * Vec3::X - Vec3::NEG_X).length() < 1e-5);
        }

        #[test]
        fn a_quarter_turn_matches_the_cross_product_form_exactly() {
            let turn = arc_between(Vec3::X, Vec3::Y);

            assert_eq!(turn, cross_form(Vec3::X, Vec3::Y));
        }

        #[test]
        fn a_small_turn_matches_the_cross_product_form_exactly() {
            let to = Vec3::new(0.01, 1.0, 0.0).normalize();

            assert_eq!(arc_between(Vec3::Y, to), cross_form(Vec3::Y, to));
        }

        #[test]
        fn a_turn_just_inside_the_antiparallel_threshold_uses_the_cross_product_form() {
            let cos = -0.999_999_f32;
            let to = Vec3::new(cos, (1.0 - cos * cos).sqrt(), 0.0);

            assert_eq!(arc_between(Vec3::X, to), cross_form(Vec3::X, to));
        }
    }
}
