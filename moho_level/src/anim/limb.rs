//! The two-bone reach shared by the feet and the hands.

use glam::{Affine3A, Mat3, Quat, Vec3};

use crate::Model;

/// The bend fallbacks of a leg: a knee bends forward (+Z), then sideways (+X).
pub(crate) const LEG: (Vec3, Vec3) = (Vec3::Z, Vec3::X);

/// The bend fallbacks of an arm: an elbow bends down (-Y), then back (-Z).
pub(crate) const ARM: (Vec3, Vec3) = (Vec3::NEG_Y, Vec3::NEG_Z);

/// Where `node` sits in `nodes`.
pub(crate) fn at(nodes: &[Affine3A], node: usize) -> Vec3 {
    Vec3::from(nodes[node].translation)
}

/// The length at or below which [`unit`] treats a vector as having no direction.
const MIN_LENGTH: f32 = 1e-12;

/// `v` scaled to unit length, or `fallback` when it has none.
pub(crate) fn unit(v: Vec3, fallback: Vec3) -> Vec3 {
    let length = v.length();
    if length > MIN_LENGTH {
        v / length
    } else {
        fallback
    }
}

/// The unit direction of `v`, or `None` for a zero or non-finite `v`.
///
/// Where [`unit`] works, the result is bit-identical to it. A finite non-zero `v` whose length
/// underflows or overflows is rescaled by its largest component first, so any such `v` has a
/// direction.
pub(crate) fn direction(v: Vec3) -> Option<Vec3> {
    let length = v.length();
    if length.is_finite() && length > MIN_LENGTH {
        return Some(v / length);
    }
    if !v.is_finite() || v == Vec3::ZERO {
        return None;
    }
    let scaled = v / v.abs().max_element();
    Some(scaled / scaled.length())
}

/// Mark in `mask` the node `root` and every node below it. Parents precede children in walk
/// order, so one pass finds them all.
pub(crate) fn mark_subtree(model: &Model, root: usize, mask: &mut [bool]) {
    mask.fill(false);
    mask[root] = true;
    for (index, node) in model.nodes().iter().enumerate().skip(root + 1) {
        mask[index] = node.parent.is_some_and(|parent| mask[parent]);
    }
}

/// Apply `motion` to every node of `nodes` that `mask` marks.
pub(crate) fn move_marked(nodes: &mut [Affine3A], mask: &[bool], motion: Affine3A) {
    for (node, _) in nodes.iter_mut().zip(mask).filter(|(_, marked)| **marked) {
        *node = motion * *node;
    }
}

/// The dot of two unit vectors below which they count as opposite: `-1 + 2 * f32::EPSILON`,
/// glam's own cut.
const NEAR_OPPOSITE: f32 = -0.999_999_76;

/// The shortest-arc turn from unit `from` to unit `to`.
///
/// [`Quat::from_rotation_arc`] returns the identity when the two dot to more than
/// `1 - 2 * f32::EPSILON`, snapping any turn under about 7e-4 rad. The cross product keeps
/// that small angle. Near opposite, where it vanishes, the turn is a half turn about an axis
/// square to `from`: that axis as `xyz` with `w = 0`, so no trigonometry.
pub(crate) fn rotation_arc(from: Vec3, to: Vec3) -> Quat {
    let dot = from.dot(to);
    if dot < NEAR_OPPOSITE {
        return Quat::from_vec4(from.any_orthonormal_vector().extend(0.0));
    }
    Quat::from_vec4(from.cross(to).extend(1.0 + dot)).normalize()
}

/// `pivot` stays put while `turn` rotates everything else.
fn turn_about(pivot: Vec3, turn: Quat) -> Affine3A {
    Affine3A::from_translation(pivot)
        * Affine3A::from_quat(turn)
        * Affine3A::from_translation(-pivot)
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
    let turn = rotation_arc(unit(arc.0, Vec3::NEG_Y), unit(arc.1, Vec3::NEG_Y));
    move_marked(nodes, mask, turn_about(pivot, turn));
}

/// The root-to-end distance a limb of segments `upper_len` and `lower_len` can take nearest to
/// `wanted`: never beyond straight, never inside the folded limb, and never 0.
fn clamped_reach(wanted: f32, upper_len: f32, lower_len: f32) -> f32 {
    wanted
        .max((upper_len - lower_len).abs())
        .min(upper_len + lower_len)
        .max(1e-6)
}

/// The unit direction the middle joint bends away from the root-to-end direction `along`: the
/// clip joint's own side, or `fallbacks.0` when the clip limb is straight and has no plane,
/// then `fallbacks.1` when that is parallel to `along`.
pub(crate) fn bend_pole(
    root: Vec3,
    mid: Vec3,
    end: Vec3,
    along: Vec3,
    fallbacks: (Vec3, Vec3),
) -> Vec3 {
    let clip_dir = unit(end - root, Vec3::NEG_Y);
    let mid_offset = mid - root;
    let clip_side = mid_offset - clip_dir * mid_offset.dot(clip_dir);
    let side = if clip_side.length() > 1e-4 * mid.distance(root) {
        mid_offset
    } else {
        fallbacks.0
    };
    let mut pole = side - along * side.dot(along);
    if pole.length_squared() <= 1e-12 {
        pole = fallbacks.1 - along * fallbacks.1.dot(along);
    }
    unit(pole, fallbacks.0)
}

/// Turn the subtrees at `joints[0]` and `joints[1]` of `nodes` so that `joints[2]` lands on
/// `end_goal` as near as the limb's segments reach without stretching, the middle joint
/// bending as [`bend_pole`] says. Returns where `joints[2]` lands. `mask` is scratch.
///
/// The subtree at `joints[2]` is moved by the turn of the middle joint only: the caller
/// places it.
///
/// # Panics
/// When a joint is not a node of `model` and `nodes`.
pub(crate) fn reach(
    model: &Model,
    nodes: &mut [Affine3A],
    mask: &mut [bool],
    joints: [usize; 3],
    end_goal: Vec3,
    fallbacks: (Vec3, Vec3),
) -> Vec3 {
    let [root_node, mid_node, end_node] = joints;
    let solved = solve(nodes, joints, end_goal, fallbacks, |pole, _| pole);
    let (root, mid, new_mid, new_end) = (solved.root, solved.mid, solved.new_mid, solved.new_end);

    turn_subtree(
        model,
        nodes,
        mask,
        root_node,
        root,
        (mid - root, new_mid - root),
    );
    let swung_end = at(nodes, end_node);
    turn_subtree(
        model,
        nodes,
        mask,
        mid_node,
        new_mid,
        (swung_end - new_mid, new_end - new_mid),
    );
    new_end
}

/// Where a limb's joints are and where the solve puts them.
struct Solved {
    root: Vec3,
    mid: Vec3,
    end: Vec3,
    along: Vec3,
    pole: Vec3,
    new_mid: Vec3,
    new_end: Vec3,
}

/// The shared length and line solve of [`reach`] and [`reach_toward`]. `choose` maps the clip's
/// bend side and the line `along` to the side the middle joint takes.
fn solve(
    nodes: &[Affine3A],
    joints: [usize; 3],
    end_goal: Vec3,
    fallbacks: (Vec3, Vec3),
    choose: impl FnOnce(Vec3, Vec3) -> Vec3,
) -> Solved {
    let [root_node, mid_node, end_node] = joints;
    let (root, mid, end) = (
        at(nodes, root_node),
        at(nodes, mid_node),
        at(nodes, end_node),
    );
    let (upper_len, lower_len) = (mid.distance(root), end.distance(mid));
    let wanted = end_goal - root;
    let reach = clamped_reach(wanted.length(), upper_len, lower_len);
    let along = unit(wanted, unit(end - root, Vec3::NEG_Y));
    let pole = choose(bend_pole(root, mid, end, along, fallbacks), along);

    let forward = (reach * reach + upper_len * upper_len - lower_len * lower_len) / (2.0 * reach);
    let bend = (upper_len * upper_len - forward * forward).max(0.0).sqrt();
    Solved {
        root,
        mid,
        end,
        along,
        pole,
        new_mid: root + along * forward + pole * bend,
        new_end: root + along * reach,
    }
}

/// The part of the unit direction of `toward` square to `along` shorter than this counts as
/// lying along the line.
const MIN_SIDE: f32 = 0.01;

/// The side the middle joint takes when the game points it along `toward`: the clip's side
/// `pole` turned about `along` by `weight` of the way to the part of `toward` square to `along`.
fn turned_side(pole: Vec3, along: Vec3, toward: Vec3, weight: f32) -> Vec3 {
    let Some(wanted) = direction(toward) else {
        return pole;
    };
    let square = wanted - along * wanted.dot(along);
    let len = square.length();
    if len <= MIN_SIDE {
        return pole;
    }
    let side = square / len;
    let dot = pole.dot(side);
    let turn = if dot < NEAR_OPPOSITE {
        Quat::from_vec4(along.extend(0.0))
    } else {
        Quat::from_vec4(pole.cross(side).extend(1.0 + dot)).normalize()
    };
    Quat::IDENTITY.slerp(turn, weight) * pole
}

/// An orthonormal frame of a bone's unit direction, its hinge axis made square to it, and their
/// cross.
fn bone_frame(bone: Vec3, hinge: Vec3) -> Mat3 {
    let square = hinge - bone * hinge.dot(bone);
    let hinge = unit(square, bone.any_orthonormal_vector());
    Mat3::from_cols(bone, hinge, bone.cross(hinge))
}

/// [`reach`], with the middle joint swung about the root-to-end line toward `toward.0`, by
/// `toward.1` of the way from the side it has without one. Each bone is turned by the one
/// rotation that carries its direction and the joint's hinge axis (`along x side`) from the
/// clip's to the new ones, so the joint stays a hinge about the same axis of each bone.
///
/// # Panics
/// When a joint is not a node of `model` and `nodes`.
pub(crate) fn reach_toward(
    model: &Model,
    nodes: &mut [Affine3A],
    mask: &mut [bool],
    joints: [usize; 3],
    end_goal: Vec3,
    fallbacks: (Vec3, Vec3),
    toward: (Vec3, f32),
) -> Vec3 {
    let [root_node, mid_node, _] = joints;
    let solved = solve(nodes, joints, end_goal, fallbacks, |pole, along| {
        turned_side(pole, along, toward.0, toward.1)
    });
    let Solved {
        root,
        mid,
        end,
        along,
        pole: new_side,
        new_mid,
        new_end,
    } = solved;

    let clip_line = unit(end - root, Vec3::NEG_Y);
    let clip_side = bend_pole(root, mid, end, clip_line, fallbacks);
    let clip_hinge = clip_line.cross(clip_side);
    let new_hinge = along.cross(new_side);
    let (upper_from, upper_to) = (
        bone_frame(unit(mid - root, clip_line), clip_hinge),
        bone_frame(unit(new_mid - root, along), new_hinge),
    );
    let (lower_from, lower_to) = (
        bone_frame(unit(end - mid, clip_line), clip_hinge),
        bone_frame(unit(new_end - new_mid, along), new_hinge),
    );
    let upper = Quat::from_mat3(&(upper_to * upper_from.transpose()));
    let lower = Quat::from_mat3(&(lower_to * lower_from.transpose()));

    mark_subtree(model, root_node, mask);
    move_marked(nodes, mask, turn_about(root, upper));
    mark_subtree(model, mid_node, mask);
    move_marked(nodes, mask, turn_about(new_mid, lower * upper.inverse()));
    new_end
}

#[cfg(test)]
mod tests {
    use glam::Vec3;
    use glam::{Affine3A, Quat};
    use proptest::prelude::*;

    use super::{ARM, bend_pole, direction, unit};
    use super::{LEG, at, reach, rotation_arc};
    use crate::{Model, ModelNode};

    #[test]
    fn rotation_arc_of_equal_vectors_is_identity() {
        let v = Vec3::new(1.0, 2.0, -3.0).normalize();

        assert_eq!(rotation_arc(v, v), Quat::IDENTITY);
    }

    #[test]
    fn rotation_arc_of_opposite_vectors_turns_half() {
        let turn = rotation_arc(Vec3::Y, Vec3::NEG_Y);

        assert!((turn.angle_between(Quat::IDENTITY) - std::f32::consts::PI).abs() < 1e-5);
        assert!((turn * Vec3::Y).abs_diff_eq(Vec3::NEG_Y, 1e-5));
    }

    #[test]
    fn rotation_arc_at_exactly_the_opposite_cut_turns_onto_the_target() {
        let cut = super::NEAR_OPPOSITE;
        let to = Vec3::new(cut, (1.0 - cut * cut).sqrt(), 0.0);
        assert_eq!(Vec3::X.dot(to), cut);

        let turn = rotation_arc(Vec3::X, to);

        assert!(
            (turn * Vec3::X).abs_diff_eq(to, 1e-5),
            "{:?} != {to}",
            turn * Vec3::X
        );
    }

    #[test]
    fn rotation_arc_just_short_of_opposite_is_a_unit_turn_onto_the_target() {
        for gap in [1e-3_f32, 1e-4] {
            let to = Quat::from_rotation_x(std::f32::consts::PI - gap) * Vec3::Y;

            let turn = rotation_arc(Vec3::Y, to);

            assert!((turn.length() - 1.0).abs() < 1e-6, "gap {gap}: {turn:?}");
            assert!(
                (turn * Vec3::Y).abs_diff_eq(to, 1e-4),
                "gap {gap}: {:?} != {to}",
                turn * Vec3::Y
            );
        }
    }

    proptest! {
        #[test]
        fn direction_equals_unit_bit_for_bit_where_unit_works(
            axes in prop::array::uniform3(-1.0_f32..=1.0).prop_map(Vec3::from),
            exponent in -12.0_f32..18.0,
            fallback in prop::array::uniform3(-1.0_f32..1.0).prop_map(Vec3::from),
        ) {
            let v = axes * 10_f32.powf(exponent);
            prop_assume!(v.length() > 1e-12 && v.length() < 1e18);

            let got = direction(v);

            let want = unit(v, fallback);
            prop_assert_eq!(got.map(|g| g.to_array()), Some(want.to_array()));
        }
    }

    #[test]
    fn rotation_arc_keeps_a_turn_below_a_thousandth_of_a_radian() {
        let to = Quat::from_rotation_x(3e-4) * Vec3::Y;

        let turn = rotation_arc(Vec3::Y, to);

        assert!(
            (turn * Vec3::Y).abs_diff_eq(to, 1e-7),
            "{:?} != {to}",
            turn * Vec3::Y
        );
    }

    #[test]
    fn reach_toward_a_goal_swung_by_4e_4_rad_lands_the_end_there_without_stretching() {
        let (root, mid, end) = (
            Vec3::ZERO,
            Vec3::new(0.0, -0.4, 0.3),
            Vec3::new(0.0, -0.8, 0.0),
        );
        let rests = [
            Affine3A::from_translation(root),
            Affine3A::from_translation(mid),
            Affine3A::from_translation(end),
        ];
        let model = Model::for_tests(
            rests
                .iter()
                .enumerate()
                .map(|(index, &rest)| ModelNode {
                    name: None,
                    parent: index.checked_sub(1),
                    local: index
                        .checked_sub(1)
                        .map_or(rest, |p| rests[p].inverse() * rest),
                    rest,
                })
                .collect(),
            Vec::new(),
        );
        let mut nodes = rests.to_vec();
        let mut mask = vec![false; 3];
        let goal = Quat::from_rotation_x(4e-4) * end;

        reach(&model, &mut nodes, &mut mask, [0, 1, 2], goal, LEG);

        let landed = at(&nodes, 2);
        assert!(landed.abs_diff_eq(goal, 2e-6), "{landed} != {goal}");
        let (upper, lower) = (at(&nodes, 1).distance(root), landed.distance(at(&nodes, 1)));
        assert!((upper - 0.5).abs() < 2e-6, "upper {upper}");
        assert!((lower - 0.5).abs() < 2e-6, "lower {lower}");
    }

    #[test]
    fn direction_of_zero_or_non_finite_is_none() {
        let bad = [
            Vec3::ZERO,
            Vec3::new(f32::NAN, 1.0, 0.0),
            Vec3::new(0.0, 0.0, f32::NAN),
            Vec3::new(f32::INFINITY, 0.0, 0.0),
            Vec3::new(1.0, f32::NEG_INFINITY, 0.0),
            Vec3::new(f32::INFINITY, f32::NAN, 1.0),
        ];

        for v in bad {
            assert_eq!(direction(v), None, "{v}");
        }
    }

    #[test]
    fn direction_of_tiny_and_huge_vectors_is_unit() {
        let along = Vec3::new(0.0, 0.94, 0.34).normalize();
        let subnormal = f32::from_bits(1);
        let cases = [
            (along * 1e-13, along),
            (along * 1e-30, along),
            (along * 1e30, along),
            (Vec3::new(subnormal, 0.0, 0.0), Vec3::X),
            (-along * 1e-30, -along),
            (-along * 1e30, -along),
            (Vec3::new(-0.6, 0.0, 0.8) * 1e30, Vec3::new(-0.6, 0.0, 0.8)),
            (Vec3::new(-0.6, 0.0, 0.8) * 1e-30, Vec3::new(-0.6, 0.0, 0.8)),
            (Vec3::new(0.0, -1e-30, 0.0), Vec3::NEG_Y),
        ];

        for (v, expected) in cases {
            let got = direction(v);

            let got = got.unwrap_or_else(|| panic!("no direction for {v}"));
            assert!((got.length() - 1.0).abs() <= 1e-5, "{v}: length of {got}");
            assert!(got.abs_diff_eq(expected, 1e-4), "{v}: {got} != {expected}");
        }
    }

    #[test]
    fn direction_at_exactly_the_cutoff_length_is_rescaled_by_its_largest_component() {
        let v = Vec3::new(7.796_383_4e-13, 2.422_459_7e-13, 5.774_779_5e-13);
        assert_eq!(v.length(), 1e-12, "the vector sits on the cutoff");
        let scaled = v / v.abs().max_element();

        let got = direction(v);

        assert_eq!(
            got.map(|g| g.to_array()),
            Some((scaled / scaled.length()).to_array())
        );
    }

    #[test]
    fn a_side_exactly_at_the_opposite_cut_swings_about_the_line_not_the_cross() {
        let cut = super::NEAR_OPPOSITE;
        let sine = (1.0 - cut * cut).sqrt();
        let (pole, along) = (Vec3::X, Vec3::Z);
        let mut hits = 0;

        for dx in -40_i32..40 {
            for dy in -40_i32..40 {
                let toward = Vec3::new(
                    -f32::from_bits(cut.abs().to_bits().wrapping_add_signed(dx)),
                    -f32::from_bits(sine.to_bits().wrapping_add_signed(dy)),
                    0.0,
                );
                let wanted = direction(toward).expect("a finite non-zero direction");
                let square = wanted - along * wanted.dot(along);
                let side = square / square.length();
                if pole.dot(side) != cut {
                    continue;
                }
                hits += 1;

                let got = super::turned_side(pole, along, toward, 0.5);

                // At the cut itself the shortest arc still applies; only past it is the turn
                // a half turn about the line.
                let cross = pole.cross(side);
                let half = 0.5 * cross.length().atan2(cut);
                let expected = Quat::from_axis_angle(cross.normalize(), half) * pole;
                assert_near(got, expected, "half way along the shortest arc");
            }
        }
        assert!(hits > 0, "some direction lands exactly on the cut");
    }

    #[test]
    fn a_bone_frame_is_orthonormal_whatever_the_hinge_it_is_given() {
        let bone = Vec3::new(1.0, 0.3, 0.0).normalize();
        let hinge = Vec3::new(0.2, 1.0, 0.1);

        let frame = super::bone_frame(bone, hinge);

        assert_near(frame.x_axis, bone, "the bone");
        assert!(
            frame.x_axis.dot(frame.y_axis).abs() <= 1e-6,
            "the hinge is square to the bone"
        );
        assert!(
            (frame.y_axis.length() - 1.0).abs() <= 1e-6,
            "the hinge is a unit"
        );
        assert!(
            (frame.determinant() - 1.0).abs() <= 1e-6,
            "the frame is a rotation"
        );
    }

    #[test]
    fn a_quarter_swing_turns_every_bone_of_a_bent_arm_by_the_quarter() {
        let rests = [
            Affine3A::from_translation(Vec3::new(0.2, 1.5, 0.3)),
            Affine3A::from_translation(Vec3::new(0.5, 1.5, 0.3)),
            Affine3A::from_translation(Vec3::new(0.75, 1.5, 0.7)),
        ];
        let model = Model::for_tests(
            rests
                .iter()
                .enumerate()
                .map(|(index, &rest)| ModelNode {
                    name: None,
                    parent: index.checked_sub(1),
                    local: index
                        .checked_sub(1)
                        .map_or(rest, |p| rests[p].inverse() * rest),
                    rest,
                })
                .collect(),
            Vec::new(),
        );
        let (root, mid, end) = (at(&rests, 0), at(&rests, 1), at(&rests, 2));
        let along = (end - root).normalize();
        let clip_side = bend_pole(root, mid, end, along, ARM);
        let swing = Quat::from_axis_angle(along, std::f32::consts::FRAC_PI_2);
        let mut nodes = rests.to_vec();
        let mut mask = vec![false; 3];

        let landed = super::reach_toward(
            &model,
            &mut nodes,
            &mut mask,
            [0, 1, 2],
            end,
            ARM,
            (swing * clip_side, 1.0),
        );

        assert_near(landed, end, "the end stays on its goal");
        for (index, node) in nodes.iter().enumerate() {
            let turned = Quat::from_mat3a(&node.matrix3);
            assert!(
                (turned.dot(swing).abs() - 1.0).abs() <= 2e-7,
                "node {index} turned {turned:?}, not {swing:?}"
            );
        }
        assert_near(
            at(&nodes, 1),
            root + swing * (mid - root),
            "the elbow swings",
        );
    }

    #[test]
    fn a_moved_end_goal_keeps_the_hinge_axis_in_both_bones_of_a_bent_arm() {
        let rests = [
            Affine3A::from_translation(Vec3::new(0.2, 1.5, 0.3)),
            Affine3A::from_translation(Vec3::new(0.5, 1.5, 0.3)),
            Affine3A::from_translation(Vec3::new(0.75, 1.5, 0.7)),
        ];
        let model = Model::for_tests(
            rests
                .iter()
                .enumerate()
                .map(|(index, &rest)| ModelNode {
                    name: None,
                    parent: index.checked_sub(1),
                    local: index
                        .checked_sub(1)
                        .map_or(rest, |p| rests[p].inverse() * rest),
                    rest,
                })
                .collect(),
            Vec::new(),
        );
        let (root, mid, end) = (at(&rests, 0), at(&rests, 1), at(&rests, 2));
        let clip_hinge = (mid - root).cross(end - mid).normalize();
        let swing = Quat::from_axis_angle(Vec3::new(1.0, 2.0, -1.0).normalize(), 0.5);
        let goal = root + swing * (end - root) * 0.85;

        for toward in [Vec3::NEG_Y, Vec3::new(1.0, 1.0, 1.0), Vec3::Z] {
            let mut nodes = rests.to_vec();
            let mut mask = vec![false; 3];

            super::reach_toward(
                &model,
                &mut nodes,
                &mut mask,
                [0, 1, 2],
                goal,
                ARM,
                (toward, 1.0),
            );

            let hinge = (at(&nodes, 1) - root)
                .cross(at(&nodes, 2) - at(&nodes, 1))
                .normalize();
            for bone in [0, 1] {
                let own = Quat::from_mat3a(&nodes[bone].matrix3).inverse() * hinge;
                assert_near(own, clip_hinge, &format!("bone {bone}, toward {toward}"));
            }
        }
    }

    fn assert_near(actual: Vec3, expected: Vec3, what: &str) {
        assert!(
            actual.abs_diff_eq(expected, 1e-5),
            "{what}: {actual} != {expected}"
        );
    }

    fn perpendicular(v: Vec3, along: Vec3) -> Vec3 {
        (v - along * v.dot(along)).normalize()
    }

    #[test]
    fn a_straight_arm_bends_its_elbow_down_then_back() {
        let (shoulder, elbow, wrist) = (
            Vec3::new(0.1, 1.0, 0.1),
            Vec3::new(0.3, 0.5, 0.2),
            Vec3::new(0.5, 0.0, 0.3),
        );
        let slanted = (wrist - shoulder).normalize();

        let down = bend_pole(shoulder, elbow, wrist, slanted, ARM);

        assert_near(down, perpendicular(Vec3::NEG_Y, slanted), "down fallback");

        let (shoulder, elbow, wrist) = (
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.5, 0.0),
            Vec3::new(0.0, 0.0, 0.0),
        );

        let hanging = bend_pole(shoulder, elbow, wrist, Vec3::NEG_Y, ARM);
        let raised = bend_pole(shoulder, elbow, wrist, Vec3::Y, ARM);

        assert_near(hanging, Vec3::NEG_Z, "back when the arm points down");
        assert_near(raised, Vec3::NEG_Z, "back when the arm points up");
    }

    #[test]
    fn a_bent_clip_arm_keeps_its_elbow_side() {
        let (shoulder, elbow, wrist) = (
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.25, 1.2, 0.0),
            Vec3::new(0.5, 1.0, 0.0),
        );

        let pole = bend_pole(shoulder, elbow, wrist, Vec3::X, ARM);

        assert_near(pole, Vec3::Y, "the elbow stays up, not down");

        let turned = (Vec3::new(1.0, 0.0, 1.0)).normalize();
        let pole = bend_pole(shoulder, elbow, wrist, turned, ARM);

        assert_near(
            pole,
            perpendicular(elbow - shoulder, turned),
            "the clip's side, projected off the new direction",
        );
    }
}
