use moho_physics::CharacterCommand;

use crate::sim::*;
use crate::test_support::{DT, long_floor, mag, rifle_from, set_eye_above_centre, test_config};

/// Slow walking, so a long volley stays near where it began; ratios are of this speed.
const WALK_SPEED: f32 = 1.0;

/// Ticks walked before a volley so the speed and the spread have settled.
const WARM_UP: usize = 10;

fn config() -> SimConfig {
    let mut config = test_config(rifle_from(mag(400, 400)), vec![]);
    crate::test_support::muzzle_on_the_eye_axis(&mut config);
    // These tests are about movement spread; rapid fire has its own tests.
    config.accuracy.per_shot = 0.0;
    config.accuracy.kick_per_shot = 0.0;
    config.move_settings.max_speed = WALK_SPEED;
    config.move_settings.friction = 100.0;
    // Enough to reach full speed in one tick, so a ratio is the one asked for from tick 1.
    config.move_settings.ground_accel = 1000.0;
    config
}

/// The player's horizontal speed in m/s.
fn ground_speed(sim: &SearchlightSim) -> f32 {
    let velocity = sim.player().velocity;
    Vec3::new(velocity.x, 0.0, velocity.z).length()
}

fn sim_with(config: SimConfig) -> SearchlightSim {
    SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config)
}

/// Walks forward at `forward` of walking speed, with the trigger held or not.
fn stride(forward: f32, fire: bool, simple: bool) -> SearchlightCommand {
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

fn walk(sim: &mut SearchlightSim, forward: f32, ticks: usize) {
    for _ in 0..ticks {
        sim.tick(&stride(forward, false, false), DT);
    }
}

/// Holds the trigger while walking at `forward` until `count` rounds have left; returns each
/// round's direction as `(x, y)` tangents off the view direction (+Z).
fn volley(sim: &mut SearchlightSim, forward: f32, count: usize) -> Vec<(f32, f32)> {
    let command = stride(forward, true, false);
    let mut offsets = Vec::new();
    for _ in 0..count * 10 {
        sim.tick(&command, DT);
        if sim.drain_feedback().contains(&Feedback::Fired) {
            let velocity = sim
                .rounds_in_flight()
                .last()
                .expect("a round fired this tick is in the air")
                .flight
                .velocity;
            offsets.push((velocity.x / velocity.z, velocity.y / velocity.z));
            if offsets.len() == count {
                break;
            }
        }
    }
    assert_eq!(offsets.len(), count, "the volley ran out of ticks");
    offsets
}

fn rms(offsets: &[(f32, f32)]) -> f32 {
    let sum: f32 = offsets.iter().map(|(a, b)| a * a + b * b).sum();
    (sum / offsets.len() as f32).sqrt()
}

fn farthest(offsets: &[(f32, f32)]) -> f32 {
    offsets.iter().map(|(a, b)| a.hypot(*b)).fold(0.0, f32::max)
}

/// The rms radius of a disc of radius `radius` drawn uniformly.
fn disc_rms(radius: f32) -> f32 {
    radius / 2.0_f32.sqrt()
}

#[test]
fn a_settled_shot_leaves_exactly_along_the_view() {
    let mut sim = sim_with(config());

    let offsets = volley(&mut sim, 0.0, 5);

    assert!(
        offsets.iter().all(|&offset| offset == (0.0, 0.0)),
        "{offsets:?}"
    );
    assert_eq!(sim.player_spread(), 0.0);
}

#[test]
fn the_speed_ratio_sets_the_player_spread() {
    let config = config();
    let walk_spread = config.accuracy.walk_spread;
    let rows = [("standing", 0.0), ("half speed", 0.5), ("walking", 1.0)];

    for (row, ratio) in rows {
        let mut sim = sim_with(config.clone());
        walk(&mut sim, ratio, WARM_UP);

        let reached = ground_speed(&sim);
        let spread = sim.player_spread();

        assert!(
            (reached - ratio * WALK_SPEED).abs() < 1e-3,
            "{row}: the fixture reached {reached} m/s, not {} m/s",
            ratio * WALK_SPEED
        );
        assert!(
            (spread - walk_spread * ratio).abs() <= walk_spread * 0.01,
            "{row}: spread {spread}, expected {}",
            walk_spread * ratio
        );
    }
}

#[test]
fn walking_shots_land_wider_than_half_speed_and_half_speed_wider_than_standing() {
    let config = config();
    let walk_spread = config.accuracy.walk_spread;
    let group_at = |forward: f32| {
        let mut sim = sim_with(config.clone());
        walk(&mut sim, forward, WARM_UP);
        volley(&mut sim, forward, 50)
    };

    let standing = group_at(0.0);
    let half = group_at(0.5);
    let walking = group_at(1.0);

    assert_eq!(rms(&standing), 0.0, "standing: shots left the crosshair");
    for (row, group, spread) in [
        ("half speed", &half, walk_spread * 0.5),
        ("walking", &walking, walk_spread),
    ] {
        let expected = disc_rms(spread.tan());
        assert!(
            (0.7 * expected..1.3 * expected).contains(&rms(group)),
            "{row}: rms {} outside the band around {expected}",
            rms(group)
        );
        assert!(
            farthest(group) <= spread.tan() * 1.001,
            "{row}: a shot left the cone, {} past {}",
            farthest(group),
            spread.tan()
        );
    }
    assert!(
        rms(&half) < rms(&walking),
        "half speed {} is not narrower than walking {}",
        rms(&half),
        rms(&walking)
    );
}

#[test]
fn a_walking_group_centres_on_the_crosshair() {
    let config = config();
    let radius = config.accuracy.walk_spread.tan();
    let mut sim = sim_with(config);
    walk(&mut sim, 1.0, WARM_UP);

    let offsets = volley(&mut sim, 1.0, 200);

    let count = offsets.len() as f32;
    let mean_a = offsets.iter().map(|o| o.0).sum::<f32>() / count;
    let mean_b = offsets.iter().map(|o| o.1).sum::<f32>() / count;
    assert!(
        mean_a.abs() < 0.25 * radius,
        "mean across {mean_a} of {radius}"
    );
    assert!(mean_b.abs() < 0.25 * radius, "mean up {mean_b} of {radius}");
    assert!(farthest(&offsets) > 0.5 * radius, "the group is not spread");
}

#[test]
fn a_shot_after_stopping_and_settling_is_exact() {
    let config = config();
    let settle_ticks = (config.accuracy.settle_seconds / DT).ceil() as usize;
    let mut sim = sim_with(config);
    walk(&mut sim, 1.0, WARM_UP);
    let walking = sim.player_spread();

    walk(&mut sim, 0.0, settle_ticks / 2);
    let midway = sim.player_spread();
    walk(&mut sim, 0.0, settle_ticks / 2 + 3);
    let settled = sim.player_spread();
    let offsets = volley(&mut sim, 0.0, 5);

    assert!(walking > 0.0, "walking opened no spread");
    assert!(midway > 0.0 && midway < walking, "{midway} of {walking}");
    assert_eq!(settled, 0.0);
    assert!(
        offsets.iter().all(|&offset| offset == (0.0, 0.0)),
        "{offsets:?}"
    );
}

#[test]
fn simple_and_simulated_shots_both_scatter_while_walking() {
    let mut config = config();
    config.move_settings.max_speed = 0.1;
    set_eye_above_centre(&mut config, 0.25);
    let walk_spread = config.accuracy.walk_spread;
    // The dummy's torso is 0.4 m wide and 0.7 m tall around the eye, so at 5 m the whole
    // cone (radius 0.15 m at the shipped spread) lands on its front face.
    let hitscan_group = |forward: f32| {
        let mut sim = SearchlightSim::new(
            long_floor(),
            Vec3::ZERO,
            &[Vec3::new(0.0, 0.0, 5.0)],
            config.clone(),
        );
        walk(&mut sim, forward, WARM_UP);
        let command = stride(forward, true, true);
        let (mut fired, mut offsets) = (0, Vec::new());
        for _ in 0..500 {
            sim.tick(&command, DT);
            let eye = sim.player_eye();
            for feedback in sim.drain_feedback() {
                match feedback {
                    Feedback::Fired => fired += 1,
                    Feedback::Hit { point, .. } => {
                        // The ray runs from the eye along the shot, so the hit point's
                        // offset over its depth is the shot's tangent off +Z, exactly.
                        let depth = point.z - eye.z;
                        offsets.push(((point.x - eye.x) / depth, (point.y - eye.y) / depth));
                    }
                    _ => {}
                }
            }
            if fired == 50 {
                break;
            }
        }
        (fired, offsets)
    };
    let mut simulated = sim_with(config.clone());
    walk(&mut simulated, 1.0, WARM_UP);

    let (standing_fired, standing) = hitscan_group(0.0);
    let (walking_fired, walking) = hitscan_group(1.0);
    let rounds = volley(&mut simulated, 1.0, 50);

    assert_eq!(standing_fired, 50);
    assert_eq!(
        standing.len(),
        50,
        "a settled hitscan shot missed the dummy"
    );
    assert!(rms(&standing) < 1e-4, "standing: {}", rms(&standing));
    assert_eq!(walking_fired, 50);
    assert_eq!(walking.len(), 50, "a walking shot left the torso's face");
    let full = disc_rms(walk_spread.tan());
    for (model, group) in [("Simple", &walking), ("simulated", &rounds)] {
        assert!(
            (0.7 * full..1.3 * full).contains(&rms(group)),
            "{model}: rms {} outside the band around {full}",
            rms(group)
        );
    }
    assert!(
        farthest(&walking) <= walk_spread.tan() * 1.001,
        "a Simple shot left the cone: {}",
        farthest(&walking)
    );
}

#[test]
fn walking_and_firing_replays_land_every_round_in_the_same_place() {
    let run = || {
        let mut sim = sim_with(config());
        walk(&mut sim, 1.0, WARM_UP);
        volley(&mut sim, 1.0, 40)
    };

    let first = run();
    let second = run();

    assert_eq!(first, second);
    assert!(
        first.iter().any(|&offset| offset != first[0]),
        "no scatter to compare"
    );
}

#[test]
fn a_settled_shot_consumes_no_randomness() {
    let walking_group = |settled_shots: usize| {
        let mut sim = sim_with(config());
        if settled_shots > 0 {
            volley(&mut sim, 0.0, settled_shots);
        }
        walk(&mut sim, 1.0, WARM_UP);
        volley(&mut sim, 1.0, 20)
    };

    let after_standing_shots = walking_group(5);
    let fresh = walking_group(0);

    assert_eq!(after_standing_shots, fresh);
    assert!(rms(&fresh) > 0.0, "walking did not scatter");
}

#[test]
fn restart_clears_the_player_spread() {
    let mut sim = sim_with(config());
    walk(&mut sim, 1.0, WARM_UP);
    let walking = sim.player_spread();
    volley(&mut sim, 1.0, 7);
    sim.kill_player();
    let restart = SearchlightCommand {
        restart: true,
        ..SearchlightCommand::default()
    };

    sim.tick(&restart, DT);
    let after = sim.player_spread();
    walk(&mut sim, 1.0, WARM_UP);
    let restarted = volley(&mut sim, 1.0, 20);

    let mut fresh = sim_with(config());
    walk(&mut fresh, 1.0, WARM_UP);
    let expected = volley(&mut fresh, 1.0, 20);
    assert!(walking > 0.0, "walking opened no spread");
    assert_eq!(after, 0.0);
    assert_eq!(restarted, expected, "the draws start over with the sim");
    assert!(rms(&expected) > 0.0, "walking did not scatter");
}

#[test]
fn the_players_shots_leave_the_enemy_spread_draws_untouched() {
    let enemy_outcomes = |fire: bool| {
        let arena = crate::test_support::arena_with(
            &[],
            Vec3::ZERO,
            &[Vec3::new(0.0, 0.0, 10.0)],
            &[Vec3::new(0.0, 0.0, 6.0)],
        );
        let mut config = config();
        config.body = BodyProfile {
            max_health: 1_000_000,
            head_status: 1_000_000,
            arm_status: 1_000_000,
            leg_status: 1_000_000,
        };
        config.enemy.aim_error = 0.05;
        config.enemy.damage = 1;
        config.move_settings.max_speed = 4.0;
        let mut sim = SearchlightSim::start(arena, config);
        let (mut enemy_fired, mut player_hit) = (Vec::new(), Vec::new());
        for tick in 0..300 {
            // Turned about on the first tick, then walking and shooting away from the enemy.
            let mut command = stride(1.0, fire, false);
            if tick == 0 {
                command.movement.yaw_delta = std::f32::consts::PI;
            }
            sim.tick(&command, DT);
            for feedback in sim.drain_feedback() {
                match feedback {
                    Feedback::EnemyFired { .. } => enemy_fired.push(tick),
                    Feedback::PlayerHit { .. } => player_hit.push(tick),
                    _ => {}
                }
            }
        }
        (enemy_fired, player_hit)
    };

    let silent = enemy_outcomes(false);
    let shooting = enemy_outcomes(true);

    assert_eq!(shooting, silent);
    assert!(!silent.0.is_empty(), "the enemy never fired");
    assert!(!silent.1.is_empty(), "no enemy shot was on target");
    assert!(
        silent.1.len() < silent.0.len(),
        "no enemy shot was off target"
    );
}

#[test]
fn a_sim_that_cannot_walk_reads_a_standing_player_as_settled() {
    let mut config = config();
    config.move_settings.max_speed = 0.0;
    let mut sim = sim_with(config);

    walk(&mut sim, 0.0, WARM_UP);
    let spread = sim.player_spread();
    let offsets = volley(&mut sim, 0.0, 5);

    assert_eq!(sim.max_speed(), 0.0);
    assert_eq!(spread, 0.0);
    assert!(
        offsets.iter().all(|&offset| offset == (0.0, 0.0)),
        "{offsets:?}"
    );
}

#[test]
fn a_walking_shot_looking_straight_up_or_down_stays_in_the_cone_of_the_view() {
    for (row, pitch) in [("up", 3.0), ("down", -3.0)] {
        let mut sim = sim_with(config());
        let mut look = stride(1.0, false, false);
        look.movement.pitch_delta = pitch;
        sim.tick(&look, DT);
        walk(&mut sim, 1.0, WARM_UP);
        let command = stride(1.0, true, false);
        let mut shots = 0;

        for _ in 0..60 {
            sim.tick(&command, DT);
            if !sim.drain_feedback().contains(&Feedback::Fired) {
                continue;
            }
            shots += 1;
            let state = sim.player();
            let view = first_person_view(&state, &state, 1.0, (0.0, 0.0)).forward;
            let shot = sim
                .rounds_in_flight()
                .last()
                .expect("a round fired this tick is in the air")
                .flight
                .velocity;

            assert!(shot.is_finite() && shot.length() > 0.0, "{row}: {shot:?}");
            let angle = shot.normalize().dot(view).clamp(-1.0, 1.0).acos();
            assert!(
                angle <= sim.player_spread() + 1e-4,
                "{row}: {angle} rad off the view, spread {}",
                sim.player_spread()
            );
        }
        assert!(shots >= 5, "{row}: only {shots} shots fired");
    }
}

#[test]
fn the_speed_ratio_comes_from_ground_speed_over_the_unleaned_walking_speed() {
    let config = config();
    let walk_spread = config.accuracy.walk_spread;
    let lean_factor = config.lean.speed_factor;
    let jump = SearchlightCommand {
        movement: CharacterCommand {
            jump: true,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    let lean_walk = SearchlightCommand {
        lean: Some(LeanSide::Left),
        ..stride(1.0, false, false)
    };
    let rows = [
        (
            "a jump from standing reads walking while airborne",
            jump,
            4,
            1.0,
        ),
        (
            "a lean-walk reads the lean's speed factor",
            lean_walk,
            40,
            lean_factor,
        ),
    ];

    for (row, command, ticks, ratio) in rows {
        let mut sim = sim_with(config.clone());
        // A fresh spawn is not grounded until its first move, so it cannot jump yet.
        sim.tick(&SearchlightCommand::default(), DT);

        for _ in 0..ticks {
            sim.tick(&command, DT);
        }

        let spread = sim.player_spread();
        assert!(
            (spread - walk_spread * ratio).abs() <= walk_spread * 0.02,
            "{row}: spread {spread}, expected {}",
            walk_spread * ratio
        );
    }
}

#[test]
fn a_shot_on_the_first_tick_of_a_jump_or_a_walk_leaves_in_the_cone_the_crosshair_showed() {
    let fire_and = |movement: CharacterCommand| SearchlightCommand {
        movement,
        fire: true,
        ..SearchlightCommand::default()
    };
    let rows = [
        (
            "jump",
            CharacterCommand {
                jump: true,
                ..CharacterCommand::default()
            },
        ),
        (
            "walk",
            CharacterCommand {
                forward: 1.0,
                ..CharacterCommand::default()
            },
        ),
    ];

    for (row, movement) in rows {
        let mut sim = sim_with(config());
        walk(&mut sim, 0.0, WARM_UP);
        let shown = sim.player_spread();
        sim.drain_feedback();

        sim.tick(&fire_and(movement), DT);

        assert_eq!(shown, 0.0, "{row}: settled before the shot");
        assert!(
            sim.drain_feedback().contains(&Feedback::Fired),
            "{row}: the rifle fired"
        );
        let velocity = sim
            .rounds_in_flight()
            .last()
            .expect("a round fired this tick is in the air")
            .flight
            .velocity;
        assert_eq!(
            (velocity.x / velocity.z, velocity.y / velocity.z),
            (0.0, 0.0),
            "{row}: the shot left outside the settled cone"
        );
        assert!(
            sim.player_spread() > 0.0,
            "{row}: the move opens the next shot"
        );
    }
}
