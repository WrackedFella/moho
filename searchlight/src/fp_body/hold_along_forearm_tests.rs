use glam::Mat3A;

use super::test_fixtures::{load, node, rifle};
use super::*;

/// The full body, its rest pose as world transforms, and `elbow`, `hand` and the hold's rotation
/// set by hand. The hold stays where the rest pose has it.
struct Laid {
    model: Model,
    nodes: Vec<Affine3A>,
    hold: usize,
}

fn laid(elbow: Vec3, hand: Vec3, hold_turn: Quat) -> Laid {
    let model = load(BODY);
    let mut nodes = model.rest_pose().nodes().to_vec();
    let hold = node(&model, RIFLE_HAND.hold);
    nodes[bone(&model, Bone::LowerArmR)] = Affine3A::from_translation(elbow);
    nodes[bone(&model, Bone::HandR)] = Affine3A::from_translation(hand);
    nodes[hold] = Affine3A::from_rotation_translation(hold_turn, Vec3::new(0.3, 1.1, 0.2));
    Laid { model, nodes, hold }
}

fn barrel(at: Affine3A) -> Vec3 {
    Vec3::from(at.matrix3.z_axis).normalize()
}

const ELBOW: Vec3 = Vec3::new(0.1, 1.2, 0.0);

fn forearm() -> Vec3 {
    Vec3::new(0.3, -0.2, 0.9).normalize()
}

#[test]
fn a_barrel_opposite_the_forearm_is_turned_onto_it_without_a_nan() {
    let direction = forearm();
    let mut body = laid(
        ELBOW,
        ELBOW + direction * 0.25,
        Quat::from_rotation_arc(Vec3::Z, -direction),
    );

    lay_hold_along_forearm(&body.model, &mut body.nodes);

    let hold = body.nodes[body.hold];
    assert!(hold.to_cols_array().iter().all(|v| v.is_finite()));
    let off = barrel(hold).angle_between(direction).to_degrees();
    assert!(off < 0.5, "the barrel is {off} degrees off the forearm");
}

#[test]
fn a_barrel_already_along_the_forearm_leaves_the_hold_unchanged() {
    let direction = forearm();
    let mut body = laid(
        ELBOW,
        ELBOW + direction * 0.25,
        Quat::from_rotation_arc(Vec3::Z, direction),
    );
    let before = body.nodes[body.hold];

    lay_hold_along_forearm(&body.model, &mut body.nodes);

    assert!(body.nodes[body.hold].abs_diff_eq(before, 1e-5));
}

#[test]
fn a_forearm_of_no_length_leaves_every_node_unchanged() {
    let mut body = laid(ELBOW, ELBOW, Quat::from_rotation_x(0.8));
    let before = body.nodes.clone();

    lay_hold_along_forearm(&body.model, &mut body.nodes);

    assert_eq!(body.nodes, before);
}

#[test]
fn only_the_hold_changes_and_it_stays_where_it_was() {
    let direction = forearm();
    let mut body = laid(
        ELBOW,
        ELBOW + direction * 0.25,
        Quat::from_euler(glam::EulerRot::XYZ, 0.3, 0.7, -0.4),
    );
    let before = body.nodes.clone();

    lay_hold_along_forearm(&body.model, &mut body.nodes);

    for (index, (after, before)) in body.nodes.iter().zip(&before).enumerate() {
        if index != body.hold {
            assert_eq!(after, before, "node {index} moved");
        }
    }
    assert_eq!(
        body.nodes[body.hold].translation,
        before[body.hold].translation
    );
    assert_ne!(body.nodes[body.hold], before[body.hold], "the hold turned");
}

#[test]
fn the_turn_is_the_smallest_one_with_no_roll_of_its_own() {
    let direction = forearm();
    let start = Quat::from_euler(glam::EulerRot::XYZ, 0.3, 0.7, -0.4);
    let mut body = laid(ELBOW, ELBOW + direction * 0.25, start);
    let before = body.nodes[body.hold];
    let arc = Quat::from_rotation_arc(barrel(before), direction);

    lay_hold_along_forearm(&body.model, &mut body.nodes);

    let hold = body.nodes[body.hold];
    let want = Mat3A::from_quat(arc) * before.matrix3;
    assert!(hold.matrix3.abs_diff_eq(want, 1e-5));
    let side = Vec3::from(before.matrix3.x_axis);
    assert!(Vec3::from(hold.matrix3.x_axis).abs_diff_eq(arc * side, 1e-5));
}

#[test]
fn a_model_with_no_hold_leaves_the_nodes_unchanged() {
    let model = rifle();
    let mut nodes = model.rest_pose().nodes().to_vec();
    let before = nodes.clone();

    lay_hold_along_forearm(&model, &mut nodes);

    assert_eq!(nodes, before);
}
