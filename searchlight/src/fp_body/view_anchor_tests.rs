use std::num::NonZeroU32;

use super::test_fixtures::{
    animator, drawn, held, held_with_body, lean_toward, lean_tuning, load, model_from, node, rifle,
};
use super::*;
use crate::assets_root;
use crate::tuning::{SHIPPED_BODY, SHIPPED_HELD_BODY, SHIPPED_LEAN};

/// The view pitches, in degrees, the rifle must keep its place at: two inside the body's 45 degree
/// limit and two past it.
const PITCHES: [f32; 4] = [-75.0, -45.0, 45.0, 75.0];

/// How far, in metres, a point may be from where the view carries it and still be in the same
/// place on screen.
const SAME_PLACE: f32 = 0.01;

/// How far, in degrees, the rifle may turn from its place in the view.
const SAME_TURN: f32 = 2.0;

const LEG_BONES: [&str; 7] = [
    "pelvis", "thigh_l", "calf_l", "foot_l", "thigh_r", "calf_r", "foot_r",
];

/// A view that is turned and stands off the origin, at `pitch` degrees up, so a placement that
/// ignores the yaw or the eye is caught.
fn view_at(pitch: f32, lean: Lean) -> Drawn {
    Drawn {
        yaw: 0.7,
        eye: Vec3::new(1.0, 1.63, 2.0),
        feet: Vec3::new(1.0, 0.0, 2.0),
        ..drawn(pitch.to_radians(), lean)
    }
}

/// The view at `drawn` as the camera has it, in the world: its right, up (both rolled by the
/// lean) and forward axes at the eye. The sim places the muzzle in this frame.
fn view_in_world(drawn: &Drawn, tuning: &LeanTuning) -> Affine3A {
    let forward = view_forward(drawn.yaw, drawn.pitch);
    let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
    let up = right.cross(forward);
    let (sin, cos) = drawn.lean.roll(tuning).sin_cos();
    Affine3A::from_cols(
        (right * cos - up * sin).into(),
        (up * cos + right * sin).into(),
        forward.into(),
        drawn.eye.into(),
    )
}

fn frame(body: &Model, animator: &Animator, drawn: &Drawn) -> FramePose {
    frame_pose_with(body, animator, drawn, &held(), &lean_tuning(), None)
}

/// `world` as the view of `drawn` sees it.
fn seen_from_the_view(drawn: &Drawn, world: Affine3A) -> Affine3A {
    view_in_world(drawn, &lean_tuning()).inverse() * world
}

/// The rifle's model placed in the view of `drawn`.
fn rifle_in_view(body: &Model, drawn: &Drawn, pose: &FramePose) -> Affine3A {
    let placed = rifle_transform(body, pose, &rifle()).expect("the rifle has grip_r");
    seen_from_the_view(drawn, placed)
}

/// The rifle's muzzle point in the view of `drawn`.
fn muzzle_in_view(body: &Model, drawn: &Drawn, pose: &FramePose) -> Vec3 {
    let muzzle = rifle().node("muzzle").expect("the rifle has a muzzle").rest;
    Vec3::from((rifle_in_view(body, drawn, pose) * muzzle).translation)
}

/// The body's point `name` in the view of `drawn`.
fn point_in_view(body: &Model, drawn: &Drawn, pose: &FramePose, name: &str) -> Vec3 {
    Vec3::from(seen_from_the_view(drawn, pose.world(node(body, name))).translation)
}

fn turn_between(a: Affine3A, b: Affine3A) -> f32 {
    Quat::from_mat3a(&a.matrix3)
        .angle_between(Quat::from_mat3a(&b.matrix3))
        .to_degrees()
}

#[test]
fn the_muzzle_keeps_its_place_in_the_view_at_every_pitch() {
    let body = load(PLAYER_BODY);
    let animator = animator(&body);
    let level = view_at(0.0, Lean::default());
    let level_pose = frame(&body, &animator, &level);
    let level_muzzle = muzzle_in_view(&body, &level, &level_pose);
    let level_rifle = rifle_in_view(&body, &level, &level_pose);

    for pitch in PITCHES {
        let looking = view_at(pitch, Lean::default());

        let pose = frame(&body, &animator, &looking);

        let muzzle = muzzle_in_view(&body, &looking, &pose);
        assert!(
            muzzle.distance(level_muzzle) < SAME_PLACE,
            "{pitch} degrees: the muzzle is {muzzle:?} in the view, level it is {level_muzzle:?}"
        );
        let turn = turn_between(rifle_in_view(&body, &looking, &pose), level_rifle);
        assert!(
            turn < SAME_TURN,
            "{pitch} degrees: the rifle is turned {turn} degrees from its level place in the view"
        );
    }
}

#[test]
fn the_left_hand_stays_on_the_handguard_at_every_pitch() {
    let body = load(PLAYER_BODY);
    let rifle = rifle();
    let animator = animator(&body);
    let level = view_at(0.0, Lean::default());
    let level_pose = frame(&body, &animator, &level);
    let level_left = point_in_view(&body, &level, &level_pose, "hold_l");
    let level_right = point_in_view(&body, &level, &level_pose, "hold_r");

    for pitch in PITCHES {
        let looking = view_at(pitch, Lean::default());

        let pose = frame(&body, &animator, &looking);

        let placed = rifle_transform(&body, &pose, &rifle).expect("the rifle has grip_r");
        let handguard =
            Vec3::from((placed * rifle.node("grip_l").expect("grip_l").rest).translation);
        let left = Vec3::from(pose.world(node(&body, "hold_l")).translation);
        assert!(
            left.distance(handguard) < GRIP_TOLERANCE,
            "{pitch} degrees: the left hand is {} m from the handguard",
            left.distance(handguard)
        );
        let left_in_view = point_in_view(&body, &looking, &pose, "hold_l");
        let right_in_view = point_in_view(&body, &looking, &pose, "hold_r");
        assert!(
            left_in_view.distance(level_left) < GRIP_TOLERANCE,
            "{pitch} degrees: the left hand is at {left_in_view:?} in the view, level {level_left:?}"
        );
        assert!(
            right_in_view.distance(level_right) < SAME_PLACE,
            "{pitch} degrees: the right hand is at {right_in_view:?} in the view, level {level_right:?}"
        );
    }
}

#[test]
fn a_level_view_draws_the_hands_where_the_clip_does() {
    let body = load(PLAYER_BODY);
    let mut animator = animator(&body);
    animator.advance(&body, 0.37);
    let drawn = view_at(0.0, Lean::default());
    let mut as_the_clip_poses = animator.clone();
    as_the_clip_poses.set_aim_pitch(body_pitch(drawn.pitch, &held()));
    let clip_nodes = as_the_clip_poses.pose(&body).nodes().to_vec();
    let standing =
        Affine3A::from_rotation_translation(Quat::from_rotation_y(drawn.yaw), drawn.feet);
    let head = standing.transform_point3(clip_nodes[node(&body, "head")].translation.into());
    let spot = head_spot(drawn.eye, view_forward(drawn.yaw, drawn.pitch), &held());
    let root = Affine3A::from_translation(pin_offset(head, spot, drawn.hold)) * standing;
    let by_the_clip = FramePose::from_nodes(root, clip_nodes);

    let pose = frame(&body, &animator, &drawn);

    for (index, (got, want)) in pose.nodes().iter().zip(by_the_clip.nodes()).enumerate() {
        assert!(
            got.abs_diff_eq(*want, 5e-3),
            "node {index} ({:?}) is {got:?}, the clip poses {want:?}",
            body.nodes()[index].name
        );
    }
    assert!(
        pose.root().abs_diff_eq(root, 1e-5),
        "the body stands under the eye as before"
    );
    let rifle = rifle();
    let drawn_rifle = rifle_transform(&body, &pose, &rifle).expect("the rifle has grip_r");
    let clip_rifle = rifle_transform(&body, &by_the_clip, &rifle).expect("the rifle has grip_r");
    assert!(
        drawn_rifle.abs_diff_eq(clip_rifle, 5e-3),
        "the rifle is {drawn_rifle:?}, the clip puts it at {clip_rifle:?}"
    );
}

#[test]
fn the_drawn_muzzle_is_the_sims_muzzle_at_every_pitch() {
    let body = load(PLAYER_BODY);
    let rifle = rifle();
    let animator = animator(&body);
    let roots = moho_core::content::ContentRoots::base(&crate::content_root())
        .expect("the shipped content");
    let config =
        crate::tuning::shipped(&roots, crate::kit::START_KIT_ID).expect("the shipped tuning loads");
    let eye = Vec3::new(1.0, SHIPPED_BODY.standing.eye_height, 2.0);

    for pitch in [-75.0_f32, -45.0, 0.0, 45.0, 70.0, 75.0] {
        let looking = Drawn {
            yaw: 0.7,
            pitch: pitch.to_radians(),
            eye,
            feet: Vec3::new(1.0, 0.0, 2.0),
            lean: Lean::default(),
            hold: VerticalHold::Floor,
        };
        let view = view_in_world(&looking, &SHIPPED_LEAN);
        let sims = config.muzzle.place(
            eye,
            Vec3::from(view.matrix3.x_axis),
            Vec3::from(view.matrix3.y_axis),
            Vec3::from(view.matrix3.z_axis),
        );

        let pose = frame_pose_with(
            &body,
            &animator,
            &looking,
            &SHIPPED_HELD_BODY,
            &SHIPPED_LEAN,
            None,
        );

        let placed = rifle_transform(&body, &pose, &rifle).expect("the rifle has grip_r");
        let drawn_muzzle = Vec3::from(
            (placed * rifle.node("muzzle").expect("the rifle has a muzzle").rest).translation,
        );
        assert!(
            drawn_muzzle.distance(sims) < SAME_PLACE,
            "{pitch} degrees: the drawn muzzle is at {drawn_muzzle:?}, the sim fires from {sims:?}"
        );
    }
}

/// The placeholder body whose `rifle_mag_out` turns the left upper arm a further `swing` radians
/// about its X over the clip, steadily: the left hand moves while the right stays on the rifle,
/// so the hand's place on the rifle changes over the clip.
fn body_whose_remove_clip_swings_the_left_arm(swing: f32) -> Model {
    let bytes = std::fs::read(assets_root().join(PLAYER_BODY)).expect("the placeholder body");
    let mut gltf = crate::test_support::Gltf::parse(&bytes);
    let upper_arm = gltf.node("upperarm_l");
    let clip = gltf.json["animations"]
        .as_array()
        .expect("animations")
        .iter()
        .find(|clip| clip["name"] == REMOVE_CLIP)
        .expect("the body has rifle_mag_out");
    let channel = clip["channels"]
        .as_array()
        .expect("channels")
        .iter()
        .find(|channel| {
            channel["target"]["node"] == upper_arm && channel["target"]["path"] == "rotation"
        })
        .expect("rifle_mag_out keys the left upper arm");
    let sampler = channel["sampler"].as_u64().expect("sampler") as usize;
    let output = clip["samplers"][sampler]["output"]
        .as_u64()
        .expect("output") as usize;
    let accessor = &gltf.json["accessors"][output];
    let count = accessor["count"].as_u64().expect("count") as usize;
    let view = &gltf.json["bufferViews"][accessor["bufferView"].as_u64().expect("view") as usize];
    let start = view["byteOffset"].as_u64().unwrap_or(0) as usize
        + accessor["byteOffset"].as_u64().unwrap_or(0) as usize;
    assert!(count > 1, "the upper arm has keys to swing");
    for key in 0..count {
        let at = start + key * 16;
        let keyed: Vec<f32> = (0..4)
            .map(|part| {
                let word: [u8; 4] = gltf.bin[at + part * 4..at + part * 4 + 4]
                    .try_into()
                    .expect("four bytes");
                f32::from_le_bytes(word)
            })
            .collect();
        let turn = Quat::from_rotation_x(key as f32 / (count - 1) as f32 * swing);
        let swung = Quat::from_xyzw(keyed[0], keyed[1], keyed[2], keyed[3]) * turn;
        for (part, value) in swung.to_array().iter().enumerate() {
            let at = at + part * 4;
            gltf.bin[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
    }
    model_from(&gltf.pack(), "body.glb")
}

const REMOVE_CLIP: &str = "rifle_mag_out";

/// The animator of `body` with its remove clip played over the upper body for `ticks` of 10.
fn removing(body: &Model, ticks: u32) -> Animator {
    let mut animator = animator(body);
    play_upper_body_action(
        body,
        &mut animator,
        REMOVE_CLIP,
        NonZeroU32::new(10).expect("ten ticks"),
    );
    for _ in 0..ticks {
        animator.advance(body, 0.0);
    }
    animator
}

#[test]
fn a_reload_keeps_the_left_hands_path_relative_to_the_rifle() {
    let held = held_with_body(body_whose_remove_clip_swings_the_left_arm(0.6));
    let body = &*held.body;
    let rifle = rifle();
    let hand_on_rifle = |drawn: &Drawn, ticks: u32| {
        let pose = frame(body, &removing(body, ticks), drawn);
        let placed = rifle_transform(body, &pose, &rifle).expect("the rifle has grip_r");
        let hand = Vec3::from(pose.world(node(body, "hold_l")).translation);
        (pose.clone(), placed.inverse().transform_point3(hand))
    };
    let level = view_at(0.0, Lean::default());
    let ticks = [3, 6, 10];
    let along_level: Vec<Vec3> = ticks.iter().map(|&t| hand_on_rifle(&level, t).1).collect();
    assert!(
        along_level[0].distance(along_level[2]) > 0.05,
        "the test clip must move the left hand on the rifle: {along_level:?}"
    );
    let level_muzzle: Vec<Vec3> = ticks
        .iter()
        .map(|&t| muzzle_in_view(body, &level, &hand_on_rifle(&level, t).0))
        .collect();

    for pitch in [-40.0, -75.0, 75.0] {
        let looking = view_at(pitch, Lean::default());
        for (at, &t) in ticks.iter().enumerate() {
            let (pose, hand) = hand_on_rifle(&looking, t);

            assert!(
                hand.distance(along_level[at]) < SAME_PLACE,
                "{pitch} degrees, tick {t}: the left hand is at {hand:?} on the rifle, level it is {:?}",
                along_level[at]
            );
            let muzzle = muzzle_in_view(body, &looking, &pose);
            assert!(
                muzzle.distance(level_muzzle[at]) < SAME_PLACE,
                "{pitch} degrees, tick {t}: the muzzle is {muzzle:?} in the view, level {:?}",
                level_muzzle[at]
            );
        }
    }
}

#[test]
fn the_anchor_leaves_the_pelvis_and_legs_unchanged() {
    let body = load(PLAYER_BODY);
    let animator = animator(&body);
    let level = frame(&body, &animator, &view_at(0.0, Lean::default()));

    for pitch in PITCHES {
        for lean in [Lean::default(), lean_toward(LeanSide::Right, 10.0)] {
            let pose = frame(&body, &animator, &view_at(pitch, lean));

            for bone in LEG_BONES {
                let at = node(&body, bone);
                assert!(
                    pose.nodes()[at].abs_diff_eq(level.nodes()[at], 1e-6),
                    "{pitch} degrees, lean {}: {bone} moved",
                    lean.amount()
                );
            }
        }
    }
}

#[test]
fn a_leaned_view_carries_the_rifle_with_its_roll() {
    let body = load(PLAYER_BODY);
    let animator = animator(&body);
    let upright = view_at(0.0, Lean::default());
    let upright_pose = frame(&body, &animator, &upright);
    let level_muzzle = muzzle_in_view(&body, &upright, &upright_pose);
    let level_rifle = rifle_in_view(&body, &upright, &upright_pose);
    let level_left = point_in_view(&body, &upright, &upright_pose, "hold_l");

    for side in [LeanSide::Right, LeanSide::Left] {
        let lean = lean_toward(side, 10.0);
        assert!(lean.amount().abs() > 0.99, "{side:?} reaches the full lean");
        for pitch in [0.0, 60.0, -60.0] {
            let leaned = view_at(pitch, lean);

            let pose = frame(&body, &animator, &leaned);

            let muzzle = muzzle_in_view(&body, &leaned, &pose);
            assert!(
                muzzle.distance(level_muzzle) < SAME_PLACE,
                "{side:?} {pitch} degrees: the muzzle is {muzzle:?} in the rolled view, upright it is {level_muzzle:?}"
            );
            let turn = turn_between(rifle_in_view(&body, &leaned, &pose), level_rifle);
            assert!(
                turn < SAME_TURN,
                "{side:?} {pitch} degrees: the rifle is turned {turn} degrees from its upright place in the view"
            );
            let left = point_in_view(&body, &leaned, &pose, "hold_l");
            assert!(
                left.distance(level_left) < GRIP_TOLERANCE,
                "{side:?} {pitch} degrees: the left hand is at {left:?} in the view, upright {level_left:?}"
            );
        }
    }
}
