use crate::input::InventoryCommand;
use crate::mode::ArenaMode;
use crate::sim::test_fixtures::*;
use crate::sim::*;
use crate::test_support::{
    DT, SEARCH_TICKS, arena_with, arena_with_controls, flat_floor, mag, test_config, wave_tuning,
};

#[test]
fn a_dead_enemy_leaves_a_body_at_its_floor_point() {
    let markers = [BODY_AT, Vec3::new(4.0, 0.0, 6.0)];
    let arena = arena_with(&[], Vec3::ZERO, &markers, &[Vec3::new(0.0, 0.0, 10.0)]);
    let config = loot_config(two_magazines());
    let mut sim = SearchlightSim::start(arena, config.clone());
    sim.tick(&idle(), DT);
    assert!(sim.bodies().is_empty(), "nothing has died yet");

    sim.kill_enemy(0);
    sim.tick(&idle(), DT);
    sim.kill_enemy(1);
    sim.tick(&idle(), DT);

    let numbers: Vec<u16> = sim.bodies().keys().copied().collect();
    assert_eq!(numbers, [0, 1]);
    for (number, marker) in markers.iter().enumerate() {
        let body = &sim.bodies()[&u16::try_from(number).unwrap()];
        assert!(
            body.point.distance(*marker) < 0.05,
            "body {number} lies at {} not at {marker}",
            body.point
        );
        assert_eq!(body.remains, config.enemy_remains);
        assert!(!body.searched);
    }
}

#[test]
fn a_finished_search_opens_the_bodys_two_magazines() {
    let mut sim = sim_with_a_body(loot_config(two_magazines()), &[]);
    look_down_at_the_body(&mut sim);

    let (opened_on, feedback) = search(&mut sim, 30);

    let tick = opened_on.expect("the search never finished");
    let ticks = usize::try_from(SEARCH_TICKS).unwrap();
    assert!(
        (ticks - 1..=ticks + 1).contains(&tick),
        "the search finished on tick {tick}, not after about {ticks}"
    );
    assert!(feedback.contains(&Feedback::SearchOpened { body: 0 }));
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
fn use_on_a_living_enemy_starts_no_search() {
    let mut dead = sim_with_a_body(loot_config(two_magazines()), &[]);
    let mut living = loot_sim(loot_config(two_magazines()), &[]);
    look_down_at_the_body(&mut dead);
    look_down_at_the_body(&mut living);

    let (dead_opened, _) = search(&mut dead, 30);
    let (living_opened, feedback) = search(&mut living, 30);

    assert!(
        dead_opened.is_some(),
        "a dead enemy in the same place is searched"
    );
    assert_eq!(living_opened, None);
    assert!(
        !feedback.contains(&Feedback::SearchCancelled),
        "no search was started to cancel"
    );
    assert_eq!(living.looting(), None);
    assert_eq!(living.enemies_alive(), 1);
    assert!(living.bodies().is_empty());
}

#[test]
fn leaving_reach_cancels_the_search() {
    let mut config = loot_config(two_magazines());
    config.search_ticks = 90;
    let mut sim = sim_with_a_body(config, &[]);
    look_down_at_the_body(&mut sim);
    assert_eq!(sim.body_in_view(), Some(0), "the body starts in view");

    let mut feedback = Vec::new();
    sim.tick(&using(), DT);
    feedback.extend(sim.drain_feedback());
    for _ in 0..60 {
        sim.tick(&backing_away(), DT);
        feedback.extend(sim.drain_feedback());
    }
    for _ in 0..100 {
        sim.tick(&idle(), DT);
        feedback.extend(sim.drain_feedback());
    }

    let cancelled = feedback
        .iter()
        .filter(|feedback| **feedback == Feedback::SearchCancelled)
        .count();
    assert_eq!(cancelled, 1, "{feedback:?}");
    assert!(!opened(&feedback), "{feedback:?}");
    assert_eq!(sim.looting(), None);
}

#[test]
fn using_a_searched_body_again_opens_it_the_same_tick() {
    let mut sim = looting_sim(loot_config(two_magazines()));
    sim.tick(&asking(InventoryCommand::Close), DT);
    sim.drain_feedback();
    assert_eq!(sim.looting(), None);

    sim.tick(&using(), DT);

    assert_eq!(
        sim.drain_feedback(),
        [Feedback::SearchOpened { body: 0 }],
        "opened on the very tick of the press"
    );
    assert_eq!(sim.looting(), Some(0));
}

/// Where a second enemy stands, facing the player and out of the body's way.
const KILLER_AT: Vec3 = Vec3::new(-6.0, 0.0, 6.0);

/// A sim with a body at [`BODY_AT`] and a living enemy that shoots the player on sight
/// after a long reaction, for `damage` a shot. Searches take `search_ticks`.
fn sim_with_a_body_and_a_shooter(damage: u32, search_ticks: u32) -> SearchlightSim {
    let mut config = test_config(rifle_with(30), vec![]);
    config.enemy.patrol_speed = 0.0;
    config.enemy.reaction_ticks = 60;
    config.enemy.damage = damage;
    config.enemy_remains = two_magazines();
    config.search_ticks = search_ticks;
    let arena = arena_with(
        &[],
        Vec3::ZERO,
        &[BODY_AT, KILLER_AT],
        &[Vec3::new(-3.0, 0.0, 3.0)],
    );
    let mut sim = SearchlightSim::start(arena, config);
    sim.tick(&idle(), DT);
    sim.kill_enemy(0);
    sim.tick(&idle(), DT);
    sim.drain_feedback();
    sim
}

/// The index, counted from the sim's start, of the tick on which the shooter kills a player
/// who does nothing.
fn death_tick() -> usize {
    let mut sim = sim_with_a_body_and_a_shooter(100, SEARCH_TICKS);
    (0..300)
        .find(|_| {
            sim.tick(&idle(), DT);
            sim.drain_feedback().contains(&Feedback::PlayerDied)
        })
        .expect("the shooter never killed the player")
}

#[test]
fn a_move_queued_on_the_tick_the_player_dies_is_not_applied() {
    let death = death_tick();
    let mut sim = sim_with_a_body_and_a_shooter(100, 2);
    look_down_at_the_body(&mut sim);
    let (opened_on, _) = search(&mut sim, 30);
    let elapsed = 1 + opened_on.expect("the search never finished") + 1;
    assert!(elapsed < death, "the screen opens after the death tick");
    for _ in elapsed..death {
        sim.tick(&idle(), DT);
    }
    assert_eq!(sim.looting(), Some(0), "the screen is still open");
    assert!(!sim.player_body().is_dead());
    sim.drain_feedback();

    sim.tick(&taking_the_first_item(), DT);

    assert!(sim.drain_feedback().contains(&Feedback::PlayerDied));
    assert_eq!(sim.loadout().inventory().len(), 0, "{:?}", sim.loadout());
    assert_eq!(sim.bodies()[&0].remains, two_magazines());
}

/// Presses use so a `search_ticks` search would finish on tick `finish` of a sim whose
/// shooter does `damage` a shot, and returns each tick's feedback up to and including it.
fn feedback_of_a_search_finishing_on(
    finish: usize,
    damage: u32,
    search_ticks: u32,
) -> Vec<Vec<Feedback>> {
    let mut sim = sim_with_a_body_and_a_shooter(damage, search_ticks);
    look_down_at_the_body(&mut sim);
    let press = finish - usize::try_from(search_ticks).unwrap();
    (1..=finish)
        .map(|tick| {
            let command = if tick == press { using() } else { idle() };
            sim.tick(&command, DT);
            sim.drain_feedback()
        })
        .collect()
}

#[test]
fn a_search_finishing_on_the_tick_the_player_dies_opens_nothing() {
    let death = death_tick();
    let ticks = 20;
    // The same schedule against a shooter that cannot kill finishes the search on `death`.
    let control = feedback_of_a_search_finishing_on(death, 1, ticks);
    let last = control.last().expect("the schedule has ticks");
    assert!(opened(last), "the schedule misses the finish: {control:?}");

    let lethal = feedback_of_a_search_finishing_on(death, 100, ticks);

    let last = lethal.last().expect("the schedule has ticks");
    assert!(last.contains(&Feedback::PlayerDied), "{lethal:?}");
    assert!(!opened(last), "{lethal:?}");
    assert!(
        !last.contains(&Feedback::SearchCancelled),
        "death ends the search without a word: {lethal:?}"
    );
}

#[test]
fn restart_removes_bodies_and_restores_the_kit_and_inventory() {
    let mut config = loot_config(two_magazines());
    config.loadout = config
        .loadout
        .clone()
        .with_backpack(ItemId::new("backpack_small"))
        .with_inventory(vec![rag()]);
    let start = config.loadout.clone();
    let mut sim = looting_sim(config);
    sim.tick(&taking_the_first_item(), DT);
    assert_eq!(sim.loadout().inventory().len(), 2, "a magazine was taken");

    sim.kill_player();
    sim.tick(&idle(), DT);
    sim.tick(&restart_now(), DT);

    assert!(sim.bodies().is_empty(), "{:?}", sim.bodies());
    assert_eq!(sim.looting(), None);
    assert_eq!(sim.loadout(), &start);
    assert_eq!(sim.enemies_alive(), 1, "the enemy stands again");
}

#[test]
fn a_move_from_the_body_being_looted_applies_on_the_tick() {
    let mut sim = looting_sim(loot_config(two_magazines()));

    sim.tick(&taking_the_first_item(), DT);

    assert_eq!(sim.loadout().inventory().len(), 1);
    assert!(matches!(sim.loadout().inventory()[0], Item::Magazine(_)));
    assert_eq!(sim.bodies()[&0].remains.carried.len(), 1);
}

#[test]
fn a_move_from_a_body_not_being_looted_is_refused() {
    let mut config = loot_config(two_magazines());
    config.loadout = config.loadout.clone().with_inventory(vec![rag()]);
    let mut sim = sim_with_a_body(config, &[]);
    assert!(sim.bodies().contains_key(&0), "the enemy left a body");
    let (loadout, body) = (sim.loadout().clone(), sim.bodies()[&0].clone());

    sim.tick(&taking_the_first_item(), DT);
    sim.tick(
        &asking(InventoryCommand::Move {
            from: Source::Inventory(0),
            to: Place::Body,
        }),
        DT,
    );

    assert_eq!(sim.loadout(), &loadout);
    assert_eq!(sim.bodies()[&0], body);
}

#[test]
fn a_move_from_a_body_out_of_reach_is_refused() {
    let mut sim = looting_sim(loot_config(two_magazines()));
    for _ in 0..90 {
        sim.tick(&backing_away(), DT);
    }
    let (loadout, body) = (sim.loadout().clone(), sim.bodies()[&0].clone());

    sim.tick(&taking_the_first_item(), DT);

    assert_eq!(sim.loadout(), &loadout);
    assert_eq!(sim.bodies()[&0], body);
}

#[test]
fn looted_out_of_reach_is_true_only_while_a_body_screen_is_open_beyond_reach() {
    let mut in_reach = looting_sim(loot_config(two_magazines()));
    let mut closed = looting_sim(loot_config(two_magazines()));
    let mut beyond = looting_sim(loot_config(two_magazines()));
    let before_any_search = sim_with_a_body(loot_config(two_magazines()), &[]);
    in_reach.tick(&idle(), DT);
    closed.tick(&asking(InventoryCommand::Close), DT);
    for _ in 0..90 {
        closed.tick(&backing_away(), DT);
        beyond.tick(&backing_away(), DT);
    }

    assert_eq!(beyond.looting(), Some(0), "the screen stays open");
    assert_eq!(closed.looting(), None);
    assert!(!in_reach.looted_out_of_reach(), "open and in reach");
    assert!(!before_any_search.looted_out_of_reach(), "no screen yet");
    assert!(!closed.looted_out_of_reach(), "closed, then out of reach");
    assert!(beyond.looted_out_of_reach(), "open and out of reach");
}

#[test]
fn close_ends_the_looting() {
    let mut sim = looting_sim(loot_config(two_magazines()));
    let (loadout, body) = (sim.loadout().clone(), sim.bodies()[&0].clone());

    sim.tick(&asking(InventoryCommand::Close), DT);
    sim.tick(&taking_the_first_item(), DT);

    assert_eq!(sim.looting(), None);
    assert_eq!(sim.loadout(), &loadout, "a closed screen moves nothing");
    assert_eq!(sim.bodies()[&0], body);
}

#[test]
fn a_body_behind_a_wall_is_not_in_view() {
    let wall = (Vec3::new(-3.0, 0.0, 0.7), Vec3::new(3.0, 4.0, 0.8));
    let mut open = sim_with_a_body(loot_config(two_magazines()), &[]);
    let mut walled = sim_with_a_body(loot_config(two_magazines()), &[wall]);
    look_down_at_the_body(&mut open);
    look_down_at_the_body(&mut walled);

    let (opened_behind_the_wall, _) = search(&mut walled, 30);

    assert_eq!(open.body_in_view(), Some(0));
    assert_eq!(walled.body_in_view(), None);
    assert_eq!(opened_behind_the_wall, None);
    assert_eq!(walled.looting(), None);
}

#[test]
fn a_control_in_reach_keeps_the_use_over_a_body_in_view() {
    // The body lies 1 m ahead; the ray, 40 degrees down, passes 0.6 m from its point and
    // reaches the post 0.1 m after its closest approach, so the post does not hide the body
    // by being nearer: only the control's priority keeps the search from starting.
    let near = Vec3::new(0.0, 0.0, 1.0);
    let post = (Vec3::new(-0.3, 0.0, 1.45), Vec3::new(0.3, 1.0, 1.9));
    let route = [Vec3::new(0.0, 0.0, 10.0)];
    let pitch = -40.0_f32.to_radians();
    let with_post = arena_with_controls(&[], Vec3::ZERO, &[near], &route, &[post]);
    let mut mode = ArenaMode::new(with_post, loot_config(two_magazines()), wave_tuning(1));
    mode.sim_mut().kill_enemy(0);
    mode.tick(&idle(), DT);
    mode.tick(&turning(0.0, pitch), DT);
    assert_eq!(
        mode.sim().body_in_view(),
        Some(0),
        "the post does not hide the body"
    );
    assert_eq!(mode.sim().control_in_reach(), Some(0));
    assert_eq!(mode.tally().map(|tally| tally.wave), Some(1));

    mode.tick(&using(), DT);
    let mut feedback = mode.drain_feedback();
    for _ in 0..20 {
        mode.tick(&idle(), DT);
        feedback.extend(mode.drain_feedback());
    }

    assert_eq!(
        mode.tally().map(|tally| tally.wave),
        Some(2),
        "the control's action fired"
    );
    assert!(!opened(&feedback), "{feedback:?}");
    assert_eq!(mode.sim().looting(), None);
}

#[test]
fn a_body_in_line_but_beyond_search_reach_is_not_in_view() {
    let mut short = loot_config(two_magazines());
    short.search_reach = 1.0;
    let mut near = sim_with_a_body(loot_config(two_magazines()), &[]);
    let mut far = sim_with_a_body(short, &[]);
    look_down_at_the_body(&mut near);
    look_down_at_the_body(&mut far);

    let (opened_far, _) = search(&mut far, 30);

    assert_eq!(
        near.body_in_view(),
        Some(0),
        "dead on the ray and within the default reach"
    );
    assert_eq!(far.body_in_view(), None);
    assert_eq!(opened_far, None);
    assert_eq!(far.looting(), None);
}

#[test]
fn a_body_looked_at_just_short_of_its_point_is_in_view() {
    let mut sim = sim_with_a_body(loot_config(two_magazines()), &[]);
    let pitch = sim.eye_height().atan2(BODY_AT.z - 0.3);

    sim.tick(&turning(0.0, -pitch), DT);
    sim.drain_feedback();
    let (opened_on, _) = search(&mut sim, 30);

    assert_eq!(
        sim.body_in_view(),
        Some(0),
        "the floor ahead of it is not a wall"
    );
    assert!(opened_on.is_some(), "the search never finished");
}

#[test]
fn a_search_opens_exactly_search_ticks_after_the_press() {
    for ticks in [1_u32, 2, 6, 10] {
        let mut config = loot_config(two_magazines());
        config.search_ticks = ticks;
        let mut sim = sim_with_a_body(config, &[]);
        look_down_at_the_body(&mut sim);

        let (opened_on, _) = search(&mut sim, 30);

        assert_eq!(
            opened_on,
            Some(usize::try_from(ticks).unwrap()),
            "{ticks} ticks"
        );
    }
}

/// A sim looking at a body whose search takes `ticks`.
fn sim_to_search_for(ticks: u32) -> SearchlightSim {
    let mut config = loot_config(two_magazines());
    config.search_ticks = ticks;
    let mut sim = sim_with_a_body(config, &[]);
    look_down_at_the_body(&mut sim);
    sim
}

#[test]
fn search_progress_counts_from_the_press() {
    let mut sim = sim_to_search_for(10);
    assert_eq!(sim.search_progress(), None, "no search before the press");

    sim.tick(&using(), DT);
    assert_eq!(
        sim.search_progress(),
        Some(SearchProgress {
            elapsed: 0,
            total: 10
        })
    );

    for elapsed in 1..=3 {
        sim.tick(&idle(), DT);
        assert_eq!(
            sim.search_progress(),
            Some(SearchProgress { elapsed, total: 10 })
        );
    }
}

#[test]
fn changing_search_ticks_mid_search_keeps_the_started_total() {
    let mut sim = sim_to_search_for(10);
    sim.tick(&using(), DT);
    sim.tick(&idle(), DT);

    sim.origin.1.search_ticks = 40;
    sim.tick(&idle(), DT);

    assert_eq!(
        sim.search_progress(),
        Some(SearchProgress {
            elapsed: 2,
            total: 10
        })
    );
}

#[test]
fn a_one_tick_search_shows_progress_after_the_press_and_opens_the_next_tick() {
    let mut sim = sim_to_search_for(1);

    sim.tick(&using(), DT);
    assert_eq!(
        sim.search_progress(),
        Some(SearchProgress {
            elapsed: 0,
            total: 1
        })
    );
    assert_eq!(sim.looting(), None);

    sim.tick(&idle(), DT);

    assert_eq!(sim.search_progress(), None);
    assert_eq!(sim.looting(), Some(0));
}

#[test]
fn pressing_use_again_mid_search_does_not_reset_the_progress() {
    let mut sim = sim_to_search_for(10);
    sim.tick(&using(), DT);
    sim.tick(&idle(), DT);
    sim.tick(&idle(), DT);

    sim.tick(&using(), DT);
    assert_eq!(
        sim.search_progress(),
        Some(SearchProgress {
            elapsed: 3,
            total: 10
        })
    );

    sim.tick(&idle(), DT);
    assert_eq!(
        sim.search_progress(),
        Some(SearchProgress {
            elapsed: 4,
            total: 10
        })
    );
}

#[test]
fn a_cancelled_search_has_no_progress() {
    let mut sim = sim_to_search_for(90);
    sim.tick(&using(), DT);
    assert!(sim.search_progress().is_some());

    for _ in 0..60 {
        sim.tick(&backing_away(), DT);
    }

    assert_eq!(sim.search_progress(), None);
}

#[test]
fn reopening_a_searched_body_has_no_progress() {
    let mut sim = looting_sim(loot_config(two_magazines()));
    sim.tick(&asking(InventoryCommand::Close), DT);

    sim.tick(&using(), DT);

    assert_eq!(sim.looting(), Some(0));
    assert_eq!(sim.search_progress(), None);
}

#[test]
fn an_inventory_move_applies_with_no_body_being_looted() {
    let mut config = test_config(rifle_with(30), vec![]);
    config.loadout = Loadout::new(rifle_with(30), empty_rig(2))
        .with_inventory(vec![rag(), Item::Magazine(mag(30, 30))]);
    let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);

    sim.tick(
        &asking(InventoryCommand::Move {
            from: Source::Inventory(1),
            to: Place::MagazineSlots,
        }),
        DT,
    );

    assert_eq!(sim.rig().slots(), [Some(mag(30, 30)), None]);
    assert_eq!(sim.loadout().inventory(), [rag()]);
}

#[test]
fn a_dying_player_ends_the_looting_and_moves_nothing() {
    let mut sim = looting_sim(loot_config(two_magazines()));
    let (loadout, body) = (sim.loadout().clone(), sim.bodies()[&0].clone());

    sim.kill_player();
    sim.tick(&idle(), DT);
    sim.tick(&taking_the_first_item(), DT);

    assert_eq!(sim.looting(), None);
    assert!(sim.player_body().is_dead(), "no restart was asked for");
    assert_eq!(sim.loadout(), &loadout);
    assert_eq!(sim.bodies()[&0], body);
}
