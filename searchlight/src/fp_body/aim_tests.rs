use moho_level::load_model;

use super::test_fixtures::{
    EYE_AHEAD, LIMIT, animator, busy, drawn, held, lean_toward, lean_tuning, load, moved, node,
    posed,
};
use super::*;
use crate::assets_root;
use crate::test_support::edit_glb_json;

/// The placeholder body with the spine bones in `extra` chained under `spine_01`, each under
/// the one before.
fn body_with_spines(extra: &[&str]) -> Model {
    let bytes = std::fs::read(assets_root().join(PLAYER_BODY)).expect("the placeholder body");
    let edited = edit_glb_json(&bytes, |json| {
        let nodes = json["nodes"].as_array_mut().expect("nodes");
        let mut parent = nodes
            .iter()
            .position(|node| node["name"] == "spine_01")
            .expect("the body has spine_01");
        for name in extra {
            let child = nodes.len();
            nodes.push(serde_json::json!({ "name": name, "translation": [0.0, 0.1, 0.0] }));
            let parent_node = nodes[parent].as_object_mut().expect("node object");
            parent_node
                .entry("children")
                .or_insert_with(|| serde_json::json!([]))
                .as_array_mut()
                .expect("children")
                .push(serde_json::json!(child));
            parent = child;
        }
    });
    let dir = tempfile::tempdir().expect("temp folder");
    let path = dir.path().join("body.glb");
    std::fs::write(&path, edited).expect("temp body");
    load_model(&path).expect("the edited body loads")
}

fn chain_names(model: &Model) -> Vec<(String, f32)> {
    aim_chain(model)
        .iter()
        .map(|link| {
            let name = model.nodes()[link.node].name.clone().expect("a named bone");
            (name, link.pitch_share)
        })
        .collect()
}

#[test]
fn aim_chain_uses_each_spine_bone_the_model_has_equally() {
    let one = load(PLAYER_BODY);
    let three = body_with_spines(&["spine_02", "spine_03"]);
    let skipping = body_with_spines(&["spine_03"]);

    let on_one = chain_names(&one);
    let on_three = chain_names(&three);
    let on_two = chain_names(&skipping);

    assert_eq!(on_one, [("spine_01".to_owned(), 1.0)]);
    let names: Vec<&str> = on_three.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["spine_01", "spine_02", "spine_03"]);
    for (name, share) in &on_three {
        assert!((share - 1.0 / 3.0).abs() < 1e-6, "{name}: {share}");
    }
    let names: Vec<&str> = on_two.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["spine_01", "spine_03"]);
    for (name, share) in &on_two {
        assert!((share - 0.5).abs() < 1e-6, "{name}: {share}");
    }
}

const LEG_BONES: [&str; 7] = [
    "pelvis", "thigh_l", "calf_l", "foot_l", "thigh_r", "calf_r", "foot_r",
];

#[test]
fn pitch_turns_spine_and_arms_and_leaves_leg_bones_unchanged() {
    let model = load(PLAYER_BODY);
    let animator = animator(&model);
    let level = posed(&model, &animator, &drawn(0.0, Lean::default()));

    let up = posed(&model, &animator, &drawn(0.5, Lean::default()));
    let down = posed(&model, &animator, &drawn(-0.5, Lean::default()));

    for (look, pose) in [("up", &up), ("down", &down)] {
        for bone in LEG_BONES {
            let at = node(&model, bone);
            assert!(
                pose.nodes()[at].abs_diff_eq(level.nodes()[at], 1e-6),
                "looking {look} moved {bone}"
            );
        }
        for bone in [
            "spine_01",
            "upperarm_l",
            "hand_l",
            "upperarm_r",
            "lowerarm_r",
            "hand_r",
            "head",
        ] {
            let at = node(&model, bone);
            assert!(
                moved(pose.nodes()[at], level.nodes()[at]),
                "looking {look} left {bone} where it was"
            );
        }
    }
    let hand = node(&model, "hand_r");
    let height = |pose: &FramePose| pose.nodes()[hand].translation.y;
    assert!(height(&up) > height(&level) + 0.02, "the rifle hand rises");
    assert!(
        height(&down) < height(&level) - 0.02,
        "the rifle hand drops"
    );
}

#[test]
fn frame_pose_uses_drawn_pitch_and_leaves_sim_animator() {
    let model = load(PLAYER_BODY);
    let mut animator = animator(&model);
    animator.set_aim_pitch(0.1);
    let reference = |pitch: f32| {
        let mut clone = animator.clone();
        clone.set_aim_pitch(pitch);
        clone.pose(&model)
    };

    let inside = posed(&model, &animator, &drawn(0.4, Lean::default()));
    let over = posed(&model, &animator, &drawn(1.2, Lean::default()));
    let under = posed(&model, &animator, &drawn(-1.2, Lean::default()));

    for (what, pose, expected) in [
        ("inside the limit", &inside, reference(0.4)),
        ("above the up limit", &over, reference(LIMIT)),
        ("below the down limit", &under, reference(-LIMIT)),
    ] {
        assert_eq!(pose.nodes().len(), expected.nodes().len(), "{what}");
        for (i, (got, want)) in pose.nodes().iter().zip(expected.nodes()).enumerate() {
            assert!(
                in_an_arm(&model, i) || got.abs_diff_eq(*want, 1e-5),
                "{what}: node {i}"
            );
        }
    }
}

/// Whether node `index` of `model` is an arm bone or rides one: the view places the arms.
fn in_an_arm(model: &Model, index: usize) -> bool {
    ["upperarm_l", "upperarm_r"]
        .iter()
        .any(|arm| crate::body::is_under(model, index, node(model, arm)))
}

#[test]
fn leaned_upper_body_head_lands_at_lean_shift_legs_stay() {
    let model = load(PLAYER_BODY);
    let animator = animator(&model);
    let upright = posed(&model, &animator, &drawn(0.0, Lean::default()));
    let head = node(&model, "head");
    let roll = 12.0_f32.to_radians();
    let cases = [
        ("right", lean_toward(LeanSide::Right, 10.0), 1.0),
        ("left", lean_toward(LeanSide::Left, 10.0), -1.0),
        ("half right", lean_toward(LeanSide::Right, 0.125), 0.5),
    ];

    for (name, lean, fraction) in cases {
        let leaned = posed(&model, &animator, &drawn(0.0, lean));

        let was = upright.nodes()[head];
        let now = leaned.nodes()[head];
        assert!(
            (now.translation.x - was.translation.x + 0.35 * fraction).abs() < 2e-3,
            "{name}: the head is at x {}, was {}",
            now.translation.x,
            was.translation.x
        );
        assert!(
            (now.translation.z - was.translation.z).abs() < 1e-4,
            "{name}: the slide is sideways only"
        );
        let turned = Quat::from_mat3a(&now.matrix3);
        let expected = Quat::from_rotation_z(roll * fraction) * Quat::from_mat3a(&was.matrix3);
        assert!(turned.angle_between(expected) < 1e-3, "{name}: the roll");
        // The head starts 0.65 m above the pelvis (1.60 m over 0.95 m), the hip pivot, and
        // the roll tips it that far along a circle: it drops 0.65 * (1 - cos roll).
        let drop = 0.65 * (1.0 - (roll * fraction).abs().cos());
        assert!(
            (now.translation.y - (was.translation.y - drop)).abs() < 1e-3,
            "{name}: the head is at y {}, should drop {drop} from {}",
            now.translation.y,
            was.translation.y
        );
        let rigid = ["spine_01", "neck_01", "head"];
        for (i, a) in rigid.iter().enumerate() {
            for b in &rigid[i + 1..] {
                let (a, b) = (node(&model, a), node(&model, b));
                let apart = |pose: &FramePose| {
                    pose.nodes()[a]
                        .translation
                        .distance(pose.nodes()[b].translation)
                };
                assert!(
                    (apart(&leaned) - apart(&upright)).abs() < 1e-4,
                    "{name}: the upper body is not rigid between nodes {a} and {b}"
                );
            }
        }
        for bone in LEG_BONES {
            let at = node(&model, bone);
            assert!(
                leaned.nodes()[at].abs_diff_eq(upright.nodes()[at], 1e-6),
                "{name}: {bone} moved"
            );
        }
        for bone in ["spine_01", "hand_r"] {
            let at = node(&model, bone);
            assert!(
                moved(leaned.nodes()[at], upright.nodes()[at]),
                "{name}: {bone} stayed upright"
            );
        }
    }
}

#[test]
fn frame_pose_is_unchanged_by_the_drawn_nodes_split() {
    let model = load(PLAYER_BODY);
    let mut animator = animator(&model);
    animator.set_aim_pitch(0.1);
    for drawn in [busy(), drawn(-1.2, Lean::default())] {
        let mut pitched = animator.clone();
        pitched.set_aim_pitch(body_pitch(drawn.pitch, &held()));
        let unleaned = pitched.pose(&model);

        let nodes = drawn_nodes(&model, &animator, &drawn, &held(), &lean_tuning());
        let pose = posed(&model, &animator, &drawn);

        assert_eq!(nodes.len(), model.nodes().len(), "one transform per node");
        assert_eq!(pose.nodes().len(), nodes.len());
        for (i, (got, want)) in pose.nodes().iter().zip(&nodes).enumerate() {
            assert!(got.abs_diff_eq(*want, 1e-6), "node {i} of {drawn:?}");
        }
        let pelvis = node(&model, "pelvis");
        let spine = node(&model, "spine_01");
        let head = node(&model, "head");
        assert!(
            nodes[pelvis].abs_diff_eq(unleaned.nodes()[pelvis], 1e-6),
            "the pelvis keeps the pitched pose"
        );
        assert_eq!(
            nodes[spine].abs_diff_eq(unleaned.nodes()[spine], 1e-4),
            drawn.lean.amount() == 0.0,
            "the lean moves the upper body and only then"
        );
        let standing =
            Affine3A::from_rotation_translation(Quat::from_rotation_y(drawn.yaw), drawn.feet);
        let at = standing.transform_point3(nodes[head].translation.into());
        let spot = head_spot(drawn.eye, view_forward(drawn.yaw, drawn.pitch), &held());
        let root = Affine3A::from_translation(pin_offset(at, spot, VerticalHold::Floor)) * standing;
        assert!(pose.root().abs_diff_eq(root, 1e-5), "the pin of {drawn:?}");
    }
}

#[test]
fn the_body_stands_on_the_feet_turned_by_the_yaw_with_its_head_just_behind_the_eye() {
    let model = load(PLAYER_BODY);
    let animator = animator(&model);
    let floor = 0.3;
    let drawn = Drawn {
        feet: Vec3::new(1.0, floor, 2.0),
        eye: Vec3::new(1.4, floor + 1.63, 2.5),
        ..busy()
    };

    let pose = posed(&model, &animator, &drawn);

    let head = pose.world(node(&model, "head")).translation;
    // At yaw 0.7 and pitch 0.3 the view's level part is cos 0.3 * (sin 0.7, 0, cos 0.7); the
    // head sits EYE_AHEAD back along it.
    let spot = drawn.eye - Vec3::new(0.7_f32.sin(), 0.0, 0.7_f32.cos()) * 0.3_f32.cos() * EYE_AHEAD;
    assert!((head.x - spot.x).abs() < 1e-3, "{head:?} vs {spot:?}");
    assert!((head.z - spot.z).abs() < 1e-3, "{head:?} vs {spot:?}");
    let rest_y = |name: &str| model.node(name).expect("a bone").rest.translation.y;
    for bone in ["foot_l", "foot_r"] {
        let at = pose.world(node(&model, bone)).translation;
        assert!(
            (at.y - (floor + rest_y(bone))).abs() < 1e-3,
            "{bone} is at {at:?}, the floor is at {floor}"
        );
    }
    let pelvis = pose.world(node(&model, "pelvis")).translation;
    assert!(
        (pelvis.y - (floor + rest_y("pelvis"))).abs() < 1e-3,
        "{pelvis:?}"
    );
    let forward = pose.root().matrix3 * Vec3::Z;
    assert!(
        forward.distance(Vec3::new(0.7_f32.sin(), 0.0, 0.7_f32.cos())) < 1e-4,
        "{forward:?}"
    );
}

/// The posed head bone's world position under the Eye pin of `drawn`.
fn pinned_head(model: &Model, drawn: &Drawn) -> Vec3 {
    let pose = frame_pose(model, &animator(model), drawn, &held(), &lean_tuning());
    Vec3::from(pose.world(node(model, "head")).translation)
}

#[test]
fn a_lean_moves_the_pinned_head_sideways_and_never_off_the_eye_height() {
    let body = load(PLAYER_BODY);
    let lift = 0.05;

    for side in [LeanSide::Right, LeanSide::Left] {
        let drawn = Drawn {
            lean: lean_toward(side, 10.0),
            hold: VerticalHold::Eye { lift },
            ..busy()
        };

        let head = pinned_head(&body, &drawn);

        assert!(
            drawn.lean.amount().abs() > 0.99,
            "{side:?} reaches the full lean"
        );
        assert!(
            (head.y - (drawn.eye.y + lift)).abs() < 1e-4,
            "{side:?}: the head is at {head:?}, the eye at {:?}",
            drawn.eye
        );
    }
}

#[test]
fn a_pitch_past_the_body_limit_keeps_the_pinned_head_on_the_eye() {
    let body = load(PLAYER_BODY);

    for pitch in [1.5, -1.5] {
        let drawn = Drawn {
            pitch,
            lean: Lean::default(),
            hold: VerticalHold::Eye { lift: 0.0 },
            ..busy()
        };

        let head = pinned_head(&body, &drawn);

        let spot = head_spot(drawn.eye, view_forward(drawn.yaw, pitch), &held());
        assert!(
            (head.y - drawn.eye.y).abs() < 1e-4,
            "pitch {pitch}: {head:?}"
        );
        assert!(
            (head.x - spot.x).abs() < 1e-4,
            "pitch {pitch}: {head:?} vs {spot:?}"
        );
        assert!(
            (head.z - spot.z).abs() < 1e-4,
            "pitch {pitch}: {head:?} vs {spot:?}"
        );
    }
}

#[test]
fn a_turned_view_over_offset_feet_pins_the_head_under_the_eye_spot() {
    let body = load(PLAYER_BODY);
    let lift = 0.02;
    let drawn = Drawn {
        yaw: 2.0,
        pitch: 0.0,
        eye: Vec3::new(4.0, 0.5, 6.0),
        feet: Vec3::new(5.0, -3.0, 7.0),
        lean: Lean::default(),
        hold: VerticalHold::Eye { lift },
    };

    let head = pinned_head(&body, &drawn);

    let spot = head_spot(drawn.eye, view_forward(2.0, 0.0), &held());
    assert!((head.y - (drawn.eye.y + lift)).abs() < 1e-4, "{head:?}");
    assert!((head.x - spot.x).abs() < 1e-4, "{head:?} vs {spot:?}");
    assert!((head.z - spot.z).abs() < 1e-4, "{head:?} vs {spot:?}");
}

#[test]
fn a_model_with_no_spine_bones_has_an_empty_aim_chain_and_still_poses() {
    let bytes = std::fs::read(assets_root().join(PLAYER_BODY)).expect("the placeholder body");
    let edited = edit_glb_json(&bytes, |json| {
        let spine = json["nodes"]
            .as_array_mut()
            .expect("nodes")
            .iter_mut()
            .find(|node| node["name"] == "spine_01")
            .expect("the body has spine_01");
        spine["name"] = serde_json::json!("torso_bone");
    });
    let dir = tempfile::tempdir().expect("temp folder");
    let path = dir.path().join("body.glb");
    std::fs::write(&path, edited).expect("temp body");
    let model = load_model(&path).expect("the edited body loads");

    let chain = aim_chain(&model);
    let animator = animator(&model);
    let level = posed(&model, &animator, &drawn(0.0, Lean::default()));
    let up = posed(&model, &animator, &drawn(0.5, Lean::default()));

    assert!(chain.is_empty(), "{chain:?}");
    for (i, (a, b)) in level.nodes().iter().zip(up.nodes()).enumerate() {
        assert!(
            in_an_arm(&model, i) || a.abs_diff_eq(*b, 1e-6),
            "pitch moved node {i}"
        );
    }
}
