//! The walk level on the command: it holds any move to the walk speed, masks sprint everywhere
//! the tick reads it, and drains no stamina.
//!
//! The test config's gaits are a 2.3 m/s walk, a 4 m/s jog and a 7 m/s sprint, with a 5 s pool.

use super::test_fixtures::*;
use super::*;
use crate::test_support::{DT, long_floor, test_config};

const WALK: f32 = 2.3;
const JOG: f32 = 4.0;
const SPRINT: f32 = 7.0;
const POOL: f32 = 5.0;

/// A standing player at (10, 0, 10) on the long floor: clear of its edges, and off the origin
/// where a back-and-left run hits a contact artifact of the hull against the floor.
fn clear_floor_sim() -> SearchlightSim {
    let config = test_config(rifle_with(5), vec![]);
    SearchlightSim::new(long_floor(), Vec3::new(10.0, 0.0, 10.0), &[], config)
}

/// Holding `forward` and `right` with `sprint` held and Walk on.
fn walking(forward: f32, right: f32, sprint: bool) -> SearchlightCommand {
    SearchlightCommand {
        walk: true,
        ..moving(forward, right, None, sprint)
    }
}

#[test]
fn walk_moves_at_the_walk_speed_forward_sideways_and_diagonally() {
    for (forward, right) in [(1.0, 0.0), (0.0, 1.0), (0.0, -1.0), (1.0, 1.0), (1.0, -1.0)] {
        let mut walker = clear_floor_sim();
        let mut jogger = clear_floor_sim();

        hold(&mut walker, &walking(forward, right, false), 60);
        hold(&mut jogger, &moving(forward, right, None, false), 60);

        assert!(
            (ground_speed(&walker) - WALK).abs() < 0.1,
            "({forward}, {right}): the {WALK} m/s walk speed, got {}",
            ground_speed(&walker)
        );
        assert!(
            (ground_speed(&jogger) - JOG).abs() < 0.1,
            "({forward}, {right}): without Walk it is the {JOG} m/s jog, got {}",
            ground_speed(&jogger)
        );
        assert_eq!(
            walker.stamina(),
            POOL,
            "({forward}, {right}): walking drained"
        );
    }
}

#[test]
fn sprint_held_while_walking_walks_and_drains_no_stamina() {
    for (forward, right) in [(1.0, 0.0), (0.0, 1.0), (1.0, 1.0), (1.0, -1.0)] {
        let mut walker = clear_floor_sim();

        hold(&mut walker, &walking(forward, right, true), 60);

        assert!(
            (ground_speed(&walker) - WALK).abs() < 0.1,
            "({forward}, {right}): sprint does nothing while walking, got {}",
            ground_speed(&walker)
        );
        assert_eq!(
            walker.stamina(),
            POOL,
            "({forward}, {right}): stamina drained"
        );
    }
}

#[test]
fn sprint_still_held_when_walk_ends_sprints() {
    let mut sim = clear_floor_sim();
    hold(&mut sim, &walking(1.0, 0.0, true), 60);
    assert!((ground_speed(&sim) - WALK).abs() < 0.1, "walking first");

    hold(&mut sim, &moving(1.0, 0.0, None, true), 60);

    assert!(
        (ground_speed(&sim) - SPRINT).abs() < 0.1,
        "the held sprint takes over at {SPRINT} m/s, got {}",
        ground_speed(&sim)
    );
    assert!(
        sim.stamina() < POOL - 0.5,
        "sprinting drains the pool, got {}",
        sim.stamina()
    );
}

#[test]
fn a_sprint_press_while_walking_leaves_a_crouched_player_crouched() {
    let mut sim = crouched_on(long_floor());

    hold(&mut sim, &walking(1.0, 0.0, true), 60);

    assert_eq!(
        sim.player().stance,
        moho_physics::Stance::Crouch,
        "a masked sprint is no press, so it does not stand the player up"
    );
    assert_eq!(sim.stamina(), POOL, "nothing drained");

    hold(
        &mut sim,
        &moving(1.0, 0.0, None, true),
        CROUCH_TICKS + SETTLE_TICKS + 60,
    );

    assert_eq!(
        sim.player().stance,
        moho_physics::Stance::Stand,
        "the held sprint acts as a fresh press when Walk ends"
    );
    assert!(
        (ground_speed(&sim) - SPRINT).abs() < 0.1,
        "then it sprints, got {}",
        ground_speed(&sim)
    );
}

#[test]
fn a_sprint_held_while_dead_and_walking_is_a_fresh_press_once_walk_ends() {
    let mut sim = crouched_on(long_floor());
    sim.kill_player();
    let restart_walking = SearchlightCommand {
        restart: true,
        ..walking(0.0, 0.0, true)
    };
    sim.tick(&restart_walking, DT);
    assert!(sim.is_standing(), "the restart stood the player up");

    let crouch_with_sprint_held = SearchlightCommand {
        crouch: true,
        sprint: true,
        ..SearchlightCommand::default()
    };
    sim.tick(&crouch_with_sprint_held, DT);
    hold(
        &mut sim,
        &SearchlightCommand {
            sprint: true,
            ..SearchlightCommand::default()
        },
        CROUCH_TICKS + SETTLE_TICKS,
    );

    assert_eq!(
        sim.player().stance,
        moho_physics::Stance::Stand,
        "the sprint held through the dead walking tick was masked, so it presses afresh"
    );
}

#[test]
fn a_crouched_walk_is_scaled_by_the_stance() {
    let mut sim = crouched_on(long_floor());

    hold(&mut sim, &walking(1.0, 0.0, false), 60);

    assert!(
        (ground_speed(&sim) - WALK / 2.0).abs() < 0.1,
        "half of the {WALK} m/s walk speed, got {}",
        ground_speed(&sim)
    );
}
