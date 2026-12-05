use crate::input::InventoryCommand;
use crate::sim::test_fixtures::*;
use crate::sim::*;
use crate::test_support::{DT, ammo_box, flat_floor, mag, test_config, with_round_defs};

#[test]
fn loading_from_a_box_of_ten_takes_ten_load_steps_and_the_box_is_gone() {
    let mut sim = loading_sim(
        rifle_with(10),
        vec![],
        vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)],
    );

    sim.tick(&loading(Source::Inventory(0), 1), DT);
    idle_for(&mut sim, 10 * L - 1);
    let before_the_last = (magazine_at(&sim, 0).rounds(), boxed_in(&sim, 1));
    idle_for(&mut sim, 1);

    assert_eq!(
        before_the_last,
        (9, Some(1)),
        "nine steps in, one round left"
    );
    assert_eq!(magazine_at(&sim, 0).rounds(), 10);
    assert_eq!(sim.loadout().inventory().len(), 1, "the empty box is gone");
    idle_for(&mut sim, 3 * L);
    assert_eq!(magazine_at(&sim, 0).rounds(), 10, "the load has ended");
}

#[test]
fn one_round_loads_every_load_ticks() {
    for load_ticks in [1_u32, 5] {
        let ticks = load_ticks as usize;
        let mut config = with_round_defs(test_config(rifle_with(10), vec![]));
        config.load_ticks = load_ticks;
        config.loadout = config
            .loadout
            .with_inventory(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)]);
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);

        sim.tick(&loading(Source::Inventory(0), 1), DT);
        idle_for(&mut sim, ticks - 1);
        let early = magazine_at(&sim, 0).rounds();
        idle_for(&mut sim, 1);
        let first = magazine_at(&sim, 0).rounds();
        idle_for(&mut sim, ticks);
        let second = magazine_at(&sim, 0).rounds();

        assert_eq!(
            (early, first, second),
            (0, 1, 2),
            "{load_ticks} ticks a round"
        );
    }
}

#[test]
fn at_1500_ms_four_rounds_take_six_seconds() {
    // 1500 ms a round is 90 ticks at 60 Hz, so four rounds are 360 ticks.
    let slow = |command: SearchlightCommand| SearchlightCommand {
        load_ticks: Some(90),
        ..command
    };
    let mut sim = loading_sim(
        rifle_with(10),
        vec![],
        vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)],
    );

    sim.tick(&slow(loading(Source::Inventory(0), 1)), DT);
    for _ in 0..359 {
        sim.tick(&slow(idle()), DT);
    }
    let just_before = magazine_at(&sim, 0).rounds();
    sim.tick(&slow(idle()), DT);
    let at_six_seconds = magazine_at(&sim, 0).rounds();
    for _ in 0..89 {
        sim.tick(&slow(idle()), DT);
    }
    let before_the_fifth = magazine_at(&sim, 0).rounds();
    sim.tick(&slow(idle()), DT);

    assert_eq!(just_before, 3, "three rounds in just short of six seconds");
    assert_eq!(at_six_seconds, 4, "the fourth round at six seconds");
    assert_eq!(before_the_fifth, 4);
    assert_eq!(magazine_at(&sim, 0).rounds(), 5);
}

/// The rounds in the magazine after a load started under `start_ticks` has run `after` more
/// ticks, each under `ticks_at(index)` from index 1.
fn rounds_after(
    start_ticks: Option<u32>,
    after: usize,
    ticks_at: impl Fn(usize) -> Option<u32>,
) -> u32 {
    let mut sim = loading_sim(
        rifle_with(10),
        vec![],
        vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)],
    );
    sim.tick(
        &SearchlightCommand {
            load_ticks: start_ticks,
            ..loading(Source::Inventory(0), 1)
        },
        DT,
    );
    for index in 1..=after {
        let command = SearchlightCommand {
            load_ticks: ticks_at(index),
            ..idle()
        };
        sim.tick(&command, DT);
    }
    magazine_at(&sim, 0).rounds()
}

#[test]
fn a_load_time_changed_mid_load_leaves_the_round_in_flight_and_times_the_next() {
    // The load starts under 90 ticks; every tick after it carries 30.
    let slow_then_quick = |_index: usize| Some(30);

    let checkpoints =
        [89, 90, 119, 120, 150].map(|idle| rounds_after(Some(90), idle, slow_then_quick));

    assert_eq!(
        checkpoints,
        [0, 1, 1, 2, 3],
        "the first round lands on its 90-tick schedule, then 30 ticks a round"
    );
}

#[test]
fn the_longest_and_shortest_load_times_set_the_pace() {
    let at = |ticks: u32, idle: usize| rounds_after(Some(ticks), idle, |_| Some(ticks));

    assert_eq!([at(120, 239), at(120, 240)], [1, 2], "2000 ms a round");
    assert_eq!([at(15, 59), at(15, 60)], [3, 4], "250 ms a round");
}

#[test]
fn a_command_carrying_no_load_ticks_loads_at_the_configs_pace() {
    let at = |idle: usize| rounds_after(None, idle, |_| None);

    assert_eq!([at(L - 1), at(L)], [0, 1]);
}

#[test]
fn closing_the_screen_after_four_load_steps_keeps_four_loaded_and_six_boxed() {
    let mut sim = loading_sim(
        rifle_with(10),
        vec![],
        vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)],
    );

    sim.tick(&loading(Source::Inventory(0), 1), DT);
    idle_for(&mut sim, 4 * L);
    sim.tick(&asking(InventoryCommand::Close), DT);
    idle_for(&mut sim, 3 * L);

    assert_eq!(magazine_at(&sim, 0).rounds(), 4);
    assert_eq!(boxed_in(&sim, 1), Some(6));
}

#[test]
fn five_ball_then_five_ap_loaded_fire_ap_first() {
    let mut sim = loading_sim(
        rifle_with(0),
        vec![mag(30, 0)],
        vec![ammo_box("test_round", 5), ammo_box("test_round_ap", 5)],
    );

    sim.tick(&loading(Source::MagazineSlot(0), 0), DT);
    idle_for(&mut sim, 5 * L);
    sim.tick(&loading(Source::MagazineSlot(0), 0), DT);
    idle_for(&mut sim, 5 * L);
    sim.tick(&reload(), DT);
    idle_for(&mut sim, 12);

    assert_eq!(
        sim.loadout().inventory(),
        [Item::Magazine(mag(30, 0))],
        "both boxes were emptied, and the reload stowed the rifle's spent magazine"
    );
    let mut chambered = Vec::new();
    let mut fired = 0;
    for _ in 0..10 {
        chambered.push(sim.rifle().chamber().cloned());
        let ticks = run(&mut sim, &[pull(), idle(), idle()]);
        fired += fired_on(&ticks).len();
    }
    let ball = Some(ItemId::new("test_round"));
    let ap = Some(ItemId::new("test_round_ap"));
    assert_eq!(fired, 10);
    assert_eq!(
        chambered[..5],
        [ap.clone(), ap.clone(), ap.clone(), ap.clone(), ap]
    );
    assert_eq!(
        chambered[5..],
        [ball.clone(), ball.clone(), ball.clone(), ball.clone(), ball]
    );
    assert_eq!(sim.rifle().chamber(), None);
}

#[test]
fn a_ball_and_an_ap_hit_report_each_profiles_damage() {
    for (round, damage) in [("test_round", 30), ("test_round_ap", 55)] {
        let mut config = with_round_defs(test_config(rifle_with(0), vec![mag(30, 0)]));
        config.loadout = config.loadout.with_inventory(vec![ammo_box(round, 3)]);
        let mut sim = dummy_ahead(10.0, BodyPart::Torso, config);
        sim.tick(&loading(Source::MagazineSlot(0), 0), DT);
        idle_for(&mut sim, 3 * L);
        sim.tick(&reload(), DT);
        idle_for(&mut sim, 12);
        sim.drain_feedback();

        let ticks = fire_and_wait(&mut sim, pull_without_gravity(), 60);

        let damages: Vec<u32> = ticks
            .iter()
            .flatten()
            .filter_map(|feedback| match feedback {
                Feedback::Hit { report, .. } => Some(report.damage),
                _ => None,
            })
            .collect();
        assert_eq!(damages, [damage], "a hit by {round}");
    }
}

#[test]
fn a_move_while_loading_ends_the_load_then_moves() {
    // Each command leaves the indices the load holds valid, so only ending the load stops it.
    let cases = [
        (
            "a move",
            bandage(),
            asking(InventoryCommand::Move {
                from: Source::Inventory(2),
                to: Place::Inventory,
            }),
            bandage(),
        ),
        (
            "a wear",
            rig_item("rig_five"),
            wearing(2),
            rig_item("test_rig"),
        ),
    ];
    for (label, last, command, last_after) in cases {
        let config = with_round_defs(with_gear_to_wear(
            test_config(rifle_with(10), vec![]),
            vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10), last],
        ));
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);

        sim.tick(&loading(Source::Inventory(0), 1), DT);
        idle_for(&mut sim, L);
        sim.tick(&command, DT);
        idle_for(&mut sim, 3 * L);

        assert_eq!(
            sim.loadout().inventory(),
            [
                Item::Magazine(mag(30, 1)),
                ammo_box("test_round", 9),
                last_after
            ],
            "{label} ends the load after the one round that went in, and still applies"
        );
    }
}

#[test]
fn a_second_load_while_loading_ends_the_first() {
    let mut sim = loading_sim(
        rifle_with(10),
        vec![],
        vec![
            Item::Magazine(mag(30, 0)),
            Item::Magazine(mag(30, 0)),
            ammo_box("test_round", 20),
        ],
    );

    sim.tick(&loading(Source::Inventory(0), 2), DT);
    idle_for(&mut sim, L);
    sim.tick(&loading(Source::Inventory(1), 2), DT);
    idle_for(&mut sim, 3 * L);

    assert_eq!(magazine_at(&sim, 0).rounds(), 1, "the first stopped");
    assert_eq!(magazine_at(&sim, 1).rounds(), 3, "the second loads on");
    assert_eq!(boxed_in(&sim, 2), Some(16));
}

#[test]
fn a_load_while_looting_is_refused() {
    let mut config = with_round_defs(loot_config(two_magazines()));
    config.loadout = config
        .loadout
        .with_inventory(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)]);
    let mut sim = looting_sim(config);
    let before = sim.loadout().clone();

    sim.tick(&loading(Source::Inventory(0), 1), DT);
    idle_for(&mut sim, 2 * L);
    let while_looting = sim.loadout().clone();
    sim.tick(&asking(InventoryCommand::Close), DT);
    sim.tick(&loading(Source::Inventory(0), 1), DT);
    idle_for(&mut sim, 2 * L);

    assert_eq!(while_looting, before, "nothing loads on the loot screen");
    assert_eq!(sim.looting(), None);
    assert_eq!(magazine_at(&sim, 0).rounds(), 2, "the gear screen loads");
    assert_eq!(boxed_in(&sim, 1), Some(8));
}

#[test]
fn a_load_while_searching_is_refused() {
    let mut config = with_round_defs(loot_config(two_magazines()));
    config.loadout = config
        .loadout
        .with_inventory(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)]);
    let mut sim = sim_with_a_body(config, &[]);
    look_down_at_the_body(&mut sim);
    sim.tick(&using(), DT);
    assert_eq!(sim.searching(), Some(0), "the search has begun");
    let before = sim.loadout().clone();

    sim.tick(&loading(Source::Inventory(0), 1), DT);
    idle_for(&mut sim, L);

    assert_eq!(sim.searching(), Some(0), "the search goes on");
    assert_eq!(sim.loadout(), &before);
}

#[test]
fn a_refused_load_changes_nothing_and_starts_no_load() {
    let mut sim = loading_sim(
        rifle_with(10),
        vec![],
        vec![
            Item::Magazine(mag(30, 0)),
            ammo_box("test_round_other", 5),
            ammo_box("test_round", 10),
        ],
    );
    let before = sim.loadout().clone();

    sim.tick(&loading(Source::Inventory(0), 1), DT);
    idle_for(&mut sim, 2 * L);
    let after_the_refusal = sim.loadout().clone();
    sim.tick(&loading(Source::Inventory(0), 2), DT);
    idle_for(&mut sim, 2 * L);

    assert_eq!(after_the_refusal, before, "another caliber loads nothing");
    assert_eq!(
        magazine_at(&sim, 0).rounds(),
        2,
        "a load of the right caliber goes on"
    );
    assert_eq!(boxed_in(&sim, 1), Some(5));
    assert_eq!(boxed_in(&sim, 2), Some(8));
}

#[test]
fn a_load_from_a_box_of_another_caliber_loads_nothing_and_ends() {
    let mut sim = loading_sim(
        rifle_with(10),
        vec![],
        vec![Item::Magazine(mag(30, 0)), ammo_box("test_round_other", 5)],
    );
    let before = sim.loadout().clone();

    sim.tick(&loading(Source::Inventory(0), 1), DT);
    idle_for(&mut sim, L);
    let ended = sim.loading();
    idle_for(&mut sim, 2 * L);

    assert_eq!(ended, None, "the first step refused and ended the load");
    assert_eq!(sim.loading(), None);
    assert_eq!(sim.loadout(), &before);
}

#[test]
fn a_reload_that_swaps_the_loading_slot_magazine_ends_the_load() {
    let mut sim = loading_sim(
        rifle_with(5),
        vec![mag(30, 0)],
        vec![ammo_box("test_round", 10)],
    );

    sim.tick(&loading(Source::MagazineSlot(0), 0), DT);
    sim.tick(&reload(), DT);
    idle_for(&mut sim, 6 * L);

    let loaded = sim.rifle().magazine().rounds();
    assert_eq!(
        sim.rig().slots(),
        [None],
        "the magazine being loaded went into the rifle, leaving its slot free"
    );
    assert_eq!(
        sim.loadout().inventory().last(),
        Some(&Item::Magazine(mag(30, 4))),
        "the rifle's old magazine went to the inventory and was not loaded into"
    );
    assert_eq!(sim.loading(), None, "the reload ended the load");
    assert_eq!(
        boxed_in(&sim, 0),
        Some(10 - loaded),
        "every round that left the box is in the magazine the reload put in the rifle"
    );
    assert!(loaded >= 1, "some rounds went in before the swap");
}

#[test]
fn a_reload_from_slot_one_ends_a_load_on_slot_one() {
    use crate::test_support::foreign_mag;

    // Slot 0 holds a magazine the rifle cannot take, so the reload takes slot 1.
    let mut sim = loading_sim(
        rifle_with(5),
        vec![foreign_mag(30, 0), mag(30, 0)],
        vec![ammo_box("test_round", 10)],
    );

    sim.tick(&loading(Source::MagazineSlot(1), 0), DT);
    sim.tick(&reload(), DT);
    idle_for(&mut sim, 6 * L);

    let loaded = sim.rifle().magazine().rounds();
    assert_eq!(sim.loading(), None);
    assert_eq!(
        sim.rig().slots(),
        [Some(foreign_mag(30, 0)), None],
        "the magazine from slot 1 went into the rifle, leaving the slot free"
    );
    assert_eq!(
        sim.loadout().inventory().last(),
        Some(&Item::Magazine(mag(30, 4))),
        "the old rifle magazine went to the inventory and was not loaded into"
    );
    assert_eq!(boxed_in(&sim, 0), Some(10 - loaded));
}

#[test]
fn a_reload_from_slot_one_leaves_a_load_on_slot_zero_going() {
    use crate::test_support::foreign_mag;

    let mut sim = loading_sim(
        rifle_with(5),
        vec![foreign_mag(30, 0), mag(30, 0)],
        vec![ammo_box("test_round", 10)],
    );

    sim.tick(&loading(Source::MagazineSlot(0), 0), DT);
    sim.tick(&reload(), DT);
    idle_for(&mut sim, 6 * L);

    assert_eq!(sim.loading(), Some(Source::MagazineSlot(0)));
    assert_eq!(
        sim.rig().slots(),
        [Some(foreign_mag(30, 6)), None],
        "slot 0 kept loading through the reload from slot 1"
    );
    assert_eq!(
        sim.loadout().inventory().last(),
        Some(&Item::Magazine(mag(30, 4)))
    );
    assert_eq!(boxed_in(&sim, 0), Some(4));
}

#[test]
fn death_ends_a_load_and_a_restart_does_not_resume_it() {
    let mut sim = loading_sim(
        rifle_with(10),
        vec![],
        vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)],
    );
    let start = sim.loadout().clone();
    sim.tick(&loading(Source::Inventory(0), 1), DT);
    idle_for(&mut sim, L);
    assert_eq!(magazine_at(&sim, 0).rounds(), 1, "the load was under way");

    sim.kill_player();
    sim.tick(&idle(), DT);
    sim.tick(&restart_now(), DT);
    idle_for(&mut sim, 3 * L);

    assert_eq!(sim.loadout(), &start, "the restart kit is not loaded into");
}

/// A sim on open ground whose rig holds `spares` and whose inventory holds `inventory`, with
/// the given reload and charge times.
fn hand_reload_sim(
    rifle: Firearm,
    spares: Vec<Magazine>,
    inventory: Vec<Item>,
    times: (u32, u32),
) -> SearchlightSim {
    let mut config = test_config(rifle, spares);
    (config.reload_ticks, config.charge_ticks) = times;
    config.loadout = config.loadout.with_inventory(inventory);
    SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config)
}

fn hand_reloading(from: Source) -> SearchlightCommand {
    asking(InventoryCommand::HandReload { from })
}

#[test]
fn a_hand_reload_seats_the_inventory_magazine_after_the_normal_time() {
    let mut sim = hand_reload_sim(
        rifle_with(10),
        vec![],
        vec![rag(), Item::Magazine(mag(30, 30))],
        (10, 4),
    );
    let mut script = vec![hand_reloading(Source::Inventory(1))];
    script.extend([idle(); 10]);

    let started = run(&mut sim, &script[..1]);
    let held = (
        sim.loadout().staged().cloned(),
        sim.rifle().magazine().clone(),
        sim.loadout().inventory().to_vec(),
    );
    let rest = run(&mut sim, &script[1..]);

    assert_eq!(started, [vec![]]);
    assert_eq!(held.0, Some(mag(30, 30)), "the magazine is in hand");
    assert_eq!(held.1, mag(30, 9), "the rifle keeps its own until the end");
    assert_eq!(held.2, [rag()]);
    assert!(rest[..9].iter().all(Vec::is_empty), "{rest:?}");
    assert_eq!(rest[9], [Feedback::ReloadDone]);
    assert_eq!(sim.rifle().magazine(), &mag(30, 30));
    assert_eq!(sim.loadout().staged(), None);
    assert_eq!(
        sim.loadout().inventory(),
        [rag(), Item::Magazine(mag(30, 9))]
    );
}

#[test]
fn the_rifle_cannot_fire_during_a_hand_reload() {
    let mut sim = hand_reload_sim(
        rifle_with(10),
        vec![],
        vec![Item::Magazine(mag(30, 30))],
        (10, 4),
    );
    let mut script = vec![hand_reloading(Source::Inventory(0))];
    script.extend([pull(); 9]);
    script.push(idle());

    let ticks = run(&mut sim, &script);

    assert!(fired_on(&ticks).is_empty(), "{ticks:?}");
    assert!(
        ticks.iter().flatten().all(|fb| *fb != Feedback::Dry),
        "{ticks:?}"
    );
    assert_eq!(ticks[10], [Feedback::ReloadDone]);
}

#[test]
fn a_hand_reload_on_an_empty_chamber_adds_the_charge_time() {
    let mut sim = hand_reload_sim(
        rifle_with(0),
        vec![],
        vec![Item::Magazine(mag(30, 30))],
        (10, 4),
    );
    let mut script = vec![hand_reloading(Source::Inventory(0))];
    script.extend([idle(); 14]);

    let ticks = run(&mut sim, &script);

    assert_eq!(ticks[..14], vec![vec![]; 14][..], "{ticks:?}");
    assert_eq!(ticks[14], [Feedback::ReloadDone]);
    assert_eq!(sim_rounds(&sim), (true, 29));
    assert_eq!(
        sim.loadout().inventory(),
        [Item::Magazine(mag(30, 0))],
        "the empty magazine was stowed"
    );
}

#[test]
fn a_hand_reload_during_a_reload_is_refused() {
    let mut sim = hand_reload_sim(
        rifle_with(10),
        vec![mag(30, 20)],
        vec![Item::Magazine(mag(30, 30))],
        (10, 4),
    );
    let mut script = vec![
        reload(),
        idle(),
        idle(),
        hand_reloading(Source::Inventory(0)),
    ];
    script.extend([idle(); 10]);

    let ticks = run(&mut sim, &script);

    let done: Vec<usize> = ticks
        .iter()
        .enumerate()
        .filter(|(_, fb)| fb.contains(&Feedback::ReloadDone))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(done, [10], "{ticks:?}");
    assert_eq!(sim.rifle().magazine(), &mag(30, 20), "the key reload's");
    assert_eq!(sim.loadout().staged(), None);
    assert_eq!(
        sim.loadout().inventory(),
        [Item::Magazine(mag(30, 30)), Item::Magazine(mag(30, 9))],
        "the refused magazine never left the inventory"
    );
}

#[test]
fn a_key_reload_during_a_hand_reload_is_refused() {
    let mut sim = hand_reload_sim(
        rifle_with(10),
        vec![mag(30, 20)],
        vec![Item::Magazine(mag(30, 30))],
        (10, 4),
    );
    let mut script = vec![hand_reloading(Source::Inventory(0)), idle(), reload()];
    script.extend([idle(); 12]);

    let ticks = run(&mut sim, &script);

    let done: Vec<usize> = ticks
        .iter()
        .enumerate()
        .filter(|(_, fb)| fb.contains(&Feedback::ReloadDone))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(done, [10], "{ticks:?}");
    assert_eq!(sim.rifle().magazine(), &mag(30, 30), "the hand reload's");
    assert_eq!(
        sim.rig().slots(),
        [Some(mag(30, 20))],
        "the rig is untouched"
    );
}

#[test]
fn a_hand_reload_of_something_that_does_not_fit_starts_no_reload() {
    use crate::test_support::foreign_mag;

    let refused = [
        (vec![rag()], Source::Inventory(0)),
        (
            vec![Item::Magazine(foreign_mag(30, 30))],
            Source::Inventory(0),
        ),
        (vec![Item::Magazine(mag(30, 30))], Source::Inventory(1)),
        (vec![Item::Magazine(mag(30, 30))], Source::MagazineSlot(0)),
        (vec![Item::Magazine(mag(30, 30))], Source::BodyCarried(0)),
    ];
    for (inventory, from) in refused {
        let mut sim = hand_reload_sim(
            rifle_with(10),
            vec![mag(30, 20)],
            inventory.clone(),
            (10, 4),
        );
        let before = sim.loadout().clone();

        let ticks = run(&mut sim, &[hand_reloading(from), pull()]);

        assert_eq!(ticks[1], [Feedback::Fired], "{inventory:?} from {from:?}");
        assert_eq!(sim.loadout().staged(), None, "{inventory:?} from {from:?}");
        assert_eq!(sim.loadout().inventory(), inventory, "{from:?}");
        assert_eq!(sim.loadout().rig(), before.rig(), "{from:?}");
    }
}

#[test]
fn closing_the_screen_does_not_cancel_a_hand_reload() {
    let mut sim = hand_reload_sim(
        rifle_with(10),
        vec![],
        vec![Item::Magazine(mag(30, 30))],
        (10, 4),
    );
    let mut script = vec![
        hand_reloading(Source::Inventory(0)),
        idle(),
        asking(InventoryCommand::Close),
    ];
    script.extend([idle(); 8]);

    let ticks = run(&mut sim, &script);

    assert!(ticks[..10].iter().all(Vec::is_empty), "{ticks:?}");
    assert_eq!(ticks[10], [Feedback::ReloadDone]);
    assert_eq!(sim.rifle().magazine(), &mag(30, 30));
    assert_eq!(sim.loadout().staged(), None);
}

#[test]
fn wearing_a_rig_during_a_hand_reload_returns_the_staged_magazine() {
    let mut sim = sim_wearing(
        vec![mag(30, 20)],
        vec![rig_item("rig_five"), Item::Magazine(mag(30, 30))],
    );

    run(&mut sim, &[hand_reloading(Source::Inventory(1)), idle()]);
    let staged = sim.loadout().staged().cloned();
    let mut script = vec![wearing(0), pull()];
    script.extend([idle(); 12]);
    let ticks = run(&mut sim, &script);

    assert_eq!(staged, Some(mag(30, 30)), "the reload had begun");
    assert_eq!(ticks[1], [Feedback::Fired], "the reload stopped");
    assert!(
        ticks.iter().flatten().all(|fb| *fb != Feedback::ReloadDone),
        "{ticks:?}"
    );
    assert_eq!(sim.loadout().staged(), None);
    assert_eq!(
        sim.loadout().inventory(),
        [
            rig_item("test_rig"),
            Item::Magazine(mag(30, 20)),
            Item::Magazine(mag(30, 30))
        ],
        "the old rig's magazines, then the staged one at the end"
    );
    assert_eq!(sim.rifle().magazine(), &mag(30, 8));
}

#[test]
fn a_death_during_a_hand_reload_drops_the_staged_magazine_and_a_restart_rebuilds_the_kit() {
    let mut sim = hand_reload_sim(
        rifle_with(10),
        vec![mag(30, 20)],
        vec![Item::Magazine(mag(30, 30))],
        (10, 4),
    );
    let start = sim.loadout().clone();
    run(&mut sim, &[hand_reloading(Source::Inventory(0)), idle()]);
    assert!(sim.loadout().staged().is_some(), "the reload had begun");

    sim.kill_player();
    sim.tick(&idle(), DT);
    sim.tick(&restart_now(), DT);
    let ticks = run(&mut sim, &[idle(); 12]);

    assert_eq!(sim.loadout(), &start);
    assert!(
        ticks.iter().flatten().all(|fb| *fb != Feedback::ReloadDone),
        "{ticks:?}"
    );
}

#[test]
fn a_hand_reload_begun_in_a_cooldown_blocks_pulls_until_it_ends_and_leaves_no_cooldown() {
    for cooldown_ticks in [3, 30] {
        let mut config = test_config(rifle_with(10), vec![]);
        config.cooldown_ticks = cooldown_ticks;
        config.loadout = config
            .loadout
            .with_inventory(vec![Item::Magazine(mag(30, 30))]);
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
        let mut script = vec![pull(), hand_reloading(Source::Inventory(0))];
        script.extend([pull(); 9]);
        script.push(pull());
        script.push(pull());

        let ticks = run(&mut sim, &script);

        for (i, fb) in ticks.iter().enumerate().take(11).skip(1) {
            assert!(
                !fb.contains(&Feedback::Fired) && !fb.contains(&Feedback::Dry),
                "cooldown {cooldown_ticks}: tick {i} acted during the reload: {fb:?}"
            );
        }
        assert_eq!(ticks[0], [Feedback::Fired]);
        assert_eq!(ticks[11], [Feedback::ReloadDone, Feedback::Fired]);
        assert_eq!(
            ticks[12],
            [],
            "the ordinary cooldown still applies after a shot"
        );
    }
}

#[test]
fn a_key_reload_over_carry_capacity_still_stows_the_spent_magazine_last() {
    let config =
        crate::test_support::carrying(test_config(rifle_with(10), vec![mag(30, 30)]), 60.0);
    let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
    let mut script = vec![reload()];
    script.extend([idle(); 10]);

    let ticks = run(&mut sim, &script);

    assert_eq!(ticks[10], [Feedback::ReloadDone]);
    assert_eq!(
        sim.loadout().inventory(),
        [
            Item::Other(ItemId::new("ballast")),
            Item::Magazine(mag(30, 9))
        ]
    );
}

#[test]
fn a_hand_reload_while_loading_ends_the_load_then_begins() {
    // The first case hand-reloads the magazine being loaded; the second another one.
    for (loaded, staged_rounds) in [(0, 1), (1, 0)] {
        let mut sim = loading_sim(
            rifle_with(10),
            vec![],
            vec![
                Item::Magazine(mag(30, 0)),
                Item::Magazine(mag(30, 0)),
                ammo_box("test_round", 10),
            ],
        );
        sim.tick(&loading(Source::Inventory(loaded), 2), DT);
        idle_for(&mut sim, L);
        assert_eq!(boxed_in(&sim, 2), Some(9), "one round went in");

        sim.tick(&hand_reloading(Source::Inventory(0)), DT);
        let after = (
            sim.loading(),
            sim.loadout().staged().map(Magazine::rounds),
            boxed_in(&sim, 1),
        );
        idle_for(&mut sim, 3 * L);

        let label = format!("loading magazine {loaded}");
        assert_eq!(after, (None, Some(staged_rounds), Some(9)), "{label}");
        assert_eq!(
            boxed_in(&sim, 1),
            Some(9),
            "{label}: no round went in later"
        );
        assert_eq!(
            sim.loadout().staged().map(Magazine::rounds),
            Some(staged_rounds)
        );
    }
}

#[test]
fn a_hand_reload_while_looting_is_refused() {
    let mut config = loot_config(two_magazines());
    config.loadout = config
        .loadout
        .with_inventory(vec![Item::Magazine(mag(30, 30))]);
    let mut sim = looting_sim(config);
    let before = sim.loadout().clone();

    sim.tick(&hand_reloading(Source::Inventory(0)), DT);
    let refused = (sim.loadout().clone(), sim.looting());
    sim.tick(&asking(InventoryCommand::Close), DT);
    sim.tick(&hand_reloading(Source::Inventory(0)), DT);

    assert_eq!(refused, (before, Some(0)));
    assert_eq!(
        sim.loadout().staged(),
        Some(&mag(30, 30)),
        "on the gear screen it begins"
    );
}

#[test]
fn a_hand_reload_after_the_player_died_stages_nothing() {
    let mut sim = hand_reload_sim(
        rifle_with(10),
        vec![],
        vec![Item::Magazine(mag(30, 30))],
        (10, 4),
    );
    let before = sim.loadout().clone();

    sim.kill_player();
    sim.tick(&idle(), DT);
    sim.tick(&hand_reloading(Source::Inventory(0)), DT);
    let ticks = run(&mut sim, &[idle(); 12]);

    assert!(sim.player_body().is_dead());
    assert_eq!(sim.loadout(), &before);
    assert!(ticks.iter().flatten().all(|fb| *fb != Feedback::ReloadDone));
}

#[test]
fn a_put_in_a_slot_on_the_magazine_being_loaded_ends_the_load_and_keeps_its_rounds() {
    let mut config = crate::test_support::with_round_defs(test_config(rifle_with(5), vec![]));
    config.loadout = Loadout::new(
        rifle_with(5),
        Rig::new(ItemId::new("test_rig"), &crate::test_support::rig_spec(1)),
    )
    .with_inventory(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)]);
    let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
    sim.tick(&loading(Source::Inventory(0), 1), DT);
    idle_for(&mut sim, L);
    assert_eq!(sim.loading(), Some(Source::Inventory(0)));

    sim.tick(
        &asking(InventoryCommand::Move {
            from: Source::Inventory(0),
            to: Place::MagazineSlots,
        }),
        DT,
    );
    let ended = sim.loading();
    idle_for(&mut sim, 3 * L);

    assert_eq!(ended, None);
    assert_eq!(sim.loading(), None);
    assert_eq!(sim.rig().slots(), [Some(mag(30, 1))]);
    assert_eq!(
        boxed_in(&sim, 0),
        Some(9),
        "no round went in after the move"
    );
}

#[test]
fn a_hand_reload_with_an_empty_magazine_is_allowed_and_leaves_the_chamber_as_it_was() {
    let cases = [
        (rifle_with(10), 10, (true, 0)),
        (rifle_with(0), 14, (false, 0)),
    ];
    for (rifle, done_at, expected) in cases {
        let chambered = rifle.is_chambered();
        let mut sim = hand_reload_sim(rifle, vec![], vec![Item::Magazine(mag(30, 0))], (10, 4));
        let mut script = vec![hand_reloading(Source::Inventory(0))];
        script.extend([idle(); 14]);

        let ticks = run(&mut sim, &script);

        assert!(
            ticks[..done_at].iter().all(Vec::is_empty),
            "chambered {chambered}: {ticks:?}"
        );
        assert_eq!(
            ticks[done_at],
            [Feedback::ReloadDone],
            "chambered {chambered}"
        );
        assert_eq!(sim.rifle().magazine(), &mag(30, 0), "chambered {chambered}");
        assert_eq!(sim_rounds(&sim), expected, "chambered {chambered}");
    }
}

#[test]
fn a_refused_wear_mid_hand_reload_changes_nothing_and_the_reload_finishes() {
    let inventory = || {
        vec![
            Item::Other(ItemId::new("bandage")),
            rig_item("rig_five"),
            Item::Magazine(mag(30, 30)),
        ]
    };
    for from in [0, 5] {
        let mut control = sim_wearing(vec![], inventory());
        let mut sim = sim_wearing(vec![], inventory());
        let mut wear_script = vec![hand_reloading(Source::Inventory(2)), idle(), wearing(from)];
        wear_script.extend([idle(); 8]);
        let mut control_script = vec![hand_reloading(Source::Inventory(2)), idle(), idle()];
        control_script.extend([idle(); 8]);

        let ticks = run(&mut sim, &wear_script);
        run(&mut control, &control_script);

        assert!(ticks[..10].iter().all(Vec::is_empty), "{from}: {ticks:?}");
        assert_eq!(ticks[10], [Feedback::ReloadDone], "{from}");
        assert_eq!(sim.rifle().magazine(), &mag(30, 30), "{from}");
        assert_eq!(sim.loadout(), control.loadout(), "{from}");
        assert_eq!(
            sim.loadout().inventory(),
            [
                Item::Other(ItemId::new("bandage")),
                rig_item("rig_five"),
                Item::Magazine(mag(30, 9))
            ],
            "{from}"
        );
    }
}
