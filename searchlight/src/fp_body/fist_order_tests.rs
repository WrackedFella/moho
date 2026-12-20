use moho_core::content::ContentRoots;
use moho_level::ModelNode;

use super::fist::{finger_bones_of, lay_over};
use super::test_fixtures::load;
use super::*;

const SAME: f32 = 1e-4;

fn bone(name: &str, parent: Option<usize>, at: Vec3) -> ModelNode {
    let local = Affine3A::from_translation(at);
    ModelNode {
        name: Some(name.to_owned()),
        parent,
        local,
        rest: local,
    }
}

/// A body in node order, parents first: two hands, fingers on them, a thumb and a hold point.
fn in_order() -> Vec<ModelNode> {
    vec![
        bone("root", None, Vec3::ZERO),
        bone("hand_l", Some(0), Vec3::new(0.2, 1.0, 0.0)),
        bone("digit_index_1_l", Some(1), Vec3::new(0.0, -0.12, 0.0)),
        bone("digit_index_2_l", Some(2), Vec3::new(0.0, -0.03, 0.0)),
        bone("hold_l", Some(1), Vec3::new(0.0, 0.0, 0.3)),
        bone("digit_thumb_1_l", Some(1), Vec3::new(0.03, -0.03, 0.0)),
        bone("hand_r", Some(0), Vec3::new(-0.2, 1.0, 0.0)),
        bone("digit_index_1_r", Some(6), Vec3::new(0.0, -0.12, 0.0)),
    ]
}

/// `nodes` listed in reverse, so every child comes before its parent; each node's new index is
/// `nodes.len() - 1 - old`.
fn reversed(nodes: &[ModelNode]) -> Vec<ModelNode> {
    let last = nodes.len() - 1;
    nodes
        .iter()
        .rev()
        .map(|node| ModelNode {
            parent: node.parent.map(|parent| last - parent),
            ..node.clone()
        })
        .collect()
}

/// A clip-like pose of `nodes` (parents first): a turned hand, fingers bent a little.
fn posed(nodes: &[ModelNode]) -> Vec<Affine3A> {
    let mut world = vec![Affine3A::IDENTITY; nodes.len()];
    for (index, node) in nodes.iter().enumerate() {
        let parent = node
            .parent
            .map_or(Affine3A::IDENTITY, |parent| world[parent]);
        let turn = Affine3A::from_rotation_z(0.1 * index as f32);
        world[index] = parent * node.local * turn;
    }
    world
}

#[test]
fn a_body_listing_children_before_parents_gets_the_same_fists_as_one_listing_parents_first() {
    let fist = Fist {
        curl: [75.0, 90.0, 60.0],
        thumb_curl: [30.0, 35.0, 30.0],
        axis: Vec3::X,
        trusted: Vec::new(),
        enabled: true,
    };
    let forward = in_order();
    let backward = reversed(&forward);
    let last = forward.len() - 1;
    let before = posed(&forward);
    let mut in_order_nodes = before.clone();
    let mut reversed_nodes: Vec<Affine3A> = before.iter().rev().copied().collect();

    lay_over(&forward, &mut in_order_nodes, &fist);
    lay_over(&backward, &mut reversed_nodes, &fist);

    let fingers = [2, 3, 5, 7];
    for index in 0..=last {
        assert!(
            in_order_nodes[index].abs_diff_eq(reversed_nodes[last - index], SAME),
            "node {index} ({:?}) differs with the order",
            forward[index].name
        );
        let curled = fingers.contains(&index);
        assert_eq!(
            !in_order_nodes[index].abs_diff_eq(before[index], 1e-3),
            curled,
            "node {index} ({:?})",
            forward[index].name
        );
    }
    assert_eq!(
        finger_bones_of(&forward),
        FingerBones {
            left: vec![2, 3, 5],
            right: vec![7]
        }
    );
    let found = finger_bones_of(&backward);
    assert_eq!(
        (found.left, found.right),
        (vec![last - 5, last - 3, last - 2], vec![last - 7])
    );
}

fn roots_with(text: &str) -> (tempfile::TempDir, ContentRoots) {
    let dir = tempfile::tempdir().expect("temp folder");
    std::fs::write(dir.path().join("fist.toml"), text).expect("temp fist.toml");
    let roots = ContentRoots::base(dir.path()).expect("the temp folder is a root");
    (dir, roots)
}

#[test]
fn a_loaded_fist_with_no_curl_still_straightens_the_fingers_and_is_not_off() {
    let (_dir, roots) = roots_with(
        "[fist]\ncurl = [0.0, 0.0, 0.0]\nthumb_curl = [0.0, 0.0, 0.0]\naxis = [1.0, 0.0, 0.0]\ntrusted = []\n",
    );
    let body = load(crate::body::PLAYER_BODY);
    let fist = Fist::load(&roots).expect("a straight fist loads");
    let mut nodes = body.rest_pose().nodes().to_vec();
    let finger = body
        .nodes()
        .iter()
        .position(|node| node.name.as_deref() == Some("digit_index_1_l"))
        .expect("the body has fingers");
    nodes[finger] *= Affine3A::from_rotation_x(0.7);
    let clip_posed = nodes.clone();

    lay_fists(&body, &mut nodes, &fist, &["rifle_idle"]);

    assert_ne!(fist, Fist::off());
    assert!(
        !nodes[finger].abs_diff_eq(clip_posed[finger], 1e-3),
        "the clip's finger was left"
    );
    let rest = body.rest_pose();
    for index in finger_bones(&body).left {
        assert!(
            nodes[index].abs_diff_eq(rest.nodes()[index], SAME),
            "finger node {index} is not straight"
        );
    }
}
