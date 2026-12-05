use moho_physics::{CharacterCommand, PITCH_LIMIT};

use crate::sim::*;
use crate::test_support::{DT, long_floor, mag, rifle_from, test_config, world_with};

/// The rifle's cooldown as shipped: 6 ticks, so a held trigger fires every 0.1 s.
const COOLDOWN_TICKS: u32 = 6;

/// Close enough for angles that went through a sine, a tangent and a division.
const CLOSE: f32 = 1e-5;

/// Spread is off, so a shot leaves exactly along the (kicked) view and a test can compare it
/// to the view's direction.
fn config() -> SimConfig {
    let mut config = test_config(rifle_from(mag(400, 400)), vec![]);
    crate::test_support::muzzle_on_the_eye_axis(&mut config);
    config.cooldown_ticks = COOLDOWN_TICKS;
    config.accuracy.per_shot = 0.0;
    config
}

fn sim_with(config: SimConfig) -> SearchlightSim {
    SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config)
}

fn command(fire: bool, pitch_delta: f32) -> SearchlightCommand {
    SearchlightCommand {
        movement: CharacterCommand {
            pitch_delta,
            ..CharacterCommand::default()
        },
        fire,
        ..SearchlightCommand::default()
    }
}

fn idle(sim: &mut SearchlightSim, ticks: usize) {
    for _ in 0..ticks {
        sim.tick(&command(false, 0.0), DT);
    }
}

fn settle_ticks(config: &SimConfig) -> usize {
    (config.accuracy.settle_seconds / DT).ceil() as usize + 2
}

/// One shot: the kick the view carried as the tick began, and the round's direction as
/// `(x, y)` tangents off +Z.
#[derive(Debug)]
struct Fired {
    kick_before: f32,
    offset: (f32, f32),
}

fn offset_of(sim: &SearchlightSim) -> (f32, f32) {
    let velocity = sim
        .rounds_in_flight()
        .last()
        .expect("a round fired this tick is in the air")
        .flight
        .velocity;
    (velocity.x / velocity.z, velocity.y / velocity.z)
}

/// Holds the trigger until `count` rounds have left.
fn rapid(sim: &mut SearchlightSim, count: usize) -> Vec<Fired> {
    let held = command(true, 0.0);
    let mut shots = Vec::new();
    for _ in 0..count * 10 {
        let kick_before = sim.player_kick();
        sim.tick(&held, DT);
        if sim.drain_feedback().contains(&Feedback::Fired) {
            shots.push(Fired {
                kick_before,
                offset: offset_of(sim),
            });
            if shots.len() == count {
                break;
            }
        }
    }
    assert_eq!(shots.len(), count, "the burst ran out of ticks");
    shots
}

fn single(sim: &mut SearchlightSim) -> Fired {
    rapid(sim, 1).remove(0)
}

/// A tick that turns the view by `pitch_delta` without a pull, then the pitch it left.
fn turn(sim: &mut SearchlightSim, pitch_delta: f32) -> f32 {
    sim.tick(&command(false, pitch_delta), DT);
    sim.player().pitch
}

fn assert_close(actual: f32, expected: f32, what: &str) {
    assert!(
        (actual - expected).abs() < CLOSE,
        "{what}: expected {expected}, got {actual}"
    );
}

#[test]
fn a_shot_kicks_the_view_up_and_it_falls_back_to_nothing() {
    let config = config();
    let tuning = config.accuracy;
    let settle = settle_ticks(&config);
    let mut sim = sim_with(config);
    idle(&mut sim, 5);
    assert_eq!(sim.player_kick(), 0.0, "a settled player is not kicked");

    sim.tick(&command(true, 0.0), DT);

    assert!(sim.drain_feedback().contains(&Feedback::Fired));
    let fall = tuning.kick_cap / tuning.settle_seconds * DT;
    assert_close(
        sim.player_kick(),
        tuning.kick_per_shot - fall,
        "one shot's kick less the tick's fall",
    );
    idle(&mut sim, settle);
    assert_eq!(sim.player_kick(), 0.0, "settled after the settle time");
}

#[test]
fn the_second_rapid_shot_leaves_along_the_kicked_view() {
    let config = config();
    let tuning = config.accuracy;
    let mut sim = sim_with(config);
    idle(&mut sim, 5);

    let shots = rapid(&mut sim, 4);

    assert_eq!(shots[0].offset, (0.0, 0.0), "the first shot is unkicked");
    let cooldown_fall = tuning.kick_cap / tuning.settle_seconds * COOLDOWN_TICKS as f32 * DT;
    assert_close(
        shots[1].kick_before,
        tuning.kick_per_shot - cooldown_fall,
        "the kick the second shot meets",
    );
    for (index, shot) in shots.iter().enumerate().skip(1) {
        assert!(shot.kick_before > 0.0, "shot {index} meets no kick");
        assert_close(
            shot.offset.1,
            shot.kick_before.tan(),
            &format!("shot {index} climb"),
        );
        assert!(
            shot.offset.0.abs() < CLOSE,
            "shot {index} drifted sideways: {:?}",
            shot.offset
        );
    }
    assert!(
        shots
            .windows(2)
            .all(|pair| pair[0].kick_before < pair[1].kick_before),
        "a burst at the shipped cooldown climbs: {shots:?}"
    );
}

#[test]
fn the_kick_adds_to_the_players_own_pitch_and_never_writes_it() {
    let mut sim = sim_with(config());
    idle(&mut sim, 5);
    let aimed = turn(&mut sim, 0.2);

    let shots = rapid(&mut sim, 3);

    for (index, shot) in shots.iter().enumerate() {
        assert_close(
            shot.offset.1,
            (aimed + shot.kick_before).tan(),
            &format!("shot {index}"),
        );
    }
    assert!(shots[2].kick_before > 0.0, "the burst kicked nothing");
    assert_eq!(
        sim.player().pitch,
        aimed,
        "the kick is not in the player's pitch"
    );
}

#[test]
fn after_settling_the_shot_view_is_the_pre_burst_view() {
    let config = config();
    let settle = settle_ticks(&config);
    let mut sim = sim_with(config);
    idle(&mut sim, 5);
    let aimed = turn(&mut sim, 0.3);
    let before = single(&mut sim);
    idle(&mut sim, settle);
    let burst = rapid(&mut sim, 3);

    idle(&mut sim, settle);
    assert_eq!(sim.player_kick(), 0.0, "no kick left after the settle time");
    let after = single(&mut sim);

    assert!(burst[2].kick_before > 0.0, "the burst kicked nothing");
    assert_close(before.offset.1, aimed.tan(), "the pre-burst shot");
    assert_eq!(after.kick_before, 0.0, "the view settled");
    assert_close(after.offset.1, aimed.tan(), "the settled shot");
}

#[test]
fn aim_moved_down_during_a_burst_is_kept_after_the_kick_settles() {
    let config = config();
    let settle = settle_ticks(&config);
    let mut sim = sim_with(config);
    idle(&mut sim, 5);
    let aimed = turn(&mut sim, 0.2);
    let first = single(&mut sim);
    let lowered = turn(&mut sim, -0.1);
    let burst = rapid(&mut sim, 2);

    idle(&mut sim, settle);
    let after = single(&mut sim);

    assert!(burst[1].kick_before > 0.0, "the burst kicked nothing");
    assert_close(
        lowered,
        aimed - 0.1,
        "the player's pitch fell by the amount",
    );
    assert_close(first.offset.1, aimed.tan(), "the shot before moving down");
    assert_eq!(after.kick_before, 0.0, "the view settled");
    assert_close(
        after.offset.1,
        (aimed - 0.1).tan(),
        "the view is the amount below where it aimed",
    );
    assert_eq!(sim.player().pitch, lowered);
}

#[test]
fn the_players_body_aims_at_the_unkicked_pitch_through_a_burst() {
    let model = Arc::new(
        moho_level::load_model(&crate::assets_root().join(crate::body::PLAYER_BODY))
            .expect("the placeholder player body loads"),
    );
    let mut sim = sim_with(config()).with_player_body(model);
    idle(&mut sim, 5);
    let aimed = turn(&mut sim, 0.3);
    let held = command(true, 0.0);
    let mut highest_kick = 0.0_f32;

    for tick in 0..40 {
        sim.tick(&held, DT);

        highest_kick = highest_kick.max(sim.player_kick());
        let aim = sim
            .player_animator()
            .expect("the sim has a player body")
            .aim_pitch();
        assert_close(aim, aimed, &format!("tick {tick}: the body's aim"));
    }

    assert!(highest_kick > 0.0, "the burst kicked nothing");
}

#[test]
fn kick_at_the_pitch_limit_is_clamped() {
    let mut sim = sim_with(config());
    idle(&mut sim, 5);
    let aimed = turn(&mut sim, 3.0);
    assert_eq!(aimed, PITCH_LIMIT, "the player looks straight up");

    let held = command(true, 0.0);
    let mut climbed = 0;
    for _ in 0..40 {
        let kick_before = sim.player_kick();
        sim.tick(&held, DT);
        if sim.drain_feedback().contains(&Feedback::Fired) {
            let velocity = sim
                .rounds_in_flight()
                .last()
                .expect("a round fired this tick is in the air")
                .flight
                .velocity;
            assert_close(
                velocity.normalize().y,
                PITCH_LIMIT.sin(),
                "the shot stays at the limit",
            );
            if kick_before > 0.0 {
                climbed += 1;
            }
        }
    }

    assert!(climbed >= 2, "only {climbed} shots met a kick");
    assert_eq!(sim.player().pitch, PITCH_LIMIT);
}

#[test]
fn aiming_down_at_the_limit_while_the_kick_settles_never_passes_the_limit() {
    let config = config();
    let settle = settle_ticks(&config);
    let mut sim = sim_with(config);
    idle(&mut sim, 5);
    let at_limit = turn(&mut sim, 3.0);
    assert_eq!(at_limit, PITCH_LIMIT);
    let burst = rapid(&mut sim, 3);
    assert!(burst[2].kick_before > 0.0, "the burst kicked nothing");
    let lowered = turn(&mut sim, -0.01);
    let held = command(true, 0.0);
    let mut clamped = 0;

    for _ in 0..40 {
        let kick_before = sim.player_kick();
        sim.tick(&held, DT);
        if sim.drain_feedback().contains(&Feedback::Fired) {
            let velocity = sim
                .rounds_in_flight()
                .last()
                .expect("a round fired this tick is in the air")
                .flight
                .velocity;
            let wanted = (lowered + kick_before).min(PITCH_LIMIT);
            assert_close(velocity.normalize().y, wanted.sin(), "the shot's climb");
            assert!(velocity.normalize().y <= PITCH_LIMIT.sin() + CLOSE);
            clamped += usize::from(lowered + kick_before > PITCH_LIMIT);
        }
    }

    assert!(clamped >= 1, "no shot was held down by the limit");
    idle(&mut sim, settle);
    assert_eq!(sim.player_kick(), 0.0);
    let after = single(&mut sim);
    assert_close(after.offset.1, lowered.tan(), "the settled shot");
    assert_eq!(sim.player().pitch, lowered);
}

#[test]
fn one_capped_burst_of_the_shipped_tuning_is_exactly_settled_after_the_settle_ticks() {
    let roots = moho_core::content::ContentRoots::base(&crate::content_root())
        .expect("the shipped content");
    let shipped =
        crate::tuning::shipped(&roots, crate::kit::START_KIT_ID).expect("the shipped tuning loads");
    let mut config = config();
    config.accuracy = shipped.accuracy;
    config.cooldown_ticks = shipped.cooldown_ticks;
    let ticks = (config.accuracy.settle_seconds / DT).ceil() as usize;
    let mut sim = sim_with(config);
    idle(&mut sim, 5);
    let burst = rapid(&mut sim, 12);
    assert!(burst[11].kick_before > 0.0, "the burst kicked nothing");

    idle(&mut sim, ticks);

    assert_eq!(sim.player_kick(), 0.0, "residue after {ticks} ticks");
}

fn leaning(fire: bool, pitch_delta: f32) -> SearchlightCommand {
    SearchlightCommand {
        lean: Some(LeanSide::Right),
        ..command(fire, pitch_delta)
    }
}

/// A sim leaned fully right with the muzzle off the eye's axis, so the roll and the shift
/// show in where a round starts.
fn leaned_sim(kick_per_shot: f32) -> SearchlightSim {
    let mut config = config();
    config.muzzle = searchlight_rules::MuzzleOffset::new(0.10, 0.29, 0.87)
        .expect("the placeholder offset is in range");
    config.accuracy.kick_per_shot = kick_per_shot;
    config.lean.blend_seconds = 0.1;
    let mut sim = sim_with(config);
    for _ in 0..40 {
        sim.tick(&leaning(false, 0.0), DT);
    }
    assert!(sim.player_lean().amount() > 0.99, "the lean never settled");
    sim
}

#[test]
fn a_kicked_shot_while_leaning_is_the_leaned_shot_of_a_view_raised_by_the_kick() {
    let mut kicked = leaned_sim(0.02);
    let mut plain = leaned_sim(0.0);
    let held = leaning(true, 0.0);
    let mut second = None;
    let mut fired = 0;
    for _ in 0..40 {
        let kick_before = kicked.player_kick();
        kicked.tick(&held, DT);
        if kicked.drain_feedback().contains(&Feedback::Fired) {
            fired += 1;
            if fired == 2 {
                second = Some((kick_before, kicked.rounds_in_flight().last().cloned()));
                break;
            }
        }
    }
    let (kick_before, round) = second.expect("a second shot left");
    let round = round.expect("the second round is in the air");
    assert!(kick_before > 0.0, "the second shot met no kick");

    plain.tick(&leaning(false, kick_before), DT);
    plain.tick(&held, DT);

    assert!(plain.drain_feedback().contains(&Feedback::Fired));
    let reference = plain
        .rounds_in_flight()
        .last()
        .expect("the reference round is in the air");
    assert!(
        round.flight.position.distance(reference.flight.position) < 1e-5,
        "the kicked round starts at {:?}, the raised view's at {:?}",
        round.flight.position,
        reference.flight.position
    );
    assert!(
        round.flight.velocity.distance(reference.flight.velocity) < 1e-2,
        "the kicked round flies {:?}, the raised view's {:?}",
        round.flight.velocity,
        reference.flight.velocity
    );
}

#[test]
fn the_kick_settles_on_the_same_schedule_standing_or_walking() {
    let mut standing = sim_with(config());
    let mut walking = sim_with(config());
    let walk = SearchlightCommand {
        movement: CharacterCommand {
            forward: 1.0,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    let walk_and_fire = SearchlightCommand { fire: true, ..walk };
    idle(&mut standing, 10);
    for _ in 0..10 {
        walking.tick(&walk, DT);
    }

    standing.tick(&command(true, 0.0), DT);
    walking.tick(&walk_and_fire, DT);

    assert!(walking.player_spread() > 0.0, "the walker has spread");
    for tick in 0..30 {
        assert_eq!(
            standing.player_kick().to_bits(),
            walking.player_kick().to_bits(),
            "tick {tick}: the kick"
        );
        standing.tick(&command(false, 0.0), DT);
        walking.tick(&walk, DT);
    }
    assert_eq!(walking.player_kick(), 0.0);
}

#[test]
fn rapid_fire_replays_match_view_and_rounds() {
    let script = |tick: usize| {
        let pitch_delta = match tick {
            8 => 0.1,
            31 => -0.05,
            _ => 0.0,
        };
        command(tick >= 5, pitch_delta)
    };
    let mut first = sim_with(config());
    let mut second = sim_with(config());
    let mut fired = 0;
    let mut kicked = 0;

    for tick in 0..90 {
        first.tick(&script(tick), DT);
        second.tick(&script(tick), DT);

        assert_eq!(first.player(), second.player(), "tick {tick}: the view");
        assert_eq!(
            first.player_kick().to_bits(),
            second.player_kick().to_bits(),
            "tick {tick}: the kick"
        );
        let velocities = |sim: &SearchlightSim| -> Vec<Vec3> {
            sim.rounds_in_flight()
                .iter()
                .map(|round| round.flight.velocity)
                .collect()
        };
        assert_eq!(
            velocities(&first),
            velocities(&second),
            "tick {tick}: rounds"
        );
        let feedback = first.drain_feedback();
        assert_eq!(feedback, second.drain_feedback(), "tick {tick}: feedback");
        fired += feedback.iter().filter(|f| **f == Feedback::Fired).count();
        kicked += usize::from(first.player_kick() > 0.0);
    }

    assert!(fired >= 10, "only {fired} rounds fired");
    assert!(kicked > 60, "the view was kicked on only {kicked} ticks");
}

#[test]
fn a_pull_that_releases_no_round_kicks_nothing() {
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
        idle(&mut sim, 5);
        sim.drain_feedback();

        sim.tick(&command(true, 0.0), DT);

        assert!(sim.drain_feedback().contains(&pulled), "{row}");
        assert_eq!(sim.player_kick(), 0.0, "{row}: nothing left the rifle");
    }
}

#[test]
fn a_round_that_leaves_kicks_the_view_in_both_models_and_with_a_blocked_muzzle() {
    let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 400.0));
    let wall = (Vec3::new(-5.0, 0.0, 0.43), Vec3::new(5.0, 4.0, 0.53));

    for (muzzle, solids) in [("clear", vec![floor]), ("blocked", vec![floor, wall])] {
        for (model, simple) in [("simple", true), ("flight", false)] {
            let mut config = config();
            config.muzzle = searchlight_rules::MuzzleOffset::new(0.10, 0.29, 0.87)
                .expect("the placeholder offset is in range");
            let mut sim = SearchlightSim::new(world_with(&solids), Vec3::ZERO, &[], config);
            idle(&mut sim, 5);
            let pull = SearchlightCommand {
                simple,
                ..command(true, 0.0)
            };

            sim.tick(&pull, DT);

            assert!(
                sim.drain_feedback().contains(&Feedback::Fired),
                "{muzzle} {model}: the rifle fired"
            );
            assert!(
                sim.player_kick() > 0.0,
                "{muzzle} {model}: the shot left the view unkicked"
            );
        }
    }
}
