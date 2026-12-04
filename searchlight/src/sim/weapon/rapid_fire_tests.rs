use moho_physics::CharacterCommand;

use crate::sim::*;
use crate::test_support::{DT, long_floor, mag, rifle_from, test_config, world_with};

/// The rifle's cooldown as shipped: 6 ticks, so a held trigger fires every 0.1 s.
const COOLDOWN_TICKS: u32 = 6;

/// Ticks walked before a volley so the speed and the spread have settled.
const WARM_UP: usize = 10;

fn config() -> SimConfig {
    let mut config = test_config(rifle_from(mag(400, 400)), vec![]);
    crate::test_support::muzzle_on_the_eye_axis(&mut config);
    config.cooldown_ticks = COOLDOWN_TICKS;
    config.move_settings.max_speed = 1.0;
    config.move_settings.friction = 100.0;
    config.move_settings.ground_accel = 1000.0;
    config
}

fn sim_with(config: SimConfig) -> SearchlightSim {
    SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config)
}

fn command(forward: f32, fire: bool, simple: bool) -> SearchlightCommand {
    SearchlightCommand {
        movement: CharacterCommand {
            forward,
            ..CharacterCommand::default()
        },
        fire,
        simple,
        ..SearchlightCommand::default()
    }
}

fn idle(sim: &mut SearchlightSim, forward: f32, ticks: usize) {
    for _ in 0..ticks {
        sim.tick(&command(forward, false, false), DT);
    }
}

/// One shot: the spread the crosshair showed as it left, and its direction as `(x, y)`
/// tangents off the view direction (+Z).
#[derive(Debug)]
struct Shot {
    shown: f32,
    offset: (f32, f32),
}

/// Holds the trigger while walking at `forward` until `count` rounds leave.
fn rapid(sim: &mut SearchlightSim, forward: f32, count: usize) -> Vec<Shot> {
    let held = command(forward, true, false);
    let mut shots = Vec::new();
    for _ in 0..count * 10 {
        let shown = sim.player_spread();
        sim.tick(&held, DT);
        if sim.drain_feedback().contains(&Feedback::Fired) {
            let velocity = sim
                .rounds_in_flight()
                .last()
                .expect("a round fired this tick is in the air")
                .flight
                .velocity;
            shots.push(Shot {
                shown,
                offset: (velocity.x / velocity.z, velocity.y / velocity.z),
            });
            if shots.len() == count {
                break;
            }
        }
    }
    assert_eq!(shots.len(), count, "the volley ran out of ticks");
    shots
}

fn single(sim: &mut SearchlightSim) -> Shot {
    let shown = sim.player_spread();
    sim.tick(&command(0.0, true, false), DT);
    assert!(sim.drain_feedback().contains(&Feedback::Fired));
    let velocity = sim
        .rounds_in_flight()
        .last()
        .expect("a round fired this tick is in the air")
        .flight
        .velocity;
    Shot {
        shown,
        offset: (velocity.x / velocity.z, velocity.y / velocity.z),
    }
}

fn settle_ticks(config: &SimConfig) -> usize {
    (config.accuracy.settle_seconds / DT).ceil() as usize + 2
}

#[test]
fn the_first_rapid_shot_is_exact_and_each_later_one_wider() {
    let config = config();
    let tuning = config.accuracy;
    let mut sim = sim_with(config);

    let shots = rapid(&mut sim, 0.0, 5);

    assert_eq!(shots[0].shown, 0.0);
    assert_eq!(shots[0].offset, (0.0, 0.0), "the first shot is exact");
    assert!(
        shots[..5]
            .windows(2)
            .all(|pair| pair[0].shown < pair[1].shown),
        "the first five shots do not each widen: {shots:?}"
    );
    let one_cooldown = tuning.fire_cap / tuning.settle_seconds * COOLDOWN_TICKS as f32 * DT;
    assert!(
        (shots[1].shown - (tuning.per_shot - one_cooldown)).abs() < 1e-4,
        "the second shot's spread {} is not one shot less one cooldown's fall",
        shots[1].shown
    );
    assert!(
        shots[1..].iter().all(|shot| shot.offset != (0.0, 0.0)),
        "a widened cone drew nothing: {shots:?}"
    );
}

#[test]
fn shots_a_settle_time_apart_are_all_exact() {
    let config = config();
    let wait = settle_ticks(&config);
    let mut sim = sim_with(config);

    let mut shots = Vec::new();
    for _ in 0..5 {
        shots.push(single(&mut sim));
        assert!(
            sim.player_spread() > 0.0,
            "the shot opened nothing to reset"
        );
        idle(&mut sim, 0.0, wait);
    }

    assert!(
        shots
            .iter()
            .all(|shot| shot.shown == 0.0 && shot.offset == (0.0, 0.0)),
        "{shots:?}"
    );
}

#[test]
fn after_a_pause_the_next_shot_is_exact() {
    let config = config();
    let wait = settle_ticks(&config);
    let mut sim = sim_with(config);
    let group = rapid(&mut sim, 0.0, 5);

    let open = sim.player_spread();
    idle(&mut sim, 0.0, wait);
    let closed = sim.player_spread();
    let next = single(&mut sim);

    assert!(
        group[4].shown > 0.0 && open > 0.0,
        "rapid fire opened nothing"
    );
    assert_eq!(closed, 0.0, "the crosshair's gap closes to today's");
    assert_eq!(next.offset, (0.0, 0.0));
}

#[test]
fn moving_and_rapid_fire_add_up_and_stop_at_the_total_cap() {
    let config = config();
    let tuning = config.accuracy;
    let mut walking = sim_with(config.clone());
    idle(&mut walking, 1.0, WARM_UP);
    let mut standing = sim_with(config);

    let moving = rapid(&mut walking, 1.0, 8);
    let still = rapid(&mut standing, 0.0, 8);

    assert!(
        (moving[0].shown - tuning.walk_spread).abs() < 1e-4,
        "walking alone: {}",
        moving[0].shown
    );
    assert!(
        moving[4].shown > moving[0].shown,
        "no wider than walking alone"
    );
    assert!(
        moving[4].shown > still[4].shown,
        "no wider than rapid fire alone"
    );
    assert!(
        moving
            .iter()
            .all(|shot| shot.shown <= tuning.total_cap + 1e-6),
        "past the total cap: {moving:?}"
    );
    assert!(
        (moving[4].shown - tuning.total_cap).abs() < 1e-4,
        "the fifth shot reads {}, the cap is {}",
        moving[4].shown,
        tuning.total_cap
    );
}

#[test]
fn a_round_that_leaves_opens_the_group_in_both_models_and_with_a_blocked_muzzle() {
    let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 400.0));
    let wall = (Vec3::new(-5.0, 0.0, 0.43), Vec3::new(5.0, 4.0, 0.53));

    for (muzzle, solids) in [("clear", vec![floor]), ("blocked", vec![floor, wall])] {
        for (model, simple) in [("simple", true), ("flight", false)] {
            let mut config = config();
            config.muzzle = searchlight_rules::MuzzleOffset::new(0.10, 0.29, 0.87)
                .expect("the placeholder offset is in range");
            let mut sim = SearchlightSim::new(world_with(&solids), Vec3::ZERO, &[], config);
            idle(&mut sim, 0.0, 5);

            sim.tick(&command(0.0, true, simple), DT);

            assert!(
                sim.drain_feedback().contains(&Feedback::Fired),
                "{muzzle} {model}: the rifle fired"
            );
            assert!(
                sim.player_spread() > 0.0,
                "{muzzle} {model}: the shot left the group closed"
            );
        }
    }
}

#[test]
fn with_the_shipped_tuning_a_shot_exactly_the_settle_time_after_a_capped_burst_is_exact() {
    let roots = moho_core::content::ContentRoots::base(&crate::content_root())
        .expect("the shipped content");
    let shipped =
        crate::tuning::shipped(&roots, crate::kit::START_KIT_ID).expect("the shipped tuning loads");
    let mut config = config();
    config.accuracy = shipped.accuracy;
    config.cooldown_ticks = shipped.cooldown_ticks;
    let settle = (config.accuracy.settle_seconds * 60.0).round() as usize;
    let mut sim = sim_with(config);
    let burst = rapid(&mut sim, 0.0, 12);

    idle(&mut sim, 0.0, settle - 1);
    let after = single(&mut sim);

    assert!(burst[11].shown > 0.0, "the burst opened nothing");
    assert_eq!(settle, 21);
    assert_eq!(after.shown, 0.0, "{after:?}");
    assert_eq!(after.offset, (0.0, 0.0));
}

#[test]
fn one_pull_held_through_the_cooldown_releases_one_round_and_opens_the_group_once() {
    let mut sim = sim_with(config());
    idle(&mut sim, 0.0, 5);
    sim.drain_feedback();
    let mut fired = 0;

    for _ in 0..COOLDOWN_TICKS {
        sim.tick(&command(0.0, true, false), DT);
        fired += sim
            .drain_feedback()
            .iter()
            .filter(|feedback| **feedback == Feedback::Fired)
            .count();
    }

    let tuning = sim.config().accuracy;
    assert_eq!(fired, 1);
    assert!(sim.player_spread() > 0.0);
    assert!(
        sim.player_spread() <= tuning.per_shot,
        "{} is more than one shot's {}",
        sim.player_spread(),
        tuning.per_shot
    );
}

#[test]
fn a_pull_that_releases_no_round_opens_nothing() {
    let mut no_stats = config();
    no_stats.rounds.clear();
    let mut empty = test_config(rifle_from(mag(30, 0)), vec![]);
    empty.cooldown_ticks = COOLDOWN_TICKS;
    let rows = [
        ("rounds with no stats", no_stats, Feedback::Fired),
        ("an empty magazine", empty, Feedback::Dry),
    ];

    for (row, config, pulled) in rows {
        let mut sim = sim_with(config);
        idle(&mut sim, 0.0, 5);
        sim.drain_feedback();

        sim.tick(&command(0.0, true, false), DT);

        assert!(sim.drain_feedback().contains(&pulled), "{row}");
        assert_eq!(sim.player_spread(), 0.0, "{row}: nothing left the rifle");
    }
}
