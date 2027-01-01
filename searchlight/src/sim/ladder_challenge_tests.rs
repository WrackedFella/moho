//! Ladders at the edges of the rules: a player too slow to make a millimetre a tick, and a
//! ladder that faces along no axis the tower tests use.

use std::f32::consts::{FRAC_PI_2, PI};

use super::test_fixtures::*;
use super::*;
use crate::ladder::Ladder;
use crate::test_support::{DT, arena_with, carrying, test_config, with_ladders};

fn feet(sim: &SearchlightSim) -> Vec3 {
    feet_of(sim.character_body(), &sim.player())
}

/// Ticks `sim` on `command` until `done`.
///
/// # Panics
/// If `done` is still false after `limit` ticks, saying what `what` waited for.
fn until(
    sim: &mut SearchlightSim,
    command: &SearchlightCommand,
    limit: usize,
    what: &str,
    done: impl Fn(&SearchlightSim) -> bool,
) {
    for _ in 0..limit {
        sim.tick(command, DT);
        if done(sim) {
            return;
        }
    }
    panic!("{what}: not within {limit} ticks, feet at {:?}", feet(sim));
}

fn forward(amount: f32) -> SearchlightCommand {
    moving(amount, 0.0, None, false)
}

#[test]
fn a_slow_but_moving_player_gets_on_and_reaches_the_rung() {
    // The tower of the ladder tests: front face z = 5, climb line z = 4.45.
    let tower = (Vec3::new(-2.0, 0.0, 5.0), Vec3::new(2.0, 4.0, 9.0));
    let player = Vec3::new(0.0, 0.0, 3.9);
    let ladder = Ladder::new(Vec3::new(0.0, 0.0, 5.0), Vec3::NEG_Z, 4.0).expect("a ladder");
    let mut config = test_config(rifle_with(30), vec![]);
    config.carry.player.slowed_scale = 0.03;
    let arena = with_ladders(arena_with(&[tower], player, &[], &[]), &[ladder]);
    let mut sim = SearchlightSim::with_start(arena, carrying(config, 25.0), Start::Empty);
    hold(&mut sim, &idle(), SETTLE_TICKS);
    assert_eq!(
        sim.ladder_in_reach(),
        Some(0),
        "a slow player is offered it"
    );

    sim.tick(&using(), DT);
    for tick in 0..1500 {
        sim.tick(&idle(), DT);
        assert_eq!(sim.on_ladder(), Some(0), "let go on tick {tick}");
    }

    assert!(
        (feet(&sim).z - 4.45).abs() < 0.05,
        "never reached the climb line: {:?}",
        feet(&sim)
    );
    let before = feet(&sim).y;
    hold(&mut sim, &forward(1.0), 120);
    assert_eq!(sim.on_ladder(), Some(0));
    assert!(
        feet(&sim).y - before > 0.05,
        "the slow climb went nowhere: {before} to {}",
        feet(&sim).y
    );
}

#[test]
fn a_ladder_facing_west_on_a_raised_floor_climbs_up_and_down() {
    let foot = Vec3::new(4.0, 0.5, -3.0);
    let raised_floor = (Vec3::new(-6.0, 0.0, -9.0), Vec3::new(10.0, 0.5, 3.0));
    let tower = (Vec3::new(4.0, 0.0, -5.0), Vec3::new(8.0, 3.5, -1.0));
    let ladder = Ladder::new(foot, Vec3::NEG_X, 3.0).expect("a ladder");
    let player = foot + Vec3::NEG_X * 0.9;
    let arena = with_ladders(
        arena_with(&[raised_floor, tower], player, &[], &[]),
        &[ladder],
    );
    let mut sim =
        SearchlightSim::with_start(arena, test_config(rifle_with(30), vec![]), Start::Empty);
    hold(&mut sim, &idle(), SETTLE_TICKS);
    sim.tick(&turning(FRAC_PI_2, 0.0), DT);
    hold(&mut sim, &idle(), 2);
    assert_eq!(sim.ladder_in_reach(), Some(0), "offered at the bottom");

    sim.tick(&using(), DT);
    assert_eq!(sim.on_ladder(), Some(0), "F got on at the bottom");
    hold(&mut sim, &idle(), 180);
    until(&mut sim, &forward(1.0), 900, "stepping off the top", |s| {
        s.on_ladder().is_none()
    });
    hold(&mut sim, &idle(), 60);

    let top = feet(&sim);
    assert!(
        sim.player().grounded,
        "not standing on the platform: {top:?}"
    );
    assert!(
        (top.y - 3.5).abs() < 0.05,
        "not at the platform's height: {top:?}"
    );
    assert!(top.x > 4.3 && top.x < 7.7, "not on the platform: {top:?}");
    assert!((top.z + 3.0).abs() < 0.1, "off the ladder's line: {top:?}");

    sim.tick(&turning(PI, -1.0), DT);
    hold(&mut sim, &idle(), 2);
    assert_eq!(sim.ladder_in_reach(), Some(0), "offered at the top");
    sim.tick(&using(), DT);
    assert_eq!(sim.on_ladder(), Some(0), "F got on at the top");
    hold(&mut sim, &idle(), 180);
    until(&mut sim, &forward(-1.0), 900, "climbing down", |s| {
        s.on_ladder().is_none()
    });
    hold(&mut sim, &idle(), 60);

    let floor = feet(&sim);
    assert!(
        sim.player().grounded,
        "not standing on the floor: {floor:?}"
    );
    assert!(sim.is_standing());
    assert!(
        (floor.y - 0.5).abs() < 0.05,
        "not at the floor's height: {floor:?}"
    );
    assert!(
        (floor.x - 3.45).abs() < 0.15 && (floor.z + 3.0).abs() < 0.1,
        "not at the foot of the ladder: {floor:?}"
    );
}
