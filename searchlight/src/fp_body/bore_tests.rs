use moho_level::load_model;

use super::checks::check_bore;
use super::test_fixtures::{held_models, held_with_body, load, model_from};
use super::*;
use crate::assets_root;
use crate::test_support::edit_glb_json;

fn rifle_with_muzzle_turned(degrees: f64) -> Model {
    let bytes = std::fs::read(assets_root().join(RIFLE)).expect("the placeholder rifle");
    let edited = edit_glb_json(&bytes, |json| {
        let half = degrees.to_radians() / 2.0;
        let muzzle = json["nodes"]
            .as_array_mut()
            .expect("nodes")
            .iter_mut()
            .find(|node| node["name"] == "muzzle")
            .expect("the rifle has a muzzle");
        muzzle["rotation"] = serde_json::json!([0.0, half.sin(), 0.0, half.cos()]);
    });
    let dir = tempfile::tempdir().expect("temp folder");
    let path = dir.path().join("rifle.glb");
    std::fs::write(&path, edited).expect("temp rifle");
    load_model(&path).expect("the edited rifle loads")
}

#[test]
fn bore_check_passes_on_the_placeholder_rifle() {
    let result = bore_check(&held_models(), &BobRun::shipped());

    assert_eq!(result, Ok(()));
}

#[test]
fn bore_check_passes_a_bore_one_and_a_half_degrees_off_the_view() {
    let held = HeldModels {
        rifle: Arc::new(rifle_with_muzzle_turned(1.5)),
        ..held_models()
    };

    assert_eq!(bore_check(&held, &BobRun::shipped()), Ok(()));
}

#[test]
fn bore_check_names_the_clip_of_a_bore_two_and_a_half_degrees_off_the_view() {
    let held = HeldModels {
        rifle: Arc::new(rifle_with_muzzle_turned(2.5)),
        ..held_models()
    };

    let result = bore_check(&held, &BobRun::shipped());

    let Err(BoreFault::OffView {
        clip,
        time,
        degrees,
    }) = result
    else {
        panic!("expected a bore off the view, got {result:?}");
    };
    assert_eq!(clip, "rifle_idle");
    assert_eq!(time, 0.0);
    assert!((degrees - 2.5).abs() < 0.01, "{degrees}");
}

#[test]
fn a_walking_muzzle_that_moves_past_the_limit_is_named_with_its_clip_and_moments() {
    let limit = 0.005;

    let result = check_bore(&held_models(), &BobRun::shipped(), 2.0, limit);

    let Err(BoreFault::Sways {
        clip,
        from,
        to,
        distance,
    }) = result
    else {
        panic!("the placeholder walk moves its muzzle over 5 mm, got {result:?}");
    };
    assert!(["rifle_idle", "rifle_walk"].contains(&clip), "{clip}");
    assert!(from < to, "{from} {to}");
    assert!(distance > limit, "{distance}");
}

#[test]
fn bore_check_refuses_a_rifle_without_a_muzzle() {
    let held = HeldModels {
        rifle: Arc::new(load(MAGAZINE)),
        ..held_models()
    };

    let result = bore_check(&held, &BobRun::shipped());

    assert_eq!(result, Err(BoreFault::NoMuzzle));
}

/// The placeholder body whose clips `names` are copies of `rifle_walk` (or `rifle_walk` itself)
/// with the rotation of `bone` unkeyed, so the bone stays at its rest rotation in them.
fn body_with_an_unkeyed_bone_in(names: &[&str], bone: &str) -> Model {
    let bytes = std::fs::read(assets_root().join(PLAYER_BODY)).expect("the placeholder body");
    let edited = edit_glb_json(&bytes, |json| {
        let bone = json["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .position(|node| node["name"] == bone)
            .unwrap_or_else(|| panic!("the body has {bone}"));
        let animations = json["animations"].as_array_mut().expect("animations");
        let walk = animations
            .iter()
            .find(|clip| clip["name"] == "rifle_walk")
            .expect("the body walks with the rifle")
            .clone();
        animations.retain(|clip| !names.iter().any(|name| clip["name"] == *name));
        for name in names {
            let mut clip = walk.clone();
            clip["name"] = serde_json::json!(name);
            clip["channels"]
                .as_array_mut()
                .expect("channels")
                .retain(|channel| channel["target"]["node"].as_u64() != Some(bone as u64));
            animations.push(clip);
        }
    });
    model_from(&edited, "body.glb")
}

#[test]
fn a_gait_clip_that_turns_the_bore_off_the_view_is_refused_naming_it() {
    for name in ["rifle_jog_slow", "rifle_jog", "rifle_run"] {
        let held = held_with_body(body_with_an_unkeyed_bone_in(&[name], "hand_r"));

        let result = bore_check(&held, &BobRun::shipped());

        assert!(
            matches!(&result, Err(BoreFault::OffView { clip, .. }) if *clip == name),
            "{name}: {result:?}"
        );
    }
}

/// How far, in degrees, the rifle's bore points off the view with `held.body` standing level in
/// the first frame of `clip`, or in its last frame when `last`.
fn bore_degrees_in(held: &HeldModels, clip: &str, last: bool) -> f32 {
    let body = &*held.body;
    let run = BobRun::shipped();
    let player = ClipPlayer::new(body, clip, Playback::Ticks(std::num::NonZeroU32::MIN))
        .unwrap_or_else(|error| panic!("the placeholder body has {clip}: {error}"));
    let mut animator = Animator::new(player);
    animator.set_aim_chain(aim_chain(body));
    if last {
        animator.advance(body, 1.0 / crate::TICK_HZ as f32);
    }
    let level = Drawn {
        yaw: 0.0,
        pitch: 0.0,
        eye: Vec3::Y * run.eye_height,
        feet: Vec3::ZERO,
        lean: Lean::default(),
        hold: VerticalHold::Floor,
    };
    let pose = frame_pose(body, &animator, &level, &run.held, &run.lean);
    let placed = rifle_transform(body, &pose, &held.rifle).expect("the models have their points");
    let muzzle = held
        .rifle
        .node("muzzle")
        .expect("the rifle has a muzzle")
        .rest;
    let bore = (placed * muzzle)
        .transform_vector3(Vec3::Z)
        .normalize_or_zero();
    bore.dot(Vec3::Z).clamp(-1.0, 1.0).acos().to_degrees()
}

#[test]
fn the_raise_clips_last_frame_is_within_two_degrees_of_the_view() {
    let held = held_models();

    let first = bore_degrees_in(&held, "rifle_raise", false);
    let last = bore_degrees_in(&held, "rifle_raise", true);

    assert!(
        first > BORE_TOLERANCE_DEGREES,
        "the raise starts lowered, {first} degrees off the view"
    );
    assert!(
        last <= BORE_TOLERANCE_DEGREES,
        "the raise ends {last} degrees off the view"
    );
    assert_eq!(bore_check(&held, &BobRun::shipped()), Ok(()));
}

/// The placeholder body whose `rifle_raise` is its `rifle_lower`: shouldered at the start and
/// lowered at the end.
fn body_whose_raise_ends_lowered() -> Model {
    let bytes = std::fs::read(assets_root().join(PLAYER_BODY)).expect("the placeholder body");
    let edited = edit_glb_json(&bytes, |json| {
        let animations = json["animations"].as_array_mut().expect("animations");
        animations.retain(|clip| clip["name"] != "rifle_raise");
        let lower = animations
            .iter_mut()
            .find(|clip| clip["name"] == "rifle_lower")
            .expect("the placeholder body lowers the rifle");
        lower["name"] = serde_json::json!("rifle_raise");
    });
    model_from(&edited, "body.glb")
}

#[test]
fn bore_check_names_a_raise_clip_that_ends_off_the_view_at_its_last_frame() {
    let held = held_with_body(body_whose_raise_ends_lowered());
    let duration = held.body.clips()[held.body.clip("rifle_raise").expect("the raise")].duration();

    let result = bore_check(&held, &BobRun::shipped());

    let Err(BoreFault::OffView {
        clip,
        time,
        degrees,
    }) = result
    else {
        panic!("expected a raise off the view, got {result:?}");
    };
    assert_eq!(clip, "rifle_raise");
    assert!((time - duration).abs() < 1e-3, "{time} of {duration}");
    assert!(degrees > BORE_TOLERANCE_DEGREES, "{degrees}");
}
