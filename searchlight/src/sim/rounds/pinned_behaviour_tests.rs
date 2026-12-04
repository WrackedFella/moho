use crate::sim::*;
use crate::test_support::{DT, arena_with, flat_floor, mag, rifle_from, test_config};

fn assert_close(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() < 1e-5,
        "expected {expected}, got {actual}"
    );
}

fn draws(seed: u64) -> [u32; 4] {
    let mut rng = SimRng::new(seed, SPREAD_STREAM);
    std::array::from_fn(|_| (next_signed(&mut rng) * 2f32.powi(23) + 2f32.powi(23)) as u32)
}

#[test]
fn spread_signed_draws_for_seed_7_are_pinned() {
    // Top 24 bits of the first four draws are 11041070, 1582717, 8475421, 1962916,
    // mapped to [-1, 1) as k / 2^24 * 2 - 1 (re-derived outside Rust).
    assert_eq!(draws(7), [11_041_070, 1_582_717, 8_475_421, 1_962_916]);
    let mut rng = SimRng::new(7, SPREAD_STREAM);
    assert_close(next_signed(&mut rng), 0.316_198);
    assert_close(next_signed(&mut rng), -0.811_325);
    assert_close(next_signed(&mut rng), 0.010_348);
    assert_close(next_signed(&mut rng), -0.766_002);
}

#[test]
fn different_seeds_draw_different_spread() {
    assert_eq!(draws(0), [7_626_714, 13_892_238, 15_447_443, 11_324_399]);
    assert_ne!(draws(7), draws(0));
}

#[test]
fn the_default_enemy_seed_is_zero() {
    assert_eq!(EnemyTuning::default().seed, 0);
}

#[test]
fn a_zero_aim_error_never_moves_the_aim() {
    let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
    config.enemy.aim_error = 0.0;
    config.enemy.seed = 7;
    let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
    let before = sim.rng.clone();

    let aimed = sim.with_spread(Vec3::new(0.0, 0.0, 5.0), sim.enemy.aim_error);

    assert!(aimed.abs_diff_eq(Vec3::Z, 1e-6), "{aimed:?}");
    assert_ne!(sim.rng, before, "the draws are still consumed");
}

#[test]
fn nearest_waypoint_picks_the_closest_on_the_ground_and_faces_it() {
    let spawn = Vec3::new(2.0, 0.0, 10.0);
    let route = [Vec3::new(5.0, 7.0, 14.0), Vec3::new(2.0, 0.0, -10.0)];

    let (index, yaw) = nearest_waypoint(spawn, &route);

    assert_eq!(index, 0);
    assert_close(yaw, 3.0_f32.atan2(4.0));
}

#[test]
fn nearest_waypoint_prefers_a_later_waypoint_when_it_is_closer() {
    let spawn = Vec3::new(-4.0, 0.0, -6.0);
    let route = [Vec3::new(20.0, 0.0, 20.0), Vec3::new(-4.0, 0.0, -9.0)];

    let (index, yaw) = nearest_waypoint(spawn, &route);

    assert_eq!(index, 1);
    assert_close(yaw, std::f32::consts::PI);
}

#[test]
fn spread_turns_the_aim_by_the_next_two_draws_across_and_up() {
    let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
    config.enemy.aim_error = 0.5;
    config.enemy.seed = 7;
    let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);

    let aimed = sim.with_spread(Vec3::new(0.0, 0.0, 5.0), sim.enemy.aim_error);

    // Facing +Z the right-hand axis is -X and up is +Y.
    assert!(
        aimed.abs_diff_eq(Vec3::new(-0.158_099, -0.405_663, 1.0), 1e-5),
        "{aimed:?}"
    );
}

#[test]
fn the_sim_reports_the_configured_maximum_health() {
    let config = test_config(rifle_from(mag(30, 30)), vec![]);
    let sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);

    assert_eq!(sim.player_max_health(), 100);
}

#[test]
fn enemies_are_counted_and_indexed_after_the_dummies() {
    let mut arena = (*arena_with(
        &[],
        Vec3::new(0.0, 0.0, -10.0),
        &[Vec3::new(5.0, 0.0, 5.0), Vec3::new(8.0, 0.0, 5.0)],
        &[Vec3::new(10.0, 0.0, 10.0)],
    ))
    .clone();
    arena.dummy_spawns = vec![Vec3::new(-10.0, 0.0, -10.0)];
    let config = test_config(rifle_from(mag(30, 30)), vec![]);

    let sim = SearchlightSim::start(Arc::new(arena), config);

    assert_eq!(sim.enemy_count(), 2);
    assert!(sim.dummy_body(0).is_some());
    assert!(sim.enemy_body(0).is_some());
    assert!(sim.enemy_body(1).is_some());
    assert!(sim.enemy_body(2).is_none());
    assert!(sim.enemy_state(1).is_some());
    assert!(sim.enemy_state(2).is_none());
}

#[test]
fn a_sim_without_enemies_has_none() {
    let config = test_config(rifle_from(mag(30, 30)), vec![]);
    let sim = SearchlightSim::new(
        flat_floor(),
        Vec3::ZERO,
        &[Vec3::new(3.0, 0.0, 3.0), Vec3::new(6.0, 0.0, 3.0)],
        config,
    );

    assert_eq!(sim.enemy_count(), 0);
}

#[test]
fn an_enemy_shoots_from_its_eye_through_a_gap_only_that_height_clears() {
    // A low wall under a lintel leaves a slot from 1.2 m to 1.8 m; the eye ray crosses it
    // at about 1.65 m, while eyes lower or higher than the configured one are blocked.
    let low = (Vec3::new(-8.0, 0.0, 5.0), Vec3::new(8.0, 1.2, 5.5));
    let lintel = (Vec3::new(-8.0, 1.8, 5.0), Vec3::new(8.0, 4.0, 5.5));
    let arena = arena_with(
        &[low, lintel],
        Vec3::ZERO,
        &[Vec3::new(0.0, 0.0, 10.0)],
        &[Vec3::new(0.0, 0.0, 6.0)],
    );
    let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
    crate::test_support::set_eye_above_centre(&mut config, 0.72);
    let mut sim = SearchlightSim::start(arena, config);

    let mut feedback = Vec::new();
    for _ in 0..3 {
        sim.tick(&SearchlightCommand::default(), DT);
        feedback.extend(sim.drain_feedback());
    }

    let hits: Vec<Vec3> = feedback
        .iter()
        .filter_map(|fb| match fb {
            Feedback::PlayerHit { from, .. } => Some(*from),
            _ => None,
        })
        .collect();
    let eye = sim.enemy_state(0).expect("alive").position + Vec3::Y * 0.72;
    assert_eq!(hits.len(), 1, "{feedback:?}");
    assert!(hits[0].abs_diff_eq(eye, 1e-4), "{:?} vs {eye:?}", hits[0]);
}
