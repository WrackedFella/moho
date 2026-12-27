use std::f32::consts::FRAC_PI_2;

use moho_level::load_model;

use super::checks::{
    View, bob_stretches, cap_crossing, posed_vertices, segment_meets_box, skin_in_view, widest_pair,
};
use super::test_fixtures::{drawn, load, posed};
use super::*;
use crate::assets_root;
use crate::body::node_name;
use crate::test_support::edit_glb_json;

#[test]
fn the_widest_pair_is_the_furthest_two_spots_earlier_first() {
    let spots = [Vec3::ZERO, Vec3::X * 0.01, Vec3::X * 0.03, Vec3::X * 0.02];

    assert_eq!(widest_pair(&spots), Some((0, 2, 0.03)));
    assert_eq!(widest_pair(&spots[..1]), None);
}

#[test]
fn bob_check_passes_on_the_placeholder_body() {
    let model = load(PLAYER_BODY);

    let gaits = crate::test_support::measured_gaits(&model);

    let result = bob_check(&model, &gaits, &BobRun::shipped());

    assert_eq!(result, Ok(()));
}

#[test]
fn bob_check_reports_skin_in_view_nearer_than_the_clearance() {
    let model = load(PLAYER_BODY);
    let neck_height = model.node("neck_01").expect("neck_01").rest.translation.y;
    let run = BobRun {
        // Chest height, level with the raised arms.
        eye_height: neck_height - 0.20,
        ..BobRun::shipped()
    };

    let gaits = crate::test_support::measured_gaits(&model);

    let result = bob_check(&model, &gaits, &run);

    let Err(BobFault::TooClose {
        tick,
        bone,
        distance,
    }) = result
    else {
        panic!("expected a bone too close to the eye, got {result:?}");
    };
    assert_eq!(
        tick, 0,
        "an eye among the arms is too close from the first tick"
    );
    assert_ne!(bone, "head", "the head is allowed under the eye");
    assert!(distance < SKIN_CLEARANCE, "{distance}");
    assert!(
        result_message(&model, &run).contains(&bone),
        "the message names the bone"
    );
}

/// The placeholder body with a bone `name` added under `pelvis` at `offset` from it, which
/// the lean and the pitch do not turn (they turn the bones above `spine_01`).
/// The body's highest skinned vertex whose normal points up, posed, with its owning bone.
fn top_of_the_skin(model: &Model, pose: &FramePose) -> (Vec3, String) {
    let mut palette = Vec::new();
    let (mut points, mut owners) = (Vec::new(), Vec::new());
    let mut top: Option<(Vec3, String)> = None;
    for mesh in model.meshes() {
        posed_vertices(model, pose, mesh, &mut palette, &mut points, &mut owners);
        for ((&point, normal), &owner) in points.iter().zip(mesh.mesh.normals()).zip(&owners) {
            let higher = top.as_ref().is_none_or(|(best, _)| point.y > best.y);
            if normal[1] > 0.9 && higher {
                top = Some((point, node_name(model, owner)));
            }
        }
    }
    top.expect("the body has skin that faces up")
}

#[test]
fn skin_straight_ahead_inside_the_clearance_is_reported_and_skin_behind_is_not() {
    let model = load(PLAYER_BODY);
    // Standing with the arms down, so the chest is the highest skin and no arm is near its top.
    let idle = ClipPlayer::new(&model, "idle", Playback::Loop).expect("the body idles");
    let pose = posed(&model, &Animator::new(idle), &drawn(0.0, Lean::default()));
    let (top, owner) = top_of_the_skin(&model, &pose);
    let above = top + Vec3::Y * 0.03;
    let mut palette = Vec::new();

    let looking_down = skin_in_view(
        &model,
        &pose,
        &View::new(above, view_forward(0.0, -FRAC_PI_2), 0.0),
        &mut palette,
    );
    let looking_up = skin_in_view(
        &model,
        &pose,
        &View::new(above, view_forward(0.0, FRAC_PI_2), 0.0),
        &mut palette,
    );

    let (bone, distance) = looking_down.expect("skin 3 cm straight ahead is in view");
    assert!(distance <= 0.03 + 1e-4, "{distance}");
    assert_eq!(bone, owner, "the vertex is named by its heaviest joint");
    assert_eq!(looking_up, None, "no skin is above the body's top");
}

#[test]
fn a_segment_meets_the_box_through_its_corner_with_both_ends_outside() {
    let half = Vec2::new(0.14, 0.06);
    let rows = [
        // Both ends outside, cutting the bottom-left corner.
        (Vec2::new(-0.10, -0.08), Vec2::new(-0.16, -0.04), true),
        // Both ends outside, passing just beyond the corner.
        (Vec2::new(-0.12, -0.09), Vec2::new(-0.17, -0.06), false),
        // Through the middle, end to end.
        (Vec2::new(-1.0, 0.0), Vec2::new(1.0, 0.0), true),
        // Wholly inside.
        (Vec2::new(0.01, 0.01), Vec2::new(0.02, -0.01), true),
        // Upright, beside the box.
        (Vec2::new(0.15, -1.0), Vec2::new(0.15, 1.0), false),
        // A point on the edge.
        (Vec2::new(0.14, 0.0), Vec2::new(0.14, 0.0), true),
    ];

    for (from, to, meets) in rows {
        assert_eq!(segment_meets_box(from, to, half), meets, "{from} .. {to}");
        assert_eq!(segment_meets_box(to, from, half), meets, "{to} .. {from}");
    }
}

#[test]
fn a_triangle_crosses_the_clearance_plane_on_the_two_edges_that_straddle_it() {
    let near = SKIN_CLEARANCE - 0.02;
    let far = SKIN_CLEARANCE + 0.02;
    let straddling = [
        (Vec2::new(0.0, 0.0), near),
        (Vec2::new(1.0, 0.0), far),
        (Vec2::new(0.0, 1.0), far),
    ];
    let behind = straddling.map(|(across, _)| (across, near));

    let (from, to) = cap_crossing(straddling).expect("it straddles the plane");

    assert!((from - Vec2::new(0.5, 0.0)).length() < 1e-4, "{from}");
    assert!((to - Vec2::new(0.0, 0.5)).length() < 1e-4, "{to}");
    assert_eq!(cap_crossing(behind), None);
}

#[test]
fn the_view_rolls_like_the_drawn_view() {
    let eye = Vec3::new(0.3, 1.6, -2.0);
    let forward = view_forward(0.7, 0.3);
    let roll = 0.2;
    let matrix = crate::lean::rolled_view_matrix(eye, forward, roll);

    let view = View::new(eye, forward, roll);

    let point = Vec3::new(1.0, 2.0, 0.5);
    let drawn = matrix.transform_point3(point);
    let (across, depth) = view.local(point);
    assert!((across.x - drawn.x).abs() < 1e-4, "{across} vs {drawn}");
    assert!((across.y - drawn.y).abs() < 1e-4, "{across} vs {drawn}");
    assert!((depth + drawn.z).abs() < 1e-4, "{depth} vs {drawn}");
}

#[test]
fn the_bob_run_walks_and_leans_both_ways_at_level_and_at_both_pitch_limits() {
    let run = BobRun::shipped();

    let covered: Vec<(f32, bool, Option<LeanSide>)> = bob_stretches(&run)
        .map(|(pitch, stretch)| (pitch, stretch.walking, stretch.lean))
        .collect();

    for pitch in [0.0, run.held.up_limit, -run.held.down_limit] {
        for walking in [false, true] {
            for lean in [None, Some(LeanSide::Left), Some(LeanSide::Right)] {
                assert!(
                    covered.contains(&(pitch, walking, lean)),
                    "pitch {pitch}, walking {walking}, lean {lean:?} is never played"
                );
            }
        }
    }
}

fn result_message(model: &Model, run: &BobRun) -> String {
    bob_check(model, &crate::test_support::measured_gaits(model), run)
        .expect_err("the check fails")
        .to_string()
}

/// The placeholder body whose `rifle_walk` also writes `bone`'s translation, using the keys
/// another clip (a crouch or prone) writes to the pelvis: a translation that is not the
/// bone's own offset from its parent.
fn body_with_walk_pulling(bone: &str) -> Model {
    let bytes = std::fs::read(assets_root().join(PLAYER_BODY)).expect("the placeholder body");
    let edited = edit_glb_json(&bytes, |json| {
        let animations = json["animations"].as_array_mut().expect("animations");
        let mut keys = None;
        for animation in animations.iter() {
            for channel in animation["channels"].as_array().expect("channels") {
                if channel["target"]["path"] == "translation" && keys.is_none() {
                    let sampler = &animation["samplers"]
                        [channel["sampler"].as_u64().expect("sampler index") as usize];
                    keys = Some((sampler["input"].clone(), sampler["output"].clone()));
                }
            }
        }
        let (input, output) = keys.expect("some placeholder clip writes a translation");
        let target = json["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .position(|node| node["name"] == bone)
            .expect("the body has the bone");
        let walk = json["animations"]
            .as_array_mut()
            .expect("animations")
            .iter_mut()
            .find(|animation| animation["name"] == "rifle_walk")
            .expect("rifle_walk");
        let sampler = walk["samplers"].as_array().expect("samplers").len();
        walk["samplers"]
            .as_array_mut()
            .expect("samplers")
            .push(serde_json::json!({
                "input": input,
                "output": output,
                "interpolation": "LINEAR"
            }));
        walk["channels"]
            .as_array_mut()
            .expect("channels")
            .push(serde_json::json!({
                "sampler": sampler,
                "target": { "node": target, "path": "translation" }
            }));
    });
    let dir = tempfile::tempdir().expect("temp folder");
    let path = dir.path().join("body.glb");
    std::fs::write(&path, edited).expect("temp body");
    load_model(&path).expect("the edited body loads")
}

fn assert_stretch_names(bone: &str) {
    let model = body_with_walk_pulling(bone);

    let gaits = crate::test_support::measured_gaits(&model);

    let result = bob_check(&model, &gaits, &BobRun::shipped());

    let Err(BobFault::Stretched {
        tick,
        bone: named,
        rest,
        posed,
    }) = result
    else {
        panic!("expected {bone} to stretch, got {result:?}");
    };
    assert_eq!(named, bone);
    assert_eq!(tick, 20, "the first walking tick of the run");
    assert!((rest - posed).abs() > 1e-3, "{rest} vs {posed}");
}

#[test]
fn bob_check_reports_a_stretched_leg_bone() {
    assert_stretch_names("calf_l");
}

#[test]
fn bob_check_reports_a_stretched_upper_body_joint_other_than_the_lean_seam() {
    assert_stretch_names("neck_01");
    assert_stretch_names("hand_r");
}

#[test]
fn bob_check_reports_the_lean_seam_opened_past_the_lean() {
    // The lean may open the pelvis to spine_01 joint by at most the lean's shift; a clip that
    // pulls spine_01 most of a metre from the pelvis is a stretch.
    assert_stretch_names("spine_01");
}
