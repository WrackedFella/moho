//! Ladders at the edges of the rules: a player too slow to make a millimetre a tick, and a
//! ladder that faces along no axis the tower tests use.

use std::f32::consts::{FRAC_PI_2, PI};

use super::test_fixtures::*;
use super::*;
use crate::ladder::Ladder;
use crate::test_support::{
    DT, arena_with, arena_with_controls, carrying, test_config, with_ladders,
};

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

#[test]
fn a_character_on_the_climb_line_makes_the_climber_give_up_and_stand_on_the_floor() {
    let tower = (Vec3::new(-2.0, 0.0, 5.0), Vec3::new(2.0, 4.0, 9.0));
    let player = Vec3::new(0.0, 0.0, 3.0);
    let in_the_way = Vec3::new(0.0, 0.0, 4.6);
    let ladder = Ladder::new(Vec3::new(0.0, 0.0, 5.0), Vec3::NEG_Z, 4.0).expect("a ladder");
    let mut config = test_config(rifle_with(30), vec![]);
    config.enemy.sight_range = 0.1;
    config.enemy.patrol_speed = 0.0;
    // The character's hull keeps the player well back from the line, beyond the shipped reach.
    config.ladder.reach = 1.6;
    let route = [Vec3::new(0.0, 0.0, -10.0)];
    let arena = with_ladders(
        arena_with(&[tower], player, &[in_the_way], &route),
        &[ladder],
    );
    let mut sim = SearchlightSim::with_start(arena, config, Start::Empty);
    sim.spawn_enemy(0, Grade::Rookie).expect("room for it");
    hold(&mut sim, &idle(), SETTLE_TICKS);
    until(&mut sim, &forward(1.0), 300, "walking up to it", |s| {
        feet(s).z >= 3.7
    });
    hold(&mut sim, &idle(), SETTLE_TICKS);
    assert_eq!(
        sim.ladder_in_reach(),
        Some(0),
        "a character does not stop the offer"
    );

    sim.tick(&using(), DT);
    assert_eq!(sim.on_ladder(), Some(0), "F got on");
    for tick in 0..10 {
        sim.tick(&idle(), DT);
        assert_eq!(sim.on_ladder(), Some(0), "gave up early, on tick {tick}");
    }
    until(&mut sim, &idle(), 10, "giving up", |s| {
        s.on_ladder().is_none()
    });
    hold(&mut sim, &idle(), 30);

    let after = feet(&sim);
    assert!(sim.player().grounded, "not on the floor: {after:?}");
    assert!(sim.is_standing());
    assert!(after.y.abs() < 0.02, "left the floor: {after:?}");
    assert!(after.z < 4.2, "got past the character: {after:?}");
}

/// The ladder of a tower beside the player, with every view counting as looking at it, so what
/// a use press names is down to the order of the targets alone.
fn ladder_to_the_left_of_the_player(
    enemies: &[Vec3],
    controls: &[(Vec3, Vec3)],
) -> (Arc<Arena>, SimConfig) {
    let wall = (Vec3::new(-3.0, 0.0, -1.0), Vec3::new(-1.0, 4.0, 2.0));
    let ladder = Ladder::new(Vec3::new(-1.0, 0.0, 0.5), Vec3::X, 4.0).expect("a ladder");
    let mut config = loot_config(two_magazines());
    config.ladder.view_cos = -1.0;
    let route = [Vec3::new(0.0, 0.0, 10.0)];
    let arena = arena_with_controls(&[wall], Vec3::ZERO, enemies, &route, controls);
    (with_ladders(arena, &[ladder]), config)
}

#[test]
fn a_body_in_view_is_the_use_target_over_a_ladder_in_reach() {
    let (arena, config) = ladder_to_the_left_of_the_player(&[BODY_AT], &[]);
    let mut sim = SearchlightSim::start(arena, config);
    sim.tick(&idle(), DT);
    sim.kill_enemy(0);
    sim.tick(&idle(), DT);
    look_down_at_the_body(&mut sim);
    hold(&mut sim, &idle(), 2);

    assert_eq!(sim.ladder_in_reach(), Some(0), "the ladder is in reach");
    assert_eq!(sim.body_in_view(), Some(0), "the body is in view");
    assert_eq!(sim.use_target(), Some(UseTarget::Body(0)));
}

#[test]
fn a_control_in_view_is_the_use_target_over_a_ladder_in_reach() {
    let (arena, config) = ladder_to_the_left_of_the_player(&[], &[post_at(1.0)]);
    let mut sim = SearchlightSim::start(arena, config);
    hold(&mut sim, &idle(), 3);

    assert_eq!(sim.ladder_in_reach(), Some(0), "the ladder is in reach");
    assert_eq!(sim.control_in_reach(), Some(0), "the post is in reach");
    assert_eq!(sim.use_target(), Some(UseTarget::Control(0)));
}
