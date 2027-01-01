//! The player on a ladder: getting on, climbing and leaving it on the command.
//!
//! The ladders stand against a tower whose front face is the plane z = 5, facing -Z: its foot is
//! (0, 0, 5) and its climb line, 0.55 m out from the rungs, is z = 4.45. A player at the bottom
//! stands in front of it looking along +Z; one at the top stands on the platform looking back
//! along -Z, down at the rungs below the edge. The numbers are the design's: a climb speed of
//! 1.5 m/s, feet 1 m under the platform on the highest rung, a landing 0.5 m past the edge and a
//! reach of 1.2 m.

use std::f32::consts::{FRAC_PI_2, PI};

use super::test_fixtures::*;
use super::*;
use crate::ladder::Ladder;
use crate::test_support::{DT, arena_with, carrying, test_config, with_ladders};

/// The floor point under the rungs, and the way the ladder faces.
const FOOT: Vec3 = Vec3::new(0.0, 0.0, 5.0);
const OUT: Vec3 = Vec3::NEG_Z;
/// Where the climber's centre line stands on the climb line, along z.
const LINE_Z: f32 = 4.45;
/// Metres a second along the ladder before the player's movement speed scales it.
const CLIMB_SPEED: f32 = 1.5;
/// Metres the feet rest below the platform on the highest rung.
const TOP_REST: f32 = 1.0;
/// The tall ladder to a clear platform, and the short one the parkour level blocks.
const CLEAR: f32 = 4.0;
const SHORT: f32 = 2.5;
/// A player at the foot of the ladder, 1.1 m from the rungs and facing them.
const AT_BOTTOM: Vec3 = Vec3::new(0.0, 0.0, 3.9);
/// Ticks getting on takes at most, with room to spare.
const GET_ON_TICKS: usize = 180;
/// Ticks a climb to the top takes at most.
const CLIMB_TICKS: usize = 600;

fn ladder(height: f32) -> Ladder {
    Ladder::new(FOOT, OUT, height).expect("a tall level ladder")
}

/// The tower the ladder leans on: a block `height` tall whose front face is z = 5.
fn tower(height: f32) -> (Vec3, Vec3) {
    (Vec3::new(-2.0, 0.0, 5.0), Vec3::new(2.0, height, 9.0))
}

/// A player standing on the tower's platform 0.6 m back from its edge.
fn at_top(height: f32) -> Vec3 {
    Vec3::new(0.0, height, 5.6)
}

/// A sim on `boxes` with one ladder `height` tall at [`FOOT`], the player on the floor point
/// `player` and settled.
fn ladder_sim_in(
    boxes: &[(Vec3, Vec3)],
    height: f32,
    player: Vec3,
    config: SimConfig,
) -> SearchlightSim {
    let arena = with_ladders(arena_with(boxes, player, &[], &[]), &[ladder(height)]);
    let mut sim = SearchlightSim::with_start(arena, config, Start::Empty);
    hold(&mut sim, &idle(), SETTLE_TICKS);
    sim
}

fn config() -> SimConfig {
    test_config(rifle_with(30), vec![])
}

fn ladder_sim(height: f32, player: Vec3) -> SearchlightSim {
    ladder_sim_in(&[tower(height)], height, player, config())
}

/// Turns the player `yaw` and `pitch` from where it faces and lets the turn settle.
fn looking(mut sim: SearchlightSim, yaw: f32, pitch: f32) -> SearchlightSim {
    sim.tick(&turning(yaw, pitch), DT);
    hold(&mut sim, &idle(), 2);
    sim
}

/// A player at the bottom of a ladder `height` tall, facing the rungs.
fn at_the_bottom(height: f32) -> SearchlightSim {
    ladder_sim(height, AT_BOTTOM)
}

/// A player on the platform of a ladder `height` tall, looking down at the top of it.
fn at_the_top_of(height: f32) -> SearchlightSim {
    looking(ladder_sim(height, at_top(height)), PI, -1.0)
}

/// The point the player's feet stand on.
fn feet(sim: &SearchlightSim) -> Vec3 {
    feet_of(sim.character_body(), &sim.player())
}

/// Holding `forward` and nothing else.
fn climbing(forward: f32) -> SearchlightCommand {
    moving(forward, 0.0, None, false)
}

/// Pressing use while holding `forward`.
fn using_while(forward: f32) -> SearchlightCommand {
    SearchlightCommand {
        use_pressed: true,
        ..climbing(forward)
    }
}

/// Ticks `sim` on `command` until `done`, returning the ticks it took.
///
/// # Panics
/// If `done` is still false after `limit` ticks, saying what `what` waited for.
fn until(
    sim: &mut SearchlightSim,
    command: &SearchlightCommand,
    limit: usize,
    what: &str,
    done: impl Fn(&SearchlightSim) -> bool,
) -> usize {
    for tick in 1..=limit {
        sim.tick(command, DT);
        if done(sim) {
            return tick;
        }
    }
    panic!("{what}: not within {limit} ticks, feet at {:?}", feet(sim));
}

/// Presses use once and lets the getting on finish, asserting the player is on the ladder.
fn get_on(sim: &mut SearchlightSim) {
    sim.tick(&using(), DT);
    assert_eq!(
        sim.on_ladder(),
        Some(0),
        "the use press did not put the player on the ladder"
    );
    hold(sim, &idle(), GET_ON_TICKS);
    assert_eq!(sim.on_ladder(), Some(0), "the player left while getting on");
}

/// A player on the tall ladder who has climbed to 2 m and stopped there.
fn halfway_up() -> SearchlightSim {
    let mut sim = at_the_bottom(CLEAR);
    get_on(&mut sim);
    until(
        &mut sim,
        &climbing(1.0),
        CLIMB_TICKS,
        "climbing to 2 m",
        |s| feet(s).y >= 2.0,
    );
    hold(&mut sim, &idle(), 10);
    assert_eq!(sim.on_ladder(), Some(0), "the player left while climbing");
    sim
}

fn assert_near(actual: f32, expected: f32, tolerance: f32, what: &str) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{what}: {actual}, not {expected} within {tolerance}"
    );
}

/// Asserts the player stands on the platform of a ladder `height` tall, at rest.
fn assert_on_the_platform(sim: &SearchlightSim, height: f32) {
    let feet = feet(sim);
    assert_eq!(sim.on_ladder(), None, "still on the ladder");
    assert!(sim.player().grounded, "not standing on anything");
    assert_near(feet.y, height, 0.05, "the feet's height");
    assert!(
        (5.3..5.8).contains(&feet.z),
        "not on the platform past its edge: {feet:?}"
    );
}

#[test]
fn f_at_either_end_gets_on_and_leaves_the_view_alone() {
    let ends = [
        ("bottom", looking(at_the_bottom(CLEAR), 0.3, 0.2), 0.0),
        (
            "top",
            looking(at_the_top_of(CLEAR), 0.3, 0.0),
            CLEAR - TOP_REST,
        ),
    ];

    for (end, mut sim, rest) in ends {
        let before = sim.player();
        assert_eq!(sim.ladder_in_reach(), Some(0), "{end}: no ladder offered");
        assert_eq!(
            sim.use_target(),
            Some(UseTarget::Ladder(0)),
            "{end}: the press would use nothing"
        );

        sim.tick(&using(), DT);
        hold(&mut sim, &idle(), GET_ON_TICKS);

        let after = sim.player();
        let feet = feet(&sim);
        assert_eq!(sim.on_ladder(), Some(0), "{end}: not on the ladder");
        assert_near(after.yaw, before.yaw, 1e-4, &format!("{end}: yaw"));
        assert_near(after.pitch, before.pitch, 1e-4, &format!("{end}: pitch"));
        assert_near(feet.x, 0.0, 0.1, &format!("{end}: feet x"));
        assert_near(feet.z, LINE_Z, 0.1, &format!("{end}: on the climb line"));
        assert_near(feet.y, rest, 0.1, &format!("{end}: on the rung"));
        assert_eq!(sim.ladder_in_reach(), None, "{end}: offered while on it");
        assert_eq!(sim.use_target(), None, "{end}: a prompt shows while on it");
    }
}

#[test]
fn forward_held_from_the_top_climbs_only_after_a_release() {
    let mut sim = at_the_top_of(CLEAR);

    sim.tick(&using_while(1.0), DT);
    hold(&mut sim, &climbing(1.0), CLIMB_TICKS);

    assert_eq!(
        sim.on_ladder(),
        Some(0),
        "the W held through the press stepped the player back off"
    );
    assert_near(
        feet(&sim).y,
        CLEAR - TOP_REST,
        0.15,
        "the feet stay on the highest rung",
    );

    hold(&mut sim, &idle(), 10);
    until(
        &mut sim,
        &climbing(1.0),
        CLIMB_TICKS,
        "W pressed again steps off",
        |s| s.on_ladder().is_none(),
    );
    hold(&mut sim, &idle(), 60);

    assert_on_the_platform(&sim, CLEAR);
}

#[test]
fn forward_held_at_the_bottom_climbs_straight_on() {
    let mut sim = at_the_bottom(CLEAR);

    sim.tick(&using_while(1.0), DT);
    hold(&mut sim, &climbing(1.0), 120);

    assert_eq!(sim.on_ladder(), Some(0));
    assert!(
        feet(&sim).y > 0.5,
        "the held W did not climb on: {:?}",
        feet(&sim)
    );
}

#[test]
fn a_wall_in_the_way_offers_no_ladder_and_the_press_does_nothing() {
    // A slab between the player and the rungs, and a beam across where the feet rest at the top.
    let slab = (Vec3::new(-1.0, 0.0, 4.5), Vec3::new(1.0, 2.5, 4.6));
    let beam = (
        Vec3::new(-1.0, CLEAR - 1.6, 4.0),
        Vec3::new(1.0, CLEAR - 0.2, 4.7),
    );
    let cases = [
        ("bottom", AT_BOTTOM, 0.0, 0.0, slab),
        ("top", at_top(CLEAR), PI, -1.0, beam),
    ];

    for (end, player, yaw, pitch, blocker) in cases {
        let free = looking(ladder_sim(CLEAR, player), yaw, pitch);
        let mut blocked = looking(
            ladder_sim_in(&[tower(CLEAR), blocker], CLEAR, player, config()),
            yaw,
            pitch,
        );
        let before = feet(&blocked);

        blocked.tick(&using(), DT);
        hold(&mut blocked, &idle(), 60);

        assert_eq!(
            free.ladder_in_reach(),
            Some(0),
            "{end}: without the blocker the ladder is offered"
        );
        assert_eq!(blocked.ladder_in_reach(), None, "{end}: offered through it");
        assert_eq!(blocked.use_target(), None, "{end}: a prompt shows");
        assert_eq!(blocked.on_ladder(), None, "{end}: the press got on");
        assert!(
            feet(&blocked).distance(before) < 0.01,
            "{end}: the player moved from {before:?} to {:?}",
            feet(&blocked)
        );
    }
}

#[test]
fn a_ladder_is_offered_only_to_a_standing_player_in_reach_who_looks_at_it() {
    let cases = [
        (
            "at the foot looking at the rungs",
            AT_BOTTOM,
            0.0,
            0.0,
            true,
        ),
        ("looking up the rungs", AT_BOTTOM, 0.0, 0.5, true),
        ("turned a little aside", AT_BOTTOM, 0.3, 0.0, true),
        ("facing away", AT_BOTTOM, PI, 0.0, false),
        ("facing along the wall", AT_BOTTOM, FRAC_PI_2, 0.0, false),
        ("looking at the sky", AT_BOTTOM, 0.0, 1.4, false),
        (
            "2 m from the rungs",
            Vec3::new(0.0, 0.0, 3.0),
            0.0,
            0.0,
            false,
        ),
        (
            "beside the tower",
            Vec3::new(3.0, 0.0, 3.9),
            0.0,
            0.0,
            false,
        ),
    ];

    for (why, player, yaw, pitch, offered) in cases {
        let sim = looking(ladder_sim(CLEAR, player), yaw, pitch);

        assert_eq!(
            sim.ladder_in_reach(),
            offered.then_some(0),
            "{why}: the ladder is {} offered",
            if offered { "not" } else { "wrongly" }
        );
    }
}

#[test]
fn a_crouched_player_is_offered_no_ladder() {
    let mut sim = at_the_bottom(CLEAR);
    assert_eq!(sim.ladder_in_reach(), Some(0), "standing, it is offered");

    sim.tick(&crouch_press(), DT);
    hold(&mut sim, &idle(), CROUCH_TICKS + SETTLE_TICKS);
    assert_eq!(sim.player().stance, moho_physics::Stance::Crouch);
    sim.tick(&using(), DT);

    assert_eq!(sim.ladder_in_reach(), None, "offered to a crouched player");
    assert_eq!(sim.on_ladder(), None, "a crouched player got on");
}

#[test]
fn forward_climbs_whatever_the_view() {
    let views = [
        ("at the rungs", 0.0, 0.0),
        ("straight down", 0.0, -1.5),
        ("away from the ladder", PI, 0.0),
    ];

    for (view, yaw, pitch) in views {
        let mut sim = at_the_bottom(CLEAR);
        get_on(&mut sim);
        sim.tick(&turning(yaw, pitch), DT);
        let before = feet(&sim);

        hold(&mut sim, &climbing(1.0), 60);

        let after = feet(&sim);
        assert_eq!(sim.on_ladder(), Some(0), "{view}: left the ladder");
        assert_near(
            after.y - before.y,
            CLIMB_SPEED,
            0.2,
            &format!("{view}: metres climbed in a second"),
        );
        assert_near(after.x, before.x, 0.05, &format!("{view}: drifted in x"));
        assert_near(after.z, before.z, 0.05, &format!("{view}: drifted in z"));
        assert_near(
            sim.player().pitch,
            pitch,
            1e-3,
            &format!("{view}: the view must still follow the look"),
        );
    }
}

#[test]
fn forward_past_the_top_stands_the_player_on_the_platform() {
    let mut sim = at_the_bottom(CLEAR);
    get_on(&mut sim);

    until(
        &mut sim,
        &climbing(1.0),
        CLIMB_TICKS,
        "stepping off the top",
        |s| s.on_ladder().is_none(),
    );
    assert!(
        sim.player().velocity.length() < 0.05,
        "leaving keeps the climb's velocity: {:?}",
        sim.player().velocity
    );
    hold(&mut sim, &idle(), 60);

    assert_on_the_platform(&sim, CLEAR);
}

#[test]
fn a_blocked_top_keeps_the_player_on_the_ladder() {
    let blockers = [
        (
            "a block on the platform",
            (
                Vec3::new(-1.0, SHORT, 5.0),
                Vec3::new(1.0, SHORT + 1.0, 6.5),
            ),
        ),
        (
            "a beam a metre over the platform",
            (
                Vec3::new(-1.0, SHORT + 1.0, 5.0),
                Vec3::new(1.0, SHORT + 1.2, 7.0),
            ),
        ),
        (
            "a ceiling",
            (
                Vec3::new(-3.0, SHORT + 1.7, 3.5),
                Vec3::new(3.0, SHORT + 2.2, 9.0),
            ),
        ),
    ];

    for (what, blocker) in blockers {
        let mut sim = ladder_sim_in(&[tower(SHORT), blocker], SHORT, AT_BOTTOM, config());
        get_on(&mut sim);

        hold(&mut sim, &climbing(1.0), CLIMB_TICKS);

        assert_eq!(sim.on_ladder(), Some(0), "{what}: the player left");
        assert!(
            sim.player().position.z < 5.0,
            "{what}: the player's centre got past the edge: {:?}",
            sim.player().position
        );
        assert!(
            feet(&sim).y < SHORT + 0.2,
            "{what}: the player rose past the platform: {:?}",
            feet(&sim)
        );

        hold(&mut sim, &idle(), GET_ON_TICKS);

        assert_eq!(sim.on_ladder(), Some(0), "{what}: let go after release");
        assert_near(
            feet(&sim).y,
            SHORT - TOP_REST,
            0.1,
            &format!("{what}: back on the highest rung"),
        );
        assert_near(
            feet(&sim).z,
            LINE_Z,
            0.1,
            &format!("{what}: back on the climb line"),
        );
    }
}

#[test]
fn back_to_the_floor_stands_the_player_on_it() {
    let mut sim = halfway_up();

    until(
        &mut sim,
        &climbing(-1.0),
        CLIMB_TICKS,
        "climbing down to the floor",
        |s| s.on_ladder().is_none(),
    );
    assert!(
        sim.player().velocity.length() < 0.05,
        "leaving keeps the climb's velocity: {:?}",
        sim.player().velocity
    );
    hold(&mut sim, &idle(), 60);

    assert_eq!(sim.on_ladder(), None);
    assert!(sim.player().grounded, "not standing on the floor");
    assert_near(feet(&sim).y, 0.0, 0.05, "the feet's height");
    assert_near(feet(&sim).z, LINE_Z, 0.15, "at the foot of the ladder");
}

#[test]
fn letting_go_falls_past_the_ladder() {
    for (key, press) in [("crouch", crouch_press()), ("F", using())] {
        let mut sim = halfway_up();
        let start = feet(&sim);

        sim.tick(&press, DT);

        assert_eq!(sim.on_ladder(), None, "{key}: still on the ladder");
        let mut height = feet(&sim).y;
        for tick in 0..240 {
            sim.tick(&idle(), DT);
            assert_eq!(sim.on_ladder(), None, "{key}: caught again on tick {tick}");
            assert!(
                feet(&sim).y <= height + 1e-3,
                "{key}: rose from {height} to {} on tick {tick}",
                feet(&sim).y
            );
            height = feet(&sim).y;
        }
        assert!(sim.player().grounded, "{key}: never reached the floor");
        assert_near(feet(&sim).y, 0.0, 0.05, &format!("{key}: the floor"));
        assert!(
            start.y > 1.5,
            "{key}: the player never climbed, so it fell from nowhere"
        );
        assert!(sim.is_standing(), "{key}: no longer standing");
        assert_eq!(sim.player_stance(), Posture::Standing, "{key}: wants to");
    }
}

#[test]
fn walking_into_a_ladder_stays_on_the_floor() {
    let mut sim = ladder_sim(CLEAR, Vec3::new(0.0, 0.0, 2.0));

    hold(&mut sim, &climbing(1.0), 300);

    assert_eq!(sim.on_ladder(), None, "walking alone caught the ladder");
    assert!(sim.player().grounded);
    assert_near(feet(&sim).y, 0.0, 0.05, "the feet's height");
    assert!(
        sim.player().position.z > 4.4 && sim.player().position.z < 5.0,
        "the player should be against the tower: {:?}",
        sim.player().position
    );
    assert_eq!(
        sim.ladder_in_reach(),
        Some(0),
        "the ladder is there to be offered, just not taken"
    );
}

#[test]
fn a_load_that_stops_movement_offers_no_ladder() {
    let mut loaded = ladder_sim_in(&[tower(CLEAR)], CLEAR, AT_BOTTOM, carrying(config(), 30.0));
    let free = at_the_bottom(CLEAR);
    let before = feet(&loaded);

    loaded.tick(&using(), DT);
    hold(&mut loaded, &idle(), 60);

    assert_eq!(free.ladder_in_reach(), Some(0), "unloaded, it is offered");
    assert_eq!(
        loaded.stat(Stat::MovementSpeed),
        0.0,
        "the load is too much"
    );
    assert_eq!(loaded.ladder_in_reach(), None, "offered to a loaded player");
    assert_eq!(loaded.use_target(), None, "a prompt shows");
    assert_eq!(loaded.on_ladder(), None, "a loaded player got on");
    assert!(feet(&loaded).distance(before) < 0.01, "the player moved");
}

/// Metres a player with `config` climbs in a second from the foot of the tall ladder.
fn climbed_in_a_second(config: SimConfig) -> f32 {
    let mut sim = ladder_sim_in(&[tower(CLEAR)], CLEAR, AT_BOTTOM, config);
    get_on(&mut sim);
    let before = feet(&sim).y;

    hold(&mut sim, &climbing(1.0), 60);

    feet(&sim).y - before
}

#[test]
fn a_load_slows_the_climb_by_its_movement_speed() {
    let free = climbed_in_a_second(config());
    let loaded = climbed_in_a_second(carrying(config(), 25.0));

    assert_near(free, CLIMB_SPEED, 0.2, "the unloaded climb");
    assert_near(loaded / free, 0.7, 0.05, "the loaded climb against it");
}

#[test]
fn ten_seconds_on_a_rung_do_not_drift() {
    let mut sim = halfway_up();
    let before = feet(&sim);

    hold(&mut sim, &idle(), 600);

    assert_eq!(sim.on_ladder(), Some(0), "the player let go");
    assert!(
        feet(&sim).distance(before) < 0.01,
        "drifted from {before:?} to {:?}",
        feet(&sim)
    );
}

/// The player's centre after each tick of a climb up and back down.
fn climb_path() -> Vec<Vec3> {
    let mut sim = at_the_bottom(CLEAR);
    let script = [
        (using(), 1),
        (idle(), 60),
        (climbing(1.0), 120),
        (idle(), 30),
        (climbing(-1.0), 60),
    ];
    let mut path = Vec::new();
    for (command, ticks) in script {
        for _ in 0..ticks {
            sim.tick(&command, DT);
            path.push(sim.player().position);
        }
    }
    path
}

#[test]
fn the_same_commands_climb_the_same_way_twice() {
    let first = climb_path();
    let second = climb_path();

    let highest = first.iter().map(|at| at.y).fold(f32::MIN, f32::max);
    assert!(
        highest > first[0].y + 2.5,
        "the script never climbed: highest centre {highest}"
    );
    assert_eq!(first, second);
}

#[test]
fn a_return_to_the_checkpoint_ends_the_climb() {
    let mut sim = halfway_up();
    let checkpoint = Vec3::new(0.0, 0.0, 2.0);

    sim.return_player_to(checkpoint, 0.0, 0.0);
    sim.tick(&idle(), DT);
    hold(&mut sim, &idle(), 60);

    assert_eq!(sim.on_ladder(), None, "still on the ladder");
    assert!(sim.player().grounded, "not standing");
    assert!(
        feet(&sim).distance(checkpoint) < 0.05,
        "not at the checkpoint: {:?}",
        feet(&sim)
    );
}

#[test]
fn a_restart_ends_the_climb_and_keeps_the_ladder() {
    let mut sim = halfway_up();

    sim.kill_player();
    sim.tick(&idle(), DT);
    sim.tick(&restart_now(), DT);
    hold(&mut sim, &idle(), SETTLE_TICKS);

    assert_eq!(sim.on_ladder(), None, "still on the ladder");
    assert_near(feet(&sim).y, 0.0, 0.05, "back on the floor");
    assert_eq!(
        sim.ladder_in_reach(),
        Some(0),
        "the restart lost the ladder"
    );
}

/// A sim whose player stands at the foot of a ladder with its back to the body of a dead enemy
/// lying 1.5 m in front of the climb line.
fn ladder_sim_with_a_body() -> SearchlightSim {
    let foot = Vec3::new(0.0, 0.0, -0.55);
    let face = (Vec3::new(-2.0, 0.0, -4.55), Vec3::new(2.0, CLEAR, -0.55));
    let arena = arena_with(
        &[face],
        Vec3::new(0.0, 0.0, 0.2),
        &[BODY_AT],
        &[Vec3::new(0.0, 0.0, 10.0)],
    );
    let ladder = Ladder::new(foot, Vec3::Z, CLEAR).expect("a tall level ladder");
    let arena = with_ladders(arena, &[ladder]);
    let mut sim = SearchlightSim::start(arena, loot_config(two_magazines()));
    sim.tick(&idle(), DT);
    sim.kill_enemy(0);
    sim.tick(&idle(), DT);
    sim.drain_feedback();
    looking(sim, PI, 0.0)
}

#[test]
fn the_press_that_lets_go_uses_nothing_else() {
    let mut twin = sim_with_a_body(loot_config(two_magazines()), &[]);
    look_down_at_the_body(&mut twin);
    let mut sim = ladder_sim_with_a_body();
    get_on(&mut sim);
    sim.tick(&turning(PI, 0.0), DT);
    look_down_at_the_body(&mut sim);

    let opened_on_the_floor = press_use(&mut twin);
    let opened_on_the_ladder = press_use(&mut sim);

    assert!(opened_on_the_floor, "the body is there to be opened");
    assert!(!opened_on_the_ladder, "the press that let go opened a body");
    assert_eq!(sim.looting(), None, "a body's screen is open");
    assert_eq!(sim.on_ladder(), None, "the press did not let go");
}
