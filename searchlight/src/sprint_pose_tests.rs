//! The held rifle while sprinting: the sprint pose is where the lowered rifle is drawn across the
//! body, it eases from and to the poses beside it without a jump, and it is shouldered on the
//! tick the carry rule lets it fire again.

use std::sync::Arc;

use glam::{Affine3A, Quat, Vec3};
use moho_level::anim::{Animator, ClipPlayer, Playback};
use moho_level::{Model, load_model};
use searchlight_rules::Stance as Posture;
use searchlight_rules::prelude::*;

use crate::body::{PLAYER_BODY, RIFLE};
use crate::fp_body::{Drawn, aim_chain, frame_pose_held, rifle_transform, view_forward};
use crate::held_pose::{HeldPose, HeldPoseEase};
use crate::input::SearchlightCommand;
use crate::sim::{Feedback, SearchlightSim, SimConfig};
use crate::test_support::{DT, long_floor, mag, measured_gaits, rifle_from, test_config};
use crate::tuning::{
    SHIPPED_BODY, SHIPPED_HELD_BODY, SHIPPED_LEAN, SHIPPED_LOW_READY, SHIPPED_SPRINT_POSE,
};

const SETTLE_TICKS: usize = 30;

/// The game's vertical field of view, and the widest ordinary window's aspect.
const FOV_DEGREES: f32 = 75.0;
const ASPECT: f32 = 16.0 / 9.0;

fn load(name: &str) -> Model {
    load_model(&crate::assets_root().join(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn player_body() -> Arc<Model> {
    Arc::new(load(PLAYER_BODY))
}

fn animator(body: &Model) -> Animator {
    let base = ClipPlayer::new(body, "rifle_idle", Playback::Loop).expect("the body idles");
    let mut animator = Animator::new(base);
    animator.set_aim_chain(aim_chain(body));
    animator
}

/// A view turned and standing off the origin, looking level.
fn level_view() -> Drawn {
    Drawn {
        yaw: 0.5,
        pitch: 0.0,
        eye: Vec3::new(1.0, SHIPPED_BODY.standing.eye_height, 2.0),
        feet: Vec3::new(1.0, 0.0, 2.0),
        lean: Lean::default(),
        hold: VerticalHold::Floor,
    }
}

/// The view's frame in the world: X to the view's left, Y up, Z ahead, the origin at the eye.
fn view_in_world(drawn: &Drawn) -> Affine3A {
    let right = Quat::from_rotation_y(drawn.yaw) * -Vec3::X;
    let forward = view_forward(drawn.yaw, drawn.pitch);
    let up = right.cross(forward);
    let (sin, cos) = drawn.lean.roll(&SHIPPED_LEAN).sin_cos();
    Affine3A::from_cols(
        (up * sin - right * cos).into(),
        (up * cos + right * sin).into(),
        forward.into(),
        drawn.eye.into(),
    )
}

/// The drawn rifle's muzzle in the view's frame with the rifle held at `held`.
fn muzzle_in_view(held: &HeldPose) -> Vec3 {
    let body = load(PLAYER_BODY);
    let rifle = load(RIFLE);
    let animator = animator(&body);
    let drawn = level_view();
    let pose = frame_pose_held(
        &body,
        &animator,
        &drawn,
        (&SHIPPED_HELD_BODY, &SHIPPED_LEAN),
        held,
    );
    let placed = rifle_transform(&body, &pose, &rifle).expect("the rifle has grip_r");
    let muzzle = rifle.node("muzzle").expect("the rifle has a muzzle");
    view_in_world(&drawn)
        .inverse()
        .transform_point3((placed * muzzle.rest).translation.into())
}

/// Where a point in the view's frame lands on the screen: `(x, y)` from -1 to 1, 0 the centre,
/// -1 the left and bottom edges.
fn on_screen(point: Vec3) -> (f32, f32) {
    let tan = (FOV_DEGREES.to_radians() / 2.0).tan();
    (
        -point.x / (point.z * tan * ASPECT),
        point.y / (point.z * tan),
    )
}

#[test]
fn the_shipped_sprint_pose_keeps_the_muzzle_on_screen_left_of_centre() {
    let sprint = muzzle_in_view(&SHIPPED_SPRINT_POSE);
    let low_ready = muzzle_in_view(&SHIPPED_LOW_READY);

    assert!(sprint.z > 0.0, "the muzzle is behind the eye: {sprint:?}");
    let (x, y) = on_screen(sprint);
    let (low_x, _) = on_screen(low_ready);
    assert!(
        (-0.5..=-0.2).contains(&x),
        "the sprinting muzzle is at screen x {x}, not left of centre and on screen"
    );
    assert!(
        (-0.98..=-0.7).contains(&y),
        "the sprinting muzzle is at screen height {y}, not low and on screen"
    );
    assert!(
        x < low_x - 0.1,
        "the sprinting muzzle at x {x} is not clearly left of low-ready's at {low_x}"
    );
}

fn idle() -> SearchlightCommand {
    SearchlightCommand::default()
}

fn requesting(request: CarryRequest) -> SearchlightCommand {
    SearchlightCommand {
        low_ready: Some(request),
        ..idle()
    }
}

fn press() -> SearchlightCommand {
    SearchlightCommand {
        fire: true,
        fire_held: true,
        ..idle()
    }
}

fn held() -> SearchlightCommand {
    SearchlightCommand {
        fire_held: true,
        ..idle()
    }
}

fn sprint() -> SearchlightCommand {
    SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            forward: 1.0,
            ..moho_physics::CharacterCommand::default()
        },
        sprint: true,
        ..idle()
    }
}

fn reload() -> SearchlightCommand {
    SearchlightCommand {
        reload: true,
        ..idle()
    }
}

/// A rifle holding `rounds` and `spares`, a lowering of `lower` ticks and a raise of `raise`.
fn config(lower: u32, raise: u32, rounds: u32, spares: Vec<Magazine>) -> SimConfig {
    let mut config = test_config(rifle_from(mag(30, rounds)), spares);
    config.rifle_carry = CarryTuning {
        lower_ticks: lower,
        raise_ticks: raise,
    };
    config
}

/// A sim over a long floor with the player holding the rifle shouldered, landed and at rest.
fn settled(model: &Arc<Model>, config: SimConfig) -> SearchlightSim {
    let mut sim = SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config)
        .with_player_body(Arc::clone(model), measured_gaits(model));
    for _ in 0..SETTLE_TICKS {
        sim.tick(&idle(), DT);
    }
    sim.drain_feedback();
    sim
}

/// A sim lowered to low-ready and settled there.
fn at_low_ready(model: &Arc<Model>, config: SimConfig) -> SearchlightSim {
    let mut sim = settled(model, config);
    for _ in 0..12 {
        let command = if sim.carry_pose() == CarryPose::LowReady {
            idle()
        } else {
            requesting(CarryRequest::Lower)
        };
        sim.tick(&command, DT);
    }
    assert_eq!(sim.carry_pose(), CarryPose::LowReady);
    assert_eq!(sim.held_pose(), SHIPPED_LOW_READY);
    sim
}

fn fields(pose: &HeldPose) -> [f32; 6] {
    [
        pose.down, pose.back, pose.side, pose.pitch, pose.yaw, pose.roll,
    ]
}

/// The most each field moves in one tick of a whole ease of `ticks` ticks, either way between
/// low-ready and the sprint pose.
fn steepest_fields(ticks: u32) -> [f32; 6] {
    let mut steepest = [0.0_f32; 6];
    for (from, to) in [
        (SHIPPED_LOW_READY, SHIPPED_SPRINT_POSE),
        (SHIPPED_SPRINT_POSE, SHIPPED_LOW_READY),
    ] {
        let mut ease = HeldPoseEase::new(from);
        ease.aim(to, ticks);
        for _ in 0..ticks {
            let before = fields(&ease.pose());
            ease.step();
            for (most, (b, a)) in steepest
                .iter_mut()
                .zip(before.iter().zip(fields(&ease.pose())))
            {
                *most = most.max((a - b).abs());
            }
        }
    }
    steepest
}

#[test]
fn after_a_sprint_the_rifle_is_shouldered_on_the_tick_fire_is_allowed() {
    let model = player_body();
    let mut sim = settled(&model, config(2, 3, 30, vec![]));
    for _ in 0..10 {
        sim.tick(&sprint(), DT);
    }
    assert_eq!(
        sim.held_pose(),
        SHIPPED_SPRINT_POSE,
        "the rifle is not on the sprint pose after a settled sprint"
    );
    sim.drain_feedback();
    let mut script = vec![press()];
    script.extend([held(); 8]);

    let mut fired = None;
    let mut poses = Vec::new();
    for (index, command) in script.iter().enumerate() {
        sim.tick(command, DT);
        poses.push(sim.held_pose());
        if fired.is_none() && sim.drain_feedback().contains(&Feedback::Fired) {
            fired = Some(index);
        }
    }

    let fired = fired.expect("the rifle fires after the sprint");
    assert!(fired > 0, "the rifle fired at once, with no time to raise");
    assert_eq!(
        poses[fired],
        HeldPose::SHOULDERED,
        "the rifle is at {:?} on the tick the shot leaves",
        poses[fired]
    );
    for (index, pose) in poses.iter().enumerate().take(fired) {
        assert!(
            *pose != HeldPose::SHOULDERED,
            "tick {index}: the rifle is up before the shot"
        );
    }
}

#[test]
fn a_sprint_from_low_ready_eases_there_and_back() {
    const LOWER: u32 = 4;
    const RAISE: u32 = 6;
    const SPRINT_TICKS: usize = 12;
    let model = player_body();
    let mut sim = at_low_ready(&model, config(LOWER, RAISE, 30, vec![]));
    let bound = steepest_fields(LOWER);
    let mut script = vec![sprint(); SPRINT_TICKS];
    script.extend([idle(); 14]);
    let mut before = sim.held_pose();
    let mut poses = Vec::new();

    for (index, command) in script.iter().enumerate() {
        sim.tick(command, DT);

        let now = sim.held_pose();
        for (field, ((b, a), limit)) in fields(&before)
            .iter()
            .zip(fields(&now))
            .zip(bound)
            .enumerate()
        {
            assert!(
                (a - b).abs() <= limit * 1.001 + 1e-6,
                "tick {index}: field {field} moved {} in a tick, a whole ease moves it {limit} at most",
                (a - b).abs()
            );
        }
        assert!(
            now != HeldPose::SHOULDERED,
            "tick {index}: the rifle came up to the shoulder"
        );
        poses.push(now);
        before = now;
    }

    let there = poses
        .iter()
        .position(|pose| *pose == SHIPPED_SPRINT_POSE)
        .expect("the rifle reaches the sprint pose");
    assert!(
        (1..=LOWER as usize + 1).contains(&there),
        "the rifle reaches the sprint pose on tick {there}, not over the lowering's {LOWER} ticks"
    );
    assert!(
        poses[..there]
            .iter()
            .any(|pose| *pose != SHIPPED_LOW_READY && *pose != SHIPPED_SPRINT_POSE),
        "the rifle goes to the sprint pose in a jump"
    );
    assert_eq!(poses[SPRINT_TICKS - 1], SHIPPED_SPRINT_POSE);
    let back = poses[SPRINT_TICKS..]
        .iter()
        .position(|pose| *pose == SHIPPED_LOW_READY)
        .expect("the rifle returns to low-ready");
    assert!(
        (1..=LOWER as usize + 1).contains(&back),
        "the rifle is back at low-ready {back} ticks after the sprint, not over the lowering's {LOWER} ticks"
    );
    assert_eq!(poses.last(), Some(&SHIPPED_LOW_READY));
}

#[test]
fn a_sprint_mid_reload_stops_it_and_lowers_the_rifle() {
    let model = player_body();
    let mut sim = settled(&model, config(2, 3, 5, vec![mag(30, 30)]));
    sim.tick(&reload(), DT);
    assert!(sim.is_reloading(), "the reload did not start");
    sim.drain_feedback();

    sim.tick(&sprint(), DT);

    assert!(!sim.is_reloading(), "the reload runs on through the sprint");
    for _ in 0..10 {
        sim.tick(&sprint(), DT);
    }
    let feedback = sim.drain_feedback();
    assert!(
        !feedback.contains(&Feedback::ReloadDone),
        "the cancelled reload finished: {feedback:?}"
    );
    assert!(!sim.is_reloading());
    assert_eq!(
        sim.held_pose(),
        SHIPPED_SPRINT_POSE,
        "the rifle is not lowered to the sprint pose"
    );
}

/// The most each field moves in one tick of a whole ease of `ticks` ticks, either way between
/// shouldered and the sprint pose.
fn steepest_fields_from_shouldered(ticks: u32) -> [f32; 6] {
    let mut steepest = [0.0_f32; 6];
    for (from, to) in [
        (HeldPose::SHOULDERED, SHIPPED_SPRINT_POSE),
        (SHIPPED_SPRINT_POSE, HeldPose::SHOULDERED),
    ] {
        let mut ease = HeldPoseEase::new(from);
        ease.aim(to, ticks);
        for _ in 0..ticks {
            let before = fields(&ease.pose());
            ease.step();
            for (most, (b, a)) in steepest
                .iter_mut()
                .zip(before.iter().zip(fields(&ease.pose())))
            {
                *most = most.max((a - b).abs());
            }
        }
    }
    steepest
}

#[test]
fn a_sprint_started_again_part_way_through_the_raise_lowers_the_rifle_without_a_jump() {
    const LOWER: u32 = 4;
    const RAISE: u32 = 6;
    let model = player_body();
    let mut sim = settled(&model, config(LOWER, RAISE, 30, vec![]));
    let bound: [f32; 6] = std::array::from_fn(|i| {
        steepest_fields_from_shouldered(LOWER)[i].max(steepest_fields_from_shouldered(RAISE)[i])
    });
    let mut script = vec![sprint(); 10];
    script.extend([idle(); 2]);
    let again = script.len();
    script.extend([sprint(); 10]);
    let mut before = sim.held_pose();
    let mut poses = Vec::new();

    for (index, command) in script.iter().enumerate() {
        sim.tick(command, DT);

        let now = sim.held_pose();
        for (field, ((b, a), limit)) in fields(&before)
            .iter()
            .zip(fields(&now))
            .zip(bound)
            .enumerate()
        {
            assert!(
                (a - b).abs() <= limit * 1.001 + 1e-6,
                "tick {index}: field {field} moved {} in a tick, a whole ease moves it {limit} at most",
                (a - b).abs()
            );
        }
        poses.push(now);
        before = now;
    }

    assert_eq!(
        poses[again - 3],
        SHIPPED_SPRINT_POSE,
        "the first sprint settled"
    );
    for (index, pose) in poses.iter().enumerate().skip(again - 2) {
        assert!(
            *pose != HeldPose::SHOULDERED,
            "tick {index}: the rifle came all the way up between the sprints"
        );
    }
    assert!(
        poses[again - 1] != SHIPPED_SPRINT_POSE,
        "the rifle was still on the sprint pose after two idle ticks"
    );
    let settled_on = poses[again..]
        .iter()
        .position(|pose| *pose == SHIPPED_SPRINT_POSE)
        .expect("the rifle returns to the sprint pose");
    assert!(
        settled_on <= LOWER as usize + 1,
        "the rifle took {settled_on} ticks to return to the sprint pose, not the lowering's {LOWER}"
    );
}

#[test]
fn a_prone_player_cannot_sprint_so_the_rifle_keeps_the_prone_low_ready() {
    const LOWER: u32 = 4;
    const PRONE: u16 = 40;
    let mut config = config(LOWER, 3, 30, vec![]);
    config.move_settings.crouch_ticks = 18;
    config.move_settings.prone_ticks = PRONE;
    let mut sim = SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config);
    for _ in 0..SETTLE_TICKS {
        sim.tick(&idle(), DT);
    }
    sim.tick(
        &SearchlightCommand {
            prone: true,
            ..idle()
        },
        DT,
    );
    for _ in 0..(18 + usize::from(PRONE) + SETTLE_TICKS) {
        sim.tick(&idle(), DT);
    }
    sim.tick(&requesting(CarryRequest::Lower), DT);
    for _ in 0..(2 * usize::from(PRONE)) {
        sim.tick(&idle(), DT);
    }
    assert_eq!(sim.drawn_posture(), Posture::Prone);
    assert_eq!(sim.carry_pose(), CarryPose::LowReady);
    let prone_ready = sim.held_pose();
    assert!(
        prone_ready != SHIPPED_LOW_READY && prone_ready != SHIPPED_SPRINT_POSE,
        "the prone low-ready is {prone_ready:?}"
    );

    for index in 0..20 {
        sim.tick(&sprint(), DT);

        assert_eq!(
            sim.held_pose(),
            prone_ready,
            "tick {index}: a prone player's rifle left the prone low-ready"
        );
    }
}
