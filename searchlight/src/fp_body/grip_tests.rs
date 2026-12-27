use moho_level::load_model;

use super::checks::{BORE_CLIPS, CROUCH_CLIPS, Limits, check_clips, check_listed};
use super::test_fixtures::{held_models, held_with_body, load, magazine, model_from, rifle};
use super::*;
use crate::assets_root;
use crate::test_support::edit_glb_json;

/// The placeholder rifle with `grip_l` moved `metres` along the rifle's length.
fn rifle_with_grip_l_moved(metres: f64) -> Model {
    let bytes = std::fs::read(assets_root().join(RIFLE)).expect("the placeholder rifle");
    let edited = edit_glb_json(&bytes, |json| {
        let grip = json["nodes"]
            .as_array_mut()
            .expect("nodes")
            .iter_mut()
            .find(|node| node["name"] == "grip_l")
            .expect("the rifle has grip_l");
        let at = grip["translation"][2].as_f64().expect("grip_l is placed");
        grip["translation"][2] = serde_json::json!(at + metres);
    });
    model_from(&edited, "rifle.glb")
}

/// The placeholder body whose clips in `names` leave the left arm unkeyed, so the hand stays
/// at the rest pose. A clip the body has is edited in place; a name it lacks becomes a copy of
/// `rifle_walk` with the same edit.
fn body_with_a_loose_left_arm_in(names: &[&str]) -> Model {
    let bytes = std::fs::read(assets_root().join(PLAYER_BODY)).expect("the placeholder body");
    let edited = edit_glb_json(&bytes, |json| {
        let arm: Vec<usize> = ["upperarm_l", "lowerarm_l", "hand_l"]
            .iter()
            .map(|name| {
                json["nodes"]
                    .as_array()
                    .expect("nodes")
                    .iter()
                    .position(|node| node["name"] == *name)
                    .unwrap_or_else(|| panic!("the body has {name}"))
            })
            .collect();
        let animations = json["animations"].as_array_mut().expect("animations");
        let walk = animations
            .iter()
            .find(|clip| clip["name"] == "rifle_walk")
            .expect("the body walks with the rifle")
            .clone();
        for name in names {
            let existing = animations.iter().position(|clip| clip["name"] == *name);
            let mut clip = existing.map_or_else(|| walk.clone(), |at| animations[at].clone());
            clip["name"] = serde_json::json!(name);
            clip["channels"]
                .as_array_mut()
                .expect("channels")
                .retain(|channel| {
                    let target = channel["target"]["node"].as_u64().expect("a target node");
                    !arm.contains(&(target as usize))
                });
            match existing {
                Some(at) => animations[at] = clip,
                None => animations.push(clip),
            }
        }
    });
    model_from(&edited, "body.glb")
}

#[test]
fn a_rifle_whose_left_grip_is_four_centimetres_off_names_the_clip_and_the_moment() {
    let held = HeldModels {
        rifle: Arc::new(rifle_with_grip_l_moved(0.04)),
        ..held_models()
    };

    let result = bore_check(&held, &BobRun::shipped());

    let Err(
        fault @ BoreFault::HandOffGrip {
            clip,
            time,
            distance,
        },
    ) = result
    else {
        panic!("expected the left hand off its grip, got {result:?}");
    };
    assert_eq!(clip, "rifle_idle");
    assert_eq!(time, 0.0);
    assert!((distance - 0.04).abs() < 0.01, "{distance}");
    let message = fault.to_string();
    assert!(message.contains("rifle_idle"), "{message}");
    assert!(message.contains("left hand"), "{message}");
}

#[test]
fn a_left_grip_one_and_a_half_centimetres_off_passes() {
    let held = HeldModels {
        rifle: Arc::new(rifle_with_grip_l_moved(0.015)),
        ..held_models()
    };

    let result = bore_check(&held, &BobRun::shipped());

    assert_eq!(result, Ok(()));
}

#[test]
fn a_left_hand_that_misses_only_in_the_walk_clip_names_the_walk_clip() {
    let held = held_with_body(body_with_a_loose_left_arm_in(&["rifle_walk"]));

    let result = bore_check(&held, &BobRun::shipped());

    let Err(BoreFault::HandOffGrip { clip, distance, .. }) = result else {
        panic!("expected the left hand off its grip in the walk, got {result:?}");
    };
    assert_eq!(clip, "rifle_walk");
    assert!(distance > GRIP_TOLERANCE, "{distance}");
}

#[test]
fn a_listed_clip_the_body_has_is_checked_for_its_grip() {
    let held = held_with_body(body_with_a_loose_left_arm_in(&["rifle_walk"]));

    let only_idle = check_clips(&held, &BobRun::shipped(), &["rifle_idle"], &[]);
    let with_walk = check_clips(&held, &BobRun::shipped(), &["rifle_idle"], &["rifle_walk"]);

    assert_eq!(only_idle, Ok(()));
    assert!(
        matches!(
            with_walk,
            Err(BoreFault::HandOffGrip {
                clip: "rifle_walk",
                ..
            })
        ),
        "{with_walk:?}"
    );
}

#[test]
fn a_listed_clip_the_body_lacks_is_skipped() {
    let held = held_models();

    let result = check_clips(
        &held,
        &BobRun::shipped(),
        &["rifle_idle"],
        &["rifle_jog_not_in_this_body"],
    );

    assert_eq!(result, Ok(()));
}

#[test]
fn a_body_without_a_gait_clip_is_not_refused() {
    for name in [
        "rifle_jog_slow",
        "rifle_jog",
        "rifle_run",
        "rifle_crouch_idle",
        "rifle_crouch_walk",
    ] {
        let held = HeldModels {
            body: Arc::new(crate::test_support::model_without_clip(
                PLAYER_BODY,
                &[name],
            )),
            full_body: Arc::new(crate::test_support::model_without_clip(
                crate::body::BODY,
                &[name],
            )),
            ..held_models()
        };
        assert!(held.body.clip(name).is_none(), "the body has {name}");

        let result = bore_check(&held, &BobRun::shipped());

        assert_eq!(result, Ok(()), "{name}");
    }
}

#[test]
fn a_body_with_a_gait_clip_gets_it_checked_for_its_grip() {
    for name in [
        "rifle_jog_slow",
        "rifle_jog",
        "rifle_run",
        "rifle_crouch_idle",
        "rifle_crouch_walk",
    ] {
        let held = held_with_body(body_with_a_loose_left_arm_in(&[name]));

        let result = bore_check(&held, &BobRun::shipped());

        assert!(
            matches!(&result, Err(BoreFault::HandOffGrip { clip, .. }) if *clip == name),
            "{name}: {result:?}"
        );
    }
}

#[test]
fn a_body_with_a_low_ready_clip_is_not_checked_for_its_grip() {
    let held = held_with_body(body_with_a_loose_left_arm_in(&["rifle_low_ready"]));

    let result = bore_check(&held, &BobRun::shipped());

    assert_eq!(result, Ok(()));
}

#[test]
fn the_placeholder_holds_the_grip_within_one_centimetre() {
    let limits = Limits {
        grip: 0.01,
        ..Limits::SHIPPED
    };

    let result = check_listed(
        &held_models(),
        &BobRun::shipped(),
        limits,
        &BORE_CLIPS,
        &CROUCH_CLIPS,
    );

    assert_eq!(result, Ok(()));
}

#[test]
fn a_crouch_clip_with_a_loose_left_hand_is_refused_naming_it() {
    let held = held_with_body(body_with_a_loose_left_arm_in(&["rifle_crouch_idle"]));

    let result = bore_check(&held, &BobRun::shipped());

    let Err(BoreFault::HandOffGrip { clip, .. }) = result else {
        panic!("expected the left hand off its grip, got {result:?}");
    };
    assert_eq!(clip, "rifle_crouch_idle");
}

#[test]
#[should_panic(expected = "checked for rifle_walk")]
fn a_body_without_a_required_clip_panics_naming_it() {
    let bytes = std::fs::read(assets_root().join(PLAYER_BODY)).expect("the placeholder body");
    let edited = edit_glb_json(&bytes, |json| {
        let clip = json["animations"]
            .as_array_mut()
            .expect("animations")
            .iter_mut()
            .find(|clip| clip["name"] == "rifle_walk")
            .expect("the body walks with the rifle");
        clip["name"] = serde_json::json!("rifle_stroll");
    });
    let held = held_with_body(model_from(&edited, "body.glb"));

    let _ = bore_check(&held, &BobRun::shipped());
}

fn model_without_point(file: &str, point: &str) -> Model {
    let bytes = std::fs::read(assets_root().join(file)).expect("the model");
    let edited = edit_glb_json(&bytes, |json| {
        let node = json["nodes"]
            .as_array_mut()
            .expect("nodes")
            .iter_mut()
            .find(|node| node["name"] == point)
            .unwrap_or_else(|| panic!("{file} has {point}"));
        node["name"] = serde_json::json!("point_elsewhere");
    });
    model_from(&edited, "model.glb")
}

#[test]
fn a_body_without_hold_l_is_refused() {
    let headless = HeldModels {
        body: Arc::new(model_without_point(PLAYER_BODY, "hold_l")),
        ..held_models()
    };
    let full = HeldModels {
        full_body: Arc::new(model_without_point(crate::body::BODY, "hold_l")),
        ..held_models()
    };

    let intact = held_models().check();
    let headless = headless.check();
    let full = full.check();

    assert!(intact.is_ok(), "{intact:?}");
    assert!(
        matches!(
            headless,
            Err(BodyError::NoPoint { file, point: "hold_l" }) if file == PLAYER_BODY
        ),
        "{headless:?}"
    );
    assert!(
        matches!(
            full,
            Err(BodyError::NoPoint { file, point: "hold_l" }) if file == crate::body::BODY
        ),
        "{full:?}"
    );
}

#[test]
fn a_rifle_without_grip_l_is_refused() {
    let held = HeldModels {
        rifle: Arc::new(model_without_point(RIFLE, "grip_l")),
        ..held_models()
    };

    let refused = held.check();

    assert!(
        matches!(
            refused,
            Err(BodyError::NoPoint { file, point: "grip_l" }) if file == RIFLE
        ),
        "{refused:?}"
    );
}

#[test]
fn held_models_check_refuses_a_full_body_without_hold_r() {
    let bytes = std::fs::read(assets_root().join(crate::body::BODY)).expect("the full body");
    let edited = edit_glb_json(&bytes, |json| {
        let hold = json["nodes"]
            .as_array_mut()
            .expect("nodes")
            .iter_mut()
            .find(|node| node["name"] == "hold_r")
            .expect("the full body has hold_r");
        hold["name"] = serde_json::json!("hold_elsewhere");
    });
    let dir = tempfile::tempdir().expect("temp folder");
    let path = dir.path().join("body.glb");
    std::fs::write(&path, edited).expect("temp body");
    let intact = HeldModels {
        body: Arc::new(load(PLAYER_BODY)),
        full_body: Arc::new(load(crate::body::BODY)),
        rifle: Arc::new(rifle()),
        magazine: Arc::new(magazine()),
    };
    let without = HeldModels {
        full_body: Arc::new(load_model(&path).expect("the edited body loads")),
        ..intact.clone()
    };

    let accepted = intact.check();
    let refused = without.check();

    assert!(accepted.is_ok(), "{accepted:?}");
    assert!(
        matches!(
            refused,
            Err(BodyError::NoPoint { file, point: "hold_r" }) if file == crate::body::BODY
        ),
        "{refused:?}"
    );
}

/// The placeholder body whose left forearm and hand are `factor` of their length: a short arm
/// that reaches the rifle level and runs out of reach looking steeply.
fn body_with_a_short_left_arm(factor: f64) -> Model {
    let bytes = std::fs::read(assets_root().join(PLAYER_BODY)).expect("the placeholder body");
    let edited = edit_glb_json(&bytes, |json| {
        for name in ["lowerarm_l", "hand_l"] {
            let bone = json["nodes"]
                .as_array_mut()
                .expect("nodes")
                .iter_mut()
                .find(|node| node["name"] == name)
                .unwrap_or_else(|| panic!("the body has {name}"));
            for axis in 0..3 {
                let at = bone["translation"][axis].as_f64().expect("a placed bone");
                bone["translation"][axis] = serde_json::json!(at * factor);
            }
        }
    });
    model_from(&edited, "body.glb")
}

/// The placeholder rifle with `grip_l` at `at`.
fn rifle_with_grip_l_at(at: Vec3) -> Model {
    let bytes = std::fs::read(assets_root().join(RIFLE)).expect("the placeholder rifle");
    let edited = edit_glb_json(&bytes, |json| {
        let grip = json["nodes"]
            .as_array_mut()
            .expect("nodes")
            .iter_mut()
            .find(|node| node["name"] == "grip_l")
            .expect("the rifle has grip_l");
        grip["translation"] = serde_json::json!([at.x, at.y, at.z]);
    });
    model_from(&edited, "rifle.glb")
}

#[test]
fn a_left_hand_that_grips_level_but_runs_out_of_reach_looking_steeply_is_refused() {
    let body = body_with_a_short_left_arm(0.5);
    let run = BobRun::shipped();
    let level = Drawn {
        yaw: 0.0,
        pitch: 0.0,
        eye: Vec3::Y * run.eye_height,
        feet: Vec3::ZERO,
        lean: Lean::default(),
        hold: VerticalHold::Floor,
    };
    let animator = super::test_fixtures::animator(&body);
    let pose = frame_pose(&body, &animator, &level, &run.held, &run.lean);
    let plain = rifle();
    let hand = pose.world(super::test_fixtures::node(&body, "hold_l"));
    let at_the_hand = rifle_transform(&body, &pose, &plain)
        .expect("the rifle has grip_r")
        .inverse()
        .transform_point3(hand.translation.into());
    let held = HeldModels {
        body: Arc::new(body),
        rifle: Arc::new(rifle_with_grip_l_at(at_the_hand)),
        ..held_models()
    };
    let placed = rifle_transform(&held.body, &pose, &held.rifle).expect("the rifle has grip_r");
    let grip_l = held
        .rifle
        .node("grip_l")
        .expect("the rifle has grip_l")
        .rest;
    let level_distance =
        Vec3::from(hand.translation).distance((placed * grip_l).translation.into());

    let result = bore_check(&held, &run);

    assert!(
        level_distance < 1e-3,
        "level, the hand is {level_distance} m off"
    );
    let Err(BoreFault::HandOffGrip { clip, distance, .. }) = result else {
        panic!("expected the left hand off its grip looking steeply, got {result:?}");
    };
    assert_eq!(clip, "rifle_idle");
    assert!(distance > GRIP_TOLERANCE, "{distance}");
}
