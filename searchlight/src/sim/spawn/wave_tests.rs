use std::f32::consts::FRAC_PI_2;

use crate::sim::*;
use crate::test_support::{
    DT, arena_with, mag, rifle_from, run_until_hit, set_round_damage, test_config,
};

fn config() -> SimConfig {
    test_config(rifle_from(mag(30, 30)), vec![])
}

fn idle() -> SearchlightCommand {
    SearchlightCommand::default()
}

fn pull() -> SearchlightCommand {
    SearchlightCommand {
        fire: true,
        ..SearchlightCommand::default()
    }
}

fn restart() -> SearchlightCommand {
    SearchlightCommand {
        restart: true,
        ..SearchlightCommand::default()
    }
}

/// A far waypoint straight ahead of the markers, so enemies face away from the player.
const AHEAD: Vec3 = Vec3::new(0.0, 0.0, 40.0);

fn empty_sim(markers: &[Vec3]) -> SearchlightSim {
    SearchlightSim::with_start(
        arena_with(&[], Vec3::ZERO, markers, &[AHEAD]),
        config(),
        Start::Empty,
    )
}

fn hits(feedback: Vec<Feedback>) -> Vec<u16> {
    feedback
        .into_iter()
        .filter_map(|feedback| match feedback {
            Feedback::Hit { target, .. } => Some(target),
            _ => None,
        })
        .collect()
}

#[test]
fn spawn_enemy_places_an_enemy_at_the_marker() {
    let mut sim = empty_sim(&[Vec3::new(5.0, 0.0, 10.0), Vec3::new(-5.0, 0.0, 10.0)]);
    assert_eq!(sim.enemy_count(), 0);

    let spawned = sim.spawn_enemy(1, Grade::Experienced);

    assert_eq!(spawned, Ok(()));
    assert_eq!(sim.enemy_count(), 1);
    assert_eq!(sim.enemies_alive(), 1);
    let state = sim.enemy_state(0).expect("the enemy spawned");
    assert!((state.position.x + 5.0).abs() < 1e-3, "{state:?}");
    assert!((state.position.z - 10.0).abs() < 1e-3, "{state:?}");
    assert!((state.position.y - STAND_HEIGHT).abs() < 1e-3, "{state:?}");
}

#[test]
fn a_spawned_enemy_faces_its_nearest_waypoint_and_walks_it() {
    let arena = arena_with(
        &[],
        Vec3::new(0.0, 0.0, -10.0),
        &[Vec3::new(0.0, 0.0, 10.0)],
        &[Vec3::new(10.0, 0.0, 10.0), AHEAD],
    );
    let mut sim = SearchlightSim::with_start(arena, config(), Start::Empty);
    sim.spawn_enemy(0, Grade::Experienced)
        .expect("the marker is free");

    let spawned = sim.enemy_state(0).expect("the enemy spawned");
    for _ in 0..30 {
        sim.tick(&idle(), DT);
    }

    let walked = sim.enemy_state(0).expect("the enemy is alive");
    assert!((spawned.yaw - FRAC_PI_2).abs() < 1e-3, "{spawned:?}");
    assert!(walked.position.x > 0.5, "{walked:?}");
}

#[test]
fn a_spawned_enemy_takes_the_next_target_number_after_the_dummies() {
    let mut arena = (*arena_with(&[], Vec3::ZERO, &[Vec3::new(0.0, 0.0, 10.0)], &[AHEAD])).clone();
    arena.dummy_spawns = vec![Vec3::new(-8.0, 0.0, 4.0), Vec3::new(-4.0, 0.0, 4.0)];
    let mut sim = SearchlightSim::with_start(Arc::new(arena), config(), Start::Empty);
    sim.spawn_enemy(0, Grade::Experienced)
        .expect("the marker is free");

    let feedback = run_until_hit(&mut sim, &pull());

    assert_eq!(hits(feedback), [2]);
}

#[test]
fn a_respawned_enemy_takes_a_new_target_number_and_the_dead_keep_theirs() {
    let mut sim = empty_sim(&[Vec3::new(0.0, 0.0, 10.0)]);
    sim.spawn_enemy(0, Grade::Experienced)
        .expect("the marker is free");
    sim.kill_enemy(0);
    sim.tick(&idle(), DT);
    assert_eq!(sim.enemies_alive(), 0);
    sim.drain_feedback();

    let respawned = sim.spawn_enemy(0, Grade::Experienced);
    let feedback = run_until_hit(&mut sim, &pull());

    assert_eq!(respawned, Ok(()));
    assert_eq!(sim.enemy_count(), 2);
    assert!(sim.enemy_state(0).is_none());
    assert!(sim.enemy_state(1).is_some());
    assert_eq!(hits(feedback), [1]);
}

#[test]
fn an_occupied_marker_is_not_free() {
    let mut sim = empty_sim(&[Vec3::new(0.0, 0.0, 10.0), Vec3::new(0.0, 0.0, 20.0)]);
    let before = sim.free_enemy_spawns();

    sim.spawn_enemy(0, Grade::Experienced)
        .expect("the marker is free");
    let while_occupied = sim.free_enemy_spawns();
    sim.kill_enemy(0);
    sim.tick(&idle(), DT);
    let after_death = sim.free_enemy_spawns();

    assert_eq!(before, [0, 1]);
    assert_eq!(while_occupied, [1]);
    assert_eq!(after_death, [0, 1]);
}

#[test]
fn a_marker_within_a_capsule_width_of_a_character_is_not_free() {
    let mut arena = (*arena_with(
        &[],
        Vec3::ZERO,
        &[
            Vec3::new(0.55, 0.0, 0.0),
            Vec3::new(0.9, 0.0, 0.0),
            Vec3::new(-8.0, 0.0, 4.0),
            Vec3::new(-8.5, 0.0, 4.0),
            Vec3::new(-8.0, 5.0, 4.0),
        ],
        &[AHEAD],
    ))
    .clone();
    arena.dummy_spawns = vec![Vec3::new(-8.0, 0.0, 4.0)];
    let sim = SearchlightSim::with_start(Arc::new(arena), config(), Start::Empty);

    let free = sim.free_enemy_spawns();

    // 0.55 m from the player and 0.0 and 0.5 m from the dummy are touching; 0.9 m is not,
    // and a marker high above the dummy still counts as on it.
    assert_eq!(free, [1]);
}

#[test]
fn spawn_enemy_refuses_an_occupied_or_unknown_marker() {
    let mut sim = empty_sim(&[Vec3::new(0.0, 0.0, 10.0)]);

    let unknown = sim.spawn_enemy(1, Grade::Experienced);
    let first = sim.spawn_enemy(0, Grade::Experienced);
    let occupied = sim.spawn_enemy(0, Grade::Experienced);

    assert_eq!(unknown, Err(SpawnError::UnknownMarker { marker: 1 }));
    assert_eq!(first, Ok(()));
    assert_eq!(occupied, Err(SpawnError::OccupiedMarker { marker: 0 }));
    assert_eq!(sim.enemy_count(), 1);
}

#[test]
fn with_start_at_markers_matches_start() {
    let arena = arena_with(
        &[],
        Vec3::ZERO,
        &[Vec3::new(0.0, 0.0, 10.0), Vec3::new(3.0, 0.0, 10.0)],
        &[AHEAD],
    );

    let with = SearchlightSim::with_start(arena.clone(), config(), Start::AtMarkers);
    let plain = SearchlightSim::start(arena, config());

    assert_eq!(with.enemy_count(), 2);
    assert_eq!(with.enemies_alive(), 2);
    assert_eq!(with.enemy_state(1), plain.enemy_state(1));
    assert_eq!(with.free_enemy_spawns(), plain.free_enemy_spawns());
    assert_eq!(with.kills(), 0);
}

#[test]
fn kills_counts_player_kills_and_resets_on_restart() {
    let mut sim = empty_sim(&[Vec3::new(-3.0, 0.0, 10.0), Vec3::new(3.0, 0.0, 10.0)]);
    sim.spawn_enemy(0, Grade::Experienced).expect("free");
    sim.spawn_enemy(1, Grade::Experienced).expect("free");
    let none = sim.kills();

    sim.kill_enemy(0);
    let one = sim.kills();
    sim.kill_enemy(1);
    let two = sim.kills();
    sim.tick(&idle(), DT);
    let after_removal = sim.kills();
    sim.kill_player();
    sim.tick(&restart(), DT);

    assert_eq!((none, one, two, after_removal), (0, 1, 2, 2));
    assert_eq!(sim.kills(), 0);
    assert_eq!(sim.enemy_count(), 0);
    assert_eq!(sim.enemies_alive(), 0);
}

#[test]
fn an_empty_start_survives_restart() {
    let mut sim = empty_sim(&[Vec3::new(-3.0, 0.0, 10.0), Vec3::new(3.0, 0.0, 10.0)]);
    sim.spawn_enemy(0, Grade::Experienced).expect("free");
    sim.kill_player();

    sim.tick(&restart(), DT);

    assert!(!sim.player_body().is_dead());
    assert_eq!(sim.enemy_count(), 0);
    assert_eq!(sim.free_enemy_spawns(), [0, 1]);
    assert_eq!(sim.spawn_enemy(0, Grade::Experienced), Ok(()));
    assert_eq!(sim.enemy_count(), 1);
}

#[test]
fn a_restart_of_an_at_markers_sim_brings_the_enemies_back() {
    let arena = arena_with(&[], Vec3::ZERO, &[Vec3::new(0.0, 0.0, 10.0)], &[AHEAD]);
    let mut sim = SearchlightSim::with_start(arena, config(), Start::AtMarkers);
    sim.kill_enemy(0);
    sim.tick(&idle(), DT);
    assert_eq!(sim.enemies_alive(), 0);
    sim.kill_player();

    sim.tick(&restart(), DT);

    assert_eq!(sim.enemies_alive(), 1);
    assert_eq!(sim.kills(), 0);
}

#[test]
fn a_hit_on_a_dummy_is_not_a_kill() {
    let mut arena = (*arena_with(&[], Vec3::ZERO, &[], &[])).clone();
    arena.dummy_spawns = vec![Vec3::new(0.0, 0.0, 10.0)];
    let mut config = config();
    set_round_damage(&mut config, 1_000);
    let mut sim = SearchlightSim::with_start(Arc::new(arena), config, Start::AtMarkers);

    let feedback = run_until_hit(&mut sim, &pull());

    assert_eq!(hits(feedback), [0]);
    assert!(sim.dummy_body(0).expect("a dummy").is_dead());
    assert_eq!(sim.kills(), 0);
}

#[test]
fn a_non_lethal_hit_on_an_enemy_is_not_a_kill_and_the_lethal_one_is() {
    let mut sim = empty_sim(&[Vec3::new(0.0, 0.0, 10.0)]);
    sim.spawn_enemy(0, Grade::Experienced).expect("free");
    // The 3-tick cooldown allows the second pull on tick 3; each round lands the tick
    // after its pull, and two 30-damage head hits kill.
    let mut kills_after = Vec::new();
    for tick in 0..5 {
        sim.tick(
            &if tick == 0 || tick == 3 {
                pull()
            } else {
                idle()
            },
            DT,
        );
        kills_after.push(sim.kills());
        if tick == 0 {
            assert!(!sim.enemy_body(0).expect("an enemy").is_dead());
            assert_eq!(sim.enemies_alive(), 1);
        }
    }

    assert_eq!(kills_after, [0, 0, 0, 0, 1]);
    assert_eq!(sim.enemies_alive(), 0);
    assert_eq!(sim.enemy_count(), 1);
}

#[test]
fn a_dead_enemy_is_counted_once_however_long_it_lies() {
    let mut sim = empty_sim(&[Vec3::new(0.0, 0.0, 10.0)]);
    sim.spawn_enemy(0, Grade::Experienced).expect("free");

    sim.kill_enemy(0);
    for _ in 0..5 {
        sim.tick(&idle(), DT);
    }

    assert_eq!(sim.kills(), 1);
}
