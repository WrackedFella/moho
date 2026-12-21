//! The two-bone reach shared by the feet and the hands.

use glam::{Affine3A, Quat, Vec3};

use crate::Model;

/// The bend fallbacks of a leg: a knee bends forward (+Z), then sideways (+X).
pub(crate) const LEG: (Vec3, Vec3) = (Vec3::Z, Vec3::X);

/// The bend fallbacks of an arm: an elbow bends down (-Y), then back (-Z).
pub(crate) const ARM: (Vec3, Vec3) = (Vec3::NEG_Y, Vec3::NEG_Z);

/// Where `node` sits in `nodes`.
pub(crate) fn at(nodes: &[Affine3A], node: usize) -> Vec3 {
    Vec3::from(nodes[node].translation)
}

/// `v` scaled to unit length, or `fallback` when it has none.
pub(crate) fn unit(v: Vec3, fallback: Vec3) -> Vec3 {
    let length = v.length();
    if length > 1e-12 { v / length } else { fallback }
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
/// that small angle, so only the near-opposite case, where it vanishes, uses glam's.
pub(crate) fn rotation_arc(from: Vec3, to: Vec3) -> Quat {
    let dot = from.dot(to);
    if dot < NEAR_OPPOSITE {
        return Quat::from_rotation_arc(from, to);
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
    let (root, mid, end) = (
        at(nodes, root_node),
        at(nodes, mid_node),
        at(nodes, end_node),
    );
    let (upper_len, lower_len) = (mid.distance(root), end.distance(mid));
    let wanted = end_goal - root;
    let reach = clamped_reach(wanted.length(), upper_len, lower_len);
    let along = unit(wanted, unit(end - root, Vec3::NEG_Y));
    let pole = bend_pole(root, mid, end, along, fallbacks);

    let forward = (reach * reach + upper_len * upper_len - lower_len * lower_len) / (2.0 * reach);
    let bend = (upper_len * upper_len - forward * forward).max(0.0).sqrt();
    let new_mid = root + along * forward + pole * bend;
    let new_end = root + along * reach;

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

#[cfg(test)]
mod tests {
    use glam::{Affine3A, Quat, Vec3};

    use super::{ARM, LEG, at, bend_pole, reach, rotation_arc};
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
