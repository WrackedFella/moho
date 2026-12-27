//! The rifle and the hands are placed from the view, not from the body: wherever the view looks,
//! the drawn rifle keeps its place in it and the arms reach for it.

use std::f32::consts::FRAC_PI_2;
use std::num::NonZeroU32;

use super::test_fixtures::{animator, lean_toward, load, node, rifle};
use super::*;
use crate::tuning::{SHIPPED_BODY, SHIPPED_HELD_BODY, SHIPPED_LEAN};

/// How far, in metres, a point of the rifle may sit from its place in the view and be in the
/// same place: the right arm reaches the rifle exactly, so only the solver's precision is left.
const SAME_SPOT: f32 = 0.01;

/// The rifle's points that tell where it is and which way it points.
const RIFLE_POINTS: [&str; 3] = ["muzzle", "magazine", "grip_l"];

/// The pitches, in degrees, the rifle must hold its place at.
const PITCHES: [f32; 4] = [-75.0, -45.0, 45.0, 75.0];

/// Ticks a reload stage runs for in these tests, and the ticks of it that are looked at.
const STAGE_TICKS: u32 = 48;
const SEEN_TICKS: [u32; 5] = [0, 12, 24, 36, 47];

/// A view turned and standing off the origin, `pitch_degrees` up, with `lean`: yaw and place
/// differ from the body's own frame so a placement that ignores them is caught.
fn view_at(pitch_degrees: f32, lean: Lean) -> Drawn {
    Drawn {
        yaw: 0.5,
        pitch: pitch_degrees.to_radians(),
        eye: Vec3::new(1.0, SHIPPED_BODY.standing.eye_height, 2.0),
        feet: Vec3::new(1.0, 0.0, 2.0),
        lean,
        hold: VerticalHold::Floor,
    }
}

/// The view's frame in the world, as the camera has it: X to the view's left, Y up, Z ahead, the
/// origin at the eye, and the roll of the lean tipping the top toward the right.
fn view_in_world(drawn: &Drawn, tuning: &LeanTuning) -> Affine3A {
    let right = Quat::from_rotation_y(drawn.yaw) * -Vec3::X;
    let forward = view_forward(drawn.yaw, drawn.pitch);
    let up = right.cross(forward);
    let (sin, cos) = drawn.lean.roll(tuning).sin_cos();
    Affine3A::from_cols(
        (up * sin - right * cos).into(),
        (up * cos + right * sin).into(),
        forward.into(),
        drawn.eye.into(),
    )
}

fn pose_of(body: &Model, animator: &Animator, drawn: &Drawn) -> FramePose {
    frame_pose(body, animator, drawn, &SHIPPED_HELD_BODY, &SHIPPED_LEAN)
}

/// The drawn rifle's [`RIFLE_POINTS`] in the view's frame.
fn rifle_in_view(body: &Model, rifle: &Model, pose: &FramePose, drawn: &Drawn) -> [Vec3; 3] {
    let placed = rifle_transform(body, pose, rifle).expect("the rifle has grip_r");
    let view = view_in_world(drawn, &SHIPPED_LEAN).inverse();
    RIFLE_POINTS.map(|name| {
        let point = rifle
            .node(name)
            .unwrap_or_else(|| panic!("the rifle has {name}"));
        view.transform_point3((placed * point.rest).translation.into())
    })
}

/// `hold_l`, and the rifle's `grip_l` it is held on, in the view's frame.
fn left_hand_and_handguard(
    body: &Model,
    rifle: &Model,
    pose: &FramePose,
    drawn: &Drawn,
) -> (Vec3, Vec3) {
    let placed = rifle_transform(body, pose, rifle).expect("the rifle has grip_r");
    let view = view_in_world(drawn, &SHIPPED_LEAN).inverse();
    let hand = pose.world(node(body, LEFT_HAND.hold)).translation.into();
    let grip = rifle.node(LEFT_HAND.grip).expect("the rifle has grip_l");
    (
        view.transform_point3(hand),
        view.transform_point3((placed * grip.rest).translation.into()),
    )
}

#[track_caller]
fn assert_rifle_in_place(got: [Vec3; 3], want: [Vec3; 3], what: &str) {
    for ((name, got), want) in RIFLE_POINTS.iter().zip(got).zip(want) {
        assert!(
            got.distance(want) < SAME_SPOT,
            "{what}: the rifle's {name} is at {got:?} in the view, expected {want:?}"
        );
    }
}

#[test]
fn the_muzzle_keeps_its_place_in_the_view_at_every_pitch() {
    let body = load(PLAYER_BODY);
    let rifle = rifle();
    let animator = animator(&body);
    let level = view_at(0.0, Lean::default());
    let expected = rifle_in_view(&body, &rifle, &pose_of(&body, &animator, &level), &level);

    for pitch in PITCHES {
        let looking = view_at(pitch, Lean::default());

        let pose = pose_of(&body, &animator, &looking);

        let seen = rifle_in_view(&body, &rifle, &pose, &looking);
        assert_rifle_in_place(seen, expected, &format!("looking {pitch} degrees up"));
    }
}

#[test]
fn the_left_hand_stays_on_the_handguard_at_every_pitch() {
    let body = load(PLAYER_BODY);
    let rifle = rifle();
    let animator = animator(&body);
    let level = view_at(0.0, Lean::default());
    let (_, handguard_level) =
        left_hand_and_handguard(&body, &rifle, &pose_of(&body, &animator, &level), &level);

    for pitch in PITCHES {
        let looking = view_at(pitch, Lean::default());

        let pose = pose_of(&body, &animator, &looking);

        let (hand, handguard) = left_hand_and_handguard(&body, &rifle, &pose, &looking);
        assert!(
            handguard.distance(handguard_level) < SAME_SPOT,
            "looking {pitch} degrees up: the handguard is at {handguard:?} in the view, \
             expected {handguard_level:?}"
        );
        assert!(
            hand.distance(handguard) <= GRIP_TOLERANCE,
            "looking {pitch} degrees up: the left hand is {} m off the handguard",
            hand.distance(handguard)
        );
    }
}

#[test]
fn a_level_view_draws_the_hands_where_the_clip_does() {
    let body = load(PLAYER_BODY);
    let rifle = rifle();
    let magazine = super::test_fixtures::magazine();
    let animator = animator(&body);
    let level = view_at(0.0, Lean::default());

    let pose = pose_of(&body, &animator, &level);

    let clip = FramePose::from_nodes(pose.root(), animator.pose(&body).nodes().to_vec());
    for name in ["hand_l", "hand_r", "hold_l", "hold_r"] {
        let (got, want) = (pose.world(node(&body, name)), clip.world(node(&body, name)));
        assert!(
            got.abs_diff_eq(want, 1e-3),
            "{name}: {got:?}, the clip has {want:?}"
        );
    }
    let drawn_rifle = rifle_transform(&body, &pose, &rifle).expect("the rifle has grip_r");
    let clip_rifle = rifle_transform(&body, &clip, &rifle).expect("the rifle has grip_r");
    assert!(
        drawn_rifle.abs_diff_eq(clip_rifle, 1e-3),
        "the rifle: {drawn_rifle:?}, the clip has {clip_rifle:?}"
    );
    let drawn_magazine =
        magazine_transform(drawn_rifle, &rifle, &magazine).expect("both points exist");
    let clip_magazine =
        magazine_transform(clip_rifle, &rifle, &magazine).expect("both points exist");
    assert!(
        drawn_magazine.abs_diff_eq(clip_magazine, 1e-3),
        "the magazine: {drawn_magazine:?}, the clip has {clip_magazine:?}"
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

    for pitch in [-75.0, -45.0, 45.0, 70.0, 75.0] {
        let looking = view_at(pitch, Lean::default());
        let view = view_in_world(&looking, &SHIPPED_LEAN);
        let sims = config.muzzle.place(
            looking.eye,
            -Vec3::from(view.matrix3.x_axis),
            Vec3::from(view.matrix3.y_axis),
            Vec3::from(view.matrix3.z_axis),
        );

        let pose = pose_of(&body, &animator, &looking);

        let placed = rifle_transform(&body, &pose, &rifle).expect("the rifle has grip_r");
        let drawn_muzzle = Vec3::from(
            (placed * rifle.node("muzzle").expect("the rifle has a muzzle").rest).translation,
        );
        assert!(
            drawn_muzzle.distance(sims) < SAME_SPOT,
            "looking {pitch} degrees up: the drawn muzzle is at {drawn_muzzle:?}, the sim fires \
             from {sims:?}"
        );
    }
}

#[test]
fn the_drawn_muzzle_is_where_the_sim_fires_from_at_every_pitch_and_lean() {
    let body = load(PLAYER_BODY);
    let rifle = rifle();
    let animator = animator(&body);
    let roots = moho_core::content::ContentRoots::base(&crate::content_root())
        .expect("the shipped content");

    for lean in [None, Some(LeanSide::Left), Some(LeanSide::Right)] {
        for look in [-1.3, -0.8, 0.6, 1.0, 1.3] {
            let config = crate::tuning::shipped(&roots, crate::kit::START_KIT_ID)
                .expect("the shipped tuning loads");
            let mut sim = crate::sim::SearchlightSim::new(
                crate::test_support::flat_floor(),
                Vec3::ZERO,
                &[],
                config,
            );
            let turn = crate::input::SearchlightCommand {
                movement: moho_physics::CharacterCommand {
                    yaw_delta: 0.8,
                    pitch_delta: look,
                    ..moho_physics::CharacterCommand::default()
                },
                lean,
                ..crate::input::SearchlightCommand::default()
            };
            sim.tick(&turn, crate::test_support::DT);
            for _ in 0..30 {
                let hold = crate::input::SearchlightCommand {
                    lean,
                    ..crate::input::SearchlightCommand::default()
                };
                sim.tick(&hold, crate::test_support::DT);
            }
            assert!(
                lean.is_none() || sim.player_lean().amount() != 0.0,
                "the sim leans {lean:?}"
            );
            let state = sim.player();
            let forward = moho_physics::first_person_view(&state, &state, 1.0, (0.0, 0.0)).forward;
            let sims = sim.muzzle_position(sim.player_eye(), forward);
            let drawn = Drawn {
                yaw: state.yaw,
                pitch: state.pitch,
                eye: sim.player_eye(),
                feet: Vec3::new(state.position.x, 0.0, state.position.z),
                lean: sim.player_lean(),
                hold: VerticalHold::Floor,
            };

            let pose = pose_of(&body, &animator, &drawn);

            let placed = rifle_transform(&body, &pose, &rifle).expect("the rifle has grip_r");
            let muzzle = Vec3::from(
                (placed * rifle.node("muzzle").expect("the rifle has a muzzle").rest).translation,
            );
            assert!(
                muzzle.distance(sims) < SAME_SPOT,
                "looking {} degrees up, leaning {lean:?}: the drawn muzzle is at {muzzle:?}, \
                 the sim fires from {sims:?}",
                state.pitch.to_degrees()
            );
        }
    }
}

/// `animator` playing `clip` over the upper body, `tick` ticks in.
fn reloading_at(body: &Model, clip: &str, tick: u32) -> Animator {
    let mut animator = animator(body);
    let ticks = NonZeroU32::new(STAGE_TICKS).expect("a stage runs for ticks");
    play_upper_body_action(body, &mut animator, clip, ticks);
    for _ in 0..tick {
        animator.advance(body, 1.0 / crate::TICK_HZ as f32);
    }
    animator
}

/// Where `hold_l` is in the rifle's own frame: the left hand's work relative to the rifle.
fn left_hand_on_rifle(body: &Model, rifle: &Model, pose: &FramePose) -> Vec3 {
    let placed = rifle_transform(body, pose, rifle).expect("the rifle has grip_r");
    placed
        .inverse()
        .transform_point3(pose.world(node(body, LEFT_HAND.hold)).translation.into())
}

#[test]
fn a_reload_keeps_the_left_hands_path_relative_to_the_rifle() {
    let body = load(PLAYER_BODY);
    let rifle = rifle();
    let level = view_at(0.0, Lean::default());

    for stage in [Stage::Remove, Stage::Seat, Stage::Charge] {
        let clip = reload_clip(stage);
        for tick in SEEN_TICKS {
            let animator = reloading_at(&body, clip, tick);
            let level_pose = pose_of(&body, &animator, &level);
            let path = left_hand_on_rifle(&body, &rifle, &level_pose);
            let place = rifle_in_view(&body, &rifle, &level_pose, &level);

            for pitch in [-75.0, -40.0, 45.0] {
                let looking = view_at(pitch, Lean::default());

                let pose = pose_of(&body, &animator, &looking);

                let what = format!("{clip} tick {tick}, looking {pitch} degrees up");
                assert_rifle_in_place(rifle_in_view(&body, &rifle, &pose, &looking), place, &what);
                let hand = left_hand_on_rifle(&body, &rifle, &pose);
                assert!(
                    hand.distance(path) <= GRIP_TOLERANCE,
                    "{what}: the left hand is at {hand:?} on the rifle, level it is at {path:?}"
                );
            }
        }
    }
}

#[test]
fn the_anchor_leaves_the_pelvis_and_legs_unchanged() {
    let body = load(PLAYER_BODY);
    let animator = animator(&body);
    let spine = bone(&body, Bone::Spine);
    let head = bone(&body, Bone::Head);

    for pitch in PITCHES {
        let looking = view_at(pitch, Lean::default());
        let mut pitched = animator.clone();
        pitched.set_aim_pitch(body_pitch(looking.pitch, &SHIPPED_HELD_BODY));
        let unanchored = pitched.pose(&body);
        let standing =
            Affine3A::from_rotation_translation(Quat::from_rotation_y(looking.yaw), looking.feet);
        let head_at = standing.transform_point3(unanchored.nodes()[head].translation.into());
        let spot = head_spot(
            looking.eye,
            view_forward(looking.yaw, looking.pitch),
            &SHIPPED_HELD_BODY,
        );
        let root = Affine3A::from_translation(pin_offset(head_at, spot, looking.hold)) * standing;

        let pose = pose_of(&body, &animator, &looking);

        assert!(
            pose.root().abs_diff_eq(root, 1e-4),
            "looking {pitch} degrees up: the body stands at {:?}, expected {root:?}",
            pose.root()
        );
        for (index, (got, want)) in pose.nodes().iter().zip(unanchored.nodes()).enumerate() {
            if !is_under(&body, index, spine) {
                assert!(
                    got.abs_diff_eq(*want, 1e-4),
                    "looking {pitch} degrees up: node {index} is {got:?}, expected {want:?}"
                );
            }
        }
    }
}

#[test]
fn a_leaned_view_carries_the_rifle_with_its_roll() {
    let body = load(PLAYER_BODY);
    let rifle = rifle();
    let animator = animator(&body);
    let level = view_at(0.0, Lean::default());
    let expected = rifle_in_view(&body, &rifle, &pose_of(&body, &animator, &level), &level);

    for side in [LeanSide::Left, LeanSide::Right] {
        let lean = lean_toward(side, 10.0);
        for pitch in [0.0, 30.0, -30.0] {
            let leaning = view_at(pitch, lean);

            let pose = pose_of(&body, &animator, &leaning);

            let seen = rifle_in_view(&body, &rifle, &pose, &leaning);
            assert_rifle_in_place(
                seen,
                expected,
                &format!("leaning {side:?}, looking {pitch} degrees up"),
            );
        }
    }
}

#[test]
fn a_view_anywhere_in_the_world_places_the_rifle_and_hand_as_at_the_origin() {
    let body = load(PLAYER_BODY);
    let rifle = rifle();
    let animator = animator(&body);
    let eye_height = SHIPPED_BODY.standing.eye_height;

    for lean in [Lean::default(), lean_toward(LeanSide::Right, 10.0)] {
        for pitch in [-75.0, 60.0] {
            let at_origin = Drawn {
                yaw: 0.0,
                eye: Vec3::new(0.0, eye_height, 0.0),
                feet: Vec3::ZERO,
                ..view_at(pitch, lean)
            };
            let elsewhere = Drawn {
                yaw: 2.1,
                eye: Vec3::new(3.0, eye_height, -4.0),
                feet: Vec3::new(3.0, 0.0, -4.0),
                ..at_origin
            };
            let pose_origin = pose_of(&body, &animator, &at_origin);
            let pose_there = pose_of(&body, &animator, &elsewhere);

            let want = rifle_in_view(&body, &rifle, &pose_origin, &at_origin);
            let got = rifle_in_view(&body, &rifle, &pose_there, &elsewhere);
            let (hand_want, _) = left_hand_and_handguard(&body, &rifle, &pose_origin, &at_origin);
            let (hand_got, _) = left_hand_and_handguard(&body, &rifle, &pose_there, &elsewhere);

            let what = format!("looking {pitch} degrees up, lean {}", lean.amount());
            assert_rifle_in_place(got, want, &what);
            assert!(
                hand_got.distance(hand_want) < SAME_SPOT,
                "{what}: the left hand is at {hand_got:?} in the view, at the origin {hand_want:?}"
            );
        }
    }
}

#[test]
fn a_view_at_its_extremes_poses_every_node_finitely() {
    let body = load(PLAYER_BODY);
    let animator = animator(&body);
    let finite = |at: Affine3A| at.to_cols_array().iter().all(|v| v.is_finite());

    for pitch in [FRAC_PI_2, -FRAC_PI_2, 1.6, -1.6] {
        for lean in [
            Lean::default(),
            lean_toward(LeanSide::Left, 10.0),
            lean_toward(LeanSide::Right, 10.0),
        ] {
            let looking = Drawn {
                pitch,
                ..view_at(0.0, lean)
            };

            let pose = pose_of(&body, &animator, &looking);

            assert!(
                finite(pose.root()),
                "pitch {pitch}: the root {:?}",
                pose.root()
            );
            for (index, node) in pose.nodes().iter().enumerate() {
                assert!(
                    finite(*node),
                    "pitch {pitch}, lean {}: node {index} is {node:?}",
                    lean.amount()
                );
            }
        }
    }
}

#[test]
fn the_full_body_poses_at_steep_pitches_with_the_left_hand_on_the_handguard() {
    let full = load(crate::body::BODY);
    let rifle = rifle();
    let animator = animator(&full);

    for pitch in [-75.0, 0.0, 75.0] {
        let looking = view_at(pitch, Lean::default());

        let pose = pose_of(&full, &animator, &looking);

        let (hand, handguard) = left_hand_and_handguard(&full, &rifle, &pose, &looking);
        assert!(
            hand.distance(handguard) <= GRIP_TOLERANCE,
            "full body, looking {pitch} degrees up: the left hand is {} m off the handguard",
            hand.distance(handguard)
        );
    }
}

#[test]
fn a_crouched_or_prone_hold_keeps_the_rifle_in_the_view_at_every_pitch() {
    let body = load(PLAYER_BODY);
    let rifle = rifle();
    let animator = animator(&body);

    for lift in [0.0, 0.05] {
        let held = |pitch: f32| Drawn {
            eye: Vec3::new(1.0, 0.9, 2.0),
            hold: VerticalHold::Eye { lift },
            ..view_at(pitch, Lean::default())
        };
        let level = held(0.0);
        let expected = rifle_in_view(&body, &rifle, &pose_of(&body, &animator, &level), &level);

        for pitch in [-60.0, 60.0] {
            let looking = held(pitch);

            let pose = pose_of(&body, &animator, &looking);

            let seen = rifle_in_view(&body, &rifle, &pose, &looking);
            assert_rifle_in_place(
                seen,
                expected,
                &format!("lift {lift}, looking {pitch} degrees up"),
            );
        }
    }
}
