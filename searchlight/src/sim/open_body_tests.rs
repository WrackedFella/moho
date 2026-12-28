//! A press on a body opens its screen on that tick, and the world runs on while it is open.

use super::test_fixtures::*;
use super::*;
use crate::test_support::{DT, ammo_box, arena_with, mag, with_round_defs};

/// [`sim_with_a_body_and_a_shooter`] with the view tilted onto the body.
fn sim_looking_at_a_body_with_a_shooter(damage: u32) -> SearchlightSim {
    let mut sim = sim_with_a_body_and_a_shooter(damage);
    look_down_at_the_body(&mut sim);
    sim
}

/// The feedback of the tick on which the player presses use after `press` idle ticks of looking
/// at the body, and whether the body is then open, against a shooter doing `damage` a shot.
fn press_on_tick(press: usize, damage: u32) -> (Vec<Feedback>, Option<u16>) {
    let mut sim = sim_looking_at_a_body_with_a_shooter(damage);
    for _ in 0..press {
        sim.tick(&idle(), DT);
    }
    sim.drain_feedback();
    sim.tick(&using(), DT);
    (sim.drain_feedback(), sim.looting())
}

#[test]
fn a_press_on_an_unopened_body_opens_it_the_same_tick() {
    let mut sim = sim_with_a_body(loot_config(two_magazines()), &[]);
    look_down_at_the_body(&mut sim);
    assert!(!sim.bodies()[&0].searched);

    sim.tick(&using(), DT);

    assert_eq!(sim.drain_feedback(), [Feedback::SearchOpened { body: 0 }]);
    assert_eq!(sim.looting(), Some(0));
    let carried = &sim.bodies()[&0].remains.carried;
    assert_eq!(carried.len(), 2, "{carried:?}");
    assert!(
        carried
            .iter()
            .all(|item| matches!(item, Item::Magazine(m) if m.rounds() == 30)),
        "{carried:?}"
    );
    assert!(sim.bodies()[&0].searched);
}

#[test]
fn turning_away_after_the_press_keeps_the_body_open() {
    let mut sim = sim_with_a_body(loot_config(two_magazines()), &[]);
    look_down_at_the_body(&mut sim);
    sim.tick(&using(), DT);
    assert_eq!(sim.looting(), Some(0), "the press opened the body");

    sim.tick(&turning(std::f32::consts::PI, 0.0), DT);
    sim.tick(&idle(), DT);

    assert_eq!(sim.body_in_view(), None, "the view left the body");
    assert_eq!(sim.looting(), Some(0));
    assert!(sim.looted_remains().is_some());
}

#[test]
fn a_shooter_kills_a_player_whose_loot_screen_is_open() {
    let mut sim = sim_looking_at_a_body_with_a_shooter(100);

    sim.tick(&using(), DT);
    assert_eq!(sim.looting(), Some(0), "the press opened the body");
    let mut open_before_each_tick = Vec::new();
    let died = (0..300).any(|_| {
        open_before_each_tick.push(sim.looting());
        sim.tick(&idle(), DT);
        sim.drain_feedback().contains(&Feedback::PlayerDied)
    });

    assert!(died, "the shooter never killed the player");
    assert_eq!(
        open_before_each_tick.last(),
        Some(&Some(0)),
        "the screen was open when the fatal shot came"
    );
    assert!(sim.player_body().is_dead());
}

#[test]
fn a_press_on_the_tick_the_player_dies_opens_nothing() {
    // `death_tick` counts from before the tick that tilts the view onto the body.
    let death = death_tick() - 1;

    let (control, control_open) = press_on_tick(death, 1);
    let (lethal, lethal_open) = press_on_tick(death, 100);

    assert!(
        opened(&control),
        "the schedule misses the press: {control:?}"
    );
    assert_eq!(control_open, Some(0));
    assert!(!control.contains(&Feedback::PlayerDied), "{control:?}");
    assert!(lethal.contains(&Feedback::PlayerDied), "{lethal:?}");
    assert!(!opened(&lethal), "{lethal:?}");
    assert_eq!(lethal_open, None);
}

#[test]
fn a_press_beyond_reach_opens_nothing() {
    let mut near = sim_with_a_body(loot_config(two_magazines()), &[]);
    let mut config = loot_config(two_magazines());
    config.search_reach = 1.0;
    let mut far = sim_with_a_body(config, &[]);
    look_down_at_the_body(&mut near);
    look_down_at_the_body(&mut far);

    near.tick(&using(), DT);
    far.tick(&using(), DT);

    assert!(opened(&near.drain_feedback()), "the body is within reach");
    assert!(!opened(&far.drain_feedback()));
    assert_eq!(far.looting(), None);
    assert!(!far.bodies()[&0].searched);
}

#[test]
fn opening_a_body_ends_a_running_load() {
    let mut config = with_round_defs(loot_config(two_magazines()));
    config.loadout = config
        .loadout
        .with_inventory(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)]);
    let mut sim = sim_with_a_body(config, &[]);
    look_down_at_the_body(&mut sim);
    sim.tick(&loading(Source::Inventory(0), 1), DT);
    assert_eq!(sim.loading(), Some(Source::Inventory(0)));

    sim.tick(&using(), DT);
    let (open, loading) = (sim.looting(), sim.loading());
    let rounds = magazine_at(&sim, 0).rounds();
    idle_for(&mut sim, 4 * L);

    assert_eq!(open, Some(0), "the press opened the body");
    assert_eq!(loading, None, "opening the body ends the load on that tick");
    assert_eq!(
        magazine_at(&sim, 0).rounds(),
        rounds,
        "no round lands after the body opens"
    );
}

/// A sim with two bodies, 1.5 m ahead of the player and 1.5 m behind, the view tilted onto the
/// one ahead (body 0) and body 0 open.
fn sim_with_body_zero_open_and_another_behind() -> SearchlightSim {
    let behind = Vec3::new(0.0, 0.0, -1.5);
    let arena = arena_with(
        &[],
        Vec3::ZERO,
        &[BODY_AT, behind],
        &[Vec3::new(0.0, 0.0, 10.0)],
    );
    let mut sim = SearchlightSim::start(arena, loot_config(two_magazines()));
    sim.tick(&idle(), DT);
    sim.kill_enemy(0);
    sim.kill_enemy(1);
    sim.tick(&idle(), DT);
    look_down_at_the_body(&mut sim);
    sim.tick(&using(), DT);
    sim.drain_feedback();
    assert_eq!(sim.looting(), Some(0), "body 0 is open to begin with");
    sim
}

/// Turns the view half way round, onto the body behind, at the pitch it already has.
fn turn_to_the_body_behind(sim: &mut SearchlightSim) {
    sim.tick(&turning(std::f32::consts::PI, 0.0), DT);
    sim.drain_feedback();
}

#[test]
fn using_a_second_body_with_the_first_open_opens_the_second() {
    let mut sim = sim_with_body_zero_open_and_another_behind();
    turn_to_the_body_behind(&mut sim);
    assert_eq!(sim.body_in_view(), Some(1), "the second body is in view");

    sim.tick(&using(), DT);

    assert_eq!(sim.looting(), Some(1));
    assert!(
        sim.drain_feedback()
            .contains(&Feedback::SearchOpened { body: 1 })
    );
    assert!(sim.bodies()[&1].searched);
}

#[test]
fn a_press_at_nothing_with_a_body_open_leaves_it_open() {
    let mut sim = sim_with_body_zero_open_and_another_behind();
    sim.tick(&turning(std::f32::consts::FRAC_PI_2, 0.0), DT);
    sim.drain_feedback();
    assert_eq!(sim.use_target(), None, "nothing is in reach to use");

    sim.tick(&using(), DT);

    assert_eq!(sim.looting(), Some(0));
    assert!(!opened(&sim.drain_feedback()));
}

#[test]
fn using_the_open_body_again_reports_it_opened_and_keeps_it_open() {
    let mut sim = sim_with_body_zero_open_and_another_behind();
    assert_eq!(
        sim.body_in_view(),
        Some(0),
        "the open body is still in view"
    );

    sim.tick(&using(), DT);

    assert_eq!(sim.drain_feedback(), [Feedback::SearchOpened { body: 0 }]);
    assert_eq!(sim.looting(), Some(0));
}

#[test]
fn a_press_on_a_body_beyond_reach_keeps_the_open_one_open() {
    let mut sim = sim_with_body_zero_open_and_another_behind();
    sim.origin.1.search_reach = 1.0;
    turn_to_the_body_behind(&mut sim);
    assert_eq!(sim.body_in_view(), None, "the second body is out of reach");

    sim.tick(&using(), DT);

    assert_eq!(sim.looting(), Some(0), "neither closed nor switched");
    assert!(!opened(&sim.drain_feedback()));
    assert!(!sim.bodies()[&1].searched);
}
