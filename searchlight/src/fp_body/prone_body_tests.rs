//! The body drawn lying prone: still, its hands on the rifle, its head at the eye, drawn on every
//! tick of lying down and getting up, with the lowered rifle clear of the floor.

use std::sync::Arc;

use moho_physics::CharacterCommand;
use searchlight_rules::Stance as Posture;

use super::checks::{View, lowest_skin, skin_in_view};
use super::low_stance::drawn_nodes_low;
use super::test_fixtures::{animator, lean_toward, load, rifle};
use super::*;
use crate::input::SearchlightCommand;
use crate::sim::SearchlightSim;
use crate::test_support::{DT, long_floor, mag, measured_gaits, rifle_from, test_config};
use crate::tuning::{
    LowStance, SHIPPED_BODY, SHIPPED_CARRY, SHIPPED_HELD_BODY, SHIPPED_LEAN, low_stance_for,
};

/// How far, in metres, a point of the rifle may sit from its place in the view and be in the
/// same place.
const SAME_SPOT: f32 = 0.01;

/// How far under the floor, in metres, the lowest skin of the first-person body may be and still
/// lie on it: the placeholder body's boxes put it 7 cm under, a crouched body 0.7 m.
const FIRST_PERSON_FLOOR_SLACK: f32 = 0.10;

/// How far the head bone may be from the height of the view, in metres, in the observer's body.
const HEAD_TOLERANCE: f32 = 0.05;

/// How far a point of the rifle may be under the floor, in metres: the real magazine rests exactly
/// on it.
const FLOOR_TOLERANCE: f32 = 0.001;

/// The most the rifle may move in the view in one tick, in metres.
const JUMP_LIMIT: f32 = 0.01;

/// How far a prone left hand may stop short of where a standing one is on the rifle in a reload, in
/// metres: the 2 cm the arm falls short of the pull's lowest point with the floor clamp, and a
/// centimetre for the solver.
const REACH_SHORT: f32 = 0.03;

/// The smallest share of the half screen the lowered muzzle must be under the shouldered one.
const LOWERED_SHARE: f32 = 0.15;

/// The game's vertical field of view, in degrees, and the widest ordinary window's aspect.
const FOV_DEGREES: f32 = 75.0;

/// The rifle's points that tell where it is and which way it points.
const RIFLE_POINTS: [&str; 3] = ["muzzle", "magazine", "grip_l"];

/// The bones of the back, the head and the legs: what crawling must not bend.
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

fn prone_stance() -> &'static LowStance {
    low_stance_for(Posture::Prone).expect("a prone body is drawn low")
}

fn prone_eye() -> f32 {
    SHIPPED_BODY
        .prone
        .expect("the shipped body lies down")
        .eye_height
}

/// A player with `model`, on shipped crouch and prone legs, who has lain down and come to rest,
/// with the rifle lowered and at low-ready when `lowered`.
fn prone_sim(model: &Arc<Model>, lowered: bool) -> SearchlightSim {
    let mut config = test_config(rifle_from(mag(30, 5)), vec![]);
    config.move_settings.crouch_ticks = 18;
    config.move_settings.prone_ticks = 42;
    config.rifle_carry = SHIPPED_CARRY;
    let mut sim = SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config)
        .with_player_body(Arc::clone(model), measured_gaits(model));
    for _ in 0..30 {
        sim.tick(&SearchlightCommand::default(), DT);
    }
    sim.tick(
        &SearchlightCommand {
            prone: true,
            ..SearchlightCommand::default()
        },
        DT,
    );
    for _ in 0..120 {
        sim.tick(&SearchlightCommand::default(), DT);
    }
    assert_eq!(
        sim.player().stance,
        moho_physics::Stance::Prone,
        "the player lay down"
    );
    if lowered {
        sim.tick(
            &SearchlightCommand {
                low_ready: Some(CarryRequest::Lower),
                ..SearchlightCommand::default()
            },
            DT,
        );
        for _ in 0..60 {
            sim.tick(&SearchlightCommand::default(), DT);
        }
        assert_ne!(
            sim.held_pose(),
            HeldPose::SHOULDERED,
            "the rifle is lowered"
        );
    }
    sim
}

/// Where the sim's view is, as a frame draws it with no look pending, turned and off the origin
/// so a placement that ignores the yaw or the place is caught.
fn drawn_from(sim: &SearchlightSim, pitch_degrees: f32, lean: Lean) -> Drawn {
    let state = sim.player();
    Drawn {
        yaw: state.yaw + 0.5,
        pitch: pitch_degrees.to_radians(),
        eye: sim.player_eye(),
        feet: crate::sim::feet_of(sim.character_body(), &state),
        lean,
        hold: sim.vertical_hold(),
    }
}

/// The first-person body as the sim's low stance poses it, with `held` the rifle's pose.
fn low_frame(
    model: &Model,
    sim: &SearchlightSim,
    animator: &Animator,
    drawn: &Drawn,
    held: &HeldPose,
) -> FramePose {
    let low = LowBody {
        animator: sim.player_low_animator().expect("a low stance is drawn"),
        place: sim.low_place().expect("a low stance is drawn"),
    };
    frame_pose_low(
        model,
        animator,
        &low,
        drawn,
        (sim.held_body_tuning(), &sim.lean_view_tuning()),
        None,
        held,
    )
}

/// The first-person body as a frame draws it from the sim's state: a low body while a low stance
/// is drawn, a standing one otherwise.
fn frame_of(model: &Model, sim: &SearchlightSim, drawn: &Drawn) -> FramePose {
    let animator = sim.player_animator().expect("the sim has a player body");
    match sim.player_low_animator() {
        Some(_) => low_frame(model, sim, animator, drawn, &sim.held_pose()),
        None => frame_pose_held_with(
            model,
            animator,
            drawn,
            (sim.held_body_tuning(), &sim.lean_view_tuning()),
            None,
            &sim.held_pose(),
        ),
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

/// The drawn rifle's [`RIFLE_POINTS`] in the view's frame.
fn rifle_in_view(
    body: &Model,
    rifle: &Model,
    pose: &FramePose,
    drawn: &Drawn,
    tuning: &LeanTuning,
) -> [Vec3; 3] {
    let placed = rifle_transform(body, pose, rifle).expect("the rifle has grip_r");
    let view = view_in_world(drawn, tuning).inverse();
    RIFLE_POINTS.map(|name| {
        let point = rifle
            .node(name)
            .unwrap_or_else(|| panic!("the rifle has {name}"));
        view.transform_point3((placed * point.rest).translation.into())
    })
}

/// `hold_l`, and the rifle's `grip_l` it is held on, in the world.
fn left_hand_and_handguard(body: &Model, rifle: &Model, pose: &FramePose) -> (Vec3, Vec3) {
    let placed = rifle_transform(body, pose, rifle).expect("the rifle has grip_r");
    let hand = pose.world(node(body, LEFT_HAND.hold)).translation.into();
    let grip = rifle.node(LEFT_HAND.grip).expect("the rifle has grip_l");
    (hand, (placed * grip.rest).translation.into())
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

/// Asserts the first-person body lies on the floor and not crouched or standing under the eye.
#[track_caller]
fn assert_body_lies(body: &Model, pose: &FramePose, floor: f32, what: &str) {
    let lowest = lowest_skin(body, pose, &mut Vec::new());
    assert!(
        lowest > floor - FIRST_PERSON_FLOOR_SLACK,
        "{what}: the lowest skin is at {lowest} m, the floor at {floor} m: the body is not lying"
    );
}

#[test]
fn a_prone_bodys_hands_are_on_the_rifle_at_every_pitch() {
    let model = Arc::new(load(PLAYER_BODY));
    let rifle = rifle();
    let sim = prone_sim(&model, false);
    let tuning = sim.lean_view_tuning();
    let animator = sim.player_animator().expect("the sim has a player body");
    let level = drawn_from(&sim, 0.0, Lean::default());
    let level_pose = low_frame(&model, &sim, animator, &level, &HeldPose::SHOULDERED);
    assert_body_lies(&model, &level_pose, level.feet.y, "prone, looking level");
    let expected = rifle_in_view(&model, &rifle, &level_pose, &level, &tuning);

    for pitch in [-45.0, 0.0, 75.0] {
        let looking = drawn_from(&sim, pitch, Lean::default());

        let pose = low_frame(&model, &sim, animator, &looking, &HeldPose::SHOULDERED);

        let what = format!("prone, looking {pitch} degrees up");
        assert_rifle_in_place(
            rifle_in_view(&model, &rifle, &pose, &looking, &tuning),
            expected,
            &what,
        );
        let (hand, handguard) = left_hand_and_handguard(&model, &rifle, &pose);
        assert!(
            hand.distance(handguard) <= GRIP_TOLERANCE,
            "{what}: the left hand is {} m off the handguard",
            hand.distance(handguard)
        );
    }
}

#[test]
fn no_prone_skin_comes_within_the_clearance_at_any_view_pitch() {
    let model = Arc::new(load(PLAYER_BODY));
    let sim = prone_sim(&model, false);
    let animator = sim.player_animator().expect("the sim has a player body");
    let level = drawn_from(&sim, 0.0, Lean::default());
    assert_body_lies(
        &model,
        &low_frame(&model, &sim, animator, &level, &HeldPose::SHOULDERED),
        level.feet.y,
        "prone, looking level",
    );
    let mut palette = Vec::new();

    for lean in [
        Lean::default(),
        lean_toward(LeanSide::Left, 10.0),
        lean_toward(LeanSide::Right, 10.0),
    ] {
        for degrees in -89..=89 {
            let drawn = drawn_from(&sim, degrees as f32, lean);
            let pose = low_frame(&model, &sim, animator, &drawn, &HeldPose::SHOULDERED);
            let forward = view_forward(drawn.yaw, drawn.pitch);
            let view = View::new(drawn.eye, forward, drawn.lean.roll(&sim.lean_view_tuning()));

            let nearest = skin_in_view(&model, &pose, &view, &mut palette);

            assert_eq!(
                nearest,
                None,
                "looking {degrees} degrees up, lean {}: skin nearer the eye than {SKIN_CLEARANCE} m",
                lean.amount()
            );
        }
    }
}

/// The observer's body in the prone stance: the full body with the drawn yaw and feet and nothing
/// added to either.
fn prone_observer_pose(full: &Model, drawn: &Drawn) -> FramePose {
    let held = animator(full);
    let low = low_animator(full, prone_stance());
    let low_body = LowBody {
        animator: &low,
        place: LowPlace::at(prone_stance(), 1.0),
    };
    let nodes = drawn_nodes_low(
        full,
        &held,
        &low_body,
        drawn,
        (&SHIPPED_HELD_BODY, &SHIPPED_LEAN),
        None,
        &HeldPose::SHOULDERED,
    );
    FramePose::from_nodes(super::observer_root(drawn, 0.0), nodes)
}

#[test]
fn the_observer_body_lies_along_the_facing_with_its_head_at_the_view() {
    let full = load(BODY);

    for pitch in [-75.0_f32, 0.0, 75.0] {
        let drawn = Drawn {
            yaw: 0.5,
            pitch: pitch.to_radians(),
            eye: Vec3::new(1.0, prone_eye(), 2.0),
            feet: Vec3::new(1.0, 0.0, 2.0),
            lean: Lean::default(),
            hold: VerticalHold::Eye {
                lift: SHIPPED_HELD_BODY.prone_lift,
            },
        };

        let pose = prone_observer_pose(&full, &drawn);

        let what = format!("observer, looking {pitch} degrees up");
        let head: Vec3 = pose.world(bone(&full, Bone::Head)).translation.into();
        assert!(
            (head.y - drawn.eye.y).abs() < HEAD_TOLERANCE,
            "{what}: the head is at {} m, the view at {} m",
            head.y,
            drawn.eye.y
        );
        let pelvis: Vec3 = pose.world(bone(&full, Bone::Pelvis)).translation.into();
        let facing = Quat::from_rotation_y(drawn.yaw) * Vec3::Z;
        let along = (head - pelvis).dot(facing);
        assert!(
            along > 0.3,
            "{what}: the head is {along} m ahead of the pelvis along the facing"
        );
        assert!(
            (head.y - pelvis.y).abs() < 0.3,
            "{what}: the head is {} m above the pelvis: the body stands",
            head.y - pelvis.y
        );
    }
}

/// The commands of a lie down, a rest, a rise to crouched, a rest and a rise to standing.
fn down_and_up() -> Vec<SearchlightCommand> {
    let press = |crouch: bool, prone: bool| SearchlightCommand {
        crouch,
        prone,
        ..SearchlightCommand::default()
    };
    let rest = |ticks| std::iter::repeat_n(SearchlightCommand::default(), ticks);
    std::iter::once(press(true, false))
        .chain(rest(40))
        .chain(std::iter::once(press(false, true)))
        .chain(rest(100))
        .chain(std::iter::once(press(true, false)))
        .chain(rest(60))
        .chain(std::iter::once(press(true, false)))
        .chain(rest(60))
        .collect()
}

/// A standing player with `model`, on shipped legs, landed and at rest.
fn standing_sim(model: &Arc<Model>) -> SearchlightSim {
    let mut config = test_config(rifle_from(mag(30, 5)), vec![]);
    config.move_settings.crouch_ticks = 18;
    config.move_settings.prone_ticks = 42;
    let mut sim = SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config)
        .with_player_body(Arc::clone(model), measured_gaits(model));
    for _ in 0..30 {
        sim.tick(&SearchlightCommand::default(), DT);
    }
    sim
}

#[test]
fn the_body_is_drawn_on_every_tick_from_standing_to_prone_and_back() {
    let model = Arc::new(load(PLAYER_BODY));
    let mut sim = standing_sim(&model);
    let mut prone_ticks = 0;

    for (tick, command) in down_and_up().iter().enumerate() {
        sim.tick(command, DT);

        let posture = sim.drawn_posture();
        let clip = sim.low_stance().map(|stance| stance.clip);
        let want = match posture {
            Posture::Standing => None,
            Posture::Crouched => Some("crouch_idle"),
            Posture::Prone => Some("prone_idle"),
        };
        assert_eq!(
            clip, want,
            "tick {tick}, {posture:?}: the clip the drawn body is held in"
        );
        assert_eq!(
            sim.player_low_pose().is_some(),
            posture != Posture::Standing,
            "tick {tick}, {posture:?}: the low body is there while a low stance is drawn"
        );
        assert_eq!(
            sim.low_place().is_some(),
            posture != Posture::Standing,
            "tick {tick}, {posture:?}: the low body has a place while a low stance is drawn"
        );
        let drawn = drawn_from(&sim, 0.0, Lean::default());
        let pose = frame_of(&model, &sim, &drawn);
        assert!(
            pose.nodes()
                .iter()
                .all(|node| node.to_cols_array().iter().all(|value| value.is_finite())),
            "tick {tick}, {posture:?}: the pose has a value that is not finite"
        );
        prone_ticks += usize::from(posture == Posture::Prone);
    }

    assert!(prone_ticks > 100, "the run lay for {prone_ticks} ticks");
}

#[test]
fn the_place_carries_the_drawn_stances_hand_floor_through_lying_down_and_getting_up() {
    let model = Arc::new(load(PLAYER_BODY));
    let mut sim = standing_sim(&model);
    let mut partway_prone = 0;

    for (tick, command) in down_and_up().iter().enumerate() {
        sim.tick(command, DT);

        let (Some(stance), Some(place)) = (sim.low_stance(), sim.low_place()) else {
            continue;
        };
        assert_eq!(
            place.hand_floor,
            stance.hand_floor,
            "tick {tick}, {:?}: the hand floor of the drawn stance",
            sim.drawn_posture()
        );
        partway_prone += usize::from(
            sim.drawn_posture() == Posture::Prone && place.rifle_back < stance.rifle_back,
        );
    }

    assert!(
        partway_prone > 0,
        "the run drew prone while the stance was still changing"
    );
}

#[test]
fn the_rest_direction_moves_from_the_standing_one_to_the_crouched_one_through_a_crouch() {
    let model = Arc::new(load(PLAYER_BODY));
    let mut sim = standing_sim(&model);
    let crouch = SearchlightCommand {
        crouch: true,
        ..SearchlightCommand::default()
    };
    let idle = SearchlightCommand::default();
    let standing = crate::tuning::SHIPPED_ELBOW_REST;
    let crouched = crate::tuning::SHIPPED_CROUCHED_ELBOW_REST;
    let mut seen = Vec::new();

    for tick in 0..40 {
        sim.tick(if tick == 0 { &crouch } else { &idle }, DT);
        if let Some(place) = sim.low_place() {
            seen.push(place.elbow_rest);
        }
    }

    let between = |rest: crate::tuning::ElbowRest| {
        rest.outward < standing.outward - 1e-3
            && rest.outward > crouched.outward + 1e-3
            && rest.forward < standing.forward - 1e-3
            && rest.forward > crouched.forward + 1e-3
    };
    assert!(
        seen.iter().any(|rest| between(*rest)),
        "no tick of the change drew a direction between the two: {seen:?}"
    );
    assert!(
        seen.windows(2)
            .all(|pair| pair[1].outward <= pair[0].outward + 1e-6),
        "the outward part doubled back: {seen:?}"
    );
    assert!(
        seen.iter().all(|rest| (rest.down - 1.0).abs() < 1e-6),
        "a direction stopped pointing down: {seen:?}"
    );
    assert_eq!(seen.last().copied(), Some(crouched));
}

#[test]
fn the_rifle_does_not_jump_between_standing_and_prone() {
    let model = Arc::new(load(PLAYER_BODY));
    let rifle = rifle();
    let mut sim = standing_sim(&model);
    let seen = |sim: &SearchlightSim| {
        let drawn = drawn_from(sim, 0.0, sim.player_lean());
        let pose = frame_of(&model, sim, &drawn);
        rifle_in_view(&model, &rifle, &pose, &drawn, &sim.lean_view_tuning())
    };
    let mut previous = seen(&sim);
    let mut lay = false;

    for (tick, command) in down_and_up().iter().enumerate() {
        sim.tick(command, DT);

        let now = seen(&sim);
        for ((name, before), after) in RIFLE_POINTS.iter().zip(previous).zip(now) {
            assert!(
                before.distance(after) < JUMP_LIMIT,
                "tick {tick}, {:?}: the rifle's {name} jumped from {before:?} to {after:?} in the view",
                sim.drawn_posture()
            );
        }
        if sim.drawn_posture() == Posture::Prone && !sim.is_standing() {
            let drawn = drawn_from(&sim, 0.0, sim.player_lean());
            let pose = frame_of(&model, &sim, &drawn);
            if sim.player().stance == moho_physics::Stance::Prone
                && sim.player().from == moho_physics::Stance::Prone
            {
                assert_body_lies(&model, &pose, drawn.feet.y, &format!("tick {tick}, prone"));
                lay = true;
            }
        }
        previous = now;
    }

    assert!(lay, "the run never lay down");
}

#[test]
fn a_crawling_body_keeps_the_held_pose() {
    let model = Arc::new(load(PLAYER_BODY));
    let mut sim = prone_sim(&model, false);
    assert_eq!(
        sim.low_stance().map(|stance| stance.clip),
        Some("prone_idle"),
        "the lying player is drawn in the prone clip"
    );
    let at_rest = sim.player_low_pose();
    assert!(at_rest.is_some(), "a prone player has a low pose");
    let held_nodes = |sim: &SearchlightSim| -> Vec<Affine3A> {
        let drawn = drawn_from(sim, 0.0, Lean::default());
        let pose = frame_of(&model, sim, &drawn);
        BACK_HEAD_AND_LEGS
            .map(|which| pose.nodes()[bone(&model, which)])
            .to_vec()
    };
    let rest = held_nodes(&sim);
    let crawl = SearchlightCommand {
        movement: CharacterCommand {
            forward: 1.0,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };

    for tick in 0..60 {
        sim.tick(&crawl, DT);

        assert_eq!(
            sim.player_low_pose(),
            at_rest,
            "tick {tick}: crawling moved the low pose"
        );
        for ((which, now), before) in BACK_HEAD_AND_LEGS.iter().zip(held_nodes(&sim)).zip(&rest) {
            assert!(
                now.abs_diff_eq(*before, 1e-3),
                "tick {tick}: crawling moved {which:?}: {now:?}, at rest {before:?}"
            );
        }
    }

    let velocity = sim.player().velocity;
    let speed = Vec2::new(velocity.x, velocity.z).length();
    assert!(speed > 0.05, "the prone player crawls: {speed} m/s");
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
fn a_prone_reload_keeps_the_left_hands_path_above_the_floor() {
    let model = Arc::new(load(PLAYER_BODY));
    let rifle = rifle();
    let sim = prone_sim(&model, false);
    let prone = drawn_from(&sim, 0.0, Lean::default());
    let standing = Drawn {
        eye: Vec3::new(prone.eye.x, SHIPPED_BODY.standing.eye_height, prone.eye.z),
        feet: prone.feet,
        hold: VerticalHold::Floor,
        ..prone
    };
    let tuning = sim.lean_view_tuning();
    let at_rest = sim.player_animator().expect("the sim has a player body");
    assert_body_lies(
        &model,
        &low_frame(&model, &sim, at_rest, &prone, &HeldPose::SHOULDERED),
        prone.feet.y,
        "prone, not reloading",
    );

    for stage in [Stage::Remove, Stage::Seat, Stage::Charge] {
        let clip = reload_clip(stage);
        for tick in SEEN_TICKS {
            let reloading = reloading_at(&model, clip, tick);
            let what = format!("{clip} tick {tick}");

            let pose = low_frame(&model, &sim, &reloading, &prone, &HeldPose::SHOULDERED);

            let hand = Vec3::from(pose.world(node(&model, LEFT_HAND.hold)).translation);
            assert!(
                hand.y >= prone.feet.y,
                "{what}: the left hand is at {} m, under the floor at {} m",
                hand.y,
                prone.feet.y
            );
            let standing_pose =
                frame_pose(&model, &reloading, &standing, &SHIPPED_HELD_BODY, &tuning);
            let path = left_hand_on_rifle(&model, &rifle, &standing_pose);
            let on_rifle = left_hand_on_rifle(&model, &rifle, &pose);
            assert!(
                on_rifle.distance(path) <= REACH_SHORT,
                "{what}: the prone left hand is at {on_rifle:?} on the rifle, standing it is at \
                 {path:?}"
            );
        }
    }
}

/// Every vertex of `model` placed at `root`, in the world.
fn vertices_at(model: &Model, root: Affine3A) -> Vec<Vec3> {
    model
        .placements(root)
        .flat_map(|(index, place)| {
            model.meshes()[index]
                .mesh
                .positions()
                .iter()
                .map(move |&position| place.transform_point3(Vec3::from(position)))
        })
        .collect()
}

#[test]
fn prone_low_ready_keeps_the_rifle_and_magazine_above_the_floor() {
    let model = Arc::new(load(PLAYER_BODY));
    let (rifle, magazine) = (rifle(), super::test_fixtures::magazine());
    let sim = prone_sim(&model, true);
    let drawn = drawn_from(&sim, 0.0, Lean::default());
    let pose = frame_of(&model, &sim, &drawn);
    let rifle_root = rifle_transform(&model, &pose, &rifle).expect("the rifle has grip_r");
    let magazine_root =
        magazine_transform(rifle_root, &rifle, &magazine).expect("the rifle takes a magazine");

    for (name, part, root) in [
        ("rifle", &rifle, rifle_root),
        ("magazine", &magazine, magazine_root),
    ] {
        let lowest = vertices_at(part, root)
            .into_iter()
            .map(|point| point.y)
            .fold(f32::INFINITY, f32::min);

        assert!(
            lowest >= drawn.feet.y - FLOOR_TOLERANCE,
            "the {name} reaches {lowest} m at low-ready, under the floor at {} m",
            drawn.feet.y
        );
    }
}

/// Where a point in the view's frame lands on the screen's height: -1 the bottom edge, 1 the top.
fn screen_height(point: Vec3) -> f32 {
    let tan = (FOV_DEGREES.to_radians() / 2.0).tan();
    point.y / (point.z * tan)
}

#[test]
fn prone_low_ready_is_seen_as_lowered() {
    let model = Arc::new(load(PLAYER_BODY));
    let rifle = rifle();
    let sim = prone_sim(&model, true);
    let animator = sim.player_animator().expect("the sim has a player body");
    let tuning = sim.lean_view_tuning();
    let drawn = drawn_from(&sim, 0.0, Lean::default());
    let muzzle = |held: &HeldPose| {
        let pose = low_frame(&model, &sim, animator, &drawn, held);
        rifle_in_view(&model, &rifle, &pose, &drawn, &tuning)[0]
    };

    assert_ne!(
        sim.held_pose(),
        crate::tuning::SHIPPED_LOW_READY,
        "lying, the rifle rests at prone's own low-ready"
    );
    assert_body_lies(
        &model,
        &low_frame(&model, &sim, animator, &drawn, &sim.held_pose()),
        drawn.feet.y,
        "prone, rifle lowered",
    );

    let shouldered = muzzle(&HeldPose::SHOULDERED);
    let lowered = muzzle(&sim.held_pose());

    assert!(
        lowered.z > 0.0,
        "the muzzle is behind the eye: {lowered:?} in the view"
    );
    let drop = screen_height(shouldered) - screen_height(lowered);
    assert!(
        drop >= LOWERED_SHARE,
        "the lowered muzzle is {drop} of the half screen under the shouldered one, not {LOWERED_SHARE}"
    );
}

#[test]
fn a_prone_bodys_hands_stay_on_the_rifle_at_low_ready_at_every_pitch() {
    let model = Arc::new(load(PLAYER_BODY));
    let rifle = rifle();
    let sim = prone_sim(&model, true);
    let animator = sim.player_animator().expect("the sim has a player body");
    assert_eq!(
        sim.held_pose(),
        crate::tuning::low_ready_for(Posture::Prone),
        "the rifle is at prone's low-ready"
    );
    let grip_r = rifle
        .node(RIFLE_HAND.grip)
        .expect("the rifle has grip_r")
        .rest;
    let grip_l = rifle
        .node(LEFT_HAND.grip)
        .expect("the rifle has grip_l")
        .rest;

    for pitch in [0.0, -45.0, 75.0] {
        let drawn = drawn_from(&sim, pitch, Lean::default());

        let pose = low_frame(&model, &sim, animator, &drawn, &sim.held_pose());

        let placed = rifle_transform(&model, &pose, &rifle).expect("the rifle has grip_r");
        let right = Vec3::from(pose.world(node(&model, RIFLE_HAND.hold)).translation);
        let left = Vec3::from(pose.world(node(&model, LEFT_HAND.hold)).translation);
        let right_off = right.distance(Vec3::from((placed * grip_r).translation));
        let left_off = left.distance(Vec3::from((placed * grip_l).translation));
        assert!(
            right_off <= GRIP_TOLERANCE,
            "looking {pitch} degrees up: the right hand is {right_off} m off grip_r"
        );
        assert!(
            left_off <= GRIP_TOLERANCE,
            "looking {pitch} degrees up: the left hand is {left_off} m off grip_l"
        );
    }
}

#[test]
fn a_prone_reload_keeps_the_left_hand_at_the_hand_floor_or_higher() {
    let model = Arc::new(load(PLAYER_BODY));
    let sim = prone_sim(&model, false);
    let prone = drawn_from(&sim, 0.0, Lean::default());
    let floor = prone.feet.y + prone_stance().hand_floor.expect("prone has a hand floor");

    for stage in [Stage::Remove, Stage::Seat, Stage::Charge] {
        let clip = reload_clip(stage);
        for tick in SEEN_TICKS {
            let reloading = reloading_at(&model, clip, tick);

            let pose = low_frame(&model, &sim, &reloading, &prone, &HeldPose::SHOULDERED);

            let hand = Vec3::from(pose.world(node(&model, LEFT_HAND.hold)).translation);
            assert!(
                hand.y >= floor - 1e-4,
                "{clip} tick {tick}: the left hand is at {} m, under its floor at {floor} m",
                hand.y
            );
        }
    }
}
