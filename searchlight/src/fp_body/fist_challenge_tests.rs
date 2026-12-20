use moho_core::content::{ContentError, ContentRoots};
use moho_level::ModelNode;

use super::fist::{finger_report_of, lay_over};
use super::*;

fn load_text(text: &str) -> Result<Fist, ContentError> {
    let dir = tempfile::tempdir().expect("temp folder");
    std::fs::write(dir.path().join("fist.toml"), text).expect("temp fist.toml");
    let roots = ContentRoots::base(dir.path()).expect("the temp folder is a root");
    Fist::load(&roots)
}

fn file(curl: &str, thumb_curl: &str, axis: &str) -> String {
    format!("[fist]\ncurl = {curl}\nthumb_curl = {thumb_curl}\naxis = {axis}\ntrusted = []\n")
}

const WHOLE_CURL: &str = "[70.0, 80.0, 50.0]";
const WHOLE_AXIS: &str = "[1.0, 0.0, 0.0]";

#[test]
fn a_fist_file_whose_axis_is_zero_or_not_finite_is_refused_naming_it() {
    for axis in ["[0.0, 0.0, 0.0]", "[nan, 0.0, 0.0]", "[1.0, inf, 0.0]"] {
        let error = load_text(&file(WHOLE_CURL, WHOLE_CURL, axis)).expect_err(axis);

        assert!(error.to_string().contains("axis"), "{axis}: {error}");
    }
    load_text(&file(WHOLE_CURL, WHOLE_CURL, "[0.0, 0.0, 2.0]"))
        .expect("a long axis is a direction");
}

#[test]
fn a_fist_file_whose_curl_is_not_finite_is_refused_naming_the_key() {
    let curl_error = load_text(&file("[70.0, nan, 50.0]", WHOLE_CURL, WHOLE_AXIS))
        .expect_err("a nan curl is refused");
    let thumb_error = load_text(&file(WHOLE_CURL, "[30.0, 35.0, inf]", WHOLE_AXIS))
        .expect_err("an infinite thumb curl is refused");

    assert!(curl_error.to_string().contains("curl"), "{curl_error}");
    assert!(
        !curl_error.to_string().contains("thumb_curl"),
        "{curl_error}"
    );
    assert!(
        thumb_error.to_string().contains("thumb_curl"),
        "{thumb_error}"
    );
}

fn bone(name: &str, parent: Option<usize>) -> ModelNode {
    let local = Affine3A::from_translation(Vec3::new(0.0, -0.03, 0.0));
    ModelNode {
        name: Some(name.to_owned()),
        parent,
        local,
        rest: local,
    }
}

/// A root, `hand_l`, and one finger chain of `joints` bones under the hand.
fn hand_with_chain(joints: usize) -> Vec<ModelNode> {
    let mut nodes = vec![bone("root", None), bone("hand_l", Some(0))];
    for depth in 1..=joints {
        nodes.push(bone(
            &format!("digit_index_{depth}_l"),
            Some(nodes.len() - 1),
        ));
    }
    nodes
}

#[test]
fn the_report_names_the_deepest_chain_past_three_joints_and_says_the_extras_take_the_distal_curl() {
    let three = finger_report_of(&hand_with_chain(3));
    let four = finger_report_of(&hand_with_chain(4));
    let five = finger_report_of(&hand_with_chain(5));

    assert!(!three.contains("deepest"), "{three}");
    assert!(
        four.contains("4 joints") && four.contains("distal curl"),
        "{four}"
    );
    assert!(
        five.contains("5 joints") && five.contains("distal curl"),
        "{five}"
    );
    assert!(four.starts_with("finger bones: 4 left, 0 right"), "{four}");
}

#[test]
fn joints_past_the_third_take_the_distal_curl() {
    let nodes = hand_with_chain(5);
    let fist = Fist {
        curl: [10.0, 20.0, 30.0],
        thumb_curl: [1.0, 2.0, 3.0],
        axis: Vec3::X,
        trusted: Vec::new(),
        enabled: true,
    };
    let mut posed = vec![Affine3A::IDENTITY; nodes.len()];
    for (index, node) in nodes.iter().enumerate() {
        let parent = node
            .parent
            .map_or(Affine3A::IDENTITY, |parent| posed[parent]);
        posed[index] = parent * node.local;
    }

    lay_over(&nodes, &mut posed, &fist);

    for (joint, degrees) in [(2, 10.0), (3, 20.0), (4, 30.0), (5, 30.0), (6, 30.0)] {
        let parent = nodes[joint].parent.expect("a finger has a parent");
        let turn = (posed[parent] * nodes[joint].local).inverse() * posed[joint];
        let want = Affine3A::from_quat(Quat::from_axis_angle(Vec3::X, f32::to_radians(degrees)));
        assert!(turn.abs_diff_eq(want, 1e-4), "joint {joint}: {turn:?}");
    }
}
