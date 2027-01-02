//! The body drawn for a low stance: crouched, still, its hands on the rifle, its lower foot on the
//! floor and its head at the eye, wherever the view looks.

use std::sync::Arc;

use moho_physics::CharacterCommand;

use super::checks::{View, posed_vertices, skin_in_view};
use super::low_stance::drawn_nodes_low;
use super::test_fixtures::{animator, lean_toward, load, rifle};
use super::*;
use crate::input::SearchlightCommand;
use crate::sim::SearchlightSim;
use crate::test_support::{
    DT, flat_floor, long_floor, mag, measured_gaits, rifle_from, test_config,
};
use crate::tuning::{LowStance, SHIPPED_BODY, SHIPPED_HELD_BODY, SHIPPED_LEAN, SHIPPED_LOW_STANCE};

/// How far, in metres, a point of the rifle may sit from its place in the view and be in the
/// same place.
const SAME_SPOT: f32 = 0.01;

/// How far the lower foot's skin may be from the floor, in metres, for the foot to be on it.
const FOOT_TOLERANCE: f32 = 0.01;

/// How far the head bone may be from the height of the view, in metres, in the observer's body.
const HEAD_TOLERANCE: f32 = 0.05;

/// How far a crouched left hand may stop short of where a standing one is on the rifle in a reload,
/// in metres: the 3 cm the arm falls short of the pull's lowest point, and a centimetre for the
/// solver.
const REACH_SHORT: f32 = 0.035;

/// The rifle's points that tell where it is and which way it points.
const RIFLE_POINTS: [&str; 3] = ["muzzle", "magazine", "grip_l"];

/// The bones of the back, the head and the legs: what a reload must not bend.
const BACK_HEAD_AND_LEGS: [Bone; 10] = [
    Bone::Pelvis,
    Bone::Spine,
    Bone::Neck,
    Bone::Head,
    Bone::ThighL,
    Bone::CalfL,
    Bone::FootL,
    Bone::ThighR,
    Bone::CalfR,
    Bone::FootR,
];

/// Ticks a reload stage runs for in these tests, and the ticks of it that are looked at.
const STAGE_TICKS: u32 = 48;
const SEEN_TICKS: [u32; 5] = [0, 12, 24, 36, 47];

fn crouched_eye() -> f32 {
    SHIPPED_BODY
        .crouched
        .expect("the shipped body crouches")
        .eye_height
}

/// A crouched view turned and standing off the origin, `pitch_degrees` up, with `lean`: yaw and
/// place differ from the body's own frame so a placement that ignores them is caught.
fn crouched_view(pitch_degrees: f32, lean: Lean) -> Drawn {
    Drawn {
        yaw: 0.5,
        pitch: pitch_degrees.to_radians(),
        eye: Vec3::new(1.0, crouched_eye(), 2.0),
        feet: Vec3::new(1.0, 0.0, 2.0),
        lean,
        hold: VerticalHold::Eye {
            lift: SHIPPED_HELD_BODY.crouch_lift,
        },
    }
}

/// The standing view at the same place as [`crouched_view`].
fn standing_view(pitch_degrees: f32) -> Drawn {
    Drawn {
        eye: Vec3::new(1.0, SHIPPED_BODY.standing.eye_height, 2.0),
        hold: VerticalHold::Floor,
        ..crouched_view(pitch_degrees, Lean::default())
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

/// The first-person body in the low stance of `low`, the hands on the rifle `held` holds, the
/// stance change `blend` of the way to its end.
fn low_pose(body: &Model, held: &Animator, low: &Animator, drawn: &Drawn, blend: f32) -> FramePose {
    let low_body = LowBody {
        animator: low,
        place: LowPlace::at(&SHIPPED_LOW_STANCE, blend),
    };
    frame_pose_low(
        body,
        held,
        &low_body,
        drawn,
        (&SHIPPED_HELD_BODY, &SHIPPED_LEAN),
        None,
        &HeldPose::SHOULDERED,
    )
}

/// The observer's body: the low body standing on the floor with no pin under the camera.
fn observer_pose(full: &Model, held: &Animator, low: &Animator, drawn: &Drawn) -> FramePose {
    let low_body = LowBody {
        animator: low,
        place: LowPlace::at(&SHIPPED_LOW_STANCE, 1.0),
    };
    let nodes = drawn_nodes_low(
        full,
        held,
        &low_body,
        drawn,
        (&SHIPPED_HELD_BODY, &SHIPPED_LEAN),
        None,
        &HeldPose::SHOULDERED,
    );
    let root = super::observer_root(drawn, super::low_sole_height(full, low));
    FramePose::from_nodes(root, nodes)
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

/// Where `hold_l` is in the rifle's own frame: the left hand's work relative to the rifle.
fn left_hand_on_rifle(body: &Model, rifle: &Model, pose: &FramePose) -> Vec3 {
    let placed = rifle_transform(body, pose, rifle).expect("the rifle has grip_r");
    placed
        .inverse()
        .transform_point3(pose.world(node(body, LEFT_HAND.hold)).translation.into())
}

fn node(body: &Model, name: &str) -> usize {
    node_index(body, name).unwrap_or_else(|| panic!("the body has {name}"))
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

/// The height of the lowest skin of `model` in `pose`, in the world.
fn lowest_skin(model: &Model, pose: &FramePose) -> f32 {
    let (mut palette, mut points, mut owners) = (Vec::new(), Vec::new(), Vec::new());
    let mut lowest = f32::INFINITY;
    for mesh in model.meshes() {
        posed_vertices(model, pose, mesh, &mut palette, &mut points, &mut owners);
        lowest = points.iter().map(|point| point.y).fold(lowest, f32::min);
    }
    lowest
}

#[track_caller]
fn assert_lower_foot_on_the_floor(body: &Model, pose: &FramePose, floor: f32, what: &str) {
    let lowest = lowest_skin(body, pose);
    assert!(
        (lowest - floor).abs() <= FOOT_TOLERANCE,
        "{what}: the lowest skin is at {lowest} m, the floor at {floor} m"
    );
}

fn head_height(body: &Model, pose: &FramePose) -> f32 {
    pose.world(bone(body, Bone::Head)).translation.y
}

#[test]
fn a_crouched_bodys_hands_are_on_the_rifle_at_every_pitch() {
    let body = load(PLAYER_BODY);
    let rifle = rifle();
    let held = animator(&body);
    let low = low_animator(&body, &SHIPPED_LOW_STANCE);
    let level = crouched_view(0.0, Lean::default());
    let level_pose = low_pose(&body, &held, &low, &level, 1.0);
    assert_lower_foot_on_the_floor(&body, &level_pose, 0.0, "crouched, looking level");
    let expected = rifle_in_view(&body, &rifle, &level_pose, &level);

    for pitch in [-75.0, 0.0, 75.0] {
        let looking = crouched_view(pitch, Lean::default());

        let pose = low_pose(&body, &held, &low, &looking, 1.0);

        let what = format!("crouched, looking {pitch} degrees up");
        assert_rifle_in_place(
            rifle_in_view(&body, &rifle, &pose, &looking),
            expected,
            &what,
        );
        let (hand, handguard) = left_hand_and_handguard(&body, &rifle, &pose, &looking);
        assert!(
            hand.distance(handguard) <= GRIP_TOLERANCE,
            "{what}: the left hand is {} m off the handguard",
            hand.distance(handguard)
        );
    }
}

#[test]
fn no_crouched_skin_comes_within_the_clearance_at_any_view_pitch() {
    let body = load(PLAYER_BODY);
    let held = animator(&body);
    let low = low_animator(&body, &SHIPPED_LOW_STANCE);
    let level = crouched_view(0.0, Lean::default());
    assert_lower_foot_on_the_floor(
        &body,
        &low_pose(&body, &held, &low, &level, 1.0),
        0.0,
        "crouched, looking level",
    );
    let mut palette = Vec::new();

    for lean in [
        Lean::default(),
        lean_toward(LeanSide::Left, 10.0),
        lean_toward(LeanSide::Right, 10.0),
    ] {
        for degrees in (-89..=89).step_by(2) {
            let drawn = crouched_view(degrees as f32, lean);
            let pose = low_pose(&body, &held, &low, &drawn, 1.0);
            let forward = view_forward(drawn.yaw, drawn.pitch);
            let view = View::new(drawn.eye, forward, drawn.lean.roll(&SHIPPED_LEAN));

            let nearest = skin_in_view(&body, &pose, &view, &mut palette);

            assert_eq!(
                nearest,
                None,
                "looking {degrees} degrees up, lean {}: skin nearer the eye than {SKIN_CLEARANCE} m",
                lean.amount()
            );
        }
    }
}

#[test]
fn the_observer_body_crouches_with_its_lower_foot_on_the_floor() {
    let full = load(BODY);
    let held = animator(&full);
    let low = low_animator(&full, &SHIPPED_LOW_STANCE);

    for pitch in [-75.0, 0.0, 75.0] {
        let drawn = crouched_view(pitch, Lean::default());

        let pose = observer_pose(&full, &held, &low, &drawn);

        let what = format!("observer, looking {pitch} degrees up");
        assert_lower_foot_on_the_floor(&full, &pose, drawn.feet.y, &what);
        let head = head_height(&full, &pose);
        assert!(
            head < SHIPPED_BODY.standing.eye_height - 0.3,
            "{what}: the head is at {head} m, a standing body's"
        );
    }
}

#[test]
fn the_observer_root_is_the_drawn_feet_lowered_by_the_sole_height() {
    let drawn = Drawn {
        feet: Vec3::new(1.0, 2.0, 3.0),
        ..crouched_view(0.0, Lean::default())
    };
    let raised_eye = Drawn {
        eye: drawn.eye + Vec3::Y,
        ..drawn
    };

    let root = super::observer_root(&drawn, 0.05);

    assert!(
        Vec3::from(root.translation).abs_diff_eq(Vec3::new(1.0, 1.95, 3.0), 1e-6),
        "the root is at {}",
        root.translation
    );
    assert_eq!(root, super::observer_root(&raised_eye, 0.05));
}

#[test]
fn the_sole_height_is_the_lowest_skin_of_the_held_pose() {
    let full = load(BODY);
    // Every clip of the placeholder rests on its origin, so bend this one through it.
    let bent = LowStance {
        clip: "prone_idle",
        back_tilt: -0.5,
        ..SHIPPED_LOW_STANCE
    };
    let low = low_animator(&full, &bent);
    let pose = FramePose::from_nodes(Affine3A::IDENTITY, low.pose(&full).nodes().to_vec());

    let height = super::low_sole_height(&full, &low);

    assert!(height.abs() > 0.01, "the pose rests on its origin");
    assert!((height - lowest_skin(&full, &pose)).abs() < 1e-6);
}

#[test]
fn the_observer_heads_height_is_the_views() {
    let full = load(BODY);
    let held = animator(&full);
    let low = low_animator(&full, &SHIPPED_LOW_STANCE);

    for pitch in [-75.0, 0.0, 75.0] {
        let drawn = crouched_view(pitch, Lean::default());

        let pose = observer_pose(&full, &held, &low, &drawn);

        let head = head_height(&full, &pose);
        assert!(
            (head - drawn.eye.y).abs() < HEAD_TOLERANCE,
            "looking {pitch} degrees up: the head is at {head} m, the view at {} m",
            drawn.eye.y
        );
    }
}

/// The sim of a player with `model`, crouched and come to rest, on a floor to walk along.
fn crouched_sim(model: &Arc<Model>) -> SearchlightSim {
    let mut config = test_config(rifle_from(mag(30, 5)), vec![]);
    config.move_settings.crouch_ticks = 18;
    let mut sim = SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config)
        .with_player_body(Arc::clone(model), measured_gaits(model));
    for _ in 0..30 {
        sim.tick(&SearchlightCommand::default(), DT);
    }
    sim.tick(
        &SearchlightCommand {
            crouch: true,
            ..SearchlightCommand::default()
        },
        DT,
    );
    for _ in 0..40 {
        sim.tick(&SearchlightCommand::default(), DT);
    }
    sim
}

/// Where the sim's view is, as a frame draws it with no look pending.
fn drawn_from(sim: &SearchlightSim) -> Drawn {
    let state = sim.player();
    Drawn {
        yaw: state.yaw,
        pitch: state.pitch,
        eye: sim.player_eye(),
        feet: crate::sim::feet_of(sim.character_body(), &state),
        lean: sim.player_lean(),
        hold: sim.vertical_hold(),
    }
}

#[test]
fn a_moving_crouched_body_keeps_the_held_pose() {
    let model = Arc::new(load(PLAYER_BODY));
    let low = low_animator(&model, &SHIPPED_LOW_STANCE);
    let mut sim = crouched_sim(&model);
    assert_ne!(
        sim.drawn_posture(),
        searchlight_rules::Stance::Standing,
        "the player crouched"
    );
    let at_rest = sim.player_low_pose();
    assert!(at_rest.is_some(), "a crouched player has a low pose");
    let held_nodes = |sim: &SearchlightSim| -> Vec<Affine3A> {
        let animator = sim.player_animator().expect("the sim has a player body");
        let pose = low_pose(&model, animator, &low, &drawn_from(sim), 1.0);
        BACK_HEAD_AND_LEGS
            .map(|which| pose.nodes()[bone(&model, which)])
            .to_vec()
    };
    let rest = held_nodes(&sim);
    let walk = SearchlightCommand {
        movement: CharacterCommand {
            forward: 1.0,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };

    for tick in 0..60 {
        sim.tick(&walk, DT);

        assert_eq!(
            sim.player_low_pose(),
            at_rest,
            "tick {tick}: walking moved the low pose"
        );
        for ((which, now), before) in BACK_HEAD_AND_LEGS.iter().zip(held_nodes(&sim)).zip(&rest) {
            assert!(
                now.abs_diff_eq(*before, 1e-3),
                "tick {tick}: walking crouched moved {which:?}: {now:?}, at rest {before:?}"
            );
        }
    }

    let velocity = sim.player().velocity;
    let speed = Vec2::new(velocity.x, velocity.z).length();
    assert!(speed > 0.3, "the crouched player walks: {speed} m/s");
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

#[test]
fn a_crouched_reload_keeps_the_left_hands_path_relative_to_the_rifle() {
    let body = load(PLAYER_BODY);
    let rifle = rifle();
    let low = low_animator(&body, &SHIPPED_LOW_STANCE);
    let crouched = crouched_view(0.0, Lean::default());
    let standing = standing_view(0.0);
    let still = low_pose(&body, &animator(&body), &low, &crouched, 1.0);
    assert_lower_foot_on_the_floor(&body, &still, 0.0, "crouched, not reloading");

    for stage in [Stage::Remove, Stage::Seat, Stage::Charge] {
        let clip = reload_clip(stage);
        for tick in SEEN_TICKS {
            let reloading = reloading_at(&body, clip, tick);
            let what = format!("{clip} tick {tick}");

            let pose = low_pose(&body, &reloading, &low, &crouched, 1.0);

            for which in BACK_HEAD_AND_LEGS {
                let index = bone(&body, which);
                assert!(
                    pose.nodes()[index].abs_diff_eq(still.nodes()[index], 1e-3),
                    "{what}: the reload bent the crouched body at {which:?}"
                );
            }
            let standing_pose = frame_pose(
                &body,
                &reloading,
                &standing,
                &SHIPPED_HELD_BODY,
                &SHIPPED_LEAN,
            );
            let path = left_hand_on_rifle(&body, &rifle, &standing_pose);
            let hand = left_hand_on_rifle(&body, &rifle, &pose);
            assert!(
                hand.distance(path) <= REACH_SHORT,
                "{what}: the crouched left hand is at {hand:?} on the rifle, standing it is at \
                 {path:?}"
            );
        }
    }
}

#[test]
fn a_leaned_crouched_body_keeps_its_hands_on_the_rifle() {
    let body = load(PLAYER_BODY);
    let rifle = rifle();
    let held = animator(&body);
    let low = low_animator(&body, &SHIPPED_LOW_STANCE);
    let level = crouched_view(0.0, Lean::default());
    let level_pose = low_pose(&body, &held, &low, &level, 1.0);
    assert_lower_foot_on_the_floor(&body, &level_pose, 0.0, "crouched, upright");
    let expected = rifle_in_view(&body, &rifle, &level_pose, &level);

    for side in [LeanSide::Left, LeanSide::Right] {
        let lean = lean_toward(side, 10.0);
        for pitch in [-60.0, 0.0, 60.0] {
            let leaning = crouched_view(pitch, lean);

            let pose = low_pose(&body, &held, &low, &leaning, 1.0);

            let what = format!("crouched, leaning {side:?}, looking {pitch} degrees up");
            assert_rifle_in_place(
                rifle_in_view(&body, &rifle, &pose, &leaning),
                expected,
                &what,
            );
            let (hand, handguard) = left_hand_and_handguard(&body, &rifle, &pose, &leaning);
            assert!(
                hand.distance(handguard) <= GRIP_TOLERANCE,
                "{what}: the left hand is {} m off the handguard",
                hand.distance(handguard)
            );
        }
    }
}

#[test]
fn the_rifle_sits_back_in_the_view_by_the_stance_changes_blend_and_up_by_its_lift() {
    let body = load(PLAYER_BODY);
    let rifle = rifle();
    let held = animator(&body);
    let low = low_animator(&body, &SHIPPED_LOW_STANCE);
    let standing = standing_view(0.0);
    let standing_pose = frame_pose(&body, &held, &standing, &SHIPPED_HELD_BODY, &SHIPPED_LEAN);
    let at_standing = rifle_in_view(&body, &rifle, &standing_pose, &standing);

    for lift in [0.0, 0.02] {
        for blend in [0.0, 0.5, 1.0] {
            let drawn = Drawn {
                hold: VerticalHold::Eye { lift },
                ..crouched_view(0.0, Lean::default())
            };

            let pose = low_pose(&body, &held, &low, &drawn, blend);

            let seen = rifle_in_view(&body, &rifle, &pose, &drawn);
            let shift = Vec3::new(0.0, lift, -SHIPPED_LOW_STANCE.rifle_back * blend);
            for ((name, seen), standing) in RIFLE_POINTS.iter().zip(seen).zip(at_standing) {
                assert!(
                    seen.distance(standing + shift) < 0.005,
                    "lift {lift}, blend {blend}: the rifle's {name} is at {seen:?} in the view, \
                     standing it is at {standing:?}, expected it moved by {shift:?}"
                );
            }
        }
    }
}

#[test]
fn a_sim_with_a_crouched_body_drawn_fires_the_same_rounds() {
    let model = Arc::new(load(PLAYER_BODY));
    let config = || {
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        config.move_settings.crouch_ticks = 18;
        config
    };
    let mut with_body = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config())
        .with_player_body(Arc::clone(&model), measured_gaits(&model));
    let mut without = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config());
    let script: Vec<SearchlightCommand> = (0..160)
        .map(|tick| SearchlightCommand {
            crouch: tick == 30 || tick == 120,
            fire: tick >= 50 && tick % 4 == 0,
            movement: CharacterCommand {
                yaw_delta: if tick % 40 == 0 { 0.05 } else { 0.0 },
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        })
        .collect();
    let mut rounds = 0;
    let mut low_ticks = 0;

    for (tick, command) in script.iter().enumerate() {
        with_body.tick(command, DT);
        without.tick(command, DT);

        assert_eq!(with_body.player_eye(), without.player_eye(), "tick {tick}");
        assert_eq!(
            with_body.round_traces(),
            without.round_traces(),
            "tick {tick}: the rounds"
        );
        assert_eq!(
            with_body.drain_feedback(),
            without.drain_feedback(),
            "tick {tick}: the feedback"
        );
        rounds += with_body.round_traces().len();
        low_ticks += usize::from(with_body.player_low_pose().is_some());
    }

    assert!(rounds > 0, "the run fired rounds");
    assert!(
        low_ticks > 60,
        "the body was drawn low for {low_ticks} ticks"
    );
    assert!(
        without.player_low_pose().is_none(),
        "the sim without a body has no low pose"
    );
}

#[test]
fn a_place_blends_both_its_head_drop_and_its_rifle_back_across_a_stance_change() {
    let standing = LowPlace {
        head_under_eye: 0.1,
        rifle_back: 0.0,
        hand_floor: None,
        elbow_rest: crate::tuning::SHIPPED_ELBOW_REST,
    };
    let low = LowPlace {
        head_under_eye: 0.02,
        rifle_back: 0.06,
        hand_floor: None,
        elbow_rest: crate::tuning::SHIPPED_ELBOW_REST,
    };

    let half = standing.lerp(low, 0.5);

    assert!((half.head_under_eye - 0.06).abs() < 1e-6, "{half:?}");
    assert!((half.rifle_back - 0.03).abs() < 1e-6, "{half:?}");
    let past = standing.lerp(low, 2.0);
    assert!(
        (past.head_under_eye - low.head_under_eye).abs() < 1e-6
            && (past.rifle_back - low.rifle_back).abs() < 1e-6,
        "the fraction is clamped: {past:?}"
    );
}

/// A rest direction unlike the shipped one, so a place that takes the wrong one shows.
const SPLAYED_REST: crate::tuning::ElbowRest = crate::tuning::ElbowRest {
    outward: 0.45,
    down: 0.6,
    forward: 0.1,
    carries_side: true,
};

#[test]
fn a_place_takes_the_rest_direction_of_its_own_stance() {
    let splayed_stance = LowStance {
        elbow_rest: SPLAYED_REST,
        ..SHIPPED_LOW_STANCE
    };

    let crouched = LowPlace::at(&SHIPPED_LOW_STANCE, 1.0);
    let splayed = LowPlace::at(&splayed_stance, 0.0);

    assert_eq!(
        crouched.elbow_rest,
        crate::tuning::SHIPPED_CROUCHED_ELBOW_REST
    );
    assert_eq!(splayed.elbow_rest, SPLAYED_REST);
}

#[test]
fn a_place_blends_each_part_of_the_rest_direction_across_a_stance_change() {
    let from = LowPlace::at(
        &LowStance {
            elbow_rest: crate::tuning::SHIPPED_ELBOW_REST,
            ..SHIPPED_LOW_STANCE
        },
        1.0,
    );
    let to = LowPlace::at(
        &LowStance {
            elbow_rest: SPLAYED_REST,
            ..SHIPPED_LOW_STANCE
        },
        1.0,
    );

    let half = from.lerp(to, 0.5).elbow_rest;

    assert!((half.outward - 0.25).abs() < 1e-6, "{half:?}");
    assert!((half.down - 0.8).abs() < 1e-6, "{half:?}");
    assert!((half.forward - 0.175).abs() < 1e-6, "{half:?}");
    let start = from.lerp(to, 0.0).elbow_rest;
    let end = from.lerp(to, 1.0).elbow_rest;
    assert_eq!(start, from.elbow_rest);
    assert!((end.outward - SPLAYED_REST.outward).abs() < 1e-6, "{end:?}");
    assert!((end.down - SPLAYED_REST.down).abs() < 1e-6, "{end:?}");
    assert!((end.forward - SPLAYED_REST.forward).abs() < 1e-6, "{end:?}");
}
