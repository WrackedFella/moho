//! The held rifle's pose: where the lowered rifle is drawn, how it eases between poses, and that it
//! is shouldered on the tick the carry rule lets it fire.
//!
//! Ticks count from the first tick after the settle, as index 0. The carry (see
//! `searchlight_rules::RifleCarry`) counts a phase that starts on tick `t` from `t + 1`, so a
//! lowering of two ticks started on tick 0 is down on tick 2, and a raise of three ticks started
//! on tick `t` is up on tick `t + 3`.

use std::sync::Arc;

use glam::{Affine3A, Quat, Vec3};
use moho_level::anim::{Animator, ClipPlayer, Playback};
use moho_level::{Model, load_model};
use proptest::prelude::*;
use searchlight_rules::Stage;
use searchlight_rules::Stance as Posture;
use searchlight_rules::prelude::*;

use crate::body::{PLAYER_BODY, RIFLE};
use crate::fp_body::{
    Drawn, HandWork, LeftHandWork, aim_chain, frame_pose_held, rifle_transform, view_forward,
};
use crate::held_pose::{HeldPose, HeldPoseEase};
use crate::input::SearchlightCommand;
use crate::sim::{Feedback, SearchlightSim, SimConfig};
use crate::test_support::{DT, long_floor, mag, measured_gaits, rifle_from, test_config};
use crate::tuning::{
    SHIPPED_BODY, SHIPPED_CHARGE_POSE, SHIPPED_HELD_BODY, SHIPPED_LEAN, SHIPPED_LOW_READY,
    SHIPPED_SPRINT_POSE, SHIPPED_WORK_POSE, WORK_LOWER_TICKS, WORK_RETURN_TICKS, charge_pose_for,
};

const LOWER_TICKS: u32 = 2;
const RAISE_TICKS: u32 = 3;
pub(super) const SETTLE_TICKS: usize = 30;

/// The game's vertical field of view, and the widest ordinary window's aspect: a point is on screen
/// when its tangent is inside these.
pub(super) const FOV_DEGREES: f32 = 75.0;
pub(super) const ASPECT: f32 = 16.0 / 9.0;

/// How far, in metres, a point of the rifle may sit from its place in the view and be in the
/// same place.
const SAME_SPOT: f32 = 0.01;

/// The rifle's points that tell where it is and which way it points.
const RIFLE_POINTS: [&str; 3] = ["muzzle", "magazine", "grip_l"];

/// The pitches, in degrees, the lowered rifle must hold its place at.
const PITCHES: [f32; 5] = [-75.0, -45.0, 0.0, 45.0, 75.0];

pub(super) fn load(name: &str) -> Model {
    load_model(&crate::assets_root().join(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
}

pub(super) fn animator(body: &Model) -> Animator {
    let base = ClipPlayer::new(body, "rifle_idle", Playback::Loop).expect("the body idles");
    let mut animator = Animator::new(base);
    animator.set_aim_chain(aim_chain(body));
    animator
}

/// A view turned and standing off the origin, `pitch_degrees` up: yaw and place differ from the
/// body's own frame so a placement that ignores them is caught.
pub(super) fn view_at(pitch_degrees: f32) -> Drawn {
    Drawn {
        yaw: 0.5,
        pitch: pitch_degrees.to_radians(),
        eye: Vec3::new(1.0, SHIPPED_BODY.standing.eye_height, 2.0),
        feet: Vec3::new(1.0, 0.0, 2.0),
        lean: Lean::default(),
        hold: VerticalHold::Floor,
    }
}

/// The view's frame in the world, as the camera has it: X to the view's left, Y up, Z ahead, the
/// origin at the eye.
pub(super) fn view_in_world(drawn: &Drawn) -> Affine3A {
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

/// The drawn rifle's [`RIFLE_POINTS`] in the view's frame with the rifle held at `held`.
fn rifle_in_view(
    body: &Model,
    rifle: &Model,
    animator: &Animator,
    drawn: &Drawn,
    held: &HeldPose,
) -> [Vec3; 3] {
    let pose = frame_pose_held(
        body,
        animator,
        drawn,
        (&SHIPPED_HELD_BODY, &SHIPPED_LEAN),
        held,
    );
    let placed = rifle_transform(body, &pose, rifle).expect("the rifle has grip_r");
    let view = view_in_world(drawn).inverse();
    RIFLE_POINTS.map(|name| {
        let point = rifle
            .node(name)
            .unwrap_or_else(|| panic!("the rifle has {name}"));
        view.transform_point3((placed * point.rest).translation.into())
    })
}

/// Where a point in the view's frame lands on the screen: `(x, y)` from -1 to 1, 0 the centre,
/// -1 the left and bottom edges.
pub(super) fn on_screen(point: Vec3) -> (f32, f32) {
    let tan = (FOV_DEGREES.to_radians() / 2.0).tan();
    (
        -point.x / (point.z * tan * ASPECT),
        point.y / (point.z * tan),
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
fn the_shipped_low_ready_keeps_the_muzzle_in_the_lower_half_of_the_view() {
    let body = load(PLAYER_BODY);
    let rifle = load(RIFLE);
    let animator = animator(&body);
    let level = view_at(0.0);

    let seen = rifle_in_view(&body, &rifle, &animator, &level, &SHIPPED_LOW_READY);

    let [muzzle, magazine, handguard] = seen;
    assert!(
        muzzle.z > 0.0,
        "the muzzle is behind the eye: {muzzle:?} in the view"
    );
    let (x, y) = on_screen(muzzle);
    assert!(
        (-0.85..=-0.4).contains(&y),
        "the muzzle is at screen height {y}, not between -0.85 and -0.4"
    );
    assert!(
        x.abs() < 1.0,
        "the muzzle is off the side of the screen: {x}"
    );
    for (name, point) in [("magazine", magazine), ("grip_l", handguard)] {
        assert!(point.z > 0.0, "the {name} is behind the eye: {point:?}");
        let (_, y) = on_screen(point);
        assert!(
            y < 0.0,
            "the {name} reaches the centre of the screen, at height {y}"
        );
    }
}

#[test]
fn the_lowered_muzzle_keeps_its_place_in_the_view_at_every_pitch() {
    let body = load(PLAYER_BODY);
    let rifle = load(RIFLE);
    let animator = animator(&body);
    let level = view_at(0.0);
    let shouldered = rifle_in_view(&body, &rifle, &animator, &level, &HeldPose::SHOULDERED);
    let expected = rifle_in_view(&body, &rifle, &animator, &level, &SHIPPED_LOW_READY);
    assert!(
        expected[0].distance(shouldered[0]) > 0.1,
        "low-ready leaves the muzzle where shouldered has it: {:?}",
        expected[0]
    );

    for pitch in PITCHES {
        let looking = view_at(pitch);

        let seen = rifle_in_view(&body, &rifle, &animator, &looking, &SHIPPED_LOW_READY);

        assert_rifle_in_place(seen, expected, &format!("looking {pitch} degrees up"));
        let (_, height) = on_screen(seen[0]);
        assert!(
            (-0.85..=-0.4).contains(&height),
            "looking {pitch} degrees up: the muzzle is at screen height {height}"
        );
    }
}

pub(super) fn idle() -> SearchlightCommand {
    SearchlightCommand::default()
}

pub(super) fn requesting(request: CarryRequest) -> SearchlightCommand {
    SearchlightCommand {
        low_ready: Some(request),
        ..idle()
    }
}

/// The trigger going down this tick.
pub(super) fn press() -> SearchlightCommand {
    SearchlightCommand {
        fire: true,
        fire_held: true,
        ..idle()
    }
}

/// The trigger still down, pressed on an earlier tick.
pub(super) fn held() -> SearchlightCommand {
    SearchlightCommand {
        fire_held: true,
        ..idle()
    }
}

pub(super) fn sprint() -> SearchlightCommand {
    SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            forward: 1.0,
            ..moho_physics::CharacterCommand::default()
        },
        sprint: true,
        ..idle()
    }
}

pub(super) fn reload() -> SearchlightCommand {
    SearchlightCommand {
        reload: true,
        ..idle()
    }
}

/// A rifle holding `rounds` and `spares`, a lowering of two ticks and a raise of three.
fn config(rounds: u32, spares: Vec<Magazine>) -> SimConfig {
    let mut config = test_config(rifle_from(mag(30, rounds)), spares);
    config.rifle_carry = CarryTuning {
        lower_ticks: LOWER_TICKS,
        raise_ticks: RAISE_TICKS,
    };
    config
}

/// A sim over a long floor with the player holding the rifle, landed and at rest.
pub(super) fn settled(model: &Arc<Model>, config: SimConfig) -> SearchlightSim {
    let mut sim = SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config)
        .with_player_body(Arc::clone(model), measured_gaits(model));
    for _ in 0..SETTLE_TICKS {
        sim.tick(&idle(), DT);
    }
    sim.drain_feedback();
    sim
}

/// A sim lowered to low-ready and settled there, the rifle on the low-ready pose.
fn at_low_ready(model: &Arc<Model>, config: SimConfig) -> SearchlightSim {
    let mut sim = settled(model, config);
    for command in [requesting(CarryRequest::Lower), idle(), idle()] {
        sim.tick(&command, DT);
    }
    assert_eq!(sim.carry_pose(), CarryPose::LowReady);
    assert_eq!(
        sim.held_pose(),
        SHIPPED_LOW_READY,
        "the rifle is on the low-ready pose the tick the carry is down"
    );
    sim
}

/// What one tick showed.
struct Tick {
    pose: HeldPose,
    carry: CarryPose,
    feedback: Vec<Feedback>,
}

fn observe(sim: &mut SearchlightSim, script: &[SearchlightCommand]) -> Vec<Tick> {
    script
        .iter()
        .map(|command| {
            sim.tick(command, DT);
            Tick {
                pose: sim.held_pose(),
                carry: sim.carry_pose(),
                feedback: sim.drain_feedback(),
            }
        })
        .collect()
}

pub(super) fn player_body() -> Arc<Model> {
    Arc::new(load(PLAYER_BODY))
}

#[test]
fn the_rifle_is_shouldered_on_the_tick_the_first_round_leaves() {
    let model = player_body();
    let mut sim = at_low_ready(&model, config(30, vec![]));
    let mut script = vec![press()];
    script.extend([held(); 4]);

    let ticks = observe(&mut sim, &script);

    let fired: Vec<usize> = ticks
        .iter()
        .enumerate()
        .filter(|(_, tick)| tick.feedback.contains(&Feedback::Fired))
        .map(|(index, _)| index)
        .collect();
    assert_eq!(fired, [RAISE_TICKS as usize]);
    for (index, tick) in ticks.iter().enumerate() {
        let on_the_way = index < RAISE_TICKS as usize;
        assert_eq!(
            tick.pose == HeldPose::SHOULDERED,
            !on_the_way,
            "tick {index}: the rifle is at {:?}",
            tick.pose
        );
    }
    for (index, tick) in ticks.iter().enumerate().take(RAISE_TICKS as usize).skip(1) {
        let pose = tick.pose;
        assert!(
            pose != SHIPPED_LOW_READY && pose != HeldPose::SHOULDERED,
            "tick {index}: the rifle is at {pose:?}, not part of the way up"
        );
    }
}

#[test]
fn a_reload_at_low_ready_raises_the_rifle_and_lowers_it_after() {
    let model = player_body();
    let mut sim = at_low_ready(&model, config(5, vec![mag(30, 30)]));
    let mut script = vec![reload()];
    script.extend([idle(); 30]);

    let ticks = observe(&mut sim, &script);

    let done = ticks
        .iter()
        .position(|tick| tick.feedback.contains(&Feedback::ReloadDone))
        .expect("the reload finishes");
    assert!(
        done > RAISE_TICKS as usize,
        "the reload ends on tick {done}, before the rifle is up"
    );
    assert!(
        ticks.iter().all(|tick| tick.carry == CarryPose::LowReady),
        "the carry stays at low-ready: only the held pose moves"
    );
    for (index, tick) in ticks.iter().enumerate().take(RAISE_TICKS as usize).skip(1) {
        assert!(
            tick.pose != SHIPPED_LOW_READY && tick.pose != HeldPose::SHOULDERED,
            "tick {index}: the rifle is at {:?}, not coming up",
            tick.pose
        );
    }
    for (index, tick) in ticks
        .iter()
        .enumerate()
        .take(done)
        .skip(RAISE_TICKS as usize)
    {
        assert_eq!(
            tick.pose, SHIPPED_WORK_POSE,
            "tick {index}: the rifle is not on the work pose during the reload"
        );
    }
    let back_down = done + WORK_LOWER_TICKS as usize + 2;
    assert!(
        back_down < ticks.len(),
        "the script ends before the rifle is down"
    );
    for (index, tick) in ticks.iter().enumerate().skip(back_down) {
        assert_eq!(
            tick.pose, SHIPPED_LOW_READY,
            "tick {index}: the rifle is not back at low-ready after the reload"
        );
    }
    assert!(
        ticks[done + 1..back_down]
            .iter()
            .any(|tick| tick.pose != HeldPose::SHOULDERED && tick.pose != SHIPPED_LOW_READY),
        "the rifle goes down in a move, not a jump"
    );
}

#[test]
fn two_sims_with_the_same_inputs_hold_the_rifle_the_same_every_tick() {
    let model = player_body();
    let spares = || vec![mag(30, 30)];
    let mut first = settled(&model, config(5, spares()));
    let mut second = settled(&model, config(5, spares()));
    let mut script = vec![requesting(CarryRequest::Lower), idle(), idle(), press()];
    script.extend([held(); 5]);
    script.extend([sprint(); 4]);
    script.extend([idle(); 5]);
    script.push(requesting(CarryRequest::Lower));
    script.extend([idle(); 4]);
    script.push(reload());
    script.extend([idle(); 14]);
    script.push(requesting(CarryRequest::Raise));
    script.extend([idle(); 5]);
    let mut seen = Vec::new();

    for (index, command) in script.iter().enumerate() {
        first.tick(command, DT);
        second.tick(command, DT);

        assert_eq!(first.held_pose(), second.held_pose(), "tick {index}");
        seen.push(first.held_pose());
    }

    assert!(
        seen.contains(&SHIPPED_LOW_READY),
        "the run never reached low-ready"
    );
    assert!(
        seen.contains(&HeldPose::SHOULDERED),
        "the run never shouldered"
    );
    assert!(
        seen.iter()
            .any(|pose| *pose != SHIPPED_LOW_READY && *pose != HeldPose::SHOULDERED),
        "the run never eased between poses"
    );
}

/// How far apart two poses are, the sum of how far each of the six values is from the other's.
fn distance(a: &HeldPose, b: &HeldPose) -> f32 {
    (a.down - b.down).abs()
        + (a.back - b.back).abs()
        + (a.side - b.side).abs()
        + (a.pitch - b.pitch).abs()
        + (a.yaw - b.yaw).abs()
        + (a.roll - b.roll).abs()
}

/// The most any one tick moves the rifle in a whole ease of `ticks` ticks, either way between
/// shouldered and low-ready.
fn steepest_step(ticks: u32) -> f32 {
    let mut steepest = 0.0_f32;
    for (from, to) in [
        (HeldPose::SHOULDERED, SHIPPED_LOW_READY),
        (SHIPPED_LOW_READY, HeldPose::SHOULDERED),
    ] {
        let mut ease = HeldPoseEase::new(from);
        ease.aim(to, ticks);
        for _ in 0..ticks {
            let before = ease.pose();
            ease.step();
            steepest = steepest.max(distance(&before, &ease.pose()));
        }
    }
    steepest
}

proptest! {
    #[test]
    fn a_goal_changed_part_way_moves_on_from_where_the_rifle_is(
        lower_ticks in 1u32..20,
        raise_ticks in 1u32..20,
        script in proptest::collection::vec((any::<bool>(), 0u32..12), 1..12),
    ) {
        let bound = steepest_step(lower_ticks).max(steepest_step(raise_ticks));
        prop_assert!(bound > 0.0, "a full ease moves the rifle");
        let mut ease = HeldPoseEase::new(HeldPose::SHOULDERED);
        let mut goal = HeldPose::SHOULDERED;

        for (go_down, hold) in script {
            let (next, ticks) = if go_down {
                (SHIPPED_LOW_READY, lower_ticks)
            } else {
                (HeldPose::SHOULDERED, raise_ticks)
            };
            let before = ease.pose();

            ease.aim(next, ticks);

            prop_assert!(
                distance(&before, &ease.pose()) <= 1e-6,
                "a new goal moved the rifle from {before:?} to {:?}",
                ease.pose()
            );
            goal = next;
            for _ in 0..hold {
                let before = ease.pose();

                ease.step();

                let moved = distance(&before, &ease.pose());
                prop_assert!(
                    moved <= bound * 1.001 + 1e-6,
                    "a tick moved the rifle {moved}, a whole ease moves it {bound} at most"
                );
            }
        }

        for _ in 0..lower_ticks.max(raise_ticks) {
            ease.step();
        }
        prop_assert_eq!(ease.pose(), goal);
        prop_assert_eq!(ease.goal(), goal);
    }
}

#[test]
fn a_zero_tick_ease_is_on_its_goal_at_once() {
    let mut ease = HeldPoseEase::new(HeldPose::SHOULDERED);

    ease.aim(SHIPPED_LOW_READY, 0);

    assert_eq!(ease.pose(), SHIPPED_LOW_READY);
    ease.step();
    assert_eq!(
        ease.pose(),
        SHIPPED_LOW_READY,
        "a step moved it off its goal"
    );

    let mut part_way = HeldPoseEase::new(SHIPPED_LOW_READY);
    part_way.aim(HeldPose::SHOULDERED, 5);
    part_way.step();
    part_way.step();
    assert!(
        part_way.pose() != SHIPPED_LOW_READY && part_way.pose() != HeldPose::SHOULDERED,
        "two ticks into five the rifle is at {:?}",
        part_way.pose()
    );

    part_way.aim(SHIPPED_LOW_READY, 0);

    assert_eq!(part_way.pose(), SHIPPED_LOW_READY);
}

/// `config` with the carry tuned to `lower` and `raise` ticks.
fn tuned(lower: u32, raise: u32, rounds: u32, spares: Vec<Magazine>) -> SimConfig {
    let mut config = config(rounds, spares);
    config.rifle_carry = CarryTuning {
        lower_ticks: lower,
        raise_ticks: raise,
    };
    config
}

fn checking() -> SearchlightCommand {
    SearchlightCommand {
        check: true,
        ..idle()
    }
}

pub(super) fn fields(pose: &HeldPose) -> [f32; 6] {
    [
        pose.down, pose.back, pose.side, pose.pitch, pose.yaw, pose.roll,
    ]
}

/// The most each field moves in one tick of a whole ease of `ticks` ticks, either way between
/// shouldered and low-ready.
fn steepest_fields(ticks: u32) -> [f32; 6] {
    let mut steepest = [0.0_f32; 6];
    for (from, to) in [
        (HeldPose::SHOULDERED, SHIPPED_LOW_READY),
        (SHIPPED_LOW_READY, HeldPose::SHOULDERED),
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

/// The most each field moves in one tick of a whole ease of `ticks` ticks from `a` to `b`.
pub(super) fn steepest_fields_between(a: HeldPose, b: HeldPose, ticks: u32) -> [f32; 6] {
    let mut steepest = [0.0_f32; 6];
    let mut ease = HeldPoseEase::new(a);
    ease.aim(b, ticks);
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
    steepest
}

#[track_caller]
fn assert_no_field_jumps(before: &HeldPose, after: &HeldPose, bound: &[f32; 6], what: &str) {
    for (index, ((b, a), limit)) in fields(before)
        .iter()
        .zip(fields(after))
        .zip(bound)
        .enumerate()
    {
        assert!(
            (a - b).abs() <= limit * 1.001 + 1e-6,
            "{what}: field {index} moved {} in a tick, a whole ease moves it {limit} at most",
            (a - b).abs()
        );
    }
}

#[test]
fn a_carry_with_no_lower_or_raise_ticks_holds_each_pose_the_tick_the_carry_reaches_it() {
    let model = player_body();
    let mut sim = settled(&model, tuned(0, 0, 30, vec![]));

    sim.tick(&requesting(CarryRequest::Lower), DT);

    assert_eq!(sim.carry_pose(), CarryPose::LowReady);
    assert_eq!(sim.held_pose(), SHIPPED_LOW_READY);

    sim.tick(&idle(), DT);
    assert_eq!(sim.held_pose(), SHIPPED_LOW_READY);

    sim.tick(&requesting(CarryRequest::Raise), DT);

    assert_eq!(sim.carry_pose(), CarryPose::Shouldered);
    assert_eq!(sim.held_pose(), HeldPose::SHOULDERED);
}

#[test]
fn a_magazine_check_at_low_ready_raises_the_rifle_and_lowers_it_after() {
    let model = player_body();
    let mut sim = at_low_ready(&model, config(30, vec![]));
    let mut seen = Vec::new();

    for command in std::iter::once(checking()).chain([idle(); 30]) {
        sim.tick(&command, DT);
        seen.push((sim.held_pose(), sim.check_view().is_some()));
    }

    let ended = seen
        .iter()
        .position(|(_, checking)| !checking)
        .expect("the check ends");
    assert!(
        ended > RAISE_TICKS as usize,
        "the check ends on tick {ended}, before the rifle is up"
    );
    for (index, (pose, _)) in seen
        .iter()
        .enumerate()
        .take(ended)
        .skip(RAISE_TICKS as usize)
    {
        assert_eq!(
            *pose, SHIPPED_WORK_POSE,
            "tick {index}: the rifle is not on the work pose during the check"
        );
    }
    let back_down = ended + WORK_LOWER_TICKS as usize + 2;
    assert!(
        back_down < seen.len(),
        "the script ends before the rifle is down"
    );
    for (index, (pose, _)) in seen.iter().enumerate().skip(back_down) {
        assert_eq!(
            *pose, SHIPPED_LOW_READY,
            "tick {index}: the rifle is not back at low-ready after the check"
        );
    }
}

#[test]
fn quick_carry_taps_never_jump_the_rifle_and_it_is_shouldered_when_the_carry_is_up() {
    const LOWER: u32 = 4;
    const RAISE: u32 = 6;
    let model = player_body();
    let mut sim = settled(&model, tuned(LOWER, RAISE, 30, vec![]));
    let bound: [f32; 6] =
        std::array::from_fn(|i| steepest_fields(LOWER)[i].max(steepest_fields(RAISE)[i]));
    let mut script = Vec::new();
    for _ in 0..6 {
        script.extend([
            requesting(CarryRequest::Lower),
            requesting(CarryRequest::Raise),
        ]);
    }
    script.push(requesting(CarryRequest::Lower));
    script.push(requesting(CarryRequest::Raise));
    script.extend([idle(); 12]);
    let mut before = sim.held_pose();
    let mut moved = false;
    let mut shouldered_events = 0;

    for (index, command) in script.iter().enumerate() {
        let was_up = sim.carry_pose() == CarryPose::Shouldered;
        sim.tick(command, DT);

        let now = sim.held_pose();
        assert_no_field_jumps(&before, &now, &bound, &format!("tick {index}"));
        moved |= now != before;
        if !was_up && sim.carry_pose() == CarryPose::Shouldered {
            shouldered_events += 1;
            assert_eq!(
                now,
                HeldPose::SHOULDERED,
                "tick {index}: the carry is up but the rifle is at {now:?}"
            );
        }
        before = now;
    }

    assert!(moved, "the rifle never moved");
    assert!(
        shouldered_events >= 1,
        "the carry never came up after the taps"
    );
    assert_eq!(sim.held_pose(), HeldPose::SHOULDERED);
}

#[test]
fn a_reload_started_mid_lowering_raises_the_rifle_from_where_it_is_without_overshoot() {
    const LOWER: u32 = 4;
    const RAISE: u32 = 3;
    let model = player_body();
    let mut sim = settled(&model, tuned(LOWER, RAISE, 5, vec![mag(30, 30)]));
    let to_work = [HeldPose::SHOULDERED, SHIPPED_LOW_READY]
        .map(|from| steepest_fields_between(from, SHIPPED_WORK_POSE, RAISE));
    let bound: [f32; 6] = std::array::from_fn(|i| {
        steepest_fields(LOWER)[i]
            .max(steepest_fields(RAISE)[i])
            .max(to_work[0][i])
            .max(to_work[1][i])
    });
    let low = fields(&SHIPPED_LOW_READY);
    let work = fields(&SHIPPED_WORK_POSE);
    let mut script = vec![requesting(CarryRequest::Lower), reload()];
    script.extend([idle(); 6]);
    let mut before = sim.held_pose();
    let mut poses = Vec::new();

    for (index, command) in script.iter().enumerate() {
        sim.tick(command, DT);

        let now = sim.held_pose();
        assert_no_field_jumps(&before, &now, &bound, &format!("tick {index}"));
        for (field, (value, (low, work))) in fields(&now)
            .iter()
            .zip(low.into_iter().zip(work))
            .enumerate()
        {
            let (lo, hi) = (0.0_f32.min(low).min(work), 0.0_f32.max(low).max(work));
            assert!(
                (lo - 1e-6..=hi + 1e-6).contains(value),
                "tick {index}: field {field} is {value}, outside the span of shouldered, low-ready and the work pose ({lo} to {hi})"
            );
        }
        assert!(
            sim.is_reloading() || index == 0,
            "tick {index}: the reload ended early"
        );
        poses.push(now);
        before = now;
    }

    assert!(
        poses[1] != HeldPose::SHOULDERED && poses[1] != SHIPPED_LOW_READY,
        "the reload began mid-lowering, the rifle is at {:?}",
        poses[1]
    );
    assert_eq!(
        poses[1 + RAISE as usize],
        SHIPPED_WORK_POSE,
        "the rifle is not on the work pose over the raise ticks"
    );
    assert!(
        poses[1 + RAISE as usize - 1] != SHIPPED_WORK_POSE,
        "the rifle was on the work pose before the raise ticks"
    );
}

/// The ease's curve at `done` of `ticks` ticks.
fn smoothstep(done: u32, ticks: u32) -> f32 {
    let t = done as f32 / ticks as f32;
    t * t * (3.0 - 2.0 * t)
}

/// A lowered pose that is not the shipped low-ready: its own numbers, as a sprint pose would have.
fn other_low_pose() -> HeldPose {
    HeldPose {
        down: 0.1,
        back: 0.02,
        side: 0.03,
        pitch: 0.5,
        yaw: -0.2,
        roll: 0.1,
    }
}

#[test]
fn the_rifle_is_raised_only_in_the_shouldered_pose_whatever_a_lowered_poses_numbers() {
    for pose in [SHIPPED_LOW_READY, other_low_pose()] {
        let ease = HeldPoseEase::new(pose);

        assert_eq!(ease.raised(), 0.0, "{pose:?}");
    }
    assert_eq!(HeldPoseEase::new(HeldPose::SHOULDERED).raised(), 1.0);
}

#[test]
fn how_far_raised_eases_over_the_poses_ticks_on_the_poses_curve() {
    for (from, to, goal) in [
        (SHIPPED_LOW_READY, HeldPose::SHOULDERED, 1.0_f32),
        (HeldPose::SHOULDERED, SHIPPED_LOW_READY, 0.0),
        (HeldPose::SHOULDERED, other_low_pose(), 0.0),
    ] {
        let start = 1.0 - goal;
        let ticks = 9;
        let mut ease = HeldPoseEase::new(from);
        ease.aim(to, ticks);

        for done in 1..=ticks {
            ease.step();

            let expected = start + (goal - start) * smoothstep(done, ticks);
            assert!(
                (ease.raised() - expected).abs() < 1e-6,
                "{from:?} to {to:?}, tick {done}: raised {} expected {expected}",
                ease.raised()
            );
        }
        assert_eq!(ease.raised(), goal, "the last tick lands on the goal");
    }
}

#[test]
fn a_goal_turned_back_part_way_leaves_how_far_raised_where_it_was() {
    let mut ease = HeldPoseEase::new(HeldPose::SHOULDERED);
    ease.aim(SHIPPED_LOW_READY, 10);
    for _ in 0..4 {
        ease.step();
    }
    let before = ease.raised();
    assert!(before > 0.0 && before < 1.0, "part way: {before}");

    ease.aim(HeldPose::SHOULDERED, 10);

    assert_eq!(ease.raised(), before, "turning the goal back moves nothing");
    let mut last = before;
    for _ in 0..10 {
        ease.step();
        assert!(
            ease.raised() >= last && ease.raised() - last <= 0.2,
            "raised went {last} to {}",
            ease.raised()
        );
        last = ease.raised();
    }
    assert_eq!(last, 1.0);
}

#[test]
fn switching_between_two_lowered_poses_keeps_the_rifle_lowered() {
    let mut ease = HeldPoseEase::new(SHIPPED_LOW_READY);

    ease.aim(other_low_pose(), 6);

    for _ in 0..6 {
        assert_eq!(ease.raised(), 0.0);
        ease.step();
    }
    assert_eq!(ease.raised(), 0.0);
}

#[test]
fn an_ease_of_no_ticks_has_the_rifle_raised_or_lowered_at_once() {
    let mut ease = HeldPoseEase::new(HeldPose::SHOULDERED);

    ease.aim(SHIPPED_LOW_READY, 0);
    assert_eq!(ease.raised(), 0.0);
    ease.aim(HeldPose::SHOULDERED, 0);
    assert_eq!(ease.raised(), 1.0);
}

/// The ticks the charge stage and the magazine check take in the work tests: long enough for the
/// raise, the hold and the return to shouldered.
const WORK_TICKS: u32 = 40;

/// `config` with every reload stage and the check long enough to see the rifle settle in each.
fn working_config(rounds: u32, spares: Vec<Magazine>) -> SimConfig {
    let mut config = config(rounds, spares);
    config.remove_ticks = 12;
    config.seat_ticks = 12;
    config.charge_ticks = WORK_TICKS;
    config.check_ticks = WORK_TICKS;
    config
}

/// The left hand's work as a frame would draw it after the last tick.
fn work_running(sim: &SearchlightSim) -> Option<HandWork> {
    sim.reload_view()
        .map(HandWork::Reload)
        .or_else(|| sim.check_view().map(HandWork::Check))
}

/// The work's name, the ticks it has run and the ticks it takes.
fn named(work: HandWork) -> (&'static str, u32, u32) {
    match work {
        HandWork::Reload(view) => (
            match view.stage {
                Stage::Remove => "remove",
                Stage::Seat => "seat",
                Stage::Charge => "charge",
            },
            view.elapsed,
            view.ticks,
        ),
        HandWork::Check(view) => ("check", view.elapsed, view.ticks),
    }
}

/// What one tick showed of the rifle and the work.
struct Worked {
    work: Option<HandWork>,
    pose: HeldPose,
    raised: f32,
}

fn run_work(sim: &mut SearchlightSim, script: &[SearchlightCommand]) -> Vec<Worked> {
    script
        .iter()
        .map(|command| {
            sim.tick(command, DT);
            Worked {
                work: work_running(sim),
                pose: sim.held_pose(),
                raised: sim.held_raised(),
            }
        })
        .collect()
}

#[test]
fn each_stage_and_the_check_raise_the_rifle_to_their_own_pose() {
    let model = player_body();
    let mut reloading = settled(&model, working_config(0, vec![mag(30, 30)]));
    let mut checking_sim = settled(&model, working_config(30, vec![]));
    let mut reload_script = vec![reload()];
    reload_script.extend([idle(); 80]);
    let mut check_script = vec![checking()];
    check_script.extend([idle(); 50]);
    let reload_run = run_work(&mut reloading, &reload_script);
    let check_run = run_work(&mut checking_sim, &check_script);

    for (name, expected, run, returns) in [
        ("remove", SHIPPED_WORK_POSE, &reload_run, false),
        ("seat", SHIPPED_WORK_POSE, &reload_run, false),
        ("charge", SHIPPED_CHARGE_POSE, &reload_run, true),
        ("check", SHIPPED_WORK_POSE, &check_run, true),
    ] {
        let of_it: Vec<(u32, u32, &Worked)> = run
            .iter()
            .filter_map(|tick| {
                let (which, elapsed, ticks) = named(tick.work?);
                (which == name).then_some((elapsed, ticks, tick))
            })
            .collect();
        assert!(!of_it.is_empty(), "the {name} never ran");
        let return_from = of_it[0].1 * 3 / 4;
        for (elapsed, _, tick) in of_it {
            let what = format!("{name}, tick {elapsed}");
            if elapsed >= RAISE_TICKS && (!returns || elapsed <= return_from) {
                assert_eq!(tick.pose, expected, "{what}: not on its pose");
            }
            if elapsed >= RAISE_TICKS {
                assert_eq!(
                    tick.raised, 1.0,
                    "{what}: the rifle does not count as raised"
                );
            }
            if returns && elapsed == return_from + WORK_RETURN_TICKS / 2 {
                assert!(
                    tick.pose != expected && tick.pose != HeldPose::SHOULDERED,
                    "{what}: half way back the rifle is at {:?}",
                    tick.pose
                );
            }
            if returns && elapsed >= return_from + WORK_RETURN_TICKS {
                assert_eq!(
                    tick.pose,
                    HeldPose::SHOULDERED,
                    "{what}: not shouldered {WORK_RETURN_TICKS} ticks after 0.75 of the stage"
                );
            }
        }
    }
}

#[test]
fn the_charge_pose_is_the_prone_one_only_lying_down() {
    assert_eq!(charge_pose_for(Posture::Standing), SHIPPED_CHARGE_POSE);
    assert_eq!(charge_pose_for(Posture::Crouched), SHIPPED_CHARGE_POSE);
    assert_eq!(
        charge_pose_for(Posture::Prone),
        crate::tuning::SHIPPED_PRONE_CHARGE_POSE
    );
    assert_ne!(
        SHIPPED_CHARGE_POSE,
        crate::tuning::SHIPPED_PRONE_CHARGE_POSE
    );
}

/// The most each field moves in one tick of a whole ease of `ticks` ticks from any of `from` to
/// any of `goals`.
fn widest_fields(from: &[HeldPose], goals: &[HeldPose], ticks: u32) -> [f32; 6] {
    let mut widest = [0.0_f32; 6];
    for &start in from {
        for &goal in goals {
            for (most, step) in widest
                .iter_mut()
                .zip(steepest_fields_between(start, goal, ticks))
            {
                *most = most.max(step);
            }
        }
    }
    widest
}

#[test]
fn a_sprint_mid_stage_moves_the_rifle_without_a_jump() {
    let model = player_body();
    let waypoints = [HeldPose::SHOULDERED, SHIPPED_WORK_POSE, SHIPPED_CHARGE_POSE];
    let after_the_cut = widest_fields(&waypoints, &[SHIPPED_SPRINT_POSE], WORK_LOWER_TICKS);
    let raising = widest_fields(&waypoints, &waypoints, RAISE_TICKS);
    let returning = widest_fields(&waypoints, &waypoints, WORK_RETURN_TICKS);
    let on_the_cut: [f32; 6] = std::array::from_fn(|i| raising[i].max(returning[i]));

    for (name, reloading, total) in [("reload", true, 64_u32), ("check", false, WORK_TICKS)] {
        for idle_ticks in 0..total - 1 {
            let mut sim = if reloading {
                settled(&model, working_config(0, vec![mag(30, 30)]))
            } else {
                settled(&model, working_config(30, vec![]))
            };
            let mut script = vec![if reloading { reload() } else { checking() }];
            script.extend(vec![idle(); idle_ticks as usize]);
            let cut = script.len();
            script.extend(vec![sprint(); WORK_LOWER_TICKS as usize + 3]);
            let mut before = sim.held_pose();
            let mut poses = Vec::new();

            for (index, command) in script.iter().enumerate() {
                sim.tick(command, DT);

                let now = sim.held_pose();
                let what = format!("{name} cut after {idle_ticks} ticks, tick {index}");
                if index == cut {
                    assert_no_field_jumps(&before, &now, &on_the_cut, &what);
                    assert!(
                        !sim.is_reloading() && sim.check_view().is_none(),
                        "{what}: the sprint did not cut the work"
                    );
                } else if index > cut {
                    assert_no_field_jumps(&before, &now, &after_the_cut, &what);
                }
                poses.push(now);
                before = now;
            }

            let reached = poses
                .iter()
                .position(|pose| *pose == SHIPPED_SPRINT_POSE)
                .unwrap_or_else(|| panic!("{name} cut after {idle_ticks} ticks: never sprinting"));
            assert!(
                reached <= cut + WORK_LOWER_TICKS as usize,
                "{name} cut after {idle_ticks} ticks: the sprint pose came on tick {reached}, \
                 not within {WORK_LOWER_TICKS} ticks of the cut on tick {cut}"
            );
        }
    }
}

#[test]
fn a_reload_cut_in_the_charge_keeps_the_stages_before_it() {
    let model = player_body();
    let mut sim = settled(&model, working_config(0, vec![mag(30, 30)]));
    sim.tick(&reload(), DT);
    while sim
        .reload_view()
        .is_none_or(|view| view.stage != Stage::Charge || view.elapsed < 5)
    {
        sim.tick(&idle(), DT);
    }

    sim.tick(&sprint(), DT);

    assert!(!sim.is_reloading(), "the sprint did not cut the reload");
    for _ in 0..40 {
        sim.tick(&idle(), DT);
    }
    sim.tick(&reload(), DT);
    assert_eq!(
        sim.reload_view().map(|view| (view.stage, view.elapsed)),
        Some((Stage::Charge, 0)),
        "the seated magazine is not kept: the reload starts over"
    );
}

#[test]
fn a_reload_at_low_ready_goes_straight_to_the_work_pose_and_back() {
    let model = player_body();
    let mut sim = at_low_ready(&model, config(5, vec![mag(30, 30)]));
    let mut script = vec![reload()];
    script.extend([idle(); 40]);

    let ticks = observe(&mut sim, &script);

    let done = ticks
        .iter()
        .position(|tick| tick.feedback.contains(&Feedback::ReloadDone))
        .expect("the reload finishes");
    for (index, tick) in ticks.iter().enumerate().take(RAISE_TICKS as usize + 1) {
        let straight =
            SHIPPED_LOW_READY.toward(SHIPPED_WORK_POSE, smoothstep(index as u32, RAISE_TICKS));
        assert!(
            distance(&tick.pose, &straight) < 1e-5,
            "tick {index}: the rifle is at {:?}, not straight up from low-ready at {straight:?}",
            tick.pose
        );
    }
    for (step, tick) in ticks[done..=done + WORK_LOWER_TICKS as usize]
        .iter()
        .enumerate()
    {
        let straight =
            SHIPPED_WORK_POSE.toward(SHIPPED_LOW_READY, smoothstep(step as u32, WORK_LOWER_TICKS));
        assert!(
            distance(&tick.pose, &straight) < 1e-5,
            "{step} ticks after the reload: the rifle is at {:?}, not straight back to \
             low-ready at {straight:?}",
            tick.pose
        );
    }
    assert!(
        ticks.iter().all(|tick| tick.carry == CarryPose::LowReady),
        "the carry stays at low-ready: only the held pose moves"
    );
}

#[test]
fn a_work_pose_counts_as_raised() {
    for goal in [SHIPPED_WORK_POSE, SHIPPED_CHARGE_POSE] {
        let mut ease = HeldPoseEase::new(SHIPPED_LOW_READY);
        ease.aim_raised(goal, 5);
        for done in 1..=5 {
            ease.step();

            let expected = smoothstep(done, 5);
            assert!(
                (ease.raised() - expected).abs() < 1e-6,
                "{goal:?}, tick {done}: raised {} expected {expected}",
                ease.raised()
            );
        }
        assert_eq!(ease.raised(), 1.0, "{goal:?}: not raised on arrival");

        ease.aim(HeldPose::SHOULDERED, 4);
        for _ in 0..4 {
            ease.step();
            assert_eq!(
                ease.raised(),
                1.0,
                "{goal:?}: dipped on the way to the shoulder"
            );
        }
        ease.aim(SHIPPED_LOW_READY, 4);
        for _ in 0..4 {
            ease.step();
        }
        assert_eq!(ease.raised(), 0.0, "{goal:?}: still raised at low-ready");
    }

    let mut plain = HeldPoseEase::new(HeldPose::SHOULDERED);
    plain.aim(SHIPPED_WORK_POSE, 5);
    for _ in 0..5 {
        plain.step();
    }
    assert_eq!(
        plain.raised(),
        0.0,
        "a plain aim keeps its meaning: only shouldered is raised"
    );
}

#[test]
fn a_work_pose_counts_as_raised_in_the_sim_from_low_ready() {
    let model = player_body();
    let mut sim = at_low_ready(&model, config(5, vec![mag(30, 30)]));
    assert_eq!(sim.held_raised(), 0.0);
    let mut script = vec![reload()];
    script.extend([idle(); 6]);
    let mut raised = Vec::new();

    for command in &script {
        sim.tick(command, DT);
        raised.push(sim.held_raised());
    }

    assert_eq!(
        sim.held_pose(),
        SHIPPED_WORK_POSE,
        "the rifle is not on the work pose"
    );
    for (index, done) in raised.iter().enumerate().take(RAISE_TICKS as usize + 1) {
        let expected = smoothstep(index as u32, RAISE_TICKS);
        assert!(
            (done - expected).abs() < 1e-6,
            "tick {index}: raised {done}, the rise over {RAISE_TICKS} ticks has {expected}"
        );
    }
    assert!(
        raised[RAISE_TICKS as usize..].iter().all(|r| *r == 1.0),
        "{raised:?}"
    );
}

/// The work as the sim reports it after each tick of `script`, with the work that was running
/// after the tick before.
fn work_after_each_tick(
    sim: &mut SearchlightSim,
    script: &[SearchlightCommand],
) -> Vec<(Option<HandWork>, Option<HandWork>, LeftHandWork)> {
    let mut before = None;
    script
        .iter()
        .map(|command| {
            sim.tick(command, DT);
            let now = work_running(sim);
            let seen = (before, now, sim.hand_work());
            before = now;
            seen
        })
        .collect()
}

#[test]
fn the_sim_keeps_the_work_it_let_go_of_and_the_ticks_since() {
    let model = player_body();
    let mut reloading = settled(&model, working_config(0, vec![mag(30, 30)]));
    let mut cut = settled(&model, working_config(0, vec![mag(30, 30)]));
    let mut script = vec![reload()];
    script.extend([idle(); 80]);
    let mut cut_script = vec![reload()];
    cut_script.extend([idle(); 20]);
    cut_script.extend([sprint(); 6]);

    let through = work_after_each_tick(&mut reloading, &script);
    let sprinted = work_after_each_tick(&mut cut, &cut_script);

    let let_go_after = |run: &[(Option<HandWork>, Option<HandWork>, LeftHandWork)], name: &str| {
        let mut ticks_since = Vec::new();
        for (index, (before, now, kept)) in run.iter().enumerate() {
            assert_eq!(kept.now, *now, "{name}, tick {index}: the work running now");
            let changed = match (before, now) {
                (Some(HandWork::Reload(a)), Some(HandWork::Reload(b))) => a.stage != b.stage,
                (Some(_), Some(_)) => false,
                (Some(_), None) => true,
                _ => false,
            };
            if changed {
                let (work, since) = kept.let_go.expect("a finished work is let go of");
                assert_eq!(
                    Some(work),
                    *before,
                    "{name}, tick {index}: what was let go of"
                );
                assert!(
                    since <= 1,
                    "{name}, tick {index}: {since} ticks since the same tick"
                );
                ticks_since.push(since);
            } else if let Some((_, since)) = kept.let_go {
                let last = *ticks_since.last().expect("let go of before it is kept");
                assert_eq!(
                    since,
                    last + 1,
                    "{name}, tick {index}: the ticks since go up by one"
                );
                ticks_since.push(since);
            }
        }
        ticks_since
    };
    let through_ticks = let_go_after(&through, "a whole reload");
    let cut_ticks = let_go_after(&sprinted, "a reload cut by a sprint");
    assert!(
        through_ticks.len() >= 12,
        "the work let go of is kept for the 12 ticks the hand eases over: {through_ticks:?}"
    );
    assert!(cut_ticks.len() >= 4, "{cut_ticks:?}");
}

/// Where a point 60 cm down the bore from the grip is, in the view's frame, with the rifle held at
/// `pose`: the rifle turns about the grip, then moves by the pose's offsets.
fn bore_point(pose: &HeldPose) -> Vec3 {
    let turn = Quat::from_rotation_y(pose.yaw)
        * Quat::from_rotation_x(pose.pitch)
        * Quat::from_rotation_z(-pose.roll);
    Vec3::new(pose.side, -pose.down, -pose.back) + turn * (Vec3::Z * 0.6)
}

/// The most a point 60 cm from the grip may move in one tick, in metres.
const BORE_STEP: f32 = 0.075;

/// A settled sim of the shipped carry, its stages and check long enough to see, with `rounds` in
/// the rifle.
fn shipped_carry_sim(rounds: u32, spares: Vec<Magazine>) -> SearchlightSim {
    let mut config = working_config(rounds, spares);
    config.rifle_carry = crate::tuning::SHIPPED_CARRY;
    settled(&player_body(), config)
}

/// Runs `script` on `sim`, asserting that no tick moves a point 60 cm from the grip by more than
/// [`BORE_STEP`], and returns the left hand's work after each tick.
fn run_without_a_bore_jump(
    sim: &mut SearchlightSim,
    script: &[SearchlightCommand],
    what: &str,
) -> Vec<LeftHandWork> {
    let mut before = bore_point(&sim.held_pose());
    let mut works = Vec::new();
    for (index, command) in script.iter().enumerate() {
        sim.tick(command, DT);

        let now = bore_point(&sim.held_pose());
        assert!(
            now.distance(before) <= BORE_STEP,
            "{what}, tick {index}: the rifle's bore moved {} m in a tick, over {BORE_STEP} m",
            now.distance(before)
        );
        works.push(sim.hand_work());
        before = now;
    }
    works
}

#[test]
fn a_reload_cut_on_the_first_tick_of_the_remove_stage_does_not_jump_the_rifle() {
    let mut sim = shipped_carry_sim(0, vec![mag(30, 30)]);
    let mut script = vec![reload()];
    script.extend([sprint(); 41]);

    let works = run_without_a_bore_jump(&mut sim, &script, "a reload cut at once");

    assert!(!sim.is_reloading(), "the sprint did not cut the reload");
    let cut = works
        .iter()
        .position(|work| work.now.is_none() && work.let_go.is_some())
        .expect("the cut reload is let go of");
    assert_eq!(works[cut].let_go.map(|(_, since)| since), Some(0));
    assert!(
        works[cut + 14..]
            .iter()
            .all(|work| *work == LeftHandWork::default()),
        "the hand still holds a work it let go of more than 12 ticks ago: {:?}",
        works.last()
    );
    assert_eq!(sim.held_pose(), SHIPPED_SPRINT_POSE);
}

#[test]
fn a_magazine_check_cut_on_its_last_tick_does_not_jump_the_rifle() {
    let mut twin = shipped_carry_sim(30, vec![]);
    let mut script = vec![checking()];
    twin.tick(&checking(), DT);
    while twin
        .check_view()
        .is_some_and(|view| view.elapsed + 1 < view.ticks)
    {
        twin.tick(&idle(), DT);
        script.push(idle());
    }
    assert!(script.len() > 10, "the check ran {} ticks", script.len());
    let cut = script.len();
    script.extend([sprint(); 41]);
    let mut sim = shipped_carry_sim(30, vec![]);

    let works = run_without_a_bore_jump(&mut sim, &script, "a check cut on its last tick");

    assert!(sim.check_view().is_none(), "the check ran on");
    assert!(
        works[cut - 1].now.is_some(),
        "the check was over before the cut"
    );
    assert!(
        works[cut + 14..]
            .iter()
            .all(|work| *work == LeftHandWork::default()),
        "the hand still holds a work it let go of more than 12 ticks ago: {:?}",
        works.last()
    );
}

#[test]
fn a_charge_at_low_ready_starts_back_to_low_ready_at_three_quarters_and_remove_and_seat_stay_up() {
    let model = player_body();
    let mut sim = at_low_ready(&model, working_config(0, vec![mag(30, 30)]));
    let mut seen = Vec::new();

    for command in std::iter::once(reload()).chain([idle(); 100]) {
        sim.tick(&command, DT);
        seen.push((sim.held_pose(), sim.reload_view(), sim.carry_pose()));
    }

    let start = seen
        .iter()
        .position(|(_, view, _)| {
            view.is_some_and(|view| {
                view.stage == Stage::Charge && view.elapsed * 4 >= view.ticks * 3
            })
        })
        .expect("the charge passes three quarters");
    assert!(
        seen.iter()
            .all(|(_, _, carry)| *carry == CarryPose::LowReady),
        "the carry stays at low-ready: only the held pose moves"
    );
    for (index, (pose, view, _)) in seen.iter().enumerate().skip(RAISE_TICKS as usize) {
        if view.is_some_and(|view| matches!(view.stage, Stage::Remove | Stage::Seat)) {
            assert_eq!(
                *pose, SHIPPED_WORK_POSE,
                "tick {index}: the rifle left the work pose during remove or seat"
            );
        }
    }
    assert_eq!(
        seen[start - 1].0,
        SHIPPED_CHARGE_POSE,
        "the charge pose is held until three quarters"
    );
    for step in 0..=WORK_LOWER_TICKS {
        let straight =
            SHIPPED_CHARGE_POSE.toward(SHIPPED_LOW_READY, smoothstep(step, WORK_LOWER_TICKS));
        let pose = seen[start + step as usize].0;
        assert!(
            distance(&pose, &straight) < 1e-5,
            "{step} ticks after three quarters of the charge: the rifle is at {pose:?}, not on the \
             way to low-ready at {straight:?}"
        );
    }
}

#[test]
fn a_magazine_check_at_low_ready_starts_back_to_low_ready_at_three_quarters() {
    let model = player_body();
    let mut sim = at_low_ready(&model, working_config(30, vec![]));
    let mut seen = Vec::new();

    for command in std::iter::once(checking()).chain([idle(); 70]) {
        sim.tick(&command, DT);
        seen.push((sim.held_pose(), sim.check_view(), sim.carry_pose()));
    }

    let start = seen
        .iter()
        .position(|(_, view, _)| view.is_some_and(|view| view.elapsed * 4 >= view.ticks * 3))
        .expect("the check passes three quarters");
    assert!(
        seen.iter()
            .all(|(_, _, carry)| *carry == CarryPose::LowReady),
        "the carry stays at low-ready: only the held pose moves"
    );
    assert_eq!(
        seen[start - 1].0,
        SHIPPED_WORK_POSE,
        "the work pose is held until three quarters"
    );
    for step in 0..=WORK_LOWER_TICKS {
        let straight =
            SHIPPED_WORK_POSE.toward(SHIPPED_LOW_READY, smoothstep(step, WORK_LOWER_TICKS));
        let pose = seen[start + step as usize].0;
        assert!(
            distance(&pose, &straight) < 1e-5,
            "{step} ticks after three quarters of the check: the rifle is at {pose:?}, not on \
             the way to low-ready at {straight:?}"
        );
    }
}
