//! Where the feet are: the player's eye and body, a spawn and every enemy stand on the floor, not
//! one collision skin above it.

use std::f32::consts::FRAC_PI_2;

use super::test_fixtures::*;
use super::*;
use crate::test_support::{DT, flat_floor};

/// How far from the floor (y = 0) a resting body's feet or eye may be, in metres. The engine's
/// measured rest gap is within 0.26 to 0.38 mm of the skin, so nothing tighter holds.
const TOLERANCE: f32 = 5e-4;

/// `sim`'s player, who has pressed `press` and been left to settle in the stance it asked for.
fn settled_after(sim: &mut SearchlightSim, press: &SearchlightCommand) {
    sim.tick(press, DT);
    hold(sim, &idle(), CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS);
}

/// The height of the player's feet over the floor at y = 0, as the game reads them.
fn feet_height(sim: &SearchlightSim) -> f32 {
    feet_of(&sim.body, &sim.player()).y
}

#[test]
fn the_players_eye_rests_at_its_authored_height_above_the_floor_in_every_stance() {
    let mut sim = settled_for_prone_on(flat_floor());
    let mut eyes = vec![(moho_physics::Stance::Stand, sim.player_eye().y)];

    settled_after(&mut sim, &crouch_press());
    eyes.push((sim.player().stance, sim.player_eye().y));
    settled_after(&mut sim, &prone_press());
    eyes.push((sim.player().stance, sim.player_eye().y));

    let authored = [
        (moho_physics::Stance::Stand, 1.63),
        (moho_physics::Stance::Crouch, 1.05),
        (moho_physics::Stance::Prone, 0.35),
    ];
    for ((stance, eye), (wanted_stance, height)) in eyes.into_iter().zip(authored) {
        assert_eq!(stance, wanted_stance, "the player never came to rest");
        assert!(
            (eye - height).abs() < TOLERANCE,
            "{stance:?}: the eye is {eye} m over the floor, authored {height}"
        );
    }
}

#[test]
fn feet_of_is_the_floor_in_every_stance() {
    let mut sim = settled_for_prone_on(flat_floor());
    let mut feet = vec![(moho_physics::Stance::Stand, feet_height(&sim))];

    settled_after(&mut sim, &crouch_press());
    feet.push((sim.player().stance, feet_height(&sim)));
    settled_after(&mut sim, &prone_press());
    feet.push((sim.player().stance, feet_height(&sim)));

    let stances = [
        moho_physics::Stance::Stand,
        moho_physics::Stance::Crouch,
        moho_physics::Stance::Prone,
    ];
    for ((stance, height), wanted) in feet.into_iter().zip(stances) {
        assert_eq!(stance, wanted, "the player never came to rest");
        assert!(
            height.abs() < TOLERANCE,
            "{stance:?}: the feet are {height} m off the floor"
        );
    }
}

#[test]
fn feet_of_stays_on_the_floor_on_every_tick_of_a_crouch_and_a_prone_leg() {
    let mut sim = settled_for_prone_on(flat_floor());
    let mut heights = Vec::new();

    for press in [crouch_press(), prone_press()] {
        sim.tick(&press, DT);
        heights.push(feet_height(&sim));
        for _ in 0..(CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS) {
            sim.tick(&idle(), DT);
            heights.push(feet_height(&sim));
        }
    }

    assert_eq!(sim.player().stance, moho_physics::Stance::Prone);
    for (tick, height) in heights.into_iter().enumerate() {
        assert!(
            height.abs() < TOLERANCE,
            "tick {tick}: the feet are {height} m off the floor"
        );
    }
}

#[test]
fn an_enemys_lowest_hit_volume_rests_on_the_floor() {
    let mut sim = loot_sim(loot_config(Remains::default()), &[]);
    hold(&mut sim, &idle(), SETTLE_TICKS);
    let state = sim.enemy_state(0).expect("the loot sim has an enemy");

    let volumes = dummy_hit_volumes_of(&sim.body, 0);

    let lowest = volumes
        .iter()
        .map(|volume| state.position.y + volume.offset.y - volume.half_extents.y)
        .fold(f32::INFINITY, f32::min);
    assert!(
        lowest.abs() < TOLERANCE,
        "the enemy's lowest volume is {lowest} m over the floor"
    );
}

#[test]
fn the_standing_volumes_are_the_standing_pose_from_the_feet() {
    let standing = searchlight_rules::pose(searchlight_rules::Stance::Standing);
    let centre_above_feet = SHIPPED_BODY.centre_above_feet(moho_physics::Stance::Stand);

    for (who, volumes) in [
        ("dummy", dummy_hit_volumes(0)),
        ("player", player_hit_volumes()),
    ] {
        for (i, (volume, posed)) in volumes.iter().zip(&standing).enumerate() {
            let from_the_feet = volume.offset + Vec3::Y * centre_above_feet;
            assert!(
                from_the_feet.abs_diff_eq(posed.offset, 1e-4),
                "{who} {:?}: {from_the_feet:?} vs {:?}",
                BodyPart::ALL[i],
                posed.offset
            );
            assert!(
                volume.half_extents.abs_diff_eq(posed.half_extents, 1e-4),
                "{who} {:?}: {:?} vs {:?}",
                BodyPart::ALL[i],
                volume.half_extents,
                posed.half_extents
            );
        }
    }
}

#[test]
fn the_standing_legs_reach_the_feet_one_skin_below_the_hull() {
    let centre_above_feet = SHIPPED_BODY.centre_above_feet(moho_physics::Stance::Stand);
    let hull_bottom = SHIPPED_BODY.standing.hull.length / 2.0;
    assert!(
        centre_above_feet > hull_bottom,
        "the engine's feet are below the hull's bottom"
    );

    for volumes in [dummy_hit_volumes(0), player_hit_volumes()] {
        for part in [BodyPart::LeftLeg, BodyPart::RightLeg] {
            let leg = volumes[part.index()];

            let bottom = leg.offset.y - leg.half_extents.y;

            assert!(
                (bottom + centre_above_feet).abs() < 1e-4,
                "{part:?}: the leg ends {bottom} m under the centre, the feet are {}",
                -centre_above_feet
            );
        }
    }
}

#[test]
fn a_crawling_prone_eye_stays_at_its_height() {
    for yaw in [0.0, FRAC_PI_2] {
        let mut sim = turned(prone_on(flat_floor()), yaw);
        let start = sim.player().position;

        for tick in 0..120 {
            sim.tick(&walking(None), DT);

            let eye = sim.player_eye().y;
            assert!(
                (eye - 0.35).abs() < TOLERANCE,
                "yaw {yaw}, tick {tick}: the eye is {eye} m over the floor"
            );
        }

        let crawled = sim.player().position - start;
        assert!(
            crawled.length() > 0.5,
            "yaw {yaw}: the player barely crawled, {crawled:?}"
        );
        assert_eq!(sim.player().stance, moho_physics::Stance::Prone);
    }
}

#[test]
fn a_spawn_is_placed_at_its_rest_height() {
    let floor = Vec3::new(2.0, 0.0, 3.0);
    let rest = floor.y + SHIPPED_BODY.centre_above_feet(moho_physics::Stance::Stand);
    let mut sim = SearchlightSim::new(
        flat_floor(),
        floor,
        &[],
        crate::test_support::test_config(rifle_with(5), vec![]),
    );
    let placed = sim.player().position;

    sim.tick(&idle(), DT);

    let after = sim.player().position;
    assert!(
        (placed.y - rest).abs() < TOLERANCE,
        "the spawn is at {} m, its rest height is {rest}",
        placed.y
    );
    assert!(
        (after.y - placed.y).abs() < TOLERANCE,
        "one tick moved the spawn from {} to {} m",
        placed.y,
        after.y
    );
}

#[test]
fn a_dead_enemys_body_is_drawn_on_the_floor() {
    let sim = sim_with_a_body(loot_config(Remains::default()), &[]);

    let body = sim.bodies().get(&0).expect("the enemy left a body");

    assert!(
        body.point.y.abs() < TOLERANCE,
        "the body lies {} m over the floor",
        body.point.y
    );
}

/// The height of the raised floor of the tests below, in metres.
const RAISED: f32 = 2.0;

/// A floor whose top is at [`RAISED`].
fn raised_floor() -> PhysicsWorld {
    crate::test_support::world_with(&[(
        Vec3::new(-30.0, 1.0, -30.0),
        Vec3::new(30.0, RAISED, 30.0),
    )])
}

/// A raised plateau over the arena's own floor, for sims started from an arena.
fn plateau() -> (Vec3, Vec3) {
    (Vec3::new(-30.0, 0.0, -30.0), Vec3::new(30.0, RAISED, 30.0))
}

/// A sim whose one enemy stands 1.5 m ahead of the player, both on the plateau.
fn enemy_on_the_plateau() -> SearchlightSim {
    let arena = crate::test_support::arena_with(
        &[plateau()],
        Vec3::new(0.0, RAISED, 0.0),
        &[Vec3::new(0.0, RAISED, 1.5)],
        &[Vec3::new(0.0, RAISED, 10.0)],
    );
    SearchlightSim::start(arena, loot_config(Remains::default()))
}

#[test]
fn a_spawn_on_a_raised_floor_has_its_eye_at_the_floor_plus_the_authored_height() {
    let mut sim = SearchlightSim::new(
        raised_floor(),
        Vec3::new(0.0, RAISED, 0.0),
        &[],
        prone_config(),
    );
    hold(&mut sim, &idle(), SETTLE_TICKS);
    let mut eyes = vec![(moho_physics::Stance::Stand, sim.player_eye().y - RAISED)];

    settled_after(&mut sim, &crouch_press());
    eyes.push((sim.player().stance, sim.player_eye().y - RAISED));
    settled_after(&mut sim, &prone_press());
    eyes.push((sim.player().stance, sim.player_eye().y - RAISED));

    let authored = [
        (moho_physics::Stance::Stand, 1.63),
        (moho_physics::Stance::Crouch, 1.05),
        (moho_physics::Stance::Prone, 0.35),
    ];
    for ((stance, eye), (wanted_stance, height)) in eyes.into_iter().zip(authored) {
        assert_eq!(stance, wanted_stance, "the player never came to rest");
        assert!(
            (eye - height).abs() < TOLERANCE,
            "{stance:?}: the eye is {eye} m over the raised floor, authored {height}"
        );
    }
}

#[test]
fn an_enemys_lowest_hit_volume_rests_on_a_raised_floor() {
    let mut sim = enemy_on_the_plateau();
    hold(&mut sim, &idle(), SETTLE_TICKS);
    let state = sim.enemy_state(0).expect("the sim has an enemy");

    let volumes = dummy_hit_volumes_of(&sim.body, 0);

    let lowest = volumes
        .iter()
        .map(|volume| state.position.y + volume.offset.y - volume.half_extents.y)
        .fold(f32::INFINITY, f32::min);
    assert!(
        (lowest - RAISED).abs() < TOLERANCE,
        "the enemy's lowest volume is at {lowest} m, the floor is at {RAISED}"
    );
}

#[test]
fn a_dead_enemys_body_on_a_raised_floor_lies_on_it() {
    let mut sim = enemy_on_the_plateau();
    hold(&mut sim, &idle(), SETTLE_TICKS);
    sim.kill_enemy(0);
    sim.tick(&idle(), DT);

    let body = sim.bodies().get(&0).expect("the enemy left a body");

    assert!(
        (body.point.y - RAISED).abs() < TOLERANCE,
        "the body lies at {} m, the floor is at {RAISED}",
        body.point.y
    );
}

/// Ticks `sim` pressing `press` once and then idling for `ticks` ticks in all, and returns the
/// feet's height over the floor at y = 0 after each.
fn feet_through(sim: &mut SearchlightSim, press: &SearchlightCommand, ticks: usize) -> Vec<f32> {
    let mut heights = Vec::new();
    for tick in 0..ticks {
        let command = if tick == 0 { *press } else { idle() };
        sim.tick(&command, DT);
        heights.push(feet_height(sim));
    }
    heights
}

fn stand_press() -> SearchlightCommand {
    SearchlightCommand {
        sprint: true,
        ..SearchlightCommand::default()
    }
}

fn assert_on_the_floor(heights: &[f32], leg: &str) {
    for (tick, height) in heights.iter().enumerate() {
        assert!(
            height.abs() < TOLERANCE,
            "{leg}, tick {tick}: the feet are {height} m off the floor"
        );
    }
}

#[test]
fn the_feet_stay_on_the_floor_through_the_stand_up_leg_from_prone() {
    let mut sim = prone_on(flat_floor());

    let heights = feet_through(
        &mut sim,
        &stand_press(),
        CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS,
    );

    assert_eq!(sim.player().stance, moho_physics::Stance::Stand);
    assert_on_the_floor(&heights, "prone to stand");
}

#[test]
fn the_feet_stay_on_the_floor_through_crouch_then_prone_then_stand() {
    let mut sim = settled_for_prone_on(flat_floor());
    let leg = CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS;

    let crouching = feet_through(&mut sim, &crouch_press(), leg);
    assert_eq!(sim.player().stance, moho_physics::Stance::Crouch);
    let lying = feet_through(&mut sim, &prone_press(), leg);
    assert_eq!(sim.player().stance, moho_physics::Stance::Prone);
    let rising = feet_through(&mut sim, &stand_press(), leg);
    assert_eq!(sim.player().stance, moho_physics::Stance::Stand);

    assert_on_the_floor(&crouching, "stand to crouch");
    assert_on_the_floor(&lying, "crouch to prone");
    assert_on_the_floor(&rising, "prone to stand");
}
