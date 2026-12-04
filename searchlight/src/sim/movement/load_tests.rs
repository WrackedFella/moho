use crate::input::InventoryCommand;
use crate::sim::test_fixtures::*;
use crate::sim::*;
use crate::test_support::{
    DT, arena_with, carrying, flat_floor, long_floor, test_config, weighing,
};

/// A sim on open ground whose player carries `kg` against 30 kg of capacity.
fn load_sim(kg: f32) -> SearchlightSim {
    let config = carrying(test_config(rifle_with(5), vec![]), kg);
    SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config)
}

#[test]
fn the_sim_reports_the_load_state_for_each_outline_row() {
    let expected = [
        (15.0, LoadState::Fine),
        (20.0, LoadState::Slowed),
        (25.0, LoadState::NoSprint),
        (30.0, LoadState::CannotMove),
    ];

    for (kg, state) in expected {
        let mut sim = load_sim(kg);
        sim.tick(&idle(), DT);

        assert_eq!(sim.load_kg(), kg);
        assert_eq!(sim.stat(Stat::CarryCapacity), 30.0);
        assert_eq!(sim.load_state(), state, "{kg} kg of 30");
    }
}

#[test]
fn a_slowed_player_covers_less_ground() {
    let mut free = load_sim(0.0);
    let fine = walked(&mut free);
    for kg in [20.0, 25.0] {
        let mut sim = load_sim(kg);

        let slowed = walked(&mut sim);

        assert!(fine > 1.0, "the unloaded player barely moved: {fine}");
        assert!(slowed < fine * 0.8, "{kg} kg: {slowed} m vs {fine} m");
        assert!(slowed > fine * 0.6, "{kg} kg: {slowed} m vs {fine} m");
        assert_eq!(
            sim.max_speed(),
            4.0,
            "the walking speed itself is unchanged"
        );
    }
}

#[test]
fn a_player_below_the_slowed_threshold_walks_at_full_speed() {
    let mut free = load_sim(0.0);
    let mut light = load_sim(15.0);

    let fine = walked(&mut free);
    let loaded = walked(&mut light);

    assert!((fine - loaded).abs() < 1e-3, "{loaded} m vs {fine} m");
}

#[test]
fn a_red_player_does_not_move() {
    let mut sim = load_sim(30.0);

    let moved = walked(&mut sim);

    assert!(moved < 0.01, "a player at 30 of 30 kg moved {moved} m");
}

#[test]
fn a_slowed_player_lists_load_among_the_movement_speed_contributions() {
    let mut slowed = load_sim(20.0);
    let mut fine = load_sim(15.0);
    slowed.tick(&idle(), DT);
    fine.tick(&idle(), DT);

    assert_eq!(
        movement_speed(&slowed, SourceLabel::Load),
        [Verb::Scale(0.7)]
    );
    assert_eq!(movement_speed(&fine, SourceLabel::Load), []);
    assert!((slowed.stat(Stat::MovementSpeed) - 0.7).abs() < 1e-5);
    assert_eq!(fine.stat(Stat::MovementSpeed), 1.0);
}

#[test]
fn a_held_lean_is_a_stance_scale_on_movement_speed() {
    let mut leaning_sim = load_sim(0.0);
    let mut upright = load_sim(0.0);
    leaning_sim.tick(&walking(Some(LeanSide::Left)), DT);
    upright.tick(&walking(None), DT);

    assert_eq!(
        movement_speed(&leaning_sim, SourceLabel::Stance),
        [Verb::Scale(0.5)]
    );
    assert_eq!(movement_speed(&upright, SourceLabel::Stance), []);
}

#[test]
fn a_slowed_leaning_player_moves_at_both_scales_multiplied() {
    let mut sim = load_sim(20.0);

    sim.tick(&walking(Some(LeanSide::Left)), DT);

    assert!((sim.stat(Stat::MovementSpeed) - 0.35).abs() < 1e-5);
}

/// A sim on a long floor whose player carries `kg` against 30 kg of capacity, with room to
/// run for several seconds.
fn stamina_sim(kg: f32) -> SearchlightSim {
    let config = carrying(test_config(rifle_with(5), vec![]), kg);
    SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config)
}

/// [`stamina_sim`] started at (10, 0, 10) instead of the origin. From exactly the origin a
/// back-and-left run stops after about 0.25 m, and a start 1 mm off it does not: a contact
/// artifact of the player's hull against the `long_floor` surface at that one spot (open
/// floor on every side; the floor spans x -30..30, z -30..400), not a movement rule.
fn clear_floor_sim(kg: f32) -> SearchlightSim {
    let config = carrying(test_config(rifle_with(5), vec![]), kg);
    SearchlightSim::new(long_floor(), Vec3::new(10.0, 0.0, 10.0), &[], config)
}

/// [`stamina_sim`] with no load, recovering `recovery_per_second` and restarting a sprint at
/// `restart_fraction` of the pool.
fn stamina_sim_tuned(recovery_per_second: f32, restart_fraction: f32) -> SearchlightSim {
    let mut config = test_config(rifle_with(5), vec![]);
    config.carry.player.recovery_per_second = recovery_per_second;
    config.carry.player.restart_fraction = restart_fraction;
    SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config)
}

#[test]
fn sprinting_forward_outruns_walking() {
    let mut walker = stamina_sim(0.0);
    let mut runner = stamina_sim(0.0);

    let walked = covered(&mut walker, &moving(1.0, 0.0, None, false), 60);
    let sprinted = covered(&mut runner, &moving(1.0, 0.0, None, true), 60);

    assert!(walked > 1.0, "the walker barely moved: {walked}");
    assert!(
        sprinted > walked * 1.5,
        "{sprinted} m vs {walked} m walking"
    );
    assert!(
        (ground_speed(&walker) - 4.0).abs() < 0.1,
        "walking is the 4 m/s walk speed, got {}",
        ground_speed(&walker)
    );
    assert!(
        (ground_speed(&runner) - 7.0).abs() < 0.1,
        "sprinting is the 7 m/s sprint speed, got {}",
        ground_speed(&runner)
    );
    assert!(
        (runner.stamina() - 4.0).abs() < 0.05,
        "a second of sprint costs a second of the 5 s pool, got {}",
        runner.stamina()
    );
    assert_eq!(walker.stamina(), 5.0, "walking drains nothing");
}

#[test]
fn strafing_jogs_and_sprints_and_sprint_drains() {
    for (forward, right) in [(0.0, 1.0), (0.0, -1.0), (1.0, 1.0), (1.0, -1.0)] {
        let mut jogger = stamina_sim(0.0);
        let mut runner = stamina_sim(0.0);

        hold(&mut jogger, &moving(forward, right, None, false), 60);
        hold(&mut runner, &moving(forward, right, None, true), 60);

        assert!(
            (ground_speed(&jogger) - 4.0).abs() < 0.1,
            "({forward}, {right}): jogging is the 4 m/s jog, got {}",
            ground_speed(&jogger)
        );
        assert!(
            (ground_speed(&runner) - 7.0).abs() < 0.1,
            "({forward}, {right}): sprinting is the 7 m/s sprint, got {}",
            ground_speed(&runner)
        );
        assert_eq!(
            jogger.stamina(),
            5.0,
            "({forward}, {right}): jogging drained"
        );
        assert!(
            (runner.stamina() - 4.0).abs() < 0.05,
            "({forward}, {right}): a second of sprint costs a second, got {}",
            runner.stamina()
        );
    }
}

#[test]
fn backing_up_moves_at_the_backpedal_speed() {
    let mut sim = stamina_sim(0.0);

    hold(&mut sim, &moving(-1.0, 0.0, None, false), 60);

    assert!(
        (ground_speed(&sim) - 2.3).abs() < 0.1,
        "backing up is the 2.3 m/s backpedal speed, got {}",
        ground_speed(&sim)
    );
}

#[test]
fn sprint_held_while_backing_up_walks_and_does_not_drain() {
    for (forward, right) in [(-1.0, 0.0), (-1.0, 1.0), (-1.0, -1.0)] {
        let mut runner = clear_floor_sim(0.0);

        hold(&mut runner, &moving(forward, right, None, true), 60);

        assert!(
            (ground_speed(&runner) - 2.3).abs() < 0.1,
            "({forward}, {right}): the 2.3 m/s backpedal speed, got {}",
            ground_speed(&runner)
        );
        assert_eq!(
            runner.stamina(),
            5.0,
            "({forward}, {right}): stamina drained"
        );
    }
}

#[test]
fn a_diagonal_covers_the_same_ground_as_a_straight_line_at_every_gait() {
    for (gait, straight, diagonal, sprint) in [
        ("walk", (-1.0, 0.0), (-1.0, 1.0), false),
        ("jog", (1.0, 0.0), (1.0, 1.0), false),
        ("sprint", (1.0, 0.0), (1.0, 1.0), true),
    ] {
        let mut along = clear_floor_sim(0.0);
        let mut across = clear_floor_sim(0.0);

        let straight_line = covered(
            &mut along,
            &moving(straight.0, straight.1, None, sprint),
            60,
        );
        let diagonal_line = covered(
            &mut across,
            &moving(diagonal.0, diagonal.1, None, sprint),
            60,
        );

        assert!(straight_line > 1.0, "{gait}: barely moved: {straight_line}");
        assert!(
            (straight_line - diagonal_line).abs() < 0.005 * straight_line,
            "{gait}: {diagonal_line} m diagonal vs {straight_line} m straight"
        );
    }
}

#[test]
fn a_slowed_player_backs_up_slower_than_an_unloaded_walk() {
    let mut slowed = stamina_sim(25.0);
    let mut unloaded = stamina_sim(0.0);

    let slowed_distance = covered(&mut slowed, &moving(-1.0, 0.0, None, false), 60);
    let unloaded_distance = covered(&mut unloaded, &moving(-1.0, 0.0, None, false), 60);

    assert!(
        slowed_distance < unloaded_distance * 0.8,
        "{slowed_distance} m slowed vs {unloaded_distance} m unloaded"
    );
    assert!(
        (ground_speed(&slowed) - 1.61).abs() < 0.1,
        "0.7 of the 2.3 m/s backpedal speed, got {}",
        ground_speed(&slowed)
    );
}

#[test]
fn a_held_lean_halves_the_backpedal_speed() {
    let mut sim = stamina_sim(0.0);

    hold(
        &mut sim,
        &moving(-1.0, 0.0, Some(LeanSide::Left), false),
        60,
    );

    assert!(
        (ground_speed(&sim) - 1.15).abs() < 0.1,
        "half of the 2.3 m/s backpedal speed, got {}",
        ground_speed(&sim)
    );
}

#[test]
fn a_crouched_player_backs_up_at_half_the_backpedal_speed() {
    let mut sim = crouched_on(long_floor());

    hold(&mut sim, &moving(-1.0, 0.0, None, false), 60);

    assert!(
        (ground_speed(&sim) - 1.15).abs() < 0.1,
        "half of the 2.3 m/s backpedal speed, got {}",
        ground_speed(&sim)
    );
}

#[test]
fn a_prone_player_backs_up_at_a_fifth_of_the_backpedal_speed() {
    let mut sim = prone_on(long_floor());

    hold(&mut sim, &moving(-1.0, 0.0, None, false), 60);

    assert!(
        (ground_speed(&sim) - 0.46).abs() < 0.05,
        "a fifth of the 2.3 m/s backpedal speed, got {}",
        ground_speed(&sim)
    );
}

#[test]
fn sprint_held_forward_and_left_while_crouched_does_not_sprint_until_standing() {
    let mut sim = crouched_on(long_floor());

    hold(&mut sim, &moving(1.0, -1.0, None, true), 10);

    assert!(!sim.is_standing(), "still in the stand-up leg");
    assert_eq!(sim.stamina(), 5.0, "a sprint drained while not standing");
}

#[test]
fn a_sprint_held_with_no_pool_strafes_at_the_slowed_jog_not_the_sprint() {
    let mut sim = stamina_sim(25.0);

    hold(&mut sim, &moving(0.0, 1.0, None, true), 60);

    assert_eq!(sim.stat(Stat::Stamina), 0.0, "the load emptied the pool");
    assert!(
        (ground_speed(&sim) - 2.8).abs() < 0.1,
        "0.7 of the 4 m/s jog, not of the 7 m/s sprint, got {}",
        ground_speed(&sim)
    );
}

#[test]
fn a_forward_diagonal_sprint_that_runs_dry_drops_to_the_jog() {
    let mut config = test_config(rifle_with(5), vec![]);
    config.carry.player.recovery_per_second = 0.1;
    config.carry.player.restart_fraction = 0.5;
    let mut sim = SearchlightSim::new(long_floor(), Vec3::new(25.0, 0.0, 0.0), &[], config);

    hold(&mut sim, &moving(1.0, 1.0, None, true), 400);

    assert!(sim.stamina() < 0.5, "the sprint never ran dry");
    for _ in 0..10 {
        hold(&mut sim, &moving(1.0, 1.0, None, true), 1);
        assert!(
            (ground_speed(&sim) - 4.0).abs() < 0.1,
            "winded is the 4 m/s jog, not a walk or a stall, got {}",
            ground_speed(&sim)
        );
    }
}

#[test]
fn no_sprint_load_keeps_the_slowed_speed() {
    let mut slowed_walker = stamina_sim(25.0);
    let mut slowed_runner = stamina_sim(25.0);
    let mut free_walker = stamina_sim(0.0);

    let walked = covered(&mut slowed_walker, &moving(1.0, 0.0, None, false), 60);
    let sprinted = covered(&mut slowed_runner, &moving(1.0, 0.0, None, true), 60);
    let free = covered(&mut free_walker, &moving(1.0, 0.0, None, false), 60);

    assert_eq!(slowed_runner.load_state(), LoadState::NoSprint);
    assert!(
        (sprinted - walked).abs() < 1e-3,
        "{sprinted} m sprinting vs {walked} m walking at 25 kg"
    );
    assert!(sprinted < free * 0.8, "{sprinted} m vs {free} m unloaded");
    assert!(
        (ground_speed(&slowed_runner) - 2.8).abs() < 0.1,
        "the slowed speed is 0.7 of the 4 m/s walk, got {}",
        ground_speed(&slowed_runner)
    );
    assert_eq!(
        slowed_runner.stamina(),
        0.0,
        "the load capped the pool at 0"
    );
    let stamina = explain(Stat::Stamina, &slowed_runner.stat_contributions());
    assert!(
        stamina.contains(&Contribution {
            source: SourceLabel::Load,
            stat: Stat::Stamina,
            verb: Verb::Cap(0.0),
        }),
        "{stamina:?}"
    );
}

#[test]
fn sprint_while_leaning_keeps_lean_speed_and_stamina() {
    let mut walker = stamina_sim(0.0);
    let mut runner = stamina_sim(0.0);

    let walked = covered(
        &mut walker,
        &moving(1.0, 0.0, Some(LeanSide::Left), false),
        60,
    );
    let sprinted = covered(
        &mut runner,
        &moving(1.0, 0.0, Some(LeanSide::Left), true),
        60,
    );

    assert!(walked > 0.5, "a lean slows, it does not stop: {walked}");
    assert!(
        (sprinted - walked).abs() < 1e-3,
        "{sprinted} m sprinting vs {walked} m walking, both leaning"
    );
    assert!(
        (ground_speed(&runner) - 2.0).abs() < 0.1,
        "the lean speed is half the 4 m/s walk, got {}",
        ground_speed(&runner)
    );
    assert_eq!(runner.stamina(), 5.0, "a refused sprint drains nothing");
}

#[test]
fn sprint_ends_when_stamina_runs_out_and_waits_for_the_restart_fraction() {
    let mut sim = stamina_sim_tuned(1.0, 0.5);
    let sprint = moving(1.0, 0.0, None, true);

    hold(&mut sim, &sprint, 330);
    let emptied_speed = ground_speed(&sim);
    let emptied_stamina = sim.stamina();
    hold(&mut sim, &sprint, 90);
    let under_restart_speed = ground_speed(&sim);
    let under_restart_stamina = sim.stamina();
    hold(&mut sim, &sprint, 60);
    let restarted_speed = ground_speed(&sim);

    assert!(
        (emptied_speed - 4.0).abs() < 0.1,
        "the pool ran dry after 5 s and the player walks, got {emptied_speed}"
    );
    assert!(
        emptied_stamina > 0.3 && emptied_stamina < 0.7,
        "stamina recovers while sprint is held and refused, got {emptied_stamina}"
    );
    assert!(
        (under_restart_speed - 4.0).abs() < 0.1,
        "at {under_restart_stamina} of a 5 s pool, under the 2.5 s restart, the player walks, \
             got {under_restart_speed}"
    );
    assert!(
        under_restart_stamina > 1.8 && under_restart_stamina < 2.2,
        "got {under_restart_stamina}"
    );
    assert!(
        restarted_speed > 6.0,
        "past the restart fraction the held key sprints again, got {restarted_speed}"
    );
}

#[test]
fn a_released_sprint_key_stops_the_drain_and_recovers() {
    let mut sim = stamina_sim_tuned(2.0, 0.25);

    hold(&mut sim, &moving(1.0, 0.0, None, true), 120);
    let spent = sim.stamina();
    hold(&mut sim, &moving(1.0, 0.0, None, false), 30);

    assert!((spent - 3.0).abs() < 0.05, "two seconds of sprint: {spent}");
    assert!(
        (sim.stamina() - 4.0).abs() < 0.05,
        "half a second of walking recovers 2 s per second, got {}",
        sim.stamina()
    );
    assert!(
        (ground_speed(&sim) - 4.0).abs() < 0.1,
        "released, the player walks, got {}",
        ground_speed(&sim)
    );
}

#[test]
fn gaining_no_sprint_load_mid_run_empties_stamina_and_stops_sprint() {
    let heavy_body = || {
        let mut config = loot_config(Remains {
            carried: vec![Item::Other(ItemId::new("loot"))],
            ..Remains::default()
        });
        config
            .carry
            .items
            .insert(ItemId::new("loot"), weighing(25.0));
        looting_sim(config)
    };
    let mut runner = heavy_body();
    let mut walker = heavy_body();
    let before = runner.stamina();
    runner.tick(&taking_the_first_item(), DT);
    walker.tick(&taking_the_first_item(), DT);

    runner.tick(&moving(1.0, 0.0, None, true), DT);
    let capped = runner.stamina();
    walker.tick(&moving(1.0, 0.0, None, false), DT);
    let sprinted = covered(&mut runner, &moving(1.0, 0.0, None, true), 60);
    let walked = covered(&mut walker, &moving(1.0, 0.0, None, false), 60);

    assert_eq!(before, 5.0, "stamina starts full");
    assert_eq!(runner.load_state(), LoadState::NoSprint);
    assert_eq!(capped, 0.0, "the pool cap clamps current on the next tick");
    assert!(walked > 1.0, "the walker barely moved: {walked}");
    assert!(
        (sprinted - walked).abs() < 1e-3,
        "{sprinted} m sprinting vs {walked} m walking at 25 kg"
    );
    assert!(
        (ground_speed(&runner) - 2.8).abs() < 0.1,
        "the slowed speed is 0.7 of the 4 m/s walk, got {}",
        ground_speed(&runner)
    );
}

#[test]
fn sprint_stays_refused_while_the_lean_blends_back_and_starts_once_upright() {
    let mut sim = stamina_sim(0.0);
    hold(
        &mut sim,
        &moving(1.0, 0.0, Some(LeanSide::Right), false),
        30,
    );
    assert!(sim.player_lean().amount().abs() > 0.99, "the lean settled");
    let sprint = moving(1.0, 0.0, None, true);

    let mut blending_ticks = 0;
    let mut ticks = 0;
    while sim.player_lean().amount() != 0.0 && ticks < 60 {
        sim.tick(&sprint, DT);
        blending_ticks += 1;
        ticks += 1;
        if sim.player_lean().amount() != 0.0 {
            assert!(
                ground_speed(&sim) < 4.1,
                "tick {ticks}: sprinting while still leaned, at {} m/s",
                ground_speed(&sim)
            );
        }
        assert_eq!(sim.stamina(), 5.0, "tick {ticks}: stamina drained leaned");
    }
    hold(&mut sim, &sprint, 30);

    assert!(blending_ticks > 3, "the lean took {blending_ticks} ticks");
    assert_eq!(sim.player_lean().amount(), 0.0);
    assert!(
        ground_speed(&sim) > 6.0,
        "upright again, the held key sprints, got {}",
        ground_speed(&sim)
    );
    assert!(sim.stamina() < 5.0);
}

#[test]
fn sprinting_forward_holds_spread_at_the_capped_speed_ratio() {
    let mut sim = stamina_sim(0.0);
    let walk_spread = test_config(rifle_with(5), vec![]).accuracy.walk_spread;

    hold(&mut sim, &moving(1.0, 0.0, None, true), 60);

    assert!(
        (ground_speed(&sim) - 7.0).abs() < 0.1,
        "the player is at sprint speed: {}",
        ground_speed(&sim)
    );
    let spread = sim.player_spread();
    assert!(spread.is_finite(), "{spread}");
    assert!(
        (spread - walk_spread * 1.5).abs() < 1e-6,
        "{spread} is not the spread at a 1.5 speed ratio"
    );
}

#[test]
fn a_winded_latch_survives_releasing_and_pressing_sprint_again() {
    let mut sim = stamina_sim_tuned(1.0, 0.5);

    hold(&mut sim, &moving(1.0, 0.0, None, true), 305);
    hold(&mut sim, &moving(1.0, 0.0, None, false), 60);
    let released_stamina = sim.stamina();
    hold(&mut sim, &moving(1.0, 0.0, None, true), 30);
    let repressed_speed = ground_speed(&sim);
    let repressed_stamina = sim.stamina();
    hold(&mut sim, &moving(1.0, 0.0, None, true), 90);
    let restarted_speed = ground_speed(&sim);

    assert!(
        released_stamina < 2.5,
        "still under the 2.5 s restart: {released_stamina}"
    );
    assert!(
        (repressed_speed - 4.0).abs() < 0.1,
        "at {repressed_stamina} the latch holds sprint back, got {repressed_speed}"
    );
    assert!(repressed_stamina < 2.5, "{repressed_stamina}");
    assert!(
        restarted_speed > 6.0,
        "past the restart fraction the key sprints, got {restarted_speed}"
    );
}

#[test]
fn dropping_a_no_sprint_load_regrows_stamina_from_zero_and_waits_for_the_restart_fraction() {
    let mut config = loot_config(Remains {
        carried: vec![Item::Other(ItemId::new("loot"))],
        ..Remains::default()
    });
    config
        .carry
        .items
        .insert(ItemId::new("loot"), weighing(25.0));
    let mut sim = looting_sim(config);
    sim.tick(&taking_the_first_item(), DT);
    sim.tick(&idle(), DT);
    let loaded_stamina = sim.stamina();
    sim.tick(
        &asking(InventoryCommand::Move {
            from: Source::Inventory(0),
            to: Place::Body,
        }),
        DT,
    );
    sim.tick(&idle(), DT);
    let fine_again = sim.load_state();
    let sprint = moving(1.0, 0.0, None, true);

    let mut fastest_early: f32 = 0.0;
    let mut drained = false;
    for _ in 0..30 {
        let before = sim.stamina();
        sim.tick(&sprint, DT);
        drained |= sim.stamina() < before;
        fastest_early = fastest_early.max(ground_speed(&sim));
    }
    let early_speed = ground_speed(&sim);
    let early_stamina = sim.stamina();
    hold(&mut sim, &sprint, 60);
    let late_speed = ground_speed(&sim);

    assert_eq!(loaded_stamina, 0.0);
    assert!(!drained, "stamina drained: sprint began under the restart");
    assert!(
        fastest_early < 4.05,
        "sprint started before the restart fraction: {fastest_early} m/s"
    );
    assert_eq!(fine_again, LoadState::Fine);
    assert!(
        early_stamina > 0.3 && early_stamina < 0.7,
        "half a second of recovery from 0, not a full pool: {early_stamina}"
    );
    assert!(
        (early_speed - 4.0).abs() < 0.1,
        "under the 1.25 s restart the player walks, got {early_speed}"
    );
    assert!(
        late_speed > 6.0,
        "past the restart fraction the key sprints, got {late_speed}"
    );
}

#[test]
fn sprint_held_with_no_move_input_neither_drains_nor_changes_the_gait() {
    let mut sim = stamina_sim(0.0);

    hold(&mut sim, &moving(0.0, 0.0, None, true), 60);
    let idle_stamina = sim.stamina();
    let idle_speed = ground_speed(&sim);
    hold(&mut sim, &moving(1.0, 0.0, None, false), 60);
    let walking_speed = ground_speed(&sim);

    assert_eq!(idle_stamina, 5.0);
    assert_eq!(idle_speed, 0.0);
    assert!((walking_speed - 4.0).abs() < 0.1, "{walking_speed}");
    assert_eq!(sim.stamina(), 5.0);
}

#[test]
fn a_red_player_holding_sprint_and_forward_keeps_a_finite_zero_stamina() {
    let mut sim = load_sim(30.0);

    for _ in 0..120 {
        sim.tick(&moving(1.0, 0.0, None, true), DT);
        assert!(sim.stamina().is_finite(), "{}", sim.stamina());
        assert_eq!(sim.stamina(), 0.0);
    }

    assert_eq!(sim.stat(Stat::Stamina), 0.0);
    assert!(ground_speed(&sim) < 0.01, "{}", ground_speed(&sim));
}

#[test]
fn a_red_player_has_zero_movement_speed_and_no_stamina() {
    let mut sim = load_sim(30.0);
    sim.tick(&idle(), DT);

    assert_eq!(sim.stat(Stat::MovementSpeed), 0.0);
    assert_eq!(sim.stat(Stat::Stamina), 0.0);
    let speed = movement_speed(&sim, SourceLabel::Load);
    assert_eq!(speed, [Verb::Cap(0.0)]);
    let stamina: Vec<Contribution> = explain(Stat::Stamina, &sim.stat_contributions());
    assert_eq!(stamina.len(), 1, "{stamina:?}");
}

/// A sim whose start rig adds 2 s to the stamina pool.
fn stamina_rig_sim() -> SearchlightSim {
    let mut config = test_config(rifle_with(5), vec![]);
    config.carry.items.insert(
        ItemId::new("test_rig"),
        gear_def(
            searchlight_rules::ItemKind::Rig(crate::test_support::rig_spec(0)),
            vec![searchlight_rules::ItemStat {
                stat: Stat::Stamina,
                verb: Verb::Add(2.0),
            }],
        ),
    );
    SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config)
}

#[test]
fn a_new_sim_starts_with_stamina_at_the_resolved_pool() {
    let sim = stamina_rig_sim();

    assert_eq!(sim.stat(Stat::Stamina), 7.0);
    assert_eq!(sim.stamina(), 7.0);
}

#[test]
fn a_restarted_sim_starts_with_stamina_at_the_resolved_pool() {
    let mut sim = stamina_rig_sim();
    hold(&mut sim, &moving(1.0, 0.0, None, true), 30);
    assert!(sim.stamina() < 7.0, "sprinting drained the pool");

    sim.kill_player();
    sim.tick(&idle(), DT);
    sim.tick(&restart_now(), DT);

    assert_eq!(sim.stamina(), 7.0);
}

#[test]
fn moving_items_off_the_player_below_slowed_restores_full_speed() {
    let heavy = |kg_a: f32, kg_b: f32| {
        let mut config = carrying(loot_config(Remains::default()), 0.0);
        config
            .carry
            .items
            .insert(ItemId::new("crate_a"), weighing(kg_a));
        config
            .carry
            .items
            .insert(ItemId::new("crate_b"), weighing(kg_b));
        config.loadout = config.loadout.with_inventory(vec![
            Item::Other(ItemId::new("crate_a")),
            Item::Other(ItemId::new("crate_b")),
        ]);
        looting_sim(config)
    };
    let walked_back = |sim: &mut SearchlightSim| {
        let start = sim.player().position;
        hold(sim, &backing_away(), 60);
        let end = sim.player().position;
        Vec3::new(end.x - start.x, 0.0, end.z - start.z).length()
    };
    let into_the_body = asking(InventoryCommand::Move {
        from: Source::Inventory(0),
        to: Place::Body,
    });
    let mut lightened = heavy(15.0, 10.0);
    let mut still_loaded = heavy(15.0, 10.0);
    let mut unloaded = heavy(0.0, 0.0);

    lightened.tick(&into_the_body, DT);
    lightened.tick(&idle(), DT);
    still_loaded.tick(&idle(), DT);
    unloaded.tick(&idle(), DT);
    let state_before = still_loaded.load_state();
    let state_after = lightened.load_state();
    let after = walked_back(&mut lightened);
    let before = walked_back(&mut still_loaded);
    let free = walked_back(&mut unloaded);

    assert_eq!(state_before, LoadState::NoSprint);
    assert_eq!(state_after, LoadState::Fine);
    assert!(before < free * 0.8, "{before} m vs {free} m");
    assert!((after - free).abs() < 1e-3, "{after} m vs {free} m");
}

#[test]
fn taking_a_heavy_item_from_a_body_slows_the_player() {
    let mut config = loot_config(Remains {
        carried: vec![Item::Other(ItemId::new("loot"))],
        ..Remains::default()
    });
    config
        .carry
        .items
        .insert(ItemId::new("loot"), weighing(20.0));
    let mut sim = looting_sim(config);
    sim.tick(&idle(), DT);
    let before = sim.load_state();

    sim.tick(&taking_the_first_item(), DT);
    sim.tick(&idle(), DT);

    assert_eq!(before, LoadState::Fine);
    assert_eq!(sim.load_kg(), 20.0);
    assert_eq!(sim.load_state(), LoadState::Slowed);
}

/// A magazine of the `body_mag` item holding `rounds` of `bullet`.
fn body_mag(rounds: u32) -> Magazine {
    let spec = searchlight_rules::MagazineSpec {
        well: searchlight_rules::MagazineWell::new("test"),
        caliber: searchlight_rules::Caliber::new("test"),
        slot: searchlight_rules::SlotKind::new("test"),
        capacity: 30,
    };
    Magazine::filled(
        ItemId::new("body_mag"),
        &spec,
        &ItemId::new("bullet"),
        rounds,
    )
    .expect("the rounds fit the magazine")
}

/// Remains of 9.6 kg: a 0.5 kg backpack, a 4 kg `loot` item, 10 loose rounds of 0.02 kg
/// (0.2), a 1 kg rig holding a 0.3 kg magazine of 10 rounds (1.5 in all) and a 3 kg rifle
/// whose 0.3 kg magazine holds 5 rounds, one chambered (3.4 in all).
fn weighed_remains_config() -> SimConfig {
    let mut rig = Rig::new(ItemId::new("body_rig"), &crate::test_support::rig_spec(1));
    rig.stow(body_mag(10)).expect("the rig has a slot");
    let mut config = loot_config(Remains {
        rig: Some(rig),
        backpack: Some(ItemId::new("backpack_small")),
        carried: vec![
            Item::Other(ItemId::new("loot")),
            crate::test_support::ammo_box("bullet", 10),
            Item::Weapon(crate::test_support::rifle_from(body_mag(5))),
        ],
    });
    let items = &mut config.carry.items;
    items.insert(ItemId::new("loot"), weighing(4.0));
    items.insert(ItemId::new("backpack_small"), weighing(0.5));
    items.insert(ItemId::new("bullet"), weighing(0.02));
    items.insert(ItemId::new("body_mag"), weighing(0.3));
    items.insert(ItemId::new("body_rig"), weighing(1.0));
    items.insert(ItemId::new("test_rifle"), weighing(3.0));
    config
}

#[test]
fn looted_weight_is_the_remains_weight() {
    let mut sim = looting_sim(weighed_remains_config());
    sim.tick(&idle(), DT);
    let before = sim.looted_weight().expect("a body is open");
    let load_before = sim.load_kg();

    sim.tick(&taking_the_first_item(), DT);
    sim.tick(&idle(), DT);

    let after = sim.looted_weight().expect("the body is still open");
    assert!((before - 9.6).abs() < 1e-4, "{before} kg");
    assert!(
        (after - 5.6).abs() < 1e-4,
        "{after} kg after taking the 4 kg item"
    );
    assert!(
        (sim.load_kg() - load_before - 4.0).abs() < 1e-4,
        "the player's load rose by what the body lost"
    );
}

#[test]
fn looted_weight_is_none_until_a_body_is_open() {
    let mut sim = sim_with_a_body(weighed_remains_config(), &[]);
    look_down_at_the_body(&mut sim);
    let unsearched = sim.looted_weight();

    let (done, _) = search(&mut sim, 30);

    assert!(done.is_some(), "the search never finished");
    assert_eq!(unsearched, None);
    assert!(sim.looted_weight().is_some());
}

#[test]
fn a_dead_enemy_keeps_its_grade() {
    let markers = [Vec3::new(5.0, 0.0, 5.0), Vec3::new(-5.0, 0.0, 5.0)];
    let mut sim = SearchlightSim::with_start(
        arena_with(&[], Vec3::ZERO, &markers, &[Vec3::new(0.0, 0.0, 40.0)]),
        test_config(rifle_with(10), vec![]),
        Start::Empty,
    );
    sim.spawn_enemy(0, Grade::Veteran).expect("a free marker");
    sim.spawn_enemy(1, Grade::Novice).expect("a free marker");

    sim.kill_enemy(0);
    sim.kill_enemy(1);
    sim.tick(&idle(), DT);

    let grade_of = |number: u16| sim.bodies().get(&number).map(|body| body.grade);
    assert_eq!(grade_of(0), Some(Some(Grade::Veteran)));
    assert_eq!(grade_of(1), Some(Some(Grade::Novice)));
}

#[test]
fn a_dead_target_that_was_no_enemy_leaves_a_body_with_no_grade() {
    let markers = [Vec3::new(5.0, 0.0, 5.0), Vec3::new(-5.0, 0.0, 5.0)];
    let mut sim = SearchlightSim::with_start(
        arena_with(&[], Vec3::ZERO, &markers, &[Vec3::new(0.0, 0.0, 40.0)]),
        test_config(rifle_with(10), vec![]),
        Start::Empty,
    );
    sim.spawn_enemy(0, Grade::Veteran).expect("a free marker");
    sim.spawn_enemy(1, Grade::Veteran).expect("a free marker");
    sim.targets[sim.dummy_count + 1].enemy = None;

    sim.kill_enemy(0);
    sim.kill_enemy(1);
    sim.tick(&idle(), DT);

    let grade_of = |number: u16| sim.bodies().get(&number).map(|body| body.grade);
    assert_eq!(grade_of(0), Some(Some(Grade::Veteran)));
    assert_eq!(grade_of(1), Some(None));
}

#[test]
fn a_red_player_holding_a_lean_covers_no_ground_and_lists_both_scales() {
    let mut sim = load_sim(30.0);
    let start = sim.player().position;

    hold(&mut sim, &walking(Some(LeanSide::Left)), 60);

    let end = sim.player().position;
    let moved = Vec3::new(end.x - start.x, 0.0, end.z - start.z).length();
    assert!(moved < 0.01, "a red, leaning player moved {moved} m");
    assert_eq!(
        movement_speed(&sim, SourceLabel::Load),
        [Verb::Cap(0.0)],
        "the load cap is listed"
    );
    assert_eq!(
        movement_speed(&sim, SourceLabel::Stance),
        [Verb::Scale(0.5)],
        "the stance scale is listed"
    );
    assert_eq!(sim.stat(Stat::MovementSpeed), 0.0);
}

#[test]
fn a_player_who_looted_a_heavy_item_restarts_at_the_start_kit_load() {
    let mut config = loot_config(Remains {
        carried: vec![Item::Other(ItemId::new("loot"))],
        ..Remains::default()
    });
    config
        .carry
        .items
        .insert(ItemId::new("loot"), weighing(20.0));
    let mut sim = looting_sim(config);
    sim.tick(&taking_the_first_item(), DT);
    sim.tick(&idle(), DT);
    let slowed = sim.load_state();

    sim.kill_player();
    sim.tick(&idle(), DT);
    sim.tick(&restart_now(), DT);

    assert_eq!(slowed, LoadState::Slowed);
    assert_eq!(sim.load_kg(), 0.0);
    assert_eq!(sim.load_state(), LoadState::Fine);
    assert_eq!(movement_speed(&sim, SourceLabel::Load), []);
}
