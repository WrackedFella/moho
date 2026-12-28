//! A magazine keeps loading while the player does other things on the gear screen.

use super::test_fixtures::*;
use super::*;
use crate::input::InventoryCommand;
use crate::test_support::{
    DT, ammo_box, flat_floor, mag, named, rig_spec, test_config, weighing, with_round_defs,
};

/// The magazine being loaded: empty, so every round it takes shows.
fn loading_mag() -> Item {
    Item::Magazine(mag(30, 0))
}

/// A sim carrying `inventory`, the rifle holding 5 rounds and the rig having one free `test`
/// slot. Knows the test rounds, the gear the wear tests name and a pistol to equip.
fn gear_screen_sim(inventory: Vec<Item>) -> SearchlightSim {
    let rifle = rifle_with(5).with_item(ItemId::new("test_rifle"));
    let mut config = with_round_defs(with_gear_to_wear(
        test_config(rifle.clone(), vec![]),
        vec![],
    ));
    config.loadout = Loadout::new(rifle, Rig::new(ItemId::new("test_rig"), &rig_spec(1)))
        .with_inventory(inventory);
    for (name, slot, well) in [
        ("test_rifle", WeaponSlotKind::LongGun, "test"),
        ("test_pistol", WeaponSlotKind::Sidearm, "pistol"),
    ] {
        config.weapons.insert(
            ItemId::new(name),
            FirearmDef {
                slot,
                draw_ticks: 0,
                one_handed: false,
                well: MagazineWell::new(well),
                fire: FireBehaviour::SemiAuto,
                cooldown_ticks: 3,
                remove_ticks: 4,
                seat_ticks: 6,
                charge_ticks: 0,
                check_ticks: crate::test_support::TEST_CHECK_TICKS,
                check_look_at: crate::test_support::test_look_at(),
                muzzle_velocity_factor: VelocityFactor::default(),
                muzzle: MuzzleOffset::new(0.0, 0.0, 0.87).expect("a muzzle in range"),
            },
        );
        config
            .carry
            .items
            .insert(ItemId::new(name), named(name, weighing(0.0)));
    }
    SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config)
}

fn a_pistol() -> Item {
    let spec = MagazineSpec {
        well: MagazineWell::new("pistol"),
        caliber: Caliber::new("test"),
        slot: SlotKind::new("test"),
        capacity: 10,
    };
    let magazine = Magazine::filled(
        ItemId::new("test_mag"),
        &spec,
        &ItemId::new("test_round"),
        3,
    )
    .expect("the rounds fit");
    Item::Weapon(
        Firearm::loaded(MagazineWell::new("pistol"), magazine)
            .expect("the magazine is of the pistol's well")
            .with_item(ItemId::new("test_pistol")),
    )
}

/// What the player does while the magazine loads, and what shows that it took effect.
struct Action {
    label: &'static str,
    inventory: Vec<Item>,
    command: InventoryCommand,
    took_effect: fn(&SearchlightSim) -> bool,
}

#[test]
fn each_other_inventory_action_leaves_the_load_running() {
    let actions = [
        Action {
            label: "puts another magazine in a rig slot",
            inventory: vec![
                Item::Magazine(mag(30, 5)),
                loading_mag(),
                ammo_box("test_round", 10),
            ],
            command: InventoryCommand::Move {
                from: Source::Inventory(0),
                to: Place::MagazineSlots,
            },
            took_effect: |sim| sim.rig().slots() == [Some(mag(30, 5))],
        },
        Action {
            label: "equips a weapon that lies earlier in the inventory",
            inventory: vec![a_pistol(), loading_mag(), ammo_box("test_round", 10)],
            command: InventoryCommand::Equip {
                from: Source::Inventory(0),
            },
            took_effect: |sim| {
                sim.loadout()
                    .weapon(WeaponSlot::Sidearm)
                    .and_then(Firearm::item)
                    == Some(&ItemId::new("test_pistol"))
            },
        },
        Action {
            label: "puts on a backpack",
            inventory: vec![
                Item::Other(Piece::new(ItemId::new("pack_big"))),
                loading_mag(),
                ammo_box("test_round", 10),
            ],
            command: InventoryCommand::Wear { from: 0 },
            took_effect: |sim| sim.loadout().backpack() == Some(&ItemId::new("pack_big")),
        },
    ];

    for action in actions {
        let mut sim = gear_screen_sim(action.inventory);
        sim.tick(&loading(Source::Inventory(1), 2), DT);
        idle_for(&mut sim, L);
        assert_eq!(
            sim.loading(),
            Some(Source::Inventory(1)),
            "{}",
            action.label
        );
        let (rounds_before, box_before) = (magazine_at(&sim, 1).rounds(), boxed_in(&sim, 2));

        sim.tick(&asking(action.command), DT);
        let after_the_action = (sim.loading(), (action.took_effect)(&sim));
        idle_for(&mut sim, 3 * L);

        let label = action.label;
        assert_eq!(
            after_the_action,
            (Some(Source::Inventory(0)), true),
            "{label}: it took effect and the load follows its magazine"
        );
        assert_eq!(sim.loading(), Some(Source::Inventory(0)), "{label}");
        let rounds_after = magazine_at(&sim, 0).rounds();
        assert!(
            rounds_after >= rounds_before + 2,
            "{label}: the same magazine kept loading, {rounds_before} to {rounds_after}"
        );
        assert_eq!(
            boxed_in(&sim, 1),
            box_before.map(|left| left - (rounds_after - rounds_before)),
            "{label}: the rounds came from the same box"
        );
    }
}

#[test]
fn a_load_ended_by_moving_its_box_leaves_no_countdown_behind() {
    let mut sim = gear_screen_sim(vec![loading_mag(), ammo_box("test_round", 10)]);
    sim.tick(&loading(Source::Inventory(0), 1), DT);
    idle_for(&mut sim, 1);

    sim.tick(
        &asking(InventoryCommand::Move {
            from: Source::Inventory(1),
            to: Place::Inventory,
        }),
        DT,
    );
    let ended = sim.loading();
    idle_for(&mut sim, 3 * L);
    let rounds_after_the_old_countdown = magazine_at(&sim, 0).rounds();
    sim.tick(&loading(Source::Inventory(0), 1), DT);
    idle_for(&mut sim, 1);
    let rounds_before_a_full_load_time = magazine_at(&sim, 0).rounds();
    idle_for(&mut sim, 2 * L);

    assert_eq!(ended, None);
    assert_eq!(
        rounds_after_the_old_countdown, 0,
        "no round after the box left"
    );
    assert_eq!(
        rounds_before_a_full_load_time, 0,
        "a fresh load waits its whole load time"
    );
    assert!(magazine_at(&sim, 0).rounds() >= 1, "the fresh load runs");
}

#[test]
fn a_second_load_replaces_the_first() {
    let mut sim = gear_screen_sim(vec![
        loading_mag(),
        loading_mag(),
        ammo_box("test_round", 10),
    ]);

    sim.tick(&loading(Source::Inventory(0), 2), DT);
    sim.tick(&loading(Source::Inventory(1), 2), DT);
    idle_for(&mut sim, 3 * L);

    assert_eq!(sim.loading(), Some(Source::Inventory(1)));
    assert_eq!(
        magazine_at(&sim, 0).rounds(),
        0,
        "the first load was replaced"
    );
    assert!(
        magazine_at(&sim, 1).rounds() >= 2,
        "the second keeps loading"
    );
}

#[test]
fn a_search_that_starts_and_is_cancelled_leaves_no_load_running() {
    let mut config = with_round_defs(loot_config(two_magazines()));
    config.search_ticks = 90;
    config.loadout = config
        .loadout
        .with_inventory(vec![loading_mag(), ammo_box("test_round", 10)]);
    let mut sim = sim_with_a_body(config, &[]);
    look_down_at_the_body(&mut sim);
    sim.tick(&loading(Source::Inventory(0), 1), DT);
    assert_eq!(sim.loading(), Some(Source::Inventory(0)));

    sim.tick(&using(), DT);
    let while_searching = sim.loading();
    let turned_away = SearchlightCommand {
        inventory: Some(InventoryCommand::Wear { from: 5 }),
        ..turning(std::f32::consts::PI, 0.0)
    };
    sim.tick(&turned_away, DT);
    let rounds = magazine_at(&sim, 0).rounds();
    idle_for(&mut sim, 4 * L);

    assert_eq!(while_searching, None, "a search ends the load");
    assert_eq!(sim.body_in_view(), None, "the body left view");
    assert_eq!(sim.loading(), None);
    assert_eq!(
        magazine_at(&sim, 0).rounds(),
        rounds,
        "no round lands after the search"
    );
}
