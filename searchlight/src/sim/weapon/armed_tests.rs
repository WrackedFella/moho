use crate::input::InventoryCommand;
use crate::sim::test_fixtures::*;
use crate::sim::*;
use crate::test_support::{DT, ammo_box, flat_floor, named, round_def, test_config, weighing};

/// A magazine of `item` for `well` and `caliber` holding `rounds` of `test_round`, 30 deep, in
/// a `test` slot.
fn a_magazine(item: &str, well: &str, caliber: &str, rounds: u32) -> Magazine {
    let spec = MagazineSpec {
        well: MagazineWell::new(well),
        caliber: Caliber::new(caliber),
        slot: SlotKind::new("test"),
        capacity: 30,
    };
    Magazine::filled(ItemId::new(item), &spec, &ItemId::new("test_round"), rounds)
        .expect("the rounds fit the magazine")
}

/// The weapon `item` for `well`, loaded from a `test`-caliber magazine `magazine` holding
/// `rounds`.
fn a_gun(item: &str, well: &str, magazine: &str, rounds: u32) -> Firearm {
    Firearm::loaded(
        MagazineWell::new(well),
        a_magazine(magazine, well, "test", rounds),
    )
    .expect("the magazine is of the gun's well")
    .with_item(ItemId::new(item))
}

/// A weapon definition: `(cooldown, reload, charge, draw)` ticks, a barrel of `factor` and a
/// muzzle `forward` metres ahead of the eye, on the eye's axis.
fn a_def(
    well: &str,
    slot: WeaponSlotKind,
    (cooldown_ticks, reload_ticks, charge_ticks, draw_ticks): (u32, u32, u32, u32),
    factor: f32,
    forward: f32,
) -> FirearmDef {
    FirearmDef {
        slot,
        draw_ticks,
        one_handed: false,
        well: MagazineWell::new(well),
        fire: FireBehaviour::SemiAuto,
        cooldown_ticks,
        reload_ticks,
        charge_ticks,
        muzzle_velocity_factor: VelocityFactor::try_from(factor).expect("a valid factor"),
        muzzle: MuzzleOffset::new(0.0, 0.0, forward).expect("a muzzle in range"),
    }
}

/// Weapon switching tuning with the rifle held and alone on the player: the rifle (draw 9,
/// cooldown 3, reload 10), a pistol item (sidearm: draw 4, cooldown 2, reload 6, barrel 0.5,
/// muzzle 0.4 m ahead) and an SMG item (long gun: draw 5, cooldown 2, reload 8) defined, with
/// `spares` on the rig.
fn armed_config(spares: Vec<Magazine>) -> SimConfig {
    let mut config = test_config(a_gun("test_rifle", "test", "rifle_mag", 10), spares);
    config.weapons = BTreeMap::from([
        (
            ItemId::new("test_rifle"),
            a_def("test", WeaponSlotKind::LongGun, (3, 10, 0, 9), 1.0, 0.87),
        ),
        (
            ItemId::new("test_pistol"),
            a_def(
                "test_pistol",
                WeaponSlotKind::Sidearm,
                (2, 6, 0, 4),
                0.5,
                0.4,
            ),
        ),
        (
            ItemId::new("test_smg"),
            a_def("test_smg", WeaponSlotKind::LongGun, (2, 8, 0, 5), 1.0, 0.87),
        ),
    ]);
    for name in [
        "test_pistol",
        "test_smg",
        "rifle_mag",
        "half_mag",
        "rifle_spare",
        "pistol_mag",
        "pistol_spare",
        "smg_mag",
    ] {
        config
            .carry
            .items
            .insert(ItemId::new(name), named(name, weighing(0.0)));
    }
    config
        .carry
        .items
        .insert(ItemId::new("round_pistol"), round_def("test_9mm", 30));
    config
}

/// [`armed_config`] with a pistol of 5 rounds worn in the sidearm slot.
fn pistol_worn(spares: Vec<Magazine>) -> SimConfig {
    let mut config = armed_config(spares);
    config.loadout =
        config
            .loadout
            .with_sidearm(a_gun("test_pistol", "test_pistol", "pistol_mag", 5));
    config
}

/// [`armed_config`] with the pistol (5 rounds) in hand and nothing else worn.
fn pistol_in_hand(spares: Vec<Magazine>) -> SimConfig {
    let mut config = armed_config(spares);
    config.loadout = Loadout::holding(
        WeaponSlot::Sidearm,
        a_gun("test_pistol", "test_pistol", "pistol_mag", 5),
        config.loadout.rig().clone(),
    );
    config
}

fn armed_sim(config: SimConfig) -> SearchlightSim {
    SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config)
}

fn switching(slot: WeaponSlot) -> SearchlightCommand {
    SearchlightCommand {
        switch: Some(slot),
        ..SearchlightCommand::default()
    }
}

fn rounds_of(sim: &SearchlightSim, slot: WeaponSlot) -> u32 {
    sim.loadout()
        .weapon(slot)
        .unwrap_or_else(|| panic!("nothing in the {slot:?} slot"))
        .magazine()
        .rounds()
}

fn ticks_with(ticks: &[Vec<Feedback>], wanted: &Feedback) -> Vec<usize> {
    ticks
        .iter()
        .enumerate()
        .filter(|(_, feedback)| feedback.contains(wanted))
        .map(|(tick, _)| tick)
        .collect()
}

/// [`armed_config`] with the SMG (cooldown 2, reload 8, draw 5) in hand with `rounds`, firing
/// as `fire`.
fn smg_in_hand(rounds: u32, fire: FireBehaviour, spares: Vec<Magazine>) -> SimConfig {
    let mut config = armed_config(spares);
    config.loadout = Loadout::new(
        a_gun("test_smg", "test_smg", "smg_mag", rounds),
        config.loadout.rig().clone(),
    );
    config
        .weapons
        .get_mut(&ItemId::new("test_smg"))
        .expect("the SMG is defined")
        .fire = fire;
    config
}

/// A command with the fire input down, a press only when `pressed`.
fn trigger(pressed: bool) -> SearchlightCommand {
    SearchlightCommand {
        fire: pressed,
        fire_held: true,
        ..SearchlightCommand::default()
    }
}

/// The trigger pressed on the first of `ticks` ticks and held on the rest.
fn trigger_held_for(ticks: usize) -> Vec<SearchlightCommand> {
    (0..ticks).map(|tick| trigger(tick == 0)).collect()
}

#[test]
fn holding_the_trigger_on_a_full_auto_weapon_fires_once_per_cooldown() {
    let mut sim = armed_sim(smg_in_hand(10, FireBehaviour::FullAuto, vec![]));

    let ticks = run(&mut sim, &trigger_held_for(10));

    assert_eq!(
        ticks_with(&ticks, &Feedback::Fired),
        [0, 2, 4, 6, 8],
        "5 cooldowns of 2 ticks fire 5 rounds"
    );
    assert_eq!(
        rounds_of(&sim, WeaponSlot::Primary),
        4,
        "10 loaded is 9 in the magazine and 1 chambered; 5 shots leave 4"
    );
}

#[test]
fn holding_the_trigger_on_a_semi_auto_weapon_fires_once() {
    let configs = [
        ("the rifle", armed_config(vec![])),
        (
            "an SMG set to semi-auto",
            smg_in_hand(10, FireBehaviour::SemiAuto, vec![]),
        ),
    ];

    for (who, config) in configs {
        let mut sim = armed_sim(config);

        let ticks = run(&mut sim, &trigger_held_for(15));

        assert_eq!(
            ticks_with(&ticks, &Feedback::Fired),
            [0],
            "{who}: 5 cooldowns held still fire one round"
        );
        assert_eq!(rounds_of(&sim, WeaponSlot::Primary), 8, "{who}");
    }
}

#[test]
fn holding_the_trigger_on_a_full_auto_weapon_fires_once_per_cooldown_under_simple() {
    let mut sim = armed_sim(smg_in_hand(10, FireBehaviour::FullAuto, vec![]));
    let script: Vec<_> = trigger_held_for(10)
        .into_iter()
        .map(|command| SearchlightCommand {
            simple: true,
            ..command
        })
        .collect();

    let ticks = run(&mut sim, &script);

    assert_eq!(ticks_with(&ticks, &Feedback::Fired), [0, 2, 4, 6, 8]);
    assert_eq!(rounds_of(&sim, WeaponSlot::Primary), 4);
}

#[test]
fn a_press_that_is_also_held_fires_one_round_on_a_full_auto_weapon() {
    let mut sim = armed_sim(smg_in_hand(10, FireBehaviour::FullAuto, vec![]));

    let ticks = run(&mut sim, &trigger_held_for(1));

    assert_eq!(ticks_with(&ticks, &Feedback::Fired), [0]);
    assert_eq!(rounds_of(&sim, WeaponSlot::Primary), 8);
}

#[test]
fn a_full_auto_weapon_with_no_cooldown_fires_every_tick_until_dry_and_clicks_once() {
    let mut config = smg_in_hand(3, FireBehaviour::FullAuto, vec![]);
    config
        .weapons
        .get_mut(&ItemId::new("test_smg"))
        .expect("the SMG is defined")
        .cooldown_ticks = 0;
    let mut sim = armed_sim(config);

    let ticks = run(&mut sim, &trigger_held_for(8));

    assert_eq!(ticks_with(&ticks, &Feedback::Fired), [0, 1, 2]);
    assert_eq!(ticks_with(&ticks, &Feedback::Dry), [3]);
}

#[test]
fn a_trigger_held_through_a_switch_to_a_full_auto_weapon_fires_when_the_draw_ends() {
    let mut sim = armed_sim(pistol_worn_with_smg());
    let mut script = vec![trigger(true)];
    script.push(SearchlightCommand {
        fire_held: true,
        ..switching(WeaponSlot::Sidearm)
    });
    script.extend((0..6).map(|_| trigger(false)));

    let ticks = run(&mut sim, &script);

    assert_eq!(
        ticks_with(&ticks, &Feedback::Fired),
        [0, 6],
        "the rifle fires on the press, nothing during the 5-tick draw, the SMG as it ends"
    );
    assert_eq!(ticks[6], [Feedback::Drawn, Feedback::Fired]);
}

#[test]
fn releasing_the_trigger_stops_full_auto_fire() {
    let mut sim = armed_sim(smg_in_hand(10, FireBehaviour::FullAuto, vec![]));
    let mut script = trigger_held_for(3);
    script.extend([idle(); 6]);

    let ticks = run(&mut sim, &script);

    assert_eq!(ticks_with(&ticks, &Feedback::Fired), [0, 2]);
}

#[test]
fn a_new_press_on_an_empty_full_auto_weapon_reports_dry_once_more() {
    let mut sim = armed_sim(smg_in_hand(3, FireBehaviour::FullAuto, vec![]));
    let mut script = trigger_held_for(8);
    script.extend([idle(); 2]);
    script.extend(trigger_held_for(4));

    let ticks = run(&mut sim, &script);

    assert_eq!(
        ticks_with(&ticks, &Feedback::Dry),
        [6, 10],
        "one click per press: {ticks:?}"
    );
}

#[test]
fn full_auto_with_three_rounds_fires_three_and_reports_dry_once() {
    let mut sim = armed_sim(smg_in_hand(3, FireBehaviour::FullAuto, vec![]));

    let ticks = run(&mut sim, &trigger_held_for(10));

    assert_eq!(ticks_with(&ticks, &Feedback::Fired), [0, 2, 4]);
    assert_eq!(
        ticks_with(&ticks, &Feedback::Dry),
        [6],
        "a held trigger on an empty gun clicks once, on the first ready tick: {ticks:?}"
    );
    assert_eq!(rounds_of(&sim, WeaponSlot::Primary), 0);
}

#[test]
fn held_fire_during_a_reload_or_draw_fires_nothing() {
    let spare = a_magazine("smg_mag", "test_smg", "test", 30);
    let mut sim = armed_sim(smg_in_hand(5, FireBehaviour::FullAuto, vec![spare]));
    let mut script = vec![reload()];
    script.extend(trigger_held_for(9));

    let ticks = run(&mut sim, &script);

    assert!(
        ticks[..8].iter().all(Vec::is_empty),
        "no round and no dry click while reloading: {ticks:?}"
    );
    assert_eq!(
        ticks[8],
        [Feedback::ReloadDone, Feedback::Fired],
        "the held trigger fires on the tick the 8-tick reload completes"
    );
    assert_eq!(ticks_with(&ticks, &Feedback::Fired), [8]);
}

#[test]
fn held_fire_during_a_draw_fires_only_when_the_draw_ends() {
    let mut sim = armed_sim(pistol_worn_with_smg());
    let mut script = vec![SearchlightCommand {
        fire_held: true,
        ..switching(WeaponSlot::Sidearm)
    }];
    script.extend((0..6).map(|_| trigger(false)));

    let ticks = run(&mut sim, &script);

    assert!(
        ticks[..5].iter().all(Vec::is_empty),
        "no round and no dry click while drawing: {ticks:?}"
    );
    assert_eq!(
        ticks[5],
        [Feedback::Drawn, Feedback::Fired],
        "the held trigger fires on the tick the 5-tick draw ends"
    );
    assert_eq!(ticks_with(&ticks, &Feedback::Fired), [5]);
}

/// [`armed_config`] with a full-auto SMG of 10 rounds worn in the sidearm slot.
fn pistol_worn_with_smg() -> SimConfig {
    let mut config = armed_config(vec![]);
    config.loadout = config
        .loadout
        .with_sidearm(a_gun("test_smg", "test_smg", "smg_mag", 10));
    config
        .weapons
        .get_mut(&ItemId::new("test_smg"))
        .expect("the SMG is defined")
        .fire = FireBehaviour::FullAuto;
    config
}

#[test]
fn switching_to_the_sidearm_holds_the_pistol_after_its_draw_time_and_it_fires_next() {
    let mut sim = armed_sim(pistol_worn(vec![]));
    let mut script = vec![switching(WeaponSlot::Sidearm)];
    script.extend([idle(); 3]);
    script.push(pull());

    sim.tick(&script[0], DT);
    let held_at_the_press = sim.loadout().held_slot();
    sim.drain_feedback();
    let rest = run(&mut sim, &script[1..]);

    assert_eq!(
        held_at_the_press,
        WeaponSlot::Sidearm,
        "the pistol is in hand as the switch starts"
    );
    assert!(rest[..3].iter().all(Vec::is_empty), "{rest:?}");
    assert_eq!(rest[3], [Feedback::Drawn, Feedback::Fired]);
    assert_eq!(sim.loadout().held_slot(), WeaponSlot::Sidearm);
    assert_eq!(rounds_of(&sim, WeaponSlot::Sidearm), 3, "the pistol fired");
    assert_eq!(rounds_of(&sim, WeaponSlot::Primary), 9, "the rifle did not");
}

#[test]
fn a_pull_during_the_draw_fires_nothing() {
    let mut sim = armed_sim(pistol_worn(vec![]));

    let ticks = run(
        &mut sim,
        &[
            switching(WeaponSlot::Sidearm),
            pull(),
            pull(),
            pull(),
            idle(),
        ],
    );

    assert!(
        ticks[..4].iter().all(Vec::is_empty),
        "no round and no dry click while drawing: {ticks:?}"
    );
    assert_eq!(ticks[4], [Feedback::Drawn]);
    assert_eq!(rounds_of(&sim, WeaponSlot::Sidearm), 4);
    assert_eq!(rounds_of(&sim, WeaponSlot::Primary), 9);
}

#[test]
fn a_reload_during_the_draw_starts_nothing() {
    let spares = vec![
        a_magazine("rifle_spare", "test", "test", 30),
        a_magazine("pistol_spare", "test_pistol", "test", 15),
    ];
    let mut sim = armed_sim(pistol_worn(spares.clone()));

    let ticks = run(
        &mut sim,
        &[switching(WeaponSlot::Sidearm), reload(), idle()],
    );
    let busy = sim.is_reloading();
    let settled = run(&mut sim, &[idle(); 20]);

    assert!(!busy, "no reload starts mid-draw");
    assert!(ticks.iter().flatten().all(|fb| *fb != Feedback::Dry));
    assert!(
        !settled
            .iter()
            .flatten()
            .any(|fb| *fb == Feedback::ReloadDone),
        "{settled:?}"
    );
    assert_eq!(sim.rig().magazines().cloned().collect::<Vec<_>>(), spares);
}

#[test]
fn the_draw_takes_the_drawn_weapons_own_ticks() {
    let mut sim = armed_sim(pistol_worn(vec![]));
    let mut script = vec![switching(WeaponSlot::Sidearm)];
    script.extend([idle(); 4]);
    script.push(switching(WeaponSlot::Primary));
    script.extend([idle(); 12]);

    let ticks = run(&mut sim, &script);

    assert_eq!(
        ticks_with(&ticks, &Feedback::Drawn),
        [4, 14],
        "the pistol takes 4 ticks, the rifle 9 from tick 5"
    );
    assert_eq!(sim.loadout().held_slot(), WeaponSlot::Primary);
}

#[test]
fn a_switch_mid_reload_leaves_the_old_magazine_in_the_rifle() {
    let spare = a_magazine("rifle_spare", "test", "test", 30);
    let mut config = pistol_worn(vec![spare.clone()]);
    config.loadout = Loadout::new(
        a_gun("test_rifle", "test", "half_mag", 15),
        config.loadout.rig().clone(),
    )
    .with_sidearm(a_gun("test_pistol", "test_pistol", "pistol_mag", 5));
    let mut sim = armed_sim(config);

    let ticks = run(
        &mut sim,
        &[reload(), idle(), idle(), switching(WeaponSlot::Sidearm)],
    );
    let mid = sim.is_reloading();
    let rest = run(&mut sim, &[idle(); 20]);

    assert!(!mid, "the switch ended the reload");
    assert!(
        !ticks
            .iter()
            .chain(&rest)
            .flatten()
            .any(|fb| *fb == Feedback::ReloadDone),
        "no magazine was seated"
    );
    let rifle = sim
        .loadout()
        .weapon(WeaponSlot::Primary)
        .expect("the rifle is still worn");
    assert_eq!(rifle.magazine().item(), &ItemId::new("half_mag"));
    assert_eq!(rifle.magazine().rounds(), 14);
    assert_eq!(sim.rig().magazines().cloned().collect::<Vec<_>>(), [spare]);
    assert_eq!(sim.loadout().inventory(), []);
}

#[test]
fn a_switch_mid_hand_reload_returns_a_hand_reloads_magazine_to_the_inventory() {
    let spare = a_magazine("rifle_spare", "test", "test", 30);
    let mut config = pistol_worn(vec![]);
    config.loadout = config
        .loadout
        .with_inventory(vec![rag(), Item::Magazine(spare.clone())]);
    let mut sim = armed_sim(config);

    let ticks = run(
        &mut sim,
        &[
            asking(InventoryCommand::HandReload {
                from: Source::Inventory(1),
            }),
            idle(),
            switching(WeaponSlot::Sidearm),
        ],
    );
    let mid = (sim.is_reloading(), sim.loadout().staged().cloned());
    let rest = run(&mut sim, &[idle(); 20]);

    assert_eq!(mid, (false, None), "nothing is in hand or being seated");
    assert!(
        !ticks
            .iter()
            .chain(&rest)
            .flatten()
            .any(|fb| *fb == Feedback::ReloadDone),
        "no magazine was seated"
    );
    assert_eq!(
        sim.loadout().inventory(),
        [rag(), Item::Magazine(spare)],
        "the staged magazine is back at the end of the inventory"
    );
    assert_eq!(rounds_of(&sim, WeaponSlot::Primary), 9);
}

#[test]
fn the_pistol_reloads_and_cools_on_its_own_numbers() {
    let spare = a_magazine("pistol_spare", "test_pistol", "test", 15);
    let mut cooling = armed_sim(pistol_in_hand(vec![]));
    let mut reloading = armed_sim(pistol_in_hand(vec![spare]));

    let shots = run(&mut cooling, &[pull(); 6]);
    let mut script = vec![reload()];
    script.extend([idle(); 5]);
    script.push(pull());
    let reloaded = run(&mut reloading, &script);

    assert_eq!(
        fired_on(&shots),
        [0, 2, 4],
        "a 2-tick cooldown, not the rifle's 3"
    );
    assert_eq!(
        reloaded[6],
        [Feedback::ReloadDone, Feedback::Fired],
        "a 6-tick reload, not the rifle's 10: {reloaded:?}"
    );
    assert!(reloaded[..6].iter().all(Vec::is_empty), "{reloaded:?}");
}

/// The first round in the air after one pull by `config`'s player, and where the eye was.
fn first_round_of(config: SimConfig) -> (RoundInFlight, Vec3) {
    let mut sim = armed_sim(config);
    sim.tick(&pull(), DT);
    let round = sim
        .rounds_in_flight()
        .first()
        .cloned()
        .expect("one pull sends one round");
    (round, sim.player_eye())
}

#[test]
fn the_pistol_shot_uses_its_own_muzzle_velocity_factor_and_muzzle() {
    let (rifle, rifle_eye) = first_round_of(armed_config(vec![]));
    let (pistol, pistol_eye) = first_round_of(pistol_in_hand(vec![]));

    let speeds = (
        rifle.flight.velocity.length(),
        pistol.flight.velocity.length(),
    );
    let ahead = (
        rifle.flight.position.z - rifle_eye.z,
        pistol.flight.position.z - pistol_eye.z,
    );

    assert!((speeds.0 - 940.0).abs() < 0.5, "{speeds:?}");
    assert!((speeds.1 - 470.0).abs() < 0.5, "the 0.5 barrel: {speeds:?}");
    assert!((ahead.0 - 0.87).abs() < 0.02, "{ahead:?}");
    assert!(
        (ahead.1 - 0.4).abs() < 0.02,
        "the pistol's muzzle: {ahead:?}"
    );
}

#[test]
fn pistol_rounds_load_both_magazines() {
    let mut config = armed_config(vec![]);
    let twelve_deep = |item: &str, well: &str| {
        let spec = MagazineSpec {
            well: MagazineWell::new(well),
            caliber: Caliber::new("test_9mm"),
            slot: SlotKind::new("test"),
            capacity: 12,
        };
        Item::Magazine(
            Magazine::filled(ItemId::new(item), &spec, &ItemId::new("round_pistol"), 0)
                .expect("an empty magazine"),
        )
    };
    config.loadout = config.loadout.with_inventory(vec![
        twelve_deep("pistol_mag", "test_pistol"),
        twelve_deep("smg_mag", "test_smg"),
        ammo_box("round_pistol", 20),
    ]);
    let mut sim = armed_sim(config);

    sim.tick(&loading(Source::Inventory(0), 2), DT);
    idle_for(&mut sim, 20 * L);
    sim.tick(&loading(Source::Inventory(1), 2), DT);
    idle_for(&mut sim, 20 * L);

    let loaded = |index: usize| {
        let magazine = magazine_at(&sim, index);
        (
            magazine.rounds(),
            magazine
                .round_items()
                .iter()
                .all(|round| *round == ItemId::new("round_pistol")),
        )
    };
    let (pistol, smg) = (loaded(0), loaded(1));
    assert!(
        pistol.0 > 0 && smg.0 > 0,
        "both magazines took rounds: {pistol:?} {smg:?}"
    );
    assert!(pistol.1 && smg.1, "only pistol rounds went in");
    assert_eq!(
        pistol.0 + smg.0 + boxed_in(&sim, 2).unwrap_or(0),
        20,
        "every round of the box is in a magazine or still in the box"
    );
}

#[test]
fn an_equip_command_on_the_gear_screen_puts_the_pack_weapon_in_its_free_slot() {
    let mut config = armed_config(vec![]);
    config.loadout = config.loadout.with_inventory(vec![
        rag(),
        Item::Weapon(a_gun("test_pistol", "test_pistol", "pistol_mag", 5)),
    ]);
    let mut sim = armed_sim(config);

    sim.tick(
        &asking(InventoryCommand::Equip {
            from: Source::Inventory(1),
        }),
        DT,
    );

    assert_eq!(
        sim.loadout()
            .weapon(WeaponSlot::Sidearm)
            .and_then(Firearm::item),
        Some(&ItemId::new("test_pistol"))
    );
    assert_eq!(sim.loadout().inventory(), [rag()]);
    assert_eq!(
        sim.loadout().held_slot(),
        WeaponSlot::Primary,
        "equipping does not change what is in hand"
    );
}

#[test]
fn an_equip_command_from_an_open_body_takes_its_weapon_into_a_free_slot() {
    let mut config = armed_config(vec![]);
    config.enemy.sight_range = 0.5;
    config.enemy.patrol_speed = 0.0;
    config.enemy_remains = Remains {
        carried: vec![
            rag(),
            Item::Weapon(a_gun("test_smg", "test_smg", "smg_mag", 0)),
        ],
        ..Remains::default()
    };
    let mut sim = looting_sim(config);

    sim.tick(
        &asking(InventoryCommand::Equip {
            from: Source::BodyCarried(1),
        }),
        DT,
    );

    assert_eq!(
        sim.loadout()
            .weapon(WeaponSlot::Secondary)
            .and_then(Firearm::item),
        Some(&ItemId::new("test_smg"))
    );
    assert_eq!(sim.bodies()[&0].remains.carried, [rag()]);
}

#[test]
fn a_refused_switch_cancels_no_reload_starts_no_draw_and_blocks_no_fire() {
    let spare = a_magazine("rifle_spare", "test", "test", 30);
    for refused in [WeaponSlot::Secondary, WeaponSlot::Primary] {
        let mut sim = armed_sim(pistol_worn(vec![spare.clone()]));

        let ticks = run(&mut sim, &[reload(), idle(), switching(refused)]);
        let rest = run(&mut sim, &[idle(); 12]);

        assert!(
            ticks
                .iter()
                .chain(&rest)
                .flatten()
                .any(|fb| *fb == Feedback::ReloadDone),
            "{refused:?}: the reload ran to its end"
        );
        assert!(
            ticks
                .iter()
                .chain(&rest)
                .flatten()
                .all(|fb| *fb != Feedback::Drawn),
            "{refused:?}: no draw started"
        );
        assert_eq!(sim.loadout().held_slot(), WeaponSlot::Primary);
        assert_eq!(
            sim.loadout()
                .weapon(WeaponSlot::Primary)
                .map(|rifle| rifle.magazine().item().clone()),
            Some(ItemId::new("rifle_spare")),
            "{refused:?}: the new magazine seated"
        );
    }
    for refused in [WeaponSlot::Secondary, WeaponSlot::Sidearm] {
        let mut sim = armed_sim(pistol_worn(vec![]));

        let ticks = run(
            &mut sim,
            &[
                switching(WeaponSlot::Sidearm),
                switching(refused),
                idle(),
                idle(),
                idle(),
                pull(),
            ],
        );

        assert_eq!(
            ticks_with(&ticks, &Feedback::Drawn),
            [4],
            "{refused:?}: the first draw ends on its own time and no second starts"
        );
        assert_eq!(ticks[5], [Feedback::Fired], "{refused:?}: the pull fires");
        assert_eq!(rounds_of(&sim, WeaponSlot::Sidearm), 3);
    }
}

fn pistol_twelve_deep(item: &str) -> Item {
    let spec = MagazineSpec {
        well: MagazineWell::new("test_pistol"),
        caliber: Caliber::new("test_9mm"),
        slot: SlotKind::new("test"),
        capacity: 12,
    };
    Item::Magazine(
        Magazine::filled(ItemId::new(item), &spec, &ItemId::new("round_pistol"), 0)
            .expect("an empty magazine"),
    )
}

fn switching_and_pulling(slot: WeaponSlot) -> SearchlightCommand {
    SearchlightCommand {
        switch: Some(slot),
        fire: true,
        ..SearchlightCommand::default()
    }
}
#[test]
fn a_hand_reload_during_a_draw_is_refused_and_stages_nothing() {
    let spare = Item::Magazine(a_magazine("pistol_spare", "test_pistol", "test", 15));
    let mut config = pistol_worn(vec![]);
    config.loadout = config.loadout.with_inventory(vec![spare.clone()]);
    let mut sim = armed_sim(config);

    let ticks = run(
        &mut sim,
        &[
            switching(WeaponSlot::Sidearm),
            asking(InventoryCommand::HandReload {
                from: Source::Inventory(0),
            }),
        ],
    );
    let during = (
        sim.is_reloading(),
        sim.loadout().staged().cloned(),
        sim.loadout().inventory().to_vec(),
    );
    let rest = run(&mut sim, &[idle(); 20]);

    assert_eq!(during, (false, None, vec![spare.clone()]));
    assert!(
        ticks
            .iter()
            .chain(&rest)
            .flatten()
            .all(|fb| *fb != Feedback::ReloadDone),
        "no magazine was seated"
    );
    assert!(
        !sim.is_reloading(),
        "nothing latched to start after the draw"
    );
    assert_eq!(sim.loadout().inventory(), [spare]);
    assert_eq!(rounds_of(&sim, WeaponSlot::Sidearm), 4);
}

#[test]
fn a_key_reload_pressed_during_a_draw_does_not_start_when_the_draw_ends() {
    let spares = vec![a_magazine("pistol_spare", "test_pistol", "test", 15)];
    let mut sim = armed_sim(pistol_worn(spares.clone()));

    let ticks = run(
        &mut sim,
        &[switching(WeaponSlot::Sidearm), idle(), reload(), idle()],
    );
    assert!(
        ticks.iter().all(Vec::is_empty),
        "no click and no reload mid-draw: {ticks:?}"
    );
    let rest = run(&mut sim, &[idle(); 4]);
    let busy_after_the_draw = sim.is_reloading();
    let settled = run(&mut sim, &[idle(); 20]);

    assert_eq!(ticks_with(&rest, &Feedback::Drawn), [0], "{rest:?}");
    assert!(!busy_after_the_draw, "the draw end did not start a reload");
    assert!(
        settled
            .iter()
            .flatten()
            .all(|fb| *fb != Feedback::ReloadDone),
        "{settled:?}"
    );
    assert_eq!(sim.rig().magazines().cloned().collect::<Vec<_>>(), spares);
}

#[test]
fn switching_back_mid_draw_restarts_the_draw_for_the_primary_and_the_pistol_never_fires() {
    let mut sim = armed_sim(pistol_worn(vec![]));
    let mut script = vec![
        switching_and_pulling(WeaponSlot::Sidearm),
        pull(),
        switching_and_pulling(WeaponSlot::Primary),
    ];
    script.extend([pull(); 9]);

    let ticks = run(&mut sim, &script);

    assert_eq!(
        sim.loadout().held_slot(),
        WeaponSlot::Primary,
        "the rifle is in hand again"
    );
    assert_eq!(
        ticks_with(&ticks, &Feedback::Drawn),
        [11],
        "one Drawn, at 2 + the rifle's 9 draw ticks: {ticks:?}"
    );
    assert!(
        ticks[..11].iter().all(Vec::is_empty),
        "no shot or click before the draw ends: {ticks:?}"
    );
    assert_eq!(ticks[11], [Feedback::Drawn, Feedback::Fired]);
    assert_eq!(
        rounds_of(&sim, WeaponSlot::Sidearm),
        4,
        "the pistol never fired"
    );
    assert_eq!(
        rounds_of(&sim, WeaponSlot::Primary),
        8,
        "the rifle fired once"
    );
}

#[test]
fn switching_while_dead_does_nothing_and_a_restart_rebuilds_the_kit_with_the_primary_held() {
    let config = pistol_worn(vec![]);
    let start = config.loadout.clone();
    let mut dead_first = armed_sim(config.clone());
    dead_first.kill_player();
    dead_first.tick(&idle(), DT);
    dead_first.drain_feedback();
    let mut sim = armed_sim(config);
    sim.tick(&switching(WeaponSlot::Sidearm), DT);
    sim.kill_player();
    sim.tick(&idle(), DT);
    sim.drain_feedback();

    let dead_ticks = run(&mut dead_first, &[switching(WeaponSlot::Sidearm), idle()]);
    sim.tick(&switching(WeaponSlot::Primary), DT);
    let held_dead = sim.loadout().held_slot();
    sim.tick(&restart_now(), DT);
    sim.drain_feedback();
    let rebuilt = sim.loadout().clone();
    let after = run(&mut sim, &[pull()]);

    assert_eq!(dead_first.loadout().held_slot(), WeaponSlot::Primary);
    assert!(dead_ticks.iter().all(Vec::is_empty), "{dead_ticks:?}");
    assert_eq!(
        held_dead,
        WeaponSlot::Sidearm,
        "a switch while dead changes nothing"
    );
    assert_eq!(rebuilt, start);
    assert_eq!(rebuilt.held_slot(), WeaponSlot::Primary);
    assert_eq!(after[0], [Feedback::Fired], "no draw is running: {after:?}");
}

fn weighted(mut config: SimConfig) -> SimConfig {
    for (name, kg) in [("test_smg", 2.0), ("smg_mag", 0.5)] {
        config
            .carry
            .items
            .insert(ItemId::new(name), named(name, weighing(kg)));
    }
    config
}

#[test]
fn equipping_from_the_inventory_leaves_the_load_and_from_a_body_raises_it_by_that_weapon() {
    let smg = || Item::Weapon(a_gun("test_smg", "test_smg", "smg_mag", 0));
    let mut packed = weighted(armed_config(vec![]));
    packed.loadout = packed.loadout.with_inventory(vec![rag(), smg()]);
    let mut sim = armed_sim(packed);
    let mut looted = weighted(armed_config(vec![]));
    looted.enemy.sight_range = 0.5;
    looted.enemy.patrol_speed = 0.0;
    looted.enemy_remains = Remains {
        carried: vec![rag(), smg()],
        ..Remains::default()
    };
    let mut at_a_body = looting_sim(looted);

    let (pack_before, body_before) = (sim.load_kg(), at_a_body.load_kg());
    sim.tick(
        &asking(InventoryCommand::Equip {
            from: Source::Inventory(1),
        }),
        DT,
    );
    at_a_body.tick(
        &asking(InventoryCommand::Equip {
            from: Source::BodyCarried(1),
        }),
        DT,
    );

    assert!(
        sim.loadout().weapon(WeaponSlot::Secondary).is_some(),
        "the pack weapon was equipped"
    );
    assert!(
        at_a_body.loadout().weapon(WeaponSlot::Secondary).is_some(),
        "the body weapon was equipped"
    );
    assert!(
        (sim.load_kg() - pack_before).abs() < 1e-4,
        "{} vs {pack_before}",
        sim.load_kg()
    );
    assert!(
        (at_a_body.load_kg() - body_before - 2.5).abs() < 1e-4,
        "{} vs {body_before} + the 2 kg SMG and its 0.5 kg magazine",
        at_a_body.load_kg()
    );
}

#[test]
fn a_key_reload_with_the_pistol_in_hand_takes_a_pistol_magazine_and_its_own_charge_time() {
    let mut config = armed_config(vec![
        a_magazine("rifle_spare", "test", "test", 30),
        a_magazine("pistol_spare", "test_pistol", "test", 15),
    ]);
    config.loadout =
        config
            .loadout
            .with_sidearm(a_gun("test_pistol", "test_pistol", "pistol_mag", 0));
    for (item, charge) in [("test_rifle", 7), ("test_pistol", 3)] {
        config
            .weapons
            .get_mut(&ItemId::new(item))
            .expect("a defined weapon")
            .charge_ticks = charge;
    }
    let mut sim = armed_sim(config);
    let mut script = vec![
        switching(WeaponSlot::Sidearm),
        idle(),
        idle(),
        idle(),
        idle(),
    ];
    script.push(reload());
    script.extend([idle(); 12]);

    let ticks = run(&mut sim, &script);

    assert_eq!(
        ticks_with(&ticks, &Feedback::ReloadDone),
        [14],
        "6 reload + the pistol's 3 charge ticks from tick 5, not the rifle's 7: {ticks:?}"
    );
    assert_eq!(
        sim.loadout()
            .weapon(WeaponSlot::Sidearm)
            .map(|pistol| pistol.magazine().item().clone()),
        Some(ItemId::new("pistol_spare"))
    );
    assert_eq!(
        sim.rig()
            .magazines()
            .map(|magazine| magazine.item().clone())
            .collect::<Vec<_>>(),
        [ItemId::new("rifle_spare")],
        "the rifle's magazine stayed in the rig"
    );
}

#[test]
fn the_weapon_in_hand_is_named_by_its_own_item() {
    let mut sim = armed_sim(pistol_worn(vec![]));

    let rifle = sim.held_weapon_name().to_owned();
    sim.tick(&switching(WeaponSlot::Sidearm), DT);
    let pistol = sim.held_weapon_name().to_owned();

    assert_eq!(
        (rifle.as_str(), pistol.as_str()),
        ("test_rifle", "test_pistol")
    );
}

#[test]
fn switching_does_not_end_a_running_round_load() {
    let setup = || {
        let mut config = pistol_worn(vec![]);
        config.loadout = config.loadout.with_inventory(vec![
            pistol_twelve_deep("pistol_mag"),
            ammo_box("round_pistol", 20),
        ]);
        armed_sim(config)
    };
    let (mut switched, mut control) = (setup(), setup());

    switched.tick(&loading(Source::Inventory(0), 1), DT);
    control.tick(&loading(Source::Inventory(0), 1), DT);
    switched.tick(&switching(WeaponSlot::Sidearm), DT);
    control.tick(&idle(), DT);
    idle_for(&mut switched, 4 * L);
    idle_for(&mut control, 4 * L);
    let midway = magazine_at(&switched, 0).rounds();
    idle_for(&mut switched, 12 * L);

    assert_eq!(switched.loadout().held_slot(), WeaponSlot::Sidearm);
    assert!(
        midway >= 3,
        "the load kept going through the switch: {midway}"
    );
    assert_eq!(midway, magazine_at(&control, 0).rounds());
    assert_eq!(magazine_at(&switched, 0).rounds(), 12, "the load finished");
    assert_eq!(boxed_in(&switched, 1), Some(8));
}

#[test]
fn a_switch_during_a_cooldown_starts_the_draw_and_the_old_cooldown_adds_nothing() {
    let mut sim = armed_sim(pistol_worn(vec![]));
    let mut script = vec![pull(), switching_and_pulling(WeaponSlot::Sidearm)];
    script.extend([pull(); 6]);

    let ticks = run(&mut sim, &script);

    assert_eq!(fired_on(&ticks), [0, 5, 7], "{ticks:?}");
    assert_eq!(
        ticks_with(&ticks, &Feedback::Drawn),
        [5],
        "the pistol is drawn 4 ticks after the press"
    );
    assert_eq!(
        rounds_of(&sim, WeaponSlot::Primary),
        8,
        "the rifle fired once"
    );
    assert_eq!(
        rounds_of(&sim, WeaponSlot::Sidearm),
        2,
        "the pistol fired twice"
    );
}
