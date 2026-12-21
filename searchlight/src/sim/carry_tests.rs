//! The rifle's carry in the simulation: when a pull may fire after a lowering or a sprint.
//!
//! Ticks count from the first tick after the settle, as index 0. The rule (see
//! `searchlight_rules::RifleCarry`) counts a phase that starts on tick `t` from `t + 1`, so a
//! raise started on tick `t` is up on tick `t + raise_ticks`.

use super::test_fixtures::*;
use super::*;
use crate::test_support::{DT, long_floor, mag, test_config};

const LOWER_TICKS: u32 = 2;
const RAISE_TICKS: u32 = 3;

/// `config` with a lowering of `lower` ticks and a raise of `raise` ticks.
fn with_carry(mut config: SimConfig, lower: u32, raise: u32) -> SimConfig {
    config.rifle_carry = CarryTuning {
        lower_ticks: lower,
        raise_ticks: raise,
    };
    config
}

fn config() -> SimConfig {
    with_carry(
        test_config(rifle_with(30), vec![]),
        LOWER_TICKS,
        RAISE_TICKS,
    )
}

/// A semi-auto sim on a long floor with the player landed and at rest.
fn settled(config: SimConfig) -> SearchlightSim {
    let mut sim = SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config);
    hold(&mut sim, &idle(), SETTLE_TICKS);
    sim.drain_feedback();
    sim
}

fn full_auto_config() -> SimConfig {
    let rifle = ItemId::new("test_rifle");
    let mut config = with_carry(
        test_config(rifle_with(30).with_item(rifle.clone()), vec![]),
        LOWER_TICKS,
        RAISE_TICKS,
    );
    config.weapons.insert(
        rifle,
        FirearmDef {
            slot: WeaponSlotKind::LongGun,
            draw_ticks: 0,
            one_handed: false,
            well: MagazineWell::new("test"),
            fire: FireBehaviour::FullAuto,
            cooldown_ticks: 2,
            remove_ticks: 4,
            seat_ticks: 6,
            charge_ticks: 0,
            muzzle_velocity_factor: VelocityFactor::default(),
            muzzle: MuzzleOffset::new(0.0, 0.0, 0.87).expect("a muzzle in range"),
        },
    );
    config
}

fn lowering() -> SearchlightCommand {
    SearchlightCommand {
        low_ready: Some(CarryRequest::Lower),
        ..idle()
    }
}

/// The trigger going down this tick.
fn press() -> SearchlightCommand {
    SearchlightCommand {
        fire: true,
        fire_held: true,
        ..idle()
    }
}

/// The trigger still down, pressed on an earlier tick.
fn held() -> SearchlightCommand {
    SearchlightCommand {
        fire_held: true,
        ..idle()
    }
}

fn sprint() -> SearchlightCommand {
    moving(1.0, 0.0, None, true)
}

fn sprint_press() -> SearchlightCommand {
    SearchlightCommand {
        fire: true,
        fire_held: true,
        ..sprint()
    }
}

fn sprint_held() -> SearchlightCommand {
    SearchlightCommand {
        fire_held: true,
        ..sprint()
    }
}

/// Moving forward at a jog, the trigger going down.
fn jog_press() -> SearchlightCommand {
    SearchlightCommand {
        fire: true,
        fire_held: true,
        ..moving(1.0, 0.0, None, false)
    }
}

fn jog_held() -> SearchlightCommand {
    SearchlightCommand {
        fire_held: true,
        ..moving(1.0, 0.0, None, false)
    }
}

/// `first` followed by `count` copies of `after`.
fn then(
    first: SearchlightCommand,
    after: SearchlightCommand,
    count: usize,
) -> Vec<SearchlightCommand> {
    let mut script = vec![first];
    script.extend(std::iter::repeat_n(after, count));
    script
}

/// What a script showed, tick by tick.
struct Observed {
    poses: Vec<CarryPose>,
    feedback: Vec<Vec<Feedback>>,
    sprinting: Vec<bool>,
}

fn observe(sim: &mut SearchlightSim, script: &[SearchlightCommand]) -> Observed {
    let mut observed = Observed {
        poses: Vec::new(),
        feedback: Vec::new(),
        sprinting: Vec::new(),
    };
    for command in script {
        sim.tick(command, DT);
        observed.poses.push(sim.carry_pose());
        observed.feedback.push(sim.drain_feedback());
        observed.sprinting.push(sim.sprinting);
    }
    observed
}

fn dry_ticks(ticks: &[Vec<Feedback>]) -> Vec<usize> {
    ticks
        .iter()
        .enumerate()
        .filter(|(_, feedback)| feedback.contains(&Feedback::Dry))
        .map(|(tick, _)| tick)
        .collect()
}

fn rounds_left(sim: &SearchlightSim) -> u32 {
    sim.rifle()
        .magazine()
        .expect("a magazine is seated")
        .rounds()
}

/// A sim lowered to low-ready and settled there.
fn at_low_ready(config: SimConfig) -> SearchlightSim {
    let mut sim = settled(config);
    let lowered = observe(&mut sim, &[lowering(), idle(), idle()]);
    assert_eq!(
        lowered.poses,
        [
            CarryPose::Lowering,
            CarryPose::Lowering,
            CarryPose::LowReady
        ]
    );
    sim
}

#[test]
fn a_held_pull_at_low_ready_sends_the_first_round_raise_ticks_later() {
    let mut sim = at_low_ready(config());

    let shown = observe(&mut sim, &then(press(), held(), 9));

    assert_eq!(fired_on(&shown.feedback), [3]);
    assert_eq!(dry_ticks(&shown.feedback), Vec::<usize>::new());
    assert_eq!(
        shown.poses[..5],
        [
            CarryPose::Raising,
            CarryPose::Raising,
            CarryPose::Raising,
            CarryPose::Shouldered,
            CarryPose::Shouldered
        ]
    );
    assert_eq!(
        rounds_left(&sim),
        28,
        "loading chambers one of 30 and the shot chambers another"
    );
    let later = observe(&mut sim, &then(idle(), idle(), 4));
    assert_eq!(
        later.poses,
        [CarryPose::Shouldered; 5],
        "the pull chose shouldered"
    );
    let next = observe(&mut sim, &[press()]);
    assert_eq!(fired_on(&next.feedback), [0]);
}

#[test]
fn a_tap_at_low_ready_raises_and_releases_no_round() {
    let mut sim = at_low_ready(config());
    let before = rounds_left(&sim);

    let shown = observe(&mut sim, &then(press(), idle(), 6));

    assert_eq!(fired_on(&shown.feedback), Vec::<usize>::new());
    assert_eq!(dry_ticks(&shown.feedback), Vec::<usize>::new());
    assert_eq!(
        shown.poses,
        [
            CarryPose::Raising,
            CarryPose::Raising,
            CarryPose::Raising,
            CarryPose::Shouldered,
            CarryPose::Shouldered,
            CarryPose::Shouldered,
            CarryPose::Shouldered
        ]
    );
    assert_eq!(rounds_left(&sim), before);
}

#[test]
fn a_pull_while_sprinting_fires_nothing_and_gives_no_dry_click() {
    let script = [
        sprint(),
        sprint(),
        sprint_press(),
        sprint_held(),
        sprint_held(),
        sprint_held(),
        sprint_held(),
        sprint_held(),
    ];
    let mut loaded = settled(config());
    let mut empty = settled(with_carry(
        test_config(rifle_with(0), vec![]),
        LOWER_TICKS,
        RAISE_TICKS,
    ));
    let before = rounds_left(&loaded);

    let with_rounds = observe(&mut loaded, &script);
    let without = observe(&mut empty, &script);

    assert_eq!(with_rounds.sprinting, [true; 8], "the player sprinted");
    assert_eq!(without.sprinting, [true; 8], "the player sprinted");
    assert_eq!(fired_on(&with_rounds.feedback), Vec::<usize>::new());
    assert_eq!(dry_ticks(&with_rounds.feedback), Vec::<usize>::new());
    assert_eq!(rounds_left(&loaded), before);
    assert_eq!(fired_on(&without.feedback), Vec::<usize>::new());
    assert_eq!(dry_ticks(&without.feedback), Vec::<usize>::new());
}

#[test]
fn after_a_sprint_fire_waits_raise_ticks() {
    let mut sim = settled(config());
    let mut script = vec![sprint(); 6];
    script.push(jog_press());
    script.extend([jog_held(); 6]);

    let shown = observe(&mut sim, &script);

    assert_eq!(
        shown.sprinting,
        [
            true, true, true, true, true, true, false, false, false, false, false, false, false
        ],
        "tick 6 is the first tick the sprint is over"
    );
    assert_eq!(
        fired_on(&shown.feedback),
        [9],
        "raise_ticks after tick 6, where the trigger went down"
    );
    assert_eq!(
        shown.poses[6..10],
        [
            CarryPose::Raising,
            CarryPose::Raising,
            CarryPose::Raising,
            CarryPose::Shouldered
        ]
    );
}

#[test]
fn a_reload_at_low_ready_ends_at_low_ready_and_the_next_shot_pays_the_raise() {
    let config = with_carry(
        test_config(rifle_with(10), vec![mag(30, 30)]),
        LOWER_TICKS,
        RAISE_TICKS,
    );
    let mut sim = at_low_ready(config);

    let reloaded = observe(&mut sim, &then(reload(), idle(), 10));

    assert_eq!(
        reloaded
            .feedback
            .iter()
            .position(|tick| tick.contains(&Feedback::ReloadDone)),
        Some(10),
        "ten ticks of reload, the first on the key's tick"
    );
    assert_eq!(reloaded.poses, [CarryPose::LowReady; 11]);
    let shot = observe(&mut sim, &then(press(), held(), 6));
    assert_eq!(fired_on(&shot.feedback), [3]);
}

#[test]
fn restart_after_lowering_starts_shouldered() {
    let mut sim = at_low_ready(config());
    assert_eq!(sim.carry_pose(), CarryPose::LowReady);
    sim.kill_player();

    sim.tick(&restart_now(), DT);
    sim.drain_feedback();

    assert_eq!(sim.carry_pose(), CarryPose::Shouldered);
    let shot = observe(&mut sim, &[press()]);
    assert_eq!(fired_on(&shot.feedback), [0]);
}

#[test]
fn two_sims_with_the_same_inputs_hold_the_same_carry_every_tick() {
    let script = [
        lowering(),
        idle(),
        idle(),
        press(),
        held(),
        held(),
        held(),
        held(),
        sprint(),
        sprint_press(),
        sprint_held(),
        jog_press(),
        jog_held(),
        jog_held(),
        jog_held(),
        jog_held(),
        lowering(),
        press(),
        idle(),
    ];
    let mut first = settled(config());
    let mut second = settled(config());

    let one = observe(&mut first, &script);
    let two = observe(&mut second, &script);

    assert_eq!(
        one.poses[..8],
        [
            CarryPose::Lowering,
            CarryPose::Lowering,
            CarryPose::LowReady,
            CarryPose::Raising,
            CarryPose::Raising,
            CarryPose::Raising,
            CarryPose::Shouldered,
            CarryPose::Shouldered
        ]
    );
    assert_eq!(fired_on(&one.feedback)[0], 6);
    assert_eq!(one.poses, two.poses);
    assert_eq!(one.feedback, two.feedback);
    assert_eq!(one.sprinting, two.sprinting);
}

#[test]
fn sprinting_again_mid_raise_lowers_over_the_lower_ticks() {
    let mut sim = settled(config());
    let script = [
        sprint(),
        sprint(),
        sprint(),
        jog_press(),
        jog_held(),
        sprint_held(),
        sprint_held(),
        sprint_held(),
        jog_held(),
        jog_held(),
        jog_held(),
        jog_held(),
        jog_held(),
    ];

    let shown = observe(&mut sim, &script);

    assert_eq!(
        shown.poses,
        [
            CarryPose::Lowering,
            CarryPose::Lowering,
            CarryPose::SprintLow,
            CarryPose::Raising,
            CarryPose::Raising,
            CarryPose::Lowering,
            CarryPose::Lowering,
            CarryPose::SprintLow,
            CarryPose::Raising,
            CarryPose::Raising,
            CarryPose::Raising,
            CarryPose::Shouldered,
            CarryPose::Shouldered
        ]
    );
    assert_eq!(
        fired_on(&shown.feedback),
        Vec::<usize>::new(),
        "the pull the cut raise carried is lost, and a held pull alone fires nothing"
    );
    assert_eq!(dry_ticks(&shown.feedback), Vec::<usize>::new());
}

#[test]
fn zero_carry_ticks_in_the_config_skip_the_raise() {
    let mut sim = settled(with_carry(test_config(rifle_with(30), vec![]), 0, 0));

    let shown = observe(&mut sim, &[lowering(), press(), held()]);

    assert_eq!(
        shown.poses,
        [
            CarryPose::LowReady,
            CarryPose::Shouldered,
            CarryPose::Shouldered
        ]
    );
    assert_eq!(fired_on(&shown.feedback), [1], "the press fires at once");
}

#[test]
fn a_held_full_auto_trigger_does_not_fire_while_sprinting() {
    let mut shouldered = settled(full_auto_config());
    let mut running = settled(full_auto_config());

    let control = observe(&mut shouldered, &then(press(), held(), 4));
    let sprinted = observe(
        &mut running,
        &[
            sprint(),
            sprint(),
            sprint_press(),
            sprint_held(),
            sprint_held(),
            sprint_held(),
            sprint_held(),
        ],
    );

    assert_eq!(
        fired_on(&control.feedback),
        [0, 2, 4],
        "a 2-tick cooldown repeats the held trigger"
    );
    assert_eq!(sprinted.sprinting, [true; 7], "the player sprinted");
    assert_eq!(fired_on(&sprinted.feedback), Vec::<usize>::new());
}

#[test]
fn a_held_full_auto_trigger_at_low_ready_starts_on_the_raise_tick_and_then_repeats() {
    let mut sim = at_low_ready(full_auto_config());

    let shown = observe(&mut sim, &then(press(), held(), 9));

    assert_eq!(
        fired_on(&shown.feedback),
        [3, 5, 7, 9],
        "the raise ends on tick 3, then one round every 2-tick cooldown"
    );
}
