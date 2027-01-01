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
use searchlight_rules::prelude::*;

use crate::body::{PLAYER_BODY, RIFLE};
use crate::fp_body::{Drawn, aim_chain, frame_pose_held, rifle_transform, view_forward};
use crate::held_pose::{HeldPose, HeldPoseEase};
use crate::input::SearchlightCommand;
use crate::sim::{Feedback, SearchlightSim, SimConfig};
use crate::test_support::{DT, long_floor, mag, measured_gaits, rifle_from, test_config};
use crate::tuning::{SHIPPED_BODY, SHIPPED_HELD_BODY, SHIPPED_LEAN, SHIPPED_LOW_READY};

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
            tick.pose,
            HeldPose::SHOULDERED,
            "tick {index}: the rifle is down during the reload"
        );
    }
    let back_down = done + LOWER_TICKS as usize + 2;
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

    for command in std::iter::once(checking()).chain([idle(); 20]) {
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
            *pose,
            HeldPose::SHOULDERED,
            "tick {index}: the rifle is down during the check"
        );
    }
    let back_down = ended + LOWER_TICKS as usize + 2;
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
    let bound: [f32; 6] =
        std::array::from_fn(|i| steepest_fields(LOWER)[i].max(steepest_fields(RAISE)[i]));
    let low = fields(&SHIPPED_LOW_READY);
    let mut script = vec![requesting(CarryRequest::Lower), reload()];
    script.extend([idle(); 6]);
    let mut before = sim.held_pose();
    let mut poses = Vec::new();

    for (index, command) in script.iter().enumerate() {
        sim.tick(command, DT);

        let now = sim.held_pose();
        assert_no_field_jumps(&before, &now, &bound, &format!("tick {index}"));
        for (field, (value, low)) in fields(&now).iter().zip(low).enumerate() {
            let (lo, hi) = (0.0_f32.min(low), 0.0_f32.max(low));
            assert!(
                (lo - 1e-6..=hi + 1e-6).contains(value),
                "tick {index}: field {field} is {value}, outside shouldered ({lo}) to low-ready ({hi})"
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
        HeldPose::SHOULDERED,
        "the rifle is not up over the raise ticks"
    );
    assert!(
        poses[1 + RAISE as usize - 1] != HeldPose::SHOULDERED,
        "the rifle was up before the raise ticks"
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
